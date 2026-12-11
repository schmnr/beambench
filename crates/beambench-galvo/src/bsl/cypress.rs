//! Exclusive Windows transport shared by the G3 light and UNO status checks.
use nusb::{MaybeFuture, descriptors::TransferType};
use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::io::{self, ErrorKind};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr;
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    CM_GET_DEVICE_INTERFACE_LIST_PRESENT, CM_Get_Device_Interface_List_SizeW,
    CM_Get_Device_Interface_ListW, CR_SUCCESS,
};
use windows_sys::Win32::Foundation::{ERROR_IO_PENDING, WAIT_OBJECT_0, WAIT_TIMEOUT};
use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OVERLAPPED;
use windows_sys::Win32::System::IO::{
    CancelIoEx, DeviceIoControl, GetOverlappedResult, OVERLAPPED,
};
use windows_sys::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows_sys::core::GUID;

const CYPRESS: GUID = GUID::from_u128(0xae18aa60_7f6a_11d4_97dd_00010229b959);
const COMMAND_OUT: u8 = 0x06;
const STATUS_IN: u8 = 0x88;

pub(super) fn open(info: &nusb::DeviceInfo) -> io::Result<File> {
    let device = info.open().wait().map_err(io::Error::other)?;
    let config = device.active_configuration().map_err(io::Error::other)?;
    let supported = config.interface_alt_settings().any(|i| {
        i.interface_number() == 0
            && i.alternate_setting() == 0
            && i.class() == 0xff
            && [COMMAND_OUT, STATUS_IN].iter().all(|&addr| {
                i.endpoints()
                    .any(|e| e.address() == addr && e.transfer_type() == TransferType::Bulk)
            })
    });
    if !supported {
        return Err(io::Error::new(
            ErrorKind::Unsupported,
            "Required Cypress endpoints are missing",
        ));
    }
    let id: Vec<_> = info.instance_id().encode_wide().chain(Some(0)).collect();
    let flags = CM_GET_DEVICE_INTERFACE_LIST_PRESENT;
    let mut size = 0;
    // Both calls use the same terminated instance ID. The list is a MULTI_SZ.
    let ret =
        unsafe { CM_Get_Device_Interface_List_SizeW(&mut size, &CYPRESS, id.as_ptr(), flags) };
    if ret != CR_SUCCESS {
        return Err(io::Error::other(format!(
            "Cypress interface size: {ret:#x}"
        )));
    }
    let mut paths = vec![0u16; size as usize];
    let ret = unsafe {
        CM_Get_Device_Interface_ListW(&CYPRESS, id.as_ptr(), paths.as_mut_ptr(), size, flags)
    };
    if ret != CR_SUCCESS {
        return Err(io::Error::other(format!(
            "Cypress interface list: {ret:#x}"
        )));
    }
    let mut entries = paths.split(|&c| c == 0).filter(|s| !s.is_empty());
    let path = entries
        .next()
        .ok_or_else(|| io::Error::new(ErrorKind::NotFound, "Cypress interface disappeared"))?;
    if entries.next().is_some() {
        return Err(io::Error::other("Ambiguous Cypress interface paths"));
    }
    OpenOptions::new()
        .read(true)
        .write(true)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OVERLAPPED)
        .open(OsString::from_wide(path))
}

const HEADER: usize = 38;

/// A CYUSB3 SINGLE_TRANSFER request: the header, then the data.
fn request(endpoint: u8, data: &[u8]) -> Vec<u8> {
    let mut packet = vec![0u8; HEADER + data.len()];
    packet[13] = endpoint;
    packet[30..34].copy_from_slice(&(HEADER as u32).to_le_bytes());
    packet[34..38].copy_from_slice(&(data.len() as u32).to_le_bytes());
    packet[HEADER..].copy_from_slice(data);
    packet
}

