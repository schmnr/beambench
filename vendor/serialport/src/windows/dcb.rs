use std::mem::MaybeUninit;
use windows_sys::Win32::Devices::Communication::{
    DCB, EVENPARITY, NOPARITY, ODDPARITY, ONESTOPBIT, TWOSTOPBITS,
};
use windows_sys::Win32::Foundation::{GetLastError, ERROR_GEN_FAILURE, HANDLE};

#[cfg(not(test))]
use super::enumerate::available_ports;
#[cfg(test)]
use super::test_driver::{available_ports, GetCommState, SetCommState};
#[cfg(not(test))]
use windows_sys::Win32::Devices::Communication::{GetCommState, SetCommState};

use crate::{DataBits, Error, ErrorKind, FlowControl, Parity, Result, SerialPortType, StopBits};

/// DTR control modes
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum DtrControl {
    Disable = 0x00,
    Enable = 0x01,
    Handshake = 0x02,
}

/// RTS control modes
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum RtsControl {
    Disable = 0x00,
    Enable = 0x01,
    Handshake = 0x02,
    Toggle = 0x03,
}

/// Helper trait to manipulate DCB bitfield flags
#[allow(non_snake_case, dead_code)]
pub(crate) trait DCBBitField {
    fn set_fBinary(&mut self, value: bool);
    fn set_fParity(&mut self, value: bool);
    fn set_fOutxCtsFlow(&mut self, value: bool);
    fn set_fOutxDsrFlow(&mut self, value: bool);
    fn set_fDtrControl(&mut self, value: DtrControl);
    fn set_fDsrSensitivity(&mut self, value: bool);
    fn set_fTXContinueOnXoff(&mut self, value: bool);
    fn set_fOutX(&mut self, value: bool);
    fn set_fInX(&mut self, value: bool);
    fn set_fErrorChar(&mut self, value: bool);
    fn set_fNull(&mut self, value: bool);
    fn set_fRtsControl(&mut self, value: RtsControl);
    fn set_fAbortOnError(&mut self, value: bool);

    // Getter methods
    fn fOutxCtsFlow(&self) -> bool;
    fn fRtsControl(&self) -> RtsControl;
    fn fOutX(&self) -> bool;
    fn fInX(&self) -> bool;
}

impl DCBBitField for DCB {
    fn set_fBinary(&mut self, value: bool) {
        if value {
            self._bitfield |= 1 << 0;
        } else {
            self._bitfield &= !(1 << 0);
        }
    }

    fn set_fParity(&mut self, value: bool) {
        if value {
            self._bitfield |= 1 << 1;
        } else {
            self._bitfield &= !(1 << 1);
        }
    }

    fn set_fOutxCtsFlow(&mut self, value: bool) {
        if value {
            self._bitfield |= 1 << 2;
        } else {
            self._bitfield &= !(1 << 2);
        }
    }

    fn set_fOutxDsrFlow(&mut self, value: bool) {
        if value {
            self._bitfield |= 1 << 3;
        } else {
            self._bitfield &= !(1 << 3);
        }
    }

    fn set_fDtrControl(&mut self, value: DtrControl) {
        // Clear bits 4-5 and set new value
        self._bitfield &= !(0b11 << 4);
        self._bitfield |= ((value as u32) & 0b11) << 4;
    }

    fn set_fDsrSensitivity(&mut self, value: bool) {
        if value {
            self._bitfield |= 1 << 6;
        } else {
            self._bitfield &= !(1 << 6);
        }
    }

    fn set_fTXContinueOnXoff(&mut self, value: bool) {
        if value {
            self._bitfield |= 1 << 7;
        } else {
            self._bitfield &= !(1 << 7);
        }
    }

    fn set_fOutX(&mut self, value: bool) {
        if value {
            self._bitfield |= 1 << 8;
        } else {
            self._bitfield &= !(1 << 8);
        }
    }

    fn set_fInX(&mut self, value: bool) {
        if value {
            self._bitfield |= 1 << 9;
        } else {
            self._bitfield &= !(1 << 9);
        }
    }

    fn set_fErrorChar(&mut self, value: bool) {
        if value {
            self._bitfield |= 1 << 10;
        } else {
            self._bitfield &= !(1 << 10);
        }
    }

    fn set_fNull(&mut self, value: bool) {
        if value {
            self._bitfield |= 1 << 11;
        } else {
            self._bitfield &= !(1 << 11);
        }
    }

    fn set_fRtsControl(&mut self, value: RtsControl) {
        // Clear bits 12-13 and set new value
        self._bitfield &= !(0b11 << 12);
        self._bitfield |= ((value as u32) & 0b11) << 12;
    }

    fn set_fAbortOnError(&mut self, value: bool) {
        if value {
            self._bitfield |= 1 << 14;
        } else {
            self._bitfield &= !(1 << 14);
        }
    }

