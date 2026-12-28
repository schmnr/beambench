use std::{
    io,
    time::{Duration, Instant},
};

use thiserror::Error;

use crate::{
    LihuiyuCompiledJob, LihuiyuPacket,
    protocol::{
        LihuiyuPadding, LihuiyuProtocolError, LihuiyuStatus, encode_epp_bulk_write, encode_packet,
        parse_status_reply, status_bulk_request,
    },
};

pub trait LihuiyuUsbIo {
    /// Put the CH341 interface into EPP 1.9 mode and clear stale buffers.
    fn initialize_epp_1_9(&mut self, timeout: Duration) -> io::Result<()>;
    fn bulk_write(&mut self, data: &[u8], timeout: Duration) -> io::Result<usize>;
    fn bulk_read(&mut self, maximum: usize, timeout: Duration) -> io::Result<Vec<u8>>;

    /// Submit once. Native USB can keep a slow write in flight between ticks.
    /// Synchronous implementations always return the completed byte count.
    fn start_job_write(&mut self, data: &[u8], timeout: Duration) -> io::Result<Option<usize>> {
        self.bulk_write(data, timeout).map(Some)
    }

    fn poll_job_write(&mut self, _wait: Duration) -> io::Result<Option<usize>> {
        Err(io::Error::other("No Lihuiyu USB write in progress"))
    }

    fn cancel_job_write(&mut self) {}
}

impl<T: LihuiyuUsbIo + ?Sized> LihuiyuUsbIo for Box<T> {
    fn initialize_epp_1_9(&mut self, timeout: Duration) -> io::Result<()> {
        (**self).initialize_epp_1_9(timeout)
    }

    fn bulk_write(&mut self, data: &[u8], timeout: Duration) -> io::Result<usize> {
        (**self).bulk_write(data, timeout)
    }

    fn bulk_read(&mut self, maximum: usize, timeout: Duration) -> io::Result<Vec<u8>> {
        (**self).bulk_read(maximum, timeout)
    }

    fn start_job_write(&mut self, data: &[u8], timeout: Duration) -> io::Result<Option<usize>> {
        (**self).start_job_write(data, timeout)
    }

    fn poll_job_write(&mut self, wait: Duration) -> io::Result<Option<usize>> {
        (**self).poll_job_write(wait)
    }

