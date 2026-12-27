//! Serial transport error types.

use thiserror::Error;

#[derive(Debug, Error)]
pub enum SerialError {
    #[error("port not found: {0}")]
    PortNotFound(String),

    #[error("connection failed: {0}")]
    ConnectionFailed(String),

    #[error(
        "[serial_port_unavailable] Could not open {port_name}: {detail}. The port may be in use by another application or the controller may have been disconnected. Close other laser or serial software, reconnect the controller, and try again."
    )]
    PortUnavailable { port_name: String, detail: String },

    #[error(
        "[serial_open_timeout] Could not open {port_name}: {detail}. Windows timed out before the port opened. Check which port disappears when you unplug the USB cable. Reconnect the laser, refresh the port list and select the port that reappears."
    )]
    OpenTimeout { port_name: String, detail: String },

    // Windows ERROR_GEN_FAILURE while opening or configuring the port: the
    // USB serial driver rejected the device. The native detail names the
    // failing call and stays in the message for diagnostic reports.
    #[error(
        "[serial_device_not_functioning] Could not start {port_name}: {detail}. Windows reported that the USB serial adapter is not functioning. Unplug the laser's USB cable and plug it back in, try a different USB port or cable, then try again. If it keeps failing, reinstall the laser's USB serial driver."
    )]
    DeviceNotFunctioning { port_name: String, detail: String },

    // Same OS error code, different likely cause per platform: on Windows an
    // access-denied COM open almost always means another program holds the
    // port; on Linux/macOS EACCES is almost always a device-permission
    // problem (dialout group, udev rules) — port contention there surfaces
    // as busy, not permission denied.
    #[cfg_attr(
        windows,
        error(
            "access denied opening {port_name}: {detail}. Another application may already be using this serial port. Close other laser or serial software, unplug and reconnect the controller, then try again."
        )
    )]
    #[cfg_attr(
        not(windows),
        error(
            "access denied opening {port_name}: {detail}. Your user account may not have permission to open serial devices. On Linux, add your user to the dialout group (or your distro's serial group), then log out and back in."
        )
    )]
    AccessDenied { port_name: String, detail: String },

    /// Linux refused a USB serial port. The app can install the rule that
    /// allows it; a computer without a desktop needs the group.
    #[error(
        "[usb_access_refused] access denied opening {port_name}: {detail}. Your user account may not have permission to open serial devices. Add your user to the dialout group (or your distro's serial group), then log out and back in."
    )]
    UsbAccessRefused { port_name: String, detail: String },

    #[error("I/O error: {0}")]
    IoError(#[from] std::io::Error),

    #[error("port already open")]
    AlreadyOpen,

    #[error("port not open")]
    NotOpen,

    #[error("read timeout")]
    Timeout,

    #[error("write failed: {0}")]
    WriteFailed(String),
}
