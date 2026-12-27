//! Wire format of JCZ LMC galvo boards.
//!
//! Every command is twelve bytes: six little-endian 16-bit words, an opcode
//! and five arguments. Single commands (opcode below `0x8000`) are sent on
//! their own and answered with an eight-byte reply. List commands (opcode
//! `0x8000` and above) are packed 256 to a 3072-byte packet and run by the
//! board on its own once execution starts.
//!
//! The facts here were taken from reading the MIT-licensed MeerK40t galvo
//! module at commit `76106c5bc54e4a33c9248e9916a0e3009b5bbf5d` and are
//! written fresh in Rust. Only the commands Beam Bench sends are listed.

/// USB identity of an LMC board in its normal state.
pub const USB_VENDOR_ID: u16 = 0x9588;
pub const USB_PRODUCT_ID: u16 = 0x9899;
/// LMC compatible boards that wait for the host to load firmware. Beam Bench
/// does not load firmware and refuses these.
pub const USB_PRODUCT_ID_NEEDS_FIRMWARE: u16 = 0x9980;
pub const BULK_WRITE_ENDPOINT: u8 = 0x02;
pub const BULK_READ_ENDPOINT: u8 = 0x88;

pub const COMMAND_SIZE: usize = 12;
pub const REPLY_SIZE: usize = 8;
pub const COMMANDS_PER_PACKET: usize = 256;
pub const PACKET_SIZE: usize = COMMAND_SIZE * COMMANDS_PER_PACKET;

/// Status bits in the last word of a reply.
pub const STATUS_BUSY: u16 = 0x0004;
pub const STATUS_READY: u16 = 0x0020;
pub const STATUS_AXIS: u16 = 0x0040;

/// Output port bit the reference raises for the whole of a marking list.
pub const PORT_BIT_MARKING: u8 = 0;
/// Default output port bit of the visible framing pointer.
pub const DEFAULT_POINTER_PORT_BIT: u8 = 8;

/// Commands sent one at a time. All are answered with a reply except
/// [`SingleCommand::WriteCorLine`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u16)]
pub enum SingleCommand {
    EnableLaser = 0x0004,
    ExecuteList = 0x0005,
    SetPwmPulseWidth = 0x0006,
    GetVersion = 0x0007,
    GetSerialNo = 0x0009,
    WriteCorLine = 0x0010,
    ResetList = 0x0012,
    RestartList = 0x0013,
    WriteCorTable = 0x0015,
    SetControlMode = 0x0016,
    SetDelayMode = 0x0017,
    SetEndOfList = 0x0019,
    SetFirstPulseKiller = 0x001A,
    SetLaserMode = 0x001B,
    SetTiming = 0x001C,
    SetStandby = 0x001D,
    SetPwmHalfPeriod = 0x001E,
    StopExecute = 0x001F,
    StopList = 0x0020,
    WritePort = 0x0021,
    WriteAnalogPort1 = 0x0022,
    ReadPort = 0x0025,
    SetAxisMotionParam = 0x0026,
    SetAxisOriginParam = 0x0027,
    MoveAxisTo = 0x0029,
    GetAxisPos = 0x002A,
    SetFpkParam2 = 0x002E,
    SetFlyRes = 0x0032,
    FiberSetMo = 0x0033,
    EnableZ = 0x003A,
    Reset = 0x0040,
    GetMarkTime = 0x0041,
}

impl SingleCommand {
    pub const fn opcode(self) -> u16 {
        self as u16
    }

    pub const fn has_reply(self) -> bool {
        !matches!(self, Self::WriteCorLine)
    }

    pub fn from_opcode(opcode: u16) -> Option<Self> {
        use SingleCommand::*;
        [
            EnableLaser,
            ExecuteList,
            SetPwmPulseWidth,
            GetVersion,
            GetSerialNo,
            WriteCorLine,
            ResetList,
            RestartList,
            WriteCorTable,
            SetControlMode,
            SetDelayMode,
            SetEndOfList,
            SetFirstPulseKiller,
            SetLaserMode,
            SetTiming,
            SetStandby,
            SetPwmHalfPeriod,
            StopExecute,
            StopList,
            WritePort,
            WriteAnalogPort1,
            ReadPort,
            SetAxisMotionParam,
            SetAxisOriginParam,
            MoveAxisTo,
            GetAxisPos,
            SetFpkParam2,
            SetFlyRes,
            FiberSetMo,
            EnableZ,
            Reset,
            GetMarkTime,
        ]
        .into_iter()
        .find(|command| command.opcode() == opcode)
    }
}

