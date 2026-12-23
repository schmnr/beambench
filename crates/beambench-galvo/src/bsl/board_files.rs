//! The files a BSL board keeps for its laser: settings, lens correction
//! tables, the autofocus height table and the camera calibration. The
//! laser's own software reads them over the control pipe; so can Beam Bench.
//! Nothing is ever written to the board.

use std::time::Duration;

/// One file from the board, under the name the laser's software gives it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardFile {
    pub path: String,
    pub bytes: Vec<u8>,
}

/// The control pipe, one frame out and its reply in.
pub trait ControlLink {
    fn exchange(&mut self, request: &[u8]) -> Result<Vec<u8>, String>;
    fn pause(&mut self, time: Duration);
}

/// The board numbers its files. The laser's software names them in this order.
pub const NAMES: [&str; 8] = [
    "ccd/calib1/calib.calib",
    "ccd/calib1/ccd.cfg",
    "ccd/calib1/hcalib.cfg",
    "lcsparam.cor",
    "lcsparam_red.cor",
    "config/lcsparam.cfg",
    "config/lcsparam_red.cfg",
    "config/uiparam.cfg",
];

/// The largest file Beam Bench accepts, before and after unpacking. The
/// largest seen on a Gweike G3 was 64 KiB unpacked. The cap bounds how long a read
/// can hold the connection.
pub const MAX_FILE_BYTES: usize = 512 * 1024; // Includes a 129 × 129 correction table.

const CLOSE: u8 = 0x15;
const OPEN: u8 = 0x11;
const READ: u8 = 0x13;
/// The status byte of every answer the board has given.
const DONE: u8 = 0x64;
/// What the board says about a file it is asked to open.
const OPENED: usize = 80;
/// The header in front of every file: a mark, the size and an MD5 checksum.
const FILE_HEADER: usize = 32;
/// How much the laser's software reads at a time.
const CHUNK: u16 = 240;
/// A request is answered in a later reply. The laser's software polls a
/// tenth of a second after each request, and then always got the whole
/// answer. A BSL board polled sooner can send an answer short of its last byte and
/// keep that byte until it has something new to send.
const FIRST_POLL_PAUSE: Duration = Duration::from_millis(100);
/// Further polls, while an answer is still on its way.
const POLL_PAUSE: Duration = Duration::from_millis(10);
const POLLS: usize = 200;
/// Enough to tell whether the board answers at all. With the first pause this
/// takes under a fifth of a second.
const QUICK_POLLS: usize = 9;
/// A Gweike G3 answers status reads within seconds of being switched on, but
/// ignored file requests for more than 20 seconds.
const NO_ANSWER: &str = "[bsl_file_timeout] The laser did not answer in time.";

/// Every file the board holds, in the order the laser's software reads them.
pub fn read_all(link: &mut dyn ControlLink) -> Result<Vec<BoardFile>, String> {
    read_selected(link, &NAMES, &|| false)
}

/// Whether the board answers file requests yet. Asks only to close a file, so
/// it changes nothing and leaves nothing open.
pub(crate) fn answers_file_requests(link: &mut dyn ControlLink) -> Result<bool, String> {
    let mut board = Board {
        cancelled: &|| false,
        link,
        sequence: 0,
        stream: Vec::new(),
    };
    board.clear()?;
    match board.call_within(CLOSE, &[], QUICK_POLLS) {
        Ok(_) => Ok(true),
        Err(error) if error == NO_ANSWER => Ok(false),
        Err(error) => Err(error),
    }
}

/// Preserve the board's original file numbers even for a subset.
pub(crate) fn read_focus_files(
    link: &mut dyn ControlLink,
    cancelled: &dyn Fn() -> bool,
) -> Result<Vec<BoardFile>, String> {
    read_selected(
        link,
        &["ccd/calib1/hcalib.cfg", "config/uiparam.cfg"],
        cancelled,
    )
}

