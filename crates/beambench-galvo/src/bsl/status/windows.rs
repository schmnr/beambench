use super::{REQUEST, Status, receive_status};
use crate::bsl::cypress;
use nusb::MaybeFuture;
use std::io::{self, ErrorKind};
const INSTANCE: &str = r"USB\VID_04B4&PID_1004\BB-SIM-001";

pub(super) fn query() -> io::Result<Status> {
    let mut devices = nusb::list_devices().wait().map_err(io::Error::other)?;
    let info = devices
        .find(|d| {
            d.vendor_id() == 0x04b4
                && d.product_id() == 0x1004
                && d.instance_id()
                    .to_string_lossy()
                    .eq_ignore_ascii_case(INSTANCE)
                && d.driver().is_some_and(|s| s.eq_ignore_ascii_case("CYUSB3"))
                && d.product_string() == Some("G3 USB discovery simulator")
        })
        .ok_or_else(|| {
            io::Error::new(
                ErrorKind::NotFound,
                "UNO Q BSL status fixture is not connected with CYUSB3",
            )
        })?;
    let file = cypress::open(&info)?;
    let mut request = REQUEST;
    cypress::send(&file, &mut request)?;
    receive_status(|| {
        let mut data = [0; 12];
        let size = cypress::receive(&file, &mut data)?;
        Ok(data[..size].to_vec())
    })
}