/// Commands that run from the board's list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u16)]
pub enum ListCommand {
    JumpTo = 0x8001,
    EndOfList = 0x8002,
    LaserOnPoint = 0x8003,
    DelayTime = 0x8004,
    MarkTo = 0x8005,
    JumpSpeed = 0x8006,
    LaserOnDelay = 0x8007,
    LaserOffDelay = 0x8008,
    MarkFrequency = 0x800A,
    MarkPowerRatio = 0x800B,
    MarkSpeed = 0x800C,
    JumpDelay = 0x800D,
    PolygonDelay = 0x800F,
    WritePort = 0x8011,
    MarkCurrent = 0x8012,
    QSwitchPeriod = 0x801B,
    SetCo2Fpk = 0x801E,
    FiberPulseWidth = 0x8026,
    ReadyMark = 0x8051,
}

impl ListCommand {
    pub const fn opcode(self) -> u16 {
        self as u16
    }

    pub fn from_opcode(opcode: u16) -> Option<Self> {
        use ListCommand::*;
        [
            JumpTo,
            EndOfList,
            LaserOnPoint,
            DelayTime,
            MarkTo,
            JumpSpeed,
            LaserOnDelay,
            LaserOffDelay,
            MarkFrequency,
            MarkPowerRatio,
            MarkSpeed,
            JumpDelay,
            PolygonDelay,
            WritePort,
            MarkCurrent,
            QSwitchPeriod,
            SetCo2Fpk,
            FiberPulseWidth,
            ReadyMark,
        ]
        .into_iter()
        .find(|command| command.opcode() == opcode)
    }
}

/// Encode an opcode and up to five arguments. Missing arguments are zero.
pub fn encode_words(opcode: u16, arguments: &[u16]) -> [u8; COMMAND_SIZE] {
    debug_assert!(arguments.len() <= 5);
    let mut bytes = [0_u8; COMMAND_SIZE];
    bytes[..2].copy_from_slice(&opcode.to_le_bytes());
    for (index, argument) in arguments.iter().take(5).enumerate() {
        let offset = 2 + index * 2;
        bytes[offset..offset + 2].copy_from_slice(&argument.to_le_bytes());
    }
    bytes
}

pub fn encode_single(command: SingleCommand, arguments: &[u16]) -> [u8; COMMAND_SIZE] {
    encode_words(command.opcode(), arguments)
}

pub fn encode_list(command: ListCommand, arguments: &[u16]) -> [u8; COMMAND_SIZE] {
    encode_words(command.opcode(), arguments)
}

/// Decode a twelve-byte command into its opcode and five arguments.
pub fn decode_words(bytes: &[u8; COMMAND_SIZE]) -> (u16, [u16; 5]) {
    let word = |index: usize| u16::from_le_bytes([bytes[index * 2], bytes[index * 2 + 1]]);
    (word(0), [word(1), word(2), word(3), word(4), word(5)])
}

/// The eight-byte answer to a single command: four little-endian words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JczReply(pub [u16; 4]);

impl JczReply {
    pub fn parse(bytes: &[u8; REPLY_SIZE]) -> Self {
        let word = |index: usize| u16::from_le_bytes([bytes[index * 2], bytes[index * 2 + 1]]);
        Self([word(0), word(1), word(2), word(3)])
    }

    pub fn to_bytes(self) -> [u8; REPLY_SIZE] {
        let mut bytes = [0_u8; REPLY_SIZE];
        for (index, word) in self.0.iter().enumerate() {
            bytes[index * 2..index * 2 + 2].copy_from_slice(&word.to_le_bytes());
        }
        bytes
    }

    pub const fn status(self) -> u16 {
        self.0[3]
    }

    /// The board can take another list packet.
    pub const fn is_ready(self) -> bool {
        self.status() & STATUS_READY != 0
    }

    /// The board is executing a list.
    pub const fn is_busy(self) -> bool {
        self.status() & STATUS_BUSY != 0
    }

    /// The extra axis (rotary motor) is moving.
    pub const fn is_axis_moving(self) -> bool {
        self.status() & STATUS_AXIS != 0
    }

    /// 16-bit input port mask carried in word 1 of a [`SingleCommand::ReadPort`] reply.
    pub const fn port_mask(self) -> u16 {
        self.0[1]
    }
}

/// A full list packet filled with end-of-list commands, which is also what
/// pads the unused tail of a packet.
pub fn empty_packet() -> Vec<u8> {
    encode_list(ListCommand::EndOfList, &[]).repeat(COMMANDS_PER_PACKET)
}

/// Scale between millimetres and field units, and the unit conversions that
/// depend on it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct JczUnits {
    pub units_per_mm: f64,
}