/// Buffered CYUSB3 SINGLE_TRANSFER ABI on any bulk endpoint of the board.
fn transfer(
    file: &File,
    endpoint: u8,
    data: &mut [u8],
    timeout: std::time::Duration,
) -> io::Result<usize> {
    const IOCTL_NON_EP0_TRANSFER: u32 = 0x0022_0024;
    let mut packet = request(endpoint, data);
    let handle = file.as_raw_handle();
    // Each request owns its event, OVERLAPPED and buffer until the kernel
    // reports completion, including after cancellation or unplug.
    let raw_event = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
    if raw_event.is_null() {
        return Err(io::Error::last_os_error());
    }
    let event = unsafe { OwnedHandle::from_raw_handle(raw_event) };
    let mut op = OVERLAPPED {
        hEvent: event.as_raw_handle(),
        ..Default::default()
    };
    let mut got = 0;
    let buffer = packet.as_mut_ptr().cast();
    let len = packet.len() as u32;
    let done = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_NON_EP0_TRANSFER,
            buffer,
            len,
            buffer,
            len,
            &mut got,
            &mut op,
        )
    };
    if done == 0 {
        let error = io::Error::last_os_error();
        if error.raw_os_error() != Some(ERROR_IO_PENDING as i32) {
            return Err(error);
        }
        let millis = u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX);
        let wait = unsafe { WaitForSingleObject(event.as_raw_handle(), millis) };
        if wait != WAIT_OBJECT_0 {
            let error = if wait == WAIT_TIMEOUT {
                io::Error::new(
                    ErrorKind::TimedOut,
                    format!("Cypress transfer timed out on endpoint {endpoint:#04x}"),
                )
            } else {
                io::Error::last_os_error()
            };
            unsafe {
                CancelIoEx(handle, &op);
                GetOverlappedResult(handle, &op, &mut got, 1);
            }
            return Err(error);
        }
        if unsafe { GetOverlappedResult(handle, &op, &mut got, 1) } == 0 {
            return Err(io::Error::last_os_error());
        }
    }
    let got = got as usize;
    if !(HEADER..=packet.len()).contains(&got) {
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            "Invalid Cypress transfer length",
        ));
    }
    let nt = u32::from_le_bytes(packet[14..18].try_into().unwrap());
    let usb = u32::from_le_bytes(packet[18..22].try_into().unwrap());
    if nt != 0 || usb != 0 {
        return Err(io::Error::other(format!(
            "Cypress endpoint {endpoint:#04x}: NT {nt:#x}, USB {usb:#x}"
        )));
    }
    let bytes = got - HEADER;
    // Endpoints with the top bit set send to the computer.
    if endpoint & 0x80 != 0 {
        data[..bytes].copy_from_slice(&packet[HEADER..got]);
    }
    Ok(bytes)
}

/// Send `data` on an OUT endpoint. Returns how much was sent.
pub(super) fn write(
    file: &File,
    endpoint: u8,
    data: &[u8],
    timeout: std::time::Duration,
) -> io::Result<usize> {
    let mut data = data.to_vec();
    let sent = transfer(file, endpoint, &mut data, timeout)?;
    // CYUSB3 may report only the completed header for an OUT transfer.
    Ok(if sent == 0 { data.len() } else { sent })
}

/// Read one transfer of at most `size` bytes from an IN endpoint.
pub(super) fn read(
    file: &File,
    endpoint: u8,
    size: usize,
    timeout: std::time::Duration,
) -> io::Result<Vec<u8>> {
    let mut data = vec![0u8; size];
    let got = transfer(file, endpoint, &mut data, timeout)?;
    data.truncate(got);
    Ok(data)
}

const WORK_LIGHT_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(750);

pub(super) fn send(file: &File, request: &mut [u8]) -> io::Result<()> {
    let sent = transfer(file, COMMAND_OUT, request, WORK_LIGHT_TIMEOUT)?;
    // CYUSB3 may report only the completed header for an OUT transfer.
    if sent == 0 || sent == request.len() {
        Ok(())
    } else {
        Err(io::Error::new(
            ErrorKind::WriteZero,
            "Incomplete Cypress command transfer",
        ))
    }
}

pub(super) fn receive(file: &File, reply: &mut [u8]) -> io::Result<usize> {
    transfer(file, STATUS_IN, reply, WORK_LIGHT_TIMEOUT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_names_its_endpoint_and_carries_its_data() {
        let packet = request(0x84, &[1, 2, 3]);
        assert_eq!(packet.len(), HEADER + 3);
        assert_eq!(packet[13], 0x84);
        assert_eq!(&packet[30..34], &(HEADER as u32).to_le_bytes());
        assert_eq!(&packet[34..38], &3u32.to_le_bytes());
        assert_eq!(&packet[HEADER..], &[1, 2, 3]);
    }
}
