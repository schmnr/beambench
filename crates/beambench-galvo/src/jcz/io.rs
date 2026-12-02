//! The byte channel to a JCZ LMC board.
//!
//! The session talks to this trait, so the same code drives a real board
//! over USB or the virtual board in tests.

use std::io;
use std::time::Duration;

use super::protocol::REPLY_SIZE;

pub trait JczUsbIo {
    /// Write one command (12 bytes) or one list packet (3072 bytes) in full.
    /// A short write is an error.
    fn write(&mut self, data: &[u8], timeout: Duration) -> io::Result<()>;

    /// Read the eight-byte reply to a single command.
    fn read_reply(&mut self, timeout: Duration) -> io::Result<[u8; REPLY_SIZE]>;
}

impl<T: JczUsbIo + ?Sized> JczUsbIo for &mut T {
    fn write(&mut self, data: &[u8], timeout: Duration) -> io::Result<()> {
        (**self).write(data, timeout)
    }

    fn read_reply(&mut self, timeout: Duration) -> io::Result<[u8; REPLY_SIZE]> {
        (**self).read_reply(timeout)
    }
}

impl<T: JczUsbIo + ?Sized> JczUsbIo for Box<T> {
    fn write(&mut self, data: &[u8], timeout: Duration) -> io::Result<()> {
        (**self).write(data, timeout)
    }

    fn read_reply(&mut self, timeout: Duration) -> io::Result<[u8; 8]> {
        (**self).read_reply(timeout)
    }
}