impl JczUnits {
    /// Speed in mm/s as field units per millisecond, truncated and capped.
    pub fn speed(&self, mm_per_s: f64) -> u16 {
        let value = (mm_per_s * self.units_per_mm / 1000.0).trunc().abs();
        if value >= f64::from(u16::MAX) {
            u16::MAX
        } else {
            value as u16
        }
    }

    pub fn distance_units(&self, mm: f64) -> f64 {
        mm * self.units_per_mm
    }
}

/// Distance between two field positions as the board wants it: whole field
/// units, truncated and capped.
pub fn travel_distance(from: (u16, u16), to: (u16, u16)) -> u16 {
    let dx = f64::from(to.0) - f64::from(from.0);
    let dy = f64::from(to.1) - f64::from(from.1);
    let distance = dx.hypot(dy).trunc();
    if distance >= f64::from(u16::MAX) {
        u16::MAX
    } else {
        distance as u16
    }
}

/// Reference Q-pulse / power-ratio word (`0x0190` = 400) observed in physical
/// USB captures of a ComMarker Omni 1 UV LMC board (equivalent to 40% at
/// 20 kHz, 60% at 30 kHz, or 80% at 40 kHz).
pub const UV_DEFAULT_POWER_RATIO: u16 = 0x0190;

/// Q-switch period for a fiber source from a pulse frequency in kHz.
pub fn fiber_qswitch_period(frequency_khz: f64) -> u16 {
    period(20_000.0, frequency_khz)
}

/// Mark frequency word for a pulse-width source from a frequency in kHz.
pub fn pwm_frequency(frequency_khz: f64) -> u16 {
    period(10_000.0, frequency_khz)
}

/// Mark frequency word for a UV source from a frequency in kHz, in 0.1 us
/// pulse-period ticks (for example 30 kHz -> 333, 40 kHz -> 250).
pub fn uv_frequency(frequency_khz: f64) -> u16 {
    period(10_000.0, frequency_khz)
}

/// First pulse killer timing word for a UV source: one-fifth of the encoded
/// pulse period (for example 333 -> 67, 250 -> 50).
pub fn uv_first_pulse_killer(period_word: u16) -> u16 {
    (f64::from(period_word) * 0.2)
        .round_ties_even()
        .clamp(0.0, f64::from(u16::MAX)) as u16
}

/// Q-pulse / power-ratio word for a UV source (`ListCommand::MarkPowerRatio`).
///
/// Only [`UV_DEFAULT_POWER_RATIO`] has been seen on real UV hardware, so `100%`
/// power sends that word and lower settings scale down from it. At high
/// frequencies the word also stays within 80% of the pulse period, so the
/// Q-switch signal always turns off between pulses. Raise this limit only with
/// captures or a test on a physical UV source.
/// Non-positive or non-finite inputs always return `0`.
pub fn uv_power_ratio(power_percent: f64, frequency_khz: f64) -> u16 {
    if !power_percent.is_finite()
        || power_percent <= 0.0
        || !frequency_khz.is_finite()
        || frequency_khz <= 0.0
    {
        return 0;
    }
    let full_period = f64::from(uv_frequency(frequency_khz)) * 2.0;
    let max_ratio = (full_period * 0.8)
        .floor()
        .min(f64::from(UV_DEFAULT_POWER_RATIO));
    (power_percent.min(100.0) / 100.0 * max_ratio).round_ties_even() as u16
}

fn period(base: f64, frequency_khz: f64) -> u16 {
    (base / frequency_khz)
        .round_ties_even()
        .clamp(1.0, f64::from(u16::MAX)) as u16
}

/// Fiber power in percent as a 12-bit current value.
pub fn fiber_current(power_percent: f64) -> u16 {
    (power_percent.clamp(0.0, 100.0) * 4095.0 / 100.0).round_ties_even() as u16
}

/// Pulse-width source power in percent as a power ratio word.
pub fn pwm_power_ratio(power_percent: f64, frequency_khz: f64) -> u16 {
    (200.0 * power_percent.clamp(0.0, 100.0) / frequency_khz)
        .round_ties_even()
        .clamp(0.0, f64::from(u16::MAX)) as u16
}

/// First pulse killer word for a pulse-width source.
pub fn pwm_first_pulse_killer(frequency_khz: f64) -> u16 {
    (2000.0 / frequency_khz)
        .round_ties_even()
        .clamp(0.0, f64::from(u16::MAX)) as u16
}

/// Standby tickle pulse width in microseconds encoded as 0.1 us ticks (2.0 us -> 20).
pub fn standby_pulse_width(micros: f64) -> u16 {
    (micros * 10.0)
        .round_ties_even()
        .clamp(0.0, f64::from(u16::MAX)) as u16
}