    fn fOutxCtsFlow(&self) -> bool {
        (self._bitfield & (1 << 2)) != 0
    }

    fn fRtsControl(&self) -> RtsControl {
        let bits = (self._bitfield >> 12) & 0b11;
        match bits {
            0 => RtsControl::Disable,
            1 => RtsControl::Enable,
            2 => RtsControl::Handshake,
            3 => RtsControl::Toggle,
            _ => unreachable!(),
        }
    }

    fn fOutX(&self) -> bool {
        (self._bitfield & (1 << 8)) != 0
    }

    fn fInX(&self) -> bool {
        (self._bitfield & (1 << 9)) != 0
    }
}

pub(crate) fn get_dcb(handle: HANDLE) -> Result<DCB> {
    get_dcb_at(handle, "GetCommState")
}

fn get_dcb_at(handle: HANDLE, operation: &str) -> Result<DCB> {
    let mut dcb: DCB = unsafe { MaybeUninit::zeroed().assume_init() };
    dcb.DCBlength = std::mem::size_of::<DCB>() as u32;

    if unsafe { GetCommState(handle, &mut dcb) } != 0 {
        Ok(dcb)
    } else {
        Err(super::error::last_os_error_at(operation))
    }
}

/// Initialize the DCB struct
/// Set all values that won't be affected by `SerialPortBuilder` options.
pub(crate) fn init(dcb: &mut DCB, initial_dtr: Option<bool>) {
    // dcb.DCBlength
    // dcb.BaudRate
    // dcb.wReserved
    // dcb.XonLim
    // dcb.XoffLim
    // dcb.ByteSize
    // dcb.Parity
    // dcb.StopBits
    dcb.XonChar = 17;
    dcb.XoffChar = 19;
    dcb.ErrorChar = 0;
    dcb.EofChar = 26;
    // dcb.EvtChar

    // always true for communications resources
    dcb.set_fBinary(true);
    // dcb.set_fParity()
    // dcb.set_fOutxCtsFlow()
    // serialport-rs doesn't support toggling DSR: so disable fOutxDsrFlow
    dcb.set_fOutxDsrFlow(false);
    // Apply an explicit opening level in the first SetCommState. Setting
    // Disable here and asserting DTR later briefly drops an already-high line.
    dcb.set_fDtrControl(if initial_dtr == Some(true) {
        DtrControl::Enable
    } else {
        DtrControl::Disable
    });
    // disable because fOutxDsrFlow is disabled as well
    dcb.set_fDsrSensitivity(false);
    // dcb.set_fTXContinueOnXoff()
    // dcb.set_fOutX()
    // dcb.set_fInX()
    dcb.set_fErrorChar(false);
    // fNull: when set to TRUE null bytes are discarded when received.
    // null bytes won't be discarded by serialport-rs
    dcb.set_fNull(false);
    // dcb.set_fRtsControl()
    // serialport-rs does not handle the fAbortOnError behaviour, so we must make sure it's not enabled
    dcb.set_fAbortOnError(false);
}

pub(crate) fn set_dcb(handle: HANDLE, dcb: DCB) -> Result<()> {
    set_dcb_at(handle, dcb, "SetCommState")
}

fn set_dcb_at(handle: HANDLE, mut dcb: DCB, operation: &str) -> Result<()> {
    if unsafe { SetCommState(handle, &mut dcb as *mut _) != 0 } {
        Ok(())
    } else {
        Err(super::error::last_os_error_at(operation))
    }
}