    fn cancel_job_write(&mut self) {
        (**self).cancel_job_write();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LihuiyuTransferConfig {
    pub io_timeout: Duration,
    /// Overall deadline for a single job write while buffered motion drains.
    pub job_write_timeout: Duration,
    pub status_attempts: u16,
    /// Separate, much larger budget for Busy polls. Busy means the controller
    /// is alive and executing buffered work, which routinely lasts longer than
    /// the `status_attempts` window mid-burn; only a genuinely wedged
    /// controller should exhaust this budget.
    pub busy_status_attempts: u32,
    pub status_delay: Duration,
    /// Total sends allowed after explicit checksum rejection, including the
    /// initial send. Ambiguous I/O is never retried.
    pub checksum_attempts: u8,
}

impl Default for LihuiyuTransferConfig {
    fn default() -> Self {
        Self {
            io_timeout: Duration::from_millis(1_500),
            job_write_timeout: Duration::from_secs(60),
            status_attempts: 500,
            // ~5 minutes: 50 polls at 2ms, then backed off to 20ms.
            busy_status_attempts: 15_000,
            status_delay: Duration::from_millis(2),
            checksum_attempts: 3,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LihuiyuTransferPhase {
    Preparing,
    Transferring,
    Complete,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LihuiyuTransferProgress {
    pub phase: LihuiyuTransferPhase,
    pub packets_acknowledged: usize,
    pub total_packets: usize,
    pub send_attempts: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LihuiyuTransferReceipt {
    pub packets_acknowledged: usize,
    pub send_attempts: usize,
    pub checksum_rejections: usize,
    pub observed_terminal_status: bool,
}

// The CH341 can hold an OUT transfer while the controller executes previously
// accepted motion. Give that single submission time to drain without holding
// the session lock for the whole wait. Identity, reads and commands retain
// their shorter timeouts.
const STOP_IO_LIMIT: Duration = Duration::from_millis(250);
pub(crate) const WRITE_POLL: Duration = Duration::from_millis(5);

#[derive(Debug, Clone, Copy)]
enum JobWrite {
    Status,
    Packet(usize),
}

impl JobWrite {
    fn expected(self) -> usize {
        match self {
            Self::Status => status_bulk_request().len(),
            Self::Packet(len) => len,
        }
    }
}

/// Resumable job-transfer cursor. Tracks the in-flight packet and the
/// bounded-wait budgets so a transfer can be advanced in small steps without
/// holding shared locks for the whole upload.
#[derive(Debug)]
pub struct LihuiyuJobTransfer {
    index: usize,
    total: usize,
    attempt: u8,
    awaiting_ack: bool,
    pending_write: Option<(JobWrite, Instant)>,
    observed_preflight_terminal: bool,
    pending_ack_terminal: bool,
    checksum_rejections: usize,
    observed_terminal_status: bool,
    attempts_before: usize,
    busy_polls: u32,
    status_polls: u16,
}

impl LihuiyuJobTransfer {
    #[cfg(test)]
    pub(crate) fn age_write(&mut self, elapsed: Duration) {
        self.pending_write.as_mut().unwrap().1 -= elapsed;
    }

    pub const fn packets_acknowledged(&self) -> usize {
        self.index
    }

    pub const fn total_packets(&self) -> usize {
        self.total
    }

    fn receipt<I>(&self, transport: &LihuiyuTransport<I>) -> LihuiyuTransferReceipt {
        LihuiyuTransferReceipt {
            packets_acknowledged: self.index,
            send_attempts: transport.send_attempts - self.attempts_before,
            checksum_rejections: self.checksum_rejections,
            observed_terminal_status: self.observed_terminal_status,
        }
    }
}

/// Outcome of one bounded transfer advance.
#[derive(Debug)]
pub enum LihuiyuTransferStep {
    /// The poll budget was exhausted without a packet acknowledgement.
    Pending,
    /// One more packet was acknowledged; more remain.
    PacketAcknowledged,
    /// Every packet was acknowledged.
    Complete(LihuiyuTransferReceipt),
}

#[derive(Debug, Error)]
pub enum LihuiyuTransferError {
    #[error(transparent)]
    Protocol(#[from] LihuiyuProtocolError),
    #[error("Lihuiyu USB I/O failed: {0}")]
    Io(#[from] io::Error),
    #[error("Lihuiyu USB write accepted {actual} of {expected} bytes")]
    ShortWrite { actual: usize, expected: usize },
    #[error("Lihuiyu transfer status_attempts must be at least one")]
    InvalidStatusLimit,
    #[error("Lihuiyu transfer checksum_attempts must be at least one")]
    InvalidChecksumLimit,
    #[error("Lihuiyu controller identity has not been positively established")]
    NotConnected,
    #[error("Lihuiyu controller returned unknown status {0:#04x}")]
    UnknownStatus(u8),
    #[error("Lihuiyu controller reported a power fault")]
    PowerFault,
    #[error("Lihuiyu controller did not become ready within the bounded status window")]
    ReadyTimeout,
    #[error("Lihuiyu controller did not acknowledge the packet within the bounded status window")]
    AcknowledgementTimeout,
    #[error("Lihuiyu controller rejected the packet checksum after {attempts} sends")]
    ChecksumRejected { attempts: u8 },
    #[error("Lihuiyu controller reported terminal completion before the final job packet")]
    PrematureTerminalStatus,
    #[error("Lihuiyu compiled job is not internally consistent or lacks a completion wait")]
    InvalidCompiledJob,
    #[error("Lihuiyu transfer state is ambiguous; reconnect before sending more commands")]
    RecoveryRequired,
}

/// Busy polls at full cadence before the status poll backs off to 10x the
/// configured delay.
const BUSY_POLL_BACKOFF_AFTER: u32 = 50;

#[derive(Debug)]
pub struct LihuiyuTransport<I> {
    io: I,
    config: LihuiyuTransferConfig,
    connected: bool,
    recovery_required: bool,
    last_status: Option<LihuiyuStatus>,
    send_attempts: usize,
}

impl<I: LihuiyuUsbIo> LihuiyuTransport<I> {
    pub fn new(io: I, config: LihuiyuTransferConfig) -> Result<Self, LihuiyuTransferError> {
        if config.status_attempts == 0 || config.busy_status_attempts == 0 {
            return Err(LihuiyuTransferError::InvalidStatusLimit);
        }
        if config.checksum_attempts == 0 {
            return Err(LihuiyuTransferError::InvalidChecksumLimit);
        }
        Ok(Self {
            io,
            config,
            connected: false,
            recovery_required: false,
            last_status: None,
            send_attempts: 0,
        })
    }

    pub fn into_inner(self) -> I {
        self.io
    }

    pub fn io(&self) -> &I {
        &self.io
    }

    pub fn io_mut(&mut self) -> &mut I {
        &mut self.io
    }

    pub const fn connected(&self) -> bool {
        self.connected
    }

    pub const fn recovery_required(&self) -> bool {
        self.recovery_required
    }

    pub const fn last_status(&self) -> Option<LihuiyuStatus> {
        self.last_status
    }

    pub const fn send_attempts(&self) -> usize {
        self.send_attempts
    }

    /// Positive identity requires successful EPP 1.9 initialization and a
    /// status byte from the documented Lihuiyu status vocabulary.
    pub fn connect(&mut self) -> Result<LihuiyuStatus, LihuiyuTransferError> {
        if self.recovery_required {
            return Err(LihuiyuTransferError::RecoveryRequired);
        }
        self.io.initialize_epp_1_9(self.config.io_timeout)?;
        let status = self.read_status_unverified()?;
        if let LihuiyuStatus::Unknown(code) = status {
            return Err(LihuiyuTransferError::UnknownStatus(code));
        }
        self.connected = true;
        self.last_status = Some(status);
        Ok(status)
    }

    pub fn read_status(&mut self) -> Result<LihuiyuStatus, LihuiyuTransferError> {
        self.ensure_connected()?;
        let status = self.read_status_unverified()?;
        self.last_status = Some(status);
        Ok(status)
    }

    pub(crate) fn send_command(
        &mut self,
        command: &[u8],
    ) -> Result<LihuiyuTransferReceipt, LihuiyuTransferError> {
        let packet = encode_packet(command, LihuiyuPadding::AsciiF)?;
        // A stop cannot wait for the job's multi-minute Busy allowance.
        // Preserve any shorter timeouts set by the caller.
        let saved = self.config;
        let stop = command == b"IUS1P";
        if stop {
            self.config.io_timeout = self.config.io_timeout.min(STOP_IO_LIMIT);
        }
        let result = self.send_packet(&packet, stop);
        self.config = saved;
        let acknowledgement = result.inspect_err(|_| self.recovery_required |= stop)?;
        Ok(LihuiyuTransferReceipt {
            packets_acknowledged: 1,
            send_attempts: acknowledgement.attempts,
            checksum_rejections: acknowledgement.checksum_rejections,
            observed_terminal_status: acknowledgement.observed_preflight_terminal
                || acknowledgement.observed_acknowledgement_terminal,
        })
    }

    pub fn send_job(
        &mut self,
        job: &LihuiyuCompiledJob,
    ) -> Result<LihuiyuTransferReceipt, LihuiyuTransferError> {
        self.send_job_with_progress(job, |_| {})
    }

    /// Validate a compiled job and return a resumable transfer cursor.
    /// Nothing is written to the controller until the cursor is advanced.
    pub fn begin_job_transfer(
        &mut self,
        job: &LihuiyuCompiledJob,
    ) -> Result<LihuiyuJobTransfer, LihuiyuTransferError> {
        self.ensure_connected()?;
        validate_compiled_job(job)?;
        Ok(LihuiyuJobTransfer {
            index: 0,
            total: job.packets.len(),
            attempt: 1,
            awaiting_ack: false,
            pending_write: None,
            observed_preflight_terminal: false,
            pending_ack_terminal: false,
            checksum_rejections: 0,
            observed_terminal_status: false,
            attempts_before: self.send_attempts,
            busy_polls: 0,
            status_polls: 0,
        })
    }

    /// Advance a job transfer by at most `max_polls` status reads, sending at
    /// most one packet's worth of protocol progress before returning. This is
    /// the resumable core of the transfer: callers holding shared locks can
    /// advance in small bounded steps so emergency stop, cancel, and status
    /// remain reachable between steps.
    pub fn advance_job_transfer(
        &mut self,
        job: &LihuiyuCompiledJob,
        transfer: &mut LihuiyuJobTransfer,
        max_polls: u32,
    ) -> Result<LihuiyuTransferStep, LihuiyuTransferError> {
        self.ensure_connected()?;
        if transfer.index >= transfer.total {
            return Ok(LihuiyuTransferStep::Complete(transfer.receipt(self)));
        }
        let mut polls = 0;
        loop {
            if polls >= max_polls {
                return Ok(LihuiyuTransferStep::Pending);
            }
            // Finish the exact outstanding USB request. A timed-out or
            // partial write may have reached the board and is never replayed.
            if let Some((kind, started)) = transfer.pending_write {
                if !self.finish_write(kind, started, false)? {
                    return Ok(LihuiyuTransferStep::Pending);
                }
                transfer.pending_write = None;
                if matches!(kind, JobWrite::Packet(_)) {
                    self.delay_status_poll(0);
                    continue;
                }
            } else if !self.start_write(transfer, JobWrite::Status, &status_bulk_request())? {
                return Ok(LihuiyuTransferStep::Pending);
            }
            let status = self
                .read_status_reply(self.config.io_timeout)
                .inspect_err(|_| {
                    self.recovery_required = true;
                })?;
            self.last_status = Some(status);
            polls += 1;
            if transfer.awaiting_ack {
                match status {
                    LihuiyuStatus::Ready => {
                        let is_last = transfer.index + 1 == transfer.total;
                        if (transfer.index > 0 && transfer.observed_preflight_terminal)
                            || (!is_last && transfer.pending_ack_terminal)
                        {
                            self.recovery_required = true;
                            return Err(LihuiyuTransferError::PrematureTerminalStatus);
                        }
                        if is_last {
                            transfer.observed_terminal_status |= transfer.pending_ack_terminal;
                        }
                        transfer.index += 1;
                        transfer.attempt = 1;
                        transfer.awaiting_ack = false;
                        transfer.observed_preflight_terminal = false;
                        transfer.pending_ack_terminal = false;
                        transfer.busy_polls = 0;
                        transfer.status_polls = 0;
                        if transfer.index == transfer.total {
                            return Ok(LihuiyuTransferStep::Complete(transfer.receipt(self)));
                        }
                        return Ok(LihuiyuTransferStep::PacketAcknowledged);
                    }
                    LihuiyuStatus::ChecksumError => {
                        transfer.checksum_rejections += 1;
                        if transfer.attempt >= self.config.checksum_attempts {
                            return Err(LihuiyuTransferError::ChecksumRejected {
                                attempts: self.config.checksum_attempts,
                            });
                        }
                        transfer.attempt += 1;
                        transfer.awaiting_ack = false;
                        transfer.busy_polls = 0;
                        transfer.status_polls = 0;
                    }
                    LihuiyuStatus::Busy => {
                        transfer.busy_polls += 1;
                        if transfer.busy_polls >= self.config.busy_status_attempts {
                            self.recovery_required = true;
                            return Err(LihuiyuTransferError::AcknowledgementTimeout);
                        }
                    }
                    LihuiyuStatus::Finished | LihuiyuStatus::SerialCorrectOrM3Finished => {
                        transfer.pending_ack_terminal = true;
                        transfer.status_polls += 1;
                        if transfer.status_polls >= self.config.status_attempts {
                            self.recovery_required = true;
                            return Err(LihuiyuTransferError::AcknowledgementTimeout);
                        }
                    }
                    LihuiyuStatus::Power => {
                        self.recovery_required = true;
                        return Err(LihuiyuTransferError::PowerFault);
                    }
                    LihuiyuStatus::Unknown(code) => {
                        self.recovery_required = true;
                        return Err(LihuiyuTransferError::UnknownStatus(code));
                    }
                }
            } else {
                match status {
                    LihuiyuStatus::Ready => {
                        let wire = encode_epp_bulk_write(&job.packets[transfer.index]);
                        self.send_attempts += 1;
                        transfer.awaiting_ack = true;
                        transfer.pending_ack_terminal = false;
                        transfer.busy_polls = 0;
                        transfer.status_polls = 0;
                        if !self.start_write(transfer, JobWrite::Packet(wire.len()), &wire)? {
                            return Ok(LihuiyuTransferStep::Pending);
                        }
                    }
                    LihuiyuStatus::Busy => {
                        transfer.busy_polls += 1;
                        if transfer.busy_polls >= self.config.busy_status_attempts {
                            return Err(LihuiyuTransferError::ReadyTimeout);
                        }
                    }
                    LihuiyuStatus::Finished | LihuiyuStatus::SerialCorrectOrM3Finished => {
                        transfer.observed_preflight_terminal = true;
                        transfer.status_polls += 1;
                        if transfer.status_polls >= self.config.status_attempts {
                            return Err(LihuiyuTransferError::ReadyTimeout);
                        }
                    }
                    LihuiyuStatus::ChecksumError => {
                        return Err(LihuiyuTransferError::ChecksumRejected { attempts: 0 });
                    }
                    LihuiyuStatus::Power => return Err(LihuiyuTransferError::PowerFault),
                    LihuiyuStatus::Unknown(code) => {
                        self.recovery_required = true;
                        return Err(LihuiyuTransferError::UnknownStatus(code));
                    }
                }
            }
            if polls < max_polls {
                self.delay_status_poll(transfer.busy_polls);
                if transfer.busy_polls > BUSY_POLL_BACKOFF_AFTER && max_polls != u32::MAX {
                    return Ok(LihuiyuTransferStep::Pending);
                }
            }
        }
    }

    pub fn send_job_with_progress(
        &mut self,
        job: &LihuiyuCompiledJob,
        mut progress: impl FnMut(LihuiyuTransferProgress),
    ) -> Result<LihuiyuTransferReceipt, LihuiyuTransferError> {
        let mut transfer = self.begin_job_transfer(job)?;
        progress(LihuiyuTransferProgress {
            phase: LihuiyuTransferPhase::Preparing,
            packets_acknowledged: 0,
            total_packets: transfer.total,
            send_attempts: 0,
        });
        loop {
            match self.advance_job_transfer(job, &mut transfer, u32::MAX)? {
                LihuiyuTransferStep::PacketAcknowledged => {
                    progress(LihuiyuTransferProgress {
                        phase: LihuiyuTransferPhase::Transferring,
                        packets_acknowledged: transfer.index,
                        total_packets: transfer.total,
                        send_attempts: self.send_attempts - transfer.attempts_before,
                    });
                }
                LihuiyuTransferStep::Complete(receipt) => {
                    progress(LihuiyuTransferProgress {
                        phase: LihuiyuTransferPhase::Transferring,
                        packets_acknowledged: receipt.packets_acknowledged,
                        total_packets: transfer.total,
                        send_attempts: receipt.send_attempts,
                    });
                    progress(LihuiyuTransferProgress {
                        phase: LihuiyuTransferPhase::Complete,
                        packets_acknowledged: receipt.packets_acknowledged,
                        total_packets: transfer.total,
                        send_attempts: receipt.send_attempts,
                    });
                    return Ok(receipt);
                }
                LihuiyuTransferStep::Pending => {}
            }
        }
    }

    fn send_packet(
        &mut self,
        packet: &LihuiyuPacket,
        stop: bool,
    ) -> Result<PacketAcknowledgement, LihuiyuTransferError> {
        self.ensure_connected()?;
        let mut checksum_rejections = 0;
        let mut observed_preflight_terminal = false;
        for attempt in 1..=self.config.checksum_attempts {
            observed_preflight_terminal |= self.wait_until_ready(stop.then(Instant::now))?;
            let wire = encode_epp_bulk_write(packet);
            self.send_attempts += 1;
            let written = match self.io.bulk_write(&wire, self.config.io_timeout) {
                Ok(written) => written,
                Err(error) => {
                    self.recovery_required = true;
                    return Err(error.into());
                }
            };
            if written != wire.len() {
                self.recovery_required = true;
                return Err(LihuiyuTransferError::ShortWrite {
                    actual: written,
                    expected: wire.len(),
                });
            }

            self.delay_status_poll(0);
            match self.wait_for_acknowledgement(stop.then(Instant::now)) {
                Ok(PacketStatus::Accepted { observed_terminal }) => {
                    return Ok(PacketAcknowledgement {
                        attempts: usize::from(attempt),
                        checksum_rejections,
                        observed_preflight_terminal,
                        observed_acknowledgement_terminal: observed_terminal,
                    });
                }
                Ok(PacketStatus::ChecksumRejected) => {
                    checksum_rejections += 1;
                    if attempt == self.config.checksum_attempts {
                        return Err(LihuiyuTransferError::ChecksumRejected {
                            attempts: self.config.checksum_attempts,
                        });
                    }
                }
                Err(error) => {
                    self.recovery_required = true;
                    return Err(error);
                }
            }
        }
        unreachable!("checksum attempt limit is validated")
    }

    fn wait_until_ready(&mut self, stop: Option<Instant>) -> Result<bool, LihuiyuTransferError> {
        let mut observed_terminal = false;
        let mut status_polls: u16 = 0;
        let mut busy_polls: u32 = 0;
        loop {
            if stop.is_some_and(|start| start.elapsed() >= Duration::from_millis(300)) {
                return Err(LihuiyuTransferError::ReadyTimeout);
            }
            let status = self.read_status()?;
            match status {
                LihuiyuStatus::Ready => return Ok(observed_terminal),
                LihuiyuStatus::Busy => {
                    busy_polls += 1;
                    if busy_polls >= self.config.busy_status_attempts {
                        return Err(LihuiyuTransferError::ReadyTimeout);
                    }
                }
                LihuiyuStatus::Finished | LihuiyuStatus::SerialCorrectOrM3Finished => {
                    observed_terminal = true;
                    status_polls += 1;
                    if status_polls >= self.config.status_attempts {
                        return Err(LihuiyuTransferError::ReadyTimeout);
                    }
                }
                LihuiyuStatus::ChecksumError => {
                    return Err(LihuiyuTransferError::ChecksumRejected { attempts: 0 });
                }
                LihuiyuStatus::Power => return Err(LihuiyuTransferError::PowerFault),
                LihuiyuStatus::Unknown(code) => {
                    self.recovery_required = true;
                    return Err(LihuiyuTransferError::UnknownStatus(code));
                }
            }
            self.delay_status_poll(busy_polls);
        }
    }

    fn wait_for_acknowledgement(
        &mut self,
        stop: Option<Instant>,
    ) -> Result<PacketStatus, LihuiyuTransferError> {
        let mut observed_terminal = false;
        let mut status_polls: u16 = 0;
        let mut busy_polls: u32 = 0;
        loop {
            if (status_polls > 0 || busy_polls > 0)
                && stop.is_some_and(|start| start.elapsed() >= Duration::from_millis(300))
            {
                return Err(LihuiyuTransferError::AcknowledgementTimeout);
            }
            let status = self.read_status()?;
            match status {
                LihuiyuStatus::Ready => {
                    return Ok(PacketStatus::Accepted { observed_terminal });
                }
                LihuiyuStatus::ChecksumError => return Ok(PacketStatus::ChecksumRejected),
                LihuiyuStatus::Busy => {
                    busy_polls += 1;
                    if busy_polls >= self.config.busy_status_attempts {
                        return Err(LihuiyuTransferError::AcknowledgementTimeout);
                    }
                }
                LihuiyuStatus::Finished | LihuiyuStatus::SerialCorrectOrM3Finished => {
                    observed_terminal = true;
                    status_polls += 1;
                    if status_polls >= self.config.status_attempts {
                        return Err(LihuiyuTransferError::AcknowledgementTimeout);
                    }
                }
                LihuiyuStatus::Power => return Err(LihuiyuTransferError::PowerFault),
                LihuiyuStatus::Unknown(code) => {
                    self.recovery_required = true;
                    return Err(LihuiyuTransferError::UnknownStatus(code));
                }
            }
            self.delay_status_poll(busy_polls);
        }
    }

    fn start_write(
        &mut self,
        transfer: &mut LihuiyuJobTransfer,
        kind: JobWrite,
        data: &[u8],
    ) -> Result<bool, LihuiyuTransferError> {
        let started = Instant::now();
        let result = self.io.start_job_write(data, self.config.job_write_timeout);
        if self.check_write(kind, result)? {
            return Ok(true);
        }
        transfer.pending_write = Some((kind, started));
        Ok(false)
    }

    fn check_write(
        &mut self,
        kind: JobWrite,
        result: io::Result<Option<usize>>,
    ) -> Result<bool, LihuiyuTransferError> {
        let expected = kind.expected();
        let Some(actual) = result.inspect_err(|_| self.recovery_required = true)? else {
            return Ok(false);
        };
        if actual != expected {
            self.recovery_required = true;
            return Err(LihuiyuTransferError::ShortWrite { actual, expected });
        }
        Ok(true)
    }

    fn finish_write(
        &mut self,
        kind: JobWrite,
        started: Instant,
        stopping: bool,
    ) -> Result<bool, LihuiyuTransferError> {
        let remaining = self
            .config
            .job_write_timeout
            .saturating_sub(started.elapsed());
        let result = self.io.poll_job_write(WRITE_POLL.min(remaining));
        if self.check_write(kind, result)? {
            return Ok(true);
        }
        if !stopping && started.elapsed() < self.config.job_write_timeout {
            return Ok(false);
        }
        self.io.cancel_job_write();
        self.recovery_required = true;
        let message = if stopping {
            "CH341 USB write still pending at stop"
        } else {
            "CH341 USB job write timed out"
        };
        Err(io::Error::new(io::ErrorKind::TimedOut, message).into())
    }

    /// Do not interleave the stop packet with a partial EPP packet or leave
    /// a status reply queued that could be mistaken for a stop acknowledgement.
    pub(crate) fn interrupt_write(
        &mut self,
        transfer: &LihuiyuJobTransfer,
    ) -> Result<(), LihuiyuTransferError> {
        if let Some((kind, started)) = transfer.pending_write {
            self.finish_write(kind, started, true)?;
            if matches!(kind, JobWrite::Status) {
                self.read_status_reply(self.config.io_timeout.min(STOP_IO_LIMIT))
                    .inspect_err(|_| self.recovery_required = true)?;
            }
        }
        Ok(())
    }

    fn read_status_unverified(&mut self) -> Result<LihuiyuStatus, LihuiyuTransferError> {
        let request = status_bulk_request();
        let written = self.io.bulk_write(&request, self.config.io_timeout)?;
        if written != request.len() {
            return Err(LihuiyuTransferError::ShortWrite {
                actual: written,
                expected: request.len(),
            });
        }
        self.read_status_reply(self.config.io_timeout)
    }

    fn read_status_reply(
        &mut self,
        timeout: Duration,
    ) -> Result<LihuiyuStatus, LihuiyuTransferError> {
        let reply = self.io.bulk_read(8, timeout)?;
        Ok(parse_status_reply(&reply)?)
    }

    fn delay_status_poll(&self, busy_polls: u32) {
        if self.config.status_delay.is_zero() {
            return;
        }
        // Back off once the controller has been Busy for a while: it is
        // executing buffered work and hammering the status endpoint at full
        // cadence only adds USB chatter.
        let delay = if busy_polls > BUSY_POLL_BACKOFF_AFTER {
            self.config.status_delay * 10
        } else {
            self.config.status_delay
        };
        std::thread::sleep(delay);
    }

    fn ensure_connected(&self) -> Result<(), LihuiyuTransferError> {
        if self.recovery_required {
            return Err(LihuiyuTransferError::RecoveryRequired);
        }
        if !self.connected {
            return Err(LihuiyuTransferError::NotConnected);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy)]
struct PacketAcknowledgement {
    attempts: usize,
    checksum_rejections: usize,
    observed_preflight_terminal: bool,
    observed_acknowledgement_terminal: bool,
}

enum PacketStatus {
    Accepted { observed_terminal: bool },
    ChecksumRejected,
}

fn validate_compiled_job(job: &LihuiyuCompiledJob) -> Result<(), LihuiyuTransferError> {
    if job.packets.is_empty()
        || !job.waits_for_completion
        || !crate::compiler::compiled_job_is_consistent(job)
        || job
            .packets
            .iter()
            .any(|packet| crate::protocol::decode_packet(packet.as_ref()).is_err())
    {
        return Err(LihuiyuTransferError::InvalidCompiledJob);
    }
    Ok(())
}