fn read_selected(
    link: &mut dyn ControlLink,
    names: &[&str],
    cancelled: &dyn Fn() -> bool,
) -> Result<Vec<BoardFile>, String> {
    let mut board = Board {
        cancelled,
        link,
        sequence: 0,
        stream: Vec::new(),
    };
    board
        .clear()
        .map_err(|error| attach_stage(error, "clear"))?;
    let files = read_files(&mut board, names);
    // Leave no file open on the board, whatever happened.
    if cancelled() {
        // One best-effort close, without waiting for more file data or polling.
        board.cancelled = &|| false;
        let _ = board.send(&inner(CLOSE, &[]));
        return Err("Focus read stopped.".into());
    }
    if let Err(error) = &files
        && error.contains(NO_ANSWER.trim_end_matches('.'))
    {
        // It is not answering, so do not wait for this answer as well.
        let _ = board.send(&inner(CLOSE, &[]));
        return files;
    }
    let closed = board
        .call(CLOSE, &[])
        .map_err(|error| attach_stage(error, "final close"));
    let files = files?;
    closed?;
    if files.is_empty() {
        return Err("The laser has no settings files to read.".into());
    }
    Ok(files)
}

fn attach_stage(error: String, stage: &str) -> String {
    if error.contains("[stage:") {
        error
    } else {
        format!("{error} [stage: {stage}]")
    }
}

fn read_files(board: &mut Board<'_>, names: &[&str]) -> Result<Vec<BoardFile>, String> {
    let mut files = Vec::new();
    for (index, name) in NAMES.iter().enumerate() {
        if !names.contains(name) {
            continue;
        }
        // The software closes before every open, whether or not a file is open.
        board
            .call(CLOSE, &[])
            .map_err(|error| attach_stage(error, &format!("close before {name}")))?;
        // A laser without a camera, or with one source, lacks some files.
        if !board
            .open(index)
            .map_err(|error| attach_stage(error, &format!("open {name}")))?
        {
            continue;
        }
        let bytes = board
            .read_file()
            .and_then(|data| unpack(&data))
            .map_err(|error| {
                format!(
                    "Beam Bench could not read {name} from the laser: {}. Check the USB cable, then try again.",
                    error.trim_end_matches('.')
                )
            })?;
        files.push(BoardFile {
            path: (*name).to_owned(),
            bytes,
        });
    }
    Ok(files)
}

fn crc16(data: &[u8]) -> u16 {
    let mut crc = 0xffffu16;
    for byte in data {
        crc ^= u16::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xa001
            } else {
                crc >> 1
            };
        }
    }
    crc
}

/// A file request inside a control frame: a mark, the operation, the length
/// of what follows, that, and a checksum.
fn inner(op: u8, payload: &[u8]) -> Vec<u8> {
    let mut inner = vec![0xaa, 0x55, 0, 0, 0, op];
    inner.extend((payload.len() as u16).to_le_bytes());
    inner.extend(payload);
    inner.extend(crc16(&inner).to_be_bytes());
    inner
}

/// A control frame carrying `inner`, or a poll when `inner` is empty.
fn frame(sequence: u8, inner: &[u8]) -> Vec<u8> {
    let mut frame = vec![0xfe, 0xff, 0, 0, 0x80, 0, 0xaa, 0xc1];
    frame.push(inner.len() as u8 + 4);
    frame.push(sequence);
    frame.extend(inner);
    frame.resize(frame.len().max(18), 0);
    frame.extend([0, 0]);
    let len = frame.len();
    frame[2..4].copy_from_slice(&(len as u16).to_be_bytes());
    frame[len - 1] = super::native::check_byte(&frame);
    frame
}

struct Answer {
    op: u8,
    status: u8,
    data: Vec<u8>,
}

/// What a reply carries: answers the board had queued, possibly part of one,
/// or more than one. Replies to requests carry them too.
fn reply_payload(reply: &[u8]) -> Result<&[u8], String> {
    let odd = || {
        format!(
            "The laser sent an unexpected reply ({} bytes).",
            reply.len()
        )
    };
    if reply.len() < 10 || reply[..2] != [0xfe, 0xff] || reply[4..8] != [0x80, 1, 0xaa, 0xc1] {
        return Err(odd());
    }
    reply.get(10..10 + usize::from(reply[8])).ok_or_else(odd)
}

/// The longest answer a request can ask for: a read of one chunk.
const MAX_ANSWER: usize = 8 + CHUNK as usize + 2;
/// Polls that clear answers left from before. One is enough on a quiet board.
const CLEARING_POLLS: usize = 50;