/// Some CH340 Windows drivers reject the first high-baud configuration until
/// the UART has been initialized at 9600. Retry only that specific opening
/// failure, on the same handle and with identical control-line settings.
///
/// Each recovery step reports its own operation name. A plain
/// `SetCommState failed` therefore means the recovery was not entered, and a
/// labelled one shows how far it got.
pub(crate) fn set_dcb_on_open(handle: HANDLE, dcb: DCB, path: &str) -> Result<()> {
    if unsafe { SetCommState(handle, &dcb) } != 0 {
        return Ok(());
    }
    let code = unsafe { GetLastError() };
    let error = super::error::os_error_at(code, "SetCommState");
    if code != ERROR_GEN_FAILURE || dcb.BaudRate <= 9600 {
        return Err(error);
    }
    let name = path.strip_prefix(r"\\.\").unwrap_or(path);
    let is_ch340 = available_ports().map_or(false, |ports| {
        ports.into_iter().any(|port| {
            port.port_name.eq_ignore_ascii_case(name)
                && matches!(port.port_type, SerialPortType::UsbPort(info)
                    if info.vid == 0x1a86 && info.pid == 0x7523)
        })
    });
    if !is_ch340 {
        return Err(error);
    }

    let mut initial = dcb;
    initial.BaudRate = 9600;
    set_dcb_at(
        handle,
        initial,
        "SetCommState (CH340 initialization at 9600 baud)",
    )?;
    set_dcb_at(handle, dcb, "SetCommState (after CH340 initialization)")?;
    let actual = get_dcb_at(handle, "GetCommState (after CH340 initialization)")?;
    if actual.BaudRate != dcb.BaudRate
        || actual.ByteSize != dcb.ByteSize
        || actual.Parity != dcb.Parity
        || actual.StopBits != dcb.StopBits
        || actual._bitfield & 0x7fff != dcb._bitfield & 0x7fff
    {
        return Err(Error::new(
            ErrorKind::Io(std::io::ErrorKind::InvalidData),
            format!(
                "CH340 initialization did not retain the requested serial settings (requested {} baud, read back {} baud)",
                dcb.BaudRate, actual.BaudRate
            ),
        ));
    }
    Ok(())
}

pub(crate) fn set_baud_rate(dcb: &mut DCB, baud_rate: u32) {
    dcb.BaudRate = baud_rate;
}

pub(crate) fn set_data_bits(dcb: &mut DCB, data_bits: DataBits) {
    dcb.ByteSize = match data_bits {
        DataBits::Five => 5,
        DataBits::Six => 6,
        DataBits::Seven => 7,
        DataBits::Eight => 8,
    };
}

pub(crate) fn set_parity(dcb: &mut DCB, parity: Parity) {
    dcb.Parity = match parity {
        Parity::None => NOPARITY,
        Parity::Odd => ODDPARITY,
        Parity::Even => EVENPARITY,
    };

    dcb.set_fParity(parity != Parity::None);
}

pub(crate) fn set_stop_bits(dcb: &mut DCB, stop_bits: StopBits) {
    dcb.StopBits = match stop_bits {
        StopBits::One => ONESTOPBIT,
        StopBits::Two => TWOSTOPBITS,
    };
}

pub(crate) fn set_flow_control(dcb: &mut DCB, flow_control: FlowControl) {
    match flow_control {
        FlowControl::None => {
            dcb.set_fOutxCtsFlow(false);
            dcb.set_fRtsControl(RtsControl::Disable);
            dcb.set_fOutX(false);
            dcb.set_fInX(false);
        }
        FlowControl::Software => {
            dcb.set_fOutxCtsFlow(false);
            dcb.set_fRtsControl(RtsControl::Disable);
            dcb.set_fOutX(true);
            dcb.set_fInX(true);
        }
        FlowControl::Hardware => {
            dcb.set_fOutxCtsFlow(true);
            dcb.set_fRtsControl(RtsControl::Enable);
            dcb.set_fOutX(false);
            dcb.set_fInX(false);
        }
    }
}

#[cfg(test)]
mod opening_dtr_tests {
    use super::*;

    #[test]
    fn failed_configuration_identifies_the_windows_call() {
        use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;

        let read_error = get_dcb(INVALID_HANDLE_VALUE).err().expect("invalid handle");
        assert!(read_error.description.starts_with("GetCommState failed: "));
        assert!(read_error.description.ends_with("(Windows error 6)"));

        let mut dcb: DCB = unsafe { std::mem::zeroed() };
        dcb.DCBlength = std::mem::size_of::<DCB>() as u32;
        init(&mut dcb, None);
        set_baud_rate(&mut dcb, 115_200);
        set_data_bits(&mut dcb, DataBits::Eight);
        set_parity(&mut dcb, Parity::None);
        set_stop_bits(&mut dcb, StopBits::One);
        set_flow_control(&mut dcb, FlowControl::None);
        let write_error = set_dcb(INVALID_HANDLE_VALUE, dcb).unwrap_err();
        assert!(write_error.description.starts_with("SetCommState failed: "));
        assert!(write_error.description.ends_with("(Windows error 6)"));
    }

    #[test]
    fn first_windows_configuration_keeps_an_explicit_high_dtr() {
        // A DCB read from an already-used port can have DTR high. The first
        // configuration sent to the driver must not lower that line when
        // the caller requested high at open.
        let mut dcb: DCB = unsafe { std::mem::zeroed() };
        dcb.set_fDtrControl(DtrControl::Enable);
        init(&mut dcb, Some(true));
        assert_eq!((dcb._bitfield >> 4) & 0b11, DtrControl::Enable as u32);
    }

    #[test]
    fn default_and_explicit_low_keep_the_existing_opening_policy() {
        for level in [None, Some(false)] {
            let mut dcb: DCB = unsafe { std::mem::zeroed() };
            dcb.set_fDtrControl(DtrControl::Enable);
            init(&mut dcb, level);
            assert_eq!((dcb._bitfield >> 4) & 0b11, DtrControl::Disable as u32);
        }
    }
}