/// A signed delay in microseconds as a magnitude word and a sign word.
pub fn signed_delay(micros: i32) -> [u16; 2] {
    let magnitude = micros.unsigned_abs().min(u32::from(u16::MAX)) as u16;
    [magnitude, if micros >= 0 { 0x0000 } else { 0x8000 }]
}

/// Polygon delay in microseconds as the board's ten-microsecond units.
pub fn polygon_delay(micros: u32) -> u16 {
    (micros / 10).min(u32::from(u16::MAX)) as u16
}

/// A wait in microseconds as the board's ten-microsecond units.
pub fn delay_time(micros: u32) -> u16 {
    (micros / 10).min(u32::from(u16::MAX)) as u16
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_are_six_little_endian_words() {
        assert_eq!(
            encode_list(ListCommand::JumpTo, &[0x4000, 0xC000, 0, 0x5A82]),
            [
                0x01, 0x80, 0x00, 0x40, 0x00, 0xC0, 0x00, 0x00, 0x82, 0x5A, 0x00, 0x00
            ]
        );
        assert_eq!(
            encode_single(SingleCommand::SetStandby, &[2000, 20]),
            [
                0x1D, 0x00, 0xD0, 0x07, 0x14, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00
            ]
        );
        let bytes = encode_words(0x8005, &[1, 2, 3, 4, 5]);
        assert_eq!(decode_words(&bytes), (0x8005, [1, 2, 3, 4, 5]));
    }

    #[test]
    fn opcodes_round_trip_and_split_at_0x8000() {
        for opcode in 0..=u16::MAX {
            if let Some(command) = SingleCommand::from_opcode(opcode) {
                assert_eq!(command.opcode(), opcode);
                assert!(opcode < 0x8000);
            }
            if let Some(command) = ListCommand::from_opcode(opcode) {
                assert_eq!(command.opcode(), opcode);
                assert!(opcode >= 0x8000);
            }
        }
        assert_eq!(
            SingleCommand::from_opcode(0x0033),
            Some(SingleCommand::FiberSetMo)
        );
        assert_eq!(
            SingleCommand::from_opcode(0x0025),
            Some(SingleCommand::ReadPort)
        );
        assert!(SingleCommand::ReadPort.has_reply());
        assert_eq!(JczReply([0, 0x00A5, 0, STATUS_READY]).port_mask(), 0x00A5);
        assert_eq!(ListCommand::from_opcode(0x8005), Some(ListCommand::MarkTo));
        assert_eq!(SingleCommand::from_opcode(0x7FFF), None);
        assert!(!SingleCommand::WriteCorLine.has_reply());
        assert!(SingleCommand::GetVersion.has_reply());
    }

    #[test]
    fn reply_status_bits() {
        let reply = JczReply::parse(&[0, 0, 0, 0, 0, 0, 0x20, 0]);
        assert!(reply.is_ready());
        assert!(!reply.is_busy());
        let reply = JczReply([1, 2, 3, STATUS_BUSY]);
        assert!(reply.is_busy());
        assert!(!reply.is_ready());
        assert_eq!(JczReply::parse(&reply.to_bytes()), reply);
    }

    #[test]
    fn empty_packet_is_256_end_of_list_commands() {
        let packet = empty_packet();
        assert_eq!(packet.len(), 3072);
        assert!(
            packet
                .chunks_exact(12)
                .all(|chunk| chunk == [0x02, 0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])
        );
    }

    #[test]
    fn conversions_match_the_reference_values() {
        // Values below were recorded from the reference for a 100 mm field.
        let units = JczUnits {
            units_per_mm: 65_534.0 / 100.0,
        };
        assert_eq!(units.speed(2000.0), 0x051E);
        assert_eq!(units.speed(1000.0), 0x028F);
        assert_eq!(units.speed(500.0), 0x0147);
        assert_eq!(units.speed(1.0e9), u16::MAX);
        assert_eq!(fiber_qswitch_period(30.0), 0x029B);
        assert_eq!(fiber_qswitch_period(60.0), 0x014D);
        assert_eq!(fiber_current(40.0), 0x0666);
        assert_eq!(fiber_current(30.0), 0x04CC);
        assert_eq!(fiber_current(80.0), 0x0CCC);
        assert_eq!(fiber_current(100.0), 0x0FFF);
        assert_eq!(fiber_current(250.0), 0x0FFF);
        assert_eq!(pwm_frequency(20.0), 0x01F4);
        assert_eq!(pwm_power_ratio(40.0, 20.0), 0x0190);
        assert_eq!(pwm_first_pulse_killer(20.0), 0x0064);
        assert_eq!(signed_delay(100), [100, 0]);
        assert_eq!(signed_delay(-100), [100, 0x8000]);
        assert_eq!(polygon_delay(100), 10);
        assert_eq!(delay_time(300), 30);
        assert_eq!(delay_time(8000), 800);
    }

    #[test]
    fn rounding_is_to_even_like_the_reference() {
        // 12.5 rounds to 12 and 13.5 to 14 under round-half-to-even.
        assert_eq!(period(125.0, 10.0), 12);
        assert_eq!(period(135.0, 10.0), 14);
    }

    #[test]
    fn uv_conversions_match_omni1_capture_and_clamp_extremes() {
        assert_eq!(UV_DEFAULT_POWER_RATIO, 0x0190);
        assert_eq!(uv_frequency(30.0), 333);
        assert_eq!(uv_frequency(40.0), 250);
        assert_eq!(uv_frequency(20.0), 500);
        assert_eq!(uv_first_pulse_killer(uv_frequency(30.0)), 67);
        assert_eq!(uv_first_pulse_killer(uv_frequency(40.0)), 50);
        assert_eq!(uv_first_pulse_killer(uv_frequency(20.0)), 100);
        // Extreme frequencies clamp instead of wrapping modulo 65536 or sending zero.
        assert_eq!(uv_frequency(0.1), u16::MAX);
        assert_eq!(fiber_qswitch_period(0.1), u16::MAX);
        assert_eq!(uv_frequency(100_000.0), 1);
        assert_eq!(fiber_qswitch_period(100_000.0), 1);
    }

    #[test]
    fn uv_power_ratio_scales_monotonically_and_zeroes_at_zero_power() {
        // Zero, negative, or non-finite inputs must never command laser output.
        assert_eq!(uv_power_ratio(0.0, 30.0), 0);
        assert_eq!(uv_power_ratio(-10.0, 30.0), 0);
        assert_eq!(uv_power_ratio(f64::NAN, 30.0), 0);
        assert_eq!(uv_power_ratio(50.0, 0.0), 0);
        assert_eq!(uv_power_ratio(50.0, -30.0), 0);
        assert_eq!(uv_power_ratio(50.0, f64::NAN), 0);

        // Power scales linearly up to the one word seen on real hardware.
        assert_eq!(uv_power_ratio(10.0, 30.0), 40);
        assert_eq!(uv_power_ratio(25.0, 30.0), 100);
        assert_eq!(uv_power_ratio(50.0, 30.0), 200);
        assert_eq!(uv_power_ratio(100.0, 30.0), UV_DEFAULT_POWER_RATIO);
        assert_eq!(uv_power_ratio(150.0, 30.0), UV_DEFAULT_POWER_RATIO);

        // Strictly monotonic across power settings at typical UV frequencies.
        for freq in [20.0, 30.0, 40.0, 100.0, 200.0] {
            let max_period = u32::from(uv_frequency(freq))
                .saturating_mul(2)
                .min(u32::from(u16::MAX)) as u16;
            let r0 = uv_power_ratio(0.0, freq);
            let r10 = uv_power_ratio(10.0, freq);
            let r25 = uv_power_ratio(25.0, freq);
            let r50 = uv_power_ratio(50.0, freq);
            let r100 = uv_power_ratio(100.0, freq);
            assert_eq!(r0, 0, "freq={freq}");
            assert!(
                r0 < r10 && r10 < r25 && r25 < r50 && r50 < r100,
                "freq={freq}"
            );
            assert!(r100 <= UV_DEFAULT_POWER_RATIO, "freq={freq}");
            assert!(r100 < max_period, "freq={freq}");
        }

        // At 100 kHz the pulse period is 200, so the period limit applies.
        assert_eq!(uv_power_ratio(100.0, 100.0), 160);

        // Extreme frequencies stay within both limits.
        assert_eq!(uv_power_ratio(100.0, 0.1), UV_DEFAULT_POWER_RATIO);
        assert_eq!(uv_power_ratio(0.0, 0.1), 0);
        assert!(uv_power_ratio(100.0, 100_000.0) < 2);
    }

    #[test]
    fn travel_distance_truncates_and_caps() {
        assert_eq!(travel_distance((0x8000, 0x8000), (0x4000, 0x4000)), 0x5A82);
        assert_eq!(travel_distance((0x4000, 0x4000), (0xC000, 0x4000)), 0x8000);
        assert_eq!(travel_distance((0, 0), (0xFFFF, 0xFFFF)), u16::MAX);
        assert_eq!(travel_distance((5, 5), (5, 5)), 0);
    }
}