struct Board<'a> {
    cancelled: &'a dyn Fn() -> bool,
    link: &'a mut dyn ControlLink,
    sequence: u8,
    /// Answer bytes received and not yet taken apart.
    stream: Vec<u8>,
}

impl Board<'_> {
    /// Send one frame and keep what its reply carries. Returns how many bytes
    /// that was.
    fn send(&mut self, inner: &[u8]) -> Result<usize, String> {
        if (self.cancelled)() {
            return Err("Focus read stopped.".into());
        }
        self.sequence = self.sequence.wrapping_add(1);
        let request = frame(self.sequence, inner);
        let reply = self.link.exchange(&request)?;
        let payload = reply_payload(&reply)?;
        self.stream.extend_from_slice(payload);
        Ok(payload.len())
    }

    /// Poll until the board has nothing left from before, as the laser's
    /// software does first, and forget what it sent.
    fn clear(&mut self) -> Result<(), String> {
        for _ in 0..CLEARING_POLLS {
            if self.send(&[])? == 0 {
                self.stream.clear();
                return Ok(());
            }
            self.link.pause(POLL_PAUSE);
        }
        Err("The laser keeps sending old answers. Turn it off and on, then try again.".into())
    }

    /// The next whole answer in the stream. Bytes that cannot start one, and
    /// answers whose checksum fails, are skipped.
    fn next_answer(&mut self) -> Option<Answer> {
        loop {
            let Some(start) = self.stream.windows(2).position(|pair| pair == [0xaa, 0x55]) else {
                // Keep a last 0xaa: it may start an answer that is still coming.
                let keep = usize::from(self.stream.last() == Some(&0xaa));
                self.stream.drain(..self.stream.len() - keep);
                return None;
            };
            self.stream.drain(..start);
            if self.stream.len() < 8 {
                return None;
            }
            let len = usize::from(u16::from_le_bytes([self.stream[6], self.stream[7]]));
            let total = 8 + len + 2;
            if total > MAX_ANSWER {
                self.stream.drain(..2);
                continue;
            }
            if self.stream.len() < total {
                return None;
            }
            let (body, sum) = self.stream[..total].split_at(total - 2);
            if sum != crc16(body).to_be_bytes() {
                self.stream.drain(..2);
                continue;
            }
            let answer = Answer {
                op: body[5],
                status: body[2],
                data: body[8..].to_vec(),
            };
            self.stream.drain(..total);
            return Some(answer);
        }
    }

    /// One request and the board's answer to it. Answers to anything else
    /// are left from before and dropped.
    fn call(&mut self, op: u8, payload: &[u8]) -> Result<Answer, String> {
        self.call_within(op, payload, POLLS)
    }

    fn call_within(&mut self, op: u8, payload: &[u8], polls: usize) -> Result<Answer, String> {
        self.send(&inner(op, payload))?;
        for attempt in 0..=polls {
            while let Some(found) = self.next_answer() {
                if found.op == op {
                    return Ok(found);
                }
            }
            if attempt < polls {
                let pause = if attempt == 0 {
                    FIRST_POLL_PAUSE
                } else {
                    POLL_PAUSE
                };
                self.link.pause(pause);
                self.send(&[])?;
            }
        }
        Err(NO_ANSWER.into())
    }

    fn open(&mut self, index: usize) -> Result<bool, String> {
        let mut payload = (index as u32).to_le_bytes().to_vec();
        payload.extend(0u32.to_le_bytes());
        let opened = self.call(OPEN, &payload)?;
        Ok(opened.status == DONE
            && opened.data.len() == OPENED
            && opened.data[72..76] == (index as u32).to_le_bytes())
    }

    fn read(&mut self, count: u16) -> Result<Vec<u8>, String> {
        let got = self.call(READ, &count.to_le_bytes())?;
        if got.status != DONE || got.data.len() != usize::from(count) {
            return Err(format!("asked for {count} bytes, got {}", got.data.len()));
        }
        Ok(got.data)
    }

    /// The packed contents of the open file, checked against its header.
    fn read_file(&mut self) -> Result<Vec<u8>, String> {
        let header = self.read(FILE_HEADER as u16)?;
        if header[..4] != *b"JWK0" {
            return Err(format!(
                "not a file the laser's software wrote (header {:02X?})",
                &header[..4]
            ));
        }
        let size = u32::from_le_bytes(header[8..12].try_into().expect("4 bytes")) as usize;
        if size > MAX_FILE_BYTES {
            return Err(format!("{size} bytes is too large"));
        }
        let mut data = Vec::with_capacity(size);
        while data.len() < size {
            let count = (size - data.len()).min(usize::from(CHUNK)) as u16;
            data.extend(self.read(count)?);
        }
        use md5::{Digest, Md5};
        if Md5::digest(&data).as_slice() != &header[16..32] {
            return Err("its checksum does not match".into());
        }
        Ok(data)
    }
}

/// The file inside packed data: its size, then a zlib stream.
fn unpack(data: &[u8]) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let size = data
        .get(..4)
        .map(|size| u32::from_be_bytes(size.try_into().expect("4 bytes")) as usize)
        .ok_or("it is empty")?;
    if size > MAX_FILE_BYTES {
        return Err(format!("{size} bytes is too large"));
    }
    let mut bytes = Vec::with_capacity(size);
    flate2::read::ZlibDecoder::new(&data[4..])
        .take(MAX_FILE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("it could not be unpacked: {error}"))?;
    if bytes.len() != size {
        return Err("it unpacked to the wrong size".into());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bsl::native::check_byte;
    use flate2::{Compression, write::ZlibEncoder};
    use md5::{Digest, Md5};
    use std::io::Write;

    fn hex(text: &str) -> Vec<u8> {
        (0..text.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
            .collect()
    }

    fn crc(data: &[u8]) -> u16 {
        let mut crc = 0xffffu16;
        for byte in data {
            crc ^= u16::from(*byte);
            for _ in 0..8 {
                crc = if crc & 1 == 1 {
                    (crc >> 1) ^ 0xa001
                } else {
                    crc >> 1
                };
            }
        }
        crc
    }

    /// A made-up board that keeps `files` the way a BSL board keeps its own.
    struct FakeBoard {
        streams: Vec<Vec<u8>>,
        /// Answers the board has ready. Every reply carries what is queued,
        /// up to `max_reply` bytes, even a reply to a request.
        queue: Vec<u8>,
        /// The answer being worked on, and how many exchanges until it is ready.
        working: Option<(usize, Vec<u8>)>,
        max_reply: usize,
        reading: Option<(usize, usize)>,
        answers_left: Option<usize>,
        slow_polls: usize,
        /// Still starting: replies come, but no file request is answered.
        starting: bool,
        missing: Vec<usize>,
        sent: Vec<Vec<u8>>,
        /// Every pause, after which frame it came.
        pauses: Vec<(usize, Duration)>,
    }

    impl FakeBoard {
        fn new(files: &[&[u8]]) -> Self {
            let streams = files
                .iter()
                .map(|content| {
                    let mut zlib = ZlibEncoder::new(Vec::new(), Compression::default());
                    zlib.write_all(content).unwrap();
                    let mut data = (content.len() as u32).to_be_bytes().to_vec();
                    data.extend(zlib.finish().unwrap());
                    let mut stream = b"JWK0".to_vec();
                    stream.extend([0; 4]);
                    stream.extend((data.len() as u32).to_le_bytes());
                    stream.extend([0; 4]);
                    stream.extend(Md5::digest(&data).as_slice());
                    stream.extend(data);
                    stream
                })
                .collect();
            Self {
                streams,
                queue: Vec::new(),
                working: None,
                max_reply: 255,
                reading: None,
                answers_left: None,
                slow_polls: 0,
                starting: false,
                missing: Vec::new(),
                sent: Vec::new(),
                pauses: Vec::new(),
            }
        }

        /// A reply as a BSL board sends it: header, what it has queued, eight zeros
        /// and the two-byte trailer.
        fn frame(payload: &[u8]) -> Vec<u8> {
            let mut frame = vec![
                0xfe,
                0xff,
                0,
                0,
                0x80,
                1,
                0xaa,
                0xc1,
                payload.len() as u8,
                0,
            ];
            frame.extend(payload);
            frame.extend([0; 10]);
            let len = frame.len();
            frame[2..4].copy_from_slice(&(len as u16).to_be_bytes());
            frame[len - 1] = check_byte(&frame);
            frame
        }

        fn answer(&mut self, op: u8, payload: &[u8]) -> Vec<u8> {
            match op {
                0x15 => {
                    self.reading = None;
                    (0x64, 0x80, Vec::new())
                }
                0x11 => {
                    let index = u32::from_le_bytes(payload[..4].try_into().unwrap()) as usize;
                    if index >= self.streams.len() || self.missing.contains(&index) {
                        (0x65, 0, Vec::new())
                    } else {
                        self.reading = Some((index, 0));
                        let mut header = b"0APPFILE".to_vec();
                        header.resize(80, 0);
                        header[72..76].copy_from_slice(&(index as u32).to_le_bytes());
                        (0x64, 0, header)
                    }
                }
                0x13 => {
                    let count = u16::from_le_bytes([payload[0], payload[1]]) as usize;
                    let (index, at) = self.reading.unwrap();
                    let stream = &self.streams[index];
                    let end = (at + count).min(stream.len());
                    self.reading = Some((index, end));
                    (0x64, 0, stream[at..end].to_vec())
                }
                _ => (0x65, 0, Vec::new()),
            }
            .pipe(|(status, flags, data)| {
                let mut inner = vec![0xaa, 0x55, status, 0, flags, op];
                inner.extend((data.len() as u16).to_le_bytes());
                inner.extend(&data);
                inner.extend(crc(&inner).to_be_bytes());
                inner
            })
        }
    }

    trait Pipe: Sized {
        fn pipe<T>(self, f: impl FnOnce(Self) -> T) -> T {
            f(self)
        }
    }
    impl<T> Pipe for T {}

    impl ControlLink for FakeBoard {
        fn exchange(&mut self, request: &[u8]) -> Result<Vec<u8>, String> {
            self.sent.push(request.to_vec());
            if let Some(left) = &mut self.answers_left {
                if *left == 0 {
                    return Err("timed out".into());
                }
                *left -= 1;
            }
            if let Some((left, answer)) = self.working.take() {
                if left == 0 {
                    self.queue.extend(answer);
                } else {
                    self.working = Some((left - 1, answer));
                }
            }
            let take = self.queue.len().min(self.max_reply);
            let reply = Self::frame(&self.queue.drain(..take).collect::<Vec<_>>());
            let n = request[8] as usize;
            if n > 4 && !self.starting {
                let inner = &request[10..10 + n - 4];
                assert_eq!(
                    crc(&inner[..inner.len() - 2]).to_be_bytes(),
                    inner[inner.len() - 2..]
                );
                let len = u16::from_le_bytes([inner[6], inner[7]]) as usize;
                let answer = self.answer(inner[5], &inner[8..8 + len]);
                if let Some((_, earlier)) = self.working.take() {
                    self.queue.extend(earlier);
                }
                self.working = Some((self.slow_polls, answer));
            }
            Ok(reply)
        }
        fn pause(&mut self, time: Duration) {
            self.pauses.push((self.sent.len(), time));
        }
    }

    const CONTENTS: [&[u8]; 3] = [b"camera calibration", b"camera settings", b"height table"];

    #[test]
    fn cancelled_focus_read_closes_without_more_polls() {
        let mut link = FakeBoard::new(&CONTENTS);
        let checks = std::cell::Cell::new(0);
        let result = read_focus_files(&mut link, &|| {
            checks.set(checks.get() + 1);
            checks.get() > 7
        });
        assert!(result.is_err());
        assert_eq!(link.sent.len(), 8);
        assert_eq!(link.sent.last().unwrap()[15], CLOSE);
    }

    #[test]
    fn focus_check_reads_only_the_original_height_and_parameter_slots() {
        let mut contents = [b"ignored".as_slice(); 8];
        contents[2] = b"height";
        contents[7] = b"parameters";
        let files = read_focus_files(&mut FakeBoard::new(&contents), &|| false).unwrap();
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].path, NAMES[2]);
        assert_eq!(files[0].bytes, b"height");
        assert_eq!(files[1].path, NAMES[7]);
        assert_eq!(files[1].bytes, b"parameters");
    }

    #[test]
    fn reads_every_file_the_board_holds() {
        let files = read_all(&mut FakeBoard::new(&CONTENTS)).unwrap();

        let got: Vec<_> = files
            .iter()
            .map(|f| (f.path.as_str(), f.bytes.as_slice()))
            .collect();
        assert_eq!(
            got,
            [
                (NAMES[0], CONTENTS[0]),
                (NAMES[1], CONTENTS[1]),
                (NAMES[2], CONTENTS[2])
            ]
        );
    }

    #[test]
    fn a_missing_file_does_not_hide_the_ones_after_it() {
        // A laser without a camera, or with one source, has gaps in the table.
        let mut board = FakeBoard::new(&CONTENTS);
        board.missing = vec![0];
        let files = read_all(&mut board).unwrap();
        let names: Vec<_> = files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(names, [NAMES[1], NAMES[2]]);
    }

    #[test]
    fn a_laser_with_no_files_says_so() {
        let mut board = FakeBoard::new(&CONTENTS);
        board.missing = vec![0, 1, 2];
        let error = read_all(&mut board).unwrap_err();
        assert!(error.contains("no settings files"), "{error}");
    }

    #[test]
    fn the_file_is_closed_when_a_read_fails() {
        let mut board = FakeBoard::new(&CONTENTS);
        let last = board.streams[0].len() - 1;
        board.streams[0][last] ^= 0xff;
        read_all(&mut board).unwrap_err();
        let last_request = board.sent.iter().rev().find(|f| f[8] > 4).unwrap();
        assert_eq!(last_request[15], 0x15, "{last_request:02x?}");
    }

    /// One answer as the board queues it.
    fn queued(status: u8, op: u8, data: &[u8]) -> Vec<u8> {
        let mut inner = vec![0xaa, 0x55, status, 0, 0, op];
        inner.extend((data.len() as u16).to_le_bytes());
        inner.extend(data);
        inner.extend(crc(&inner).to_be_bytes());
        inner
    }

    #[test]
    fn answers_left_from_an_earlier_read_are_cleared_first() {
        // As seen on a Gweike G3 after an interrupted read: the tail of an answer,
        // then a whole one, both still queued.
        let mut board = FakeBoard::new(&CONTENTS);
        board.queue = [0, 0, 0, 0, 0, 0, 0x47, 0xf0, 0xe0, 0x3c].to_vec();
        board.queue.extend(queued(0x64, 0x15, b"0APPFILE"));
        board.queue.extend(queued(0x64, 0x13, b"old data"));
        board.max_reply = 12;
        let files = read_all(&mut board).unwrap();
        assert_eq!(files.len(), 3);
        assert_eq!(files[2].bytes, CONTENTS[2]);
    }

    #[test]
    fn an_answer_split_across_replies_is_joined() {
        let mut board = FakeBoard::new(&CONTENTS);
        board.max_reply = 7;
        let files = read_all(&mut board).unwrap();
        assert_eq!(files[1].bytes, CONTENTS[1]);
    }

    #[test]
    fn a_damaged_answer_is_not_taken_for_one() {
        let mut board = FakeBoard::new(&CONTENTS);
        let mut damaged = queued(0x64, 0x15, b"");
        damaged[9] ^= 0xff;
        board.queue = damaged;
        assert_eq!(read_all(&mut board).unwrap().len(), 3);
    }

    #[test]
    fn the_board_has_a_tenth_of_a_second_before_the_first_poll() {
        // A BSL board polled sooner can send an answer short of its last byte and
        // keep that byte until it has something new to send.
        let mut board = FakeBoard::new(&CONTENTS);
        read_all(&mut board).unwrap();
        for (index, frame) in board.sent.iter().enumerate().filter(|(_, f)| f[8] > 4) {
            let waited = board.pauses.iter().find(|(after, _)| *after == index + 1);
            assert!(
                waited.is_some_and(|(_, time)| *time >= Duration::from_millis(100)),
                "request {index} ({:#04x}) was polled too soon",
                frame[15]
            );
        }
    }

    #[test]
    fn a_file_longer_than_one_read_comes_whole() {
        let long: Vec<u8> = (0..5000u32).flat_map(|n| n.to_le_bytes()).collect();
        let files = read_all(&mut FakeBoard::new(&[&long])).unwrap();
        assert_eq!(files[0].bytes, long);
    }

    #[test]
    fn stops_with_an_error_when_the_board_stops_answering() {
        let mut board = FakeBoard::new(&CONTENTS);
        board.answers_left = Some(25);
        let error = read_all(&mut board).unwrap_err();
        assert!(error.contains("timed out"), "{error}");
    }

    #[test]
    fn a_damaged_file_is_refused_by_name() {
        let mut board = FakeBoard::new(&CONTENTS);
        let last = board.streams[1].len() - 1;
        board.streams[1][last] ^= 0xff;
        let error = read_all(&mut board).unwrap_err();
        assert!(error.contains(NAMES[1]), "{error}");
    }

    #[test]
    fn an_oversized_file_is_refused() {
        let mut board = FakeBoard::new(&CONTENTS);
        board.streams[0][8..12].copy_from_slice(&((MAX_FILE_BYTES + 1) as u32).to_le_bytes());
        let error = read_all(&mut board).unwrap_err();
        assert!(error.contains(NAMES[0]), "{error}");
    }

    #[test]
    fn a_board_that_is_not_ready_is_asked_again() {
        let mut board = FakeBoard::new(&CONTENTS[..1]);
        board.slow_polls = 3;
        assert_eq!(read_all(&mut board).unwrap().len(), 1);
    }

    fn waited(board: &FakeBoard) -> Duration {
        board.pauses.iter().map(|(_, time)| *time).sum()
    }

    #[test]
    fn a_starting_laser_is_recognized_without_a_long_wait() {
        let mut board = FakeBoard::new(&CONTENTS);
        board.starting = true;
        assert_eq!(answers_file_requests(&mut board), Ok(false));
        assert!(waited(&board) <= Duration::from_millis(200));
        // Only closes a file. Nothing is opened, so nothing is left open.
        assert!(
            board
                .sent
                .iter()
                .filter(|f| f[8] > 4)
                .all(|f| f[15] == CLOSE)
        );
    }

    #[test]
    fn a_laser_that_has_started_answers_the_quick_check() {
        let mut board = FakeBoard::new(&CONTENTS);
        assert_eq!(answers_file_requests(&mut board), Ok(true));
        assert_eq!(read_all(&mut board).unwrap().len(), 3);
    }

    #[test]
    fn a_read_the_laser_ignores_ends_after_one_wait_with_a_code() {
        let mut board = FakeBoard::new(&CONTENTS);
        board.starting = true;
        let error = read_focus_files(&mut board, &|| false).unwrap_err();
        assert!(error.contains("[bsl_file_timeout]"), "{error}");
        assert!(waited(&board) < Duration::from_millis(2500));
        assert_eq!(board.sent.last().unwrap()[15], CLOSE);
    }

    #[test]
    fn every_frame_carries_its_check_byte_and_checksum() {
        let mut board = FakeBoard::new(&CONTENTS);
        read_all(&mut board).unwrap();
        assert!(board.sent.len() > 10);
        for frame in &board.sent {
            assert_eq!(*frame.last().unwrap(), check_byte(frame), "{frame:02x?}");
        }
    }

    #[test]
    fn requests_are_laid_out_as_the_board_expects() {
        // Frames as a BSL board accepted them, with their sequence numbers.
        let mut board = FakeBoard::new(&CONTENTS[..1]);
        read_all(&mut board).unwrap();
        let close = hex("feff00168000aac10e0baa55000000150000cdde0016");
        let open = hex("feff001e8000aac1160eaa550000001108000000000000000000c60400");
        let read = hex("feff00188000aac11010aa5500000013020020004d0800c0");
        let same = |a: &[u8], b: &[u8]| {
            a.len() == b.len() && a[..9] == b[..9] && a[10..a.len() - 1] == b[10..b.len() - 1]
        };
        assert!(board.sent.iter().any(|f| same(f, &close)));
        assert!(board.sent.iter().any(|f| same(f, &read)));
        let opened = board.sent.iter().find(|f| f.len() == 30).unwrap();
        assert_eq!(opened[10..28], open[10..28]);
        // Like the laser's software, a poll comes first, to clear old answers.
        let poll = &board.sent[0];
        assert_eq!(poll[..9], hex("feff00148000aac104")[..]);
        assert_eq!(board.sent[1][9], poll[9].wrapping_add(1));
    }
}
