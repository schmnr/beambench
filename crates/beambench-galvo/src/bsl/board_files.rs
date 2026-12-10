//! The files a G3's board keeps for its laser: settings, lens correction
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
/// largest seen on a G3 was 64 KiB unpacked. The cap bounds how long a read
/// can hold the connection.
pub const MAX_FILE_BYTES: usize = 256 * 1024;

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
/// A request is answered by the next poll. The laser's software polls once,
/// a tenth of a second later; Beam Bench asks sooner and more often.
const POLL_PAUSE: Duration = Duration::from_millis(10);
const POLLS: usize = 200;

/// Every file the board holds, in the order the laser's software reads them.
pub fn read_all(link: &mut dyn ControlLink) -> Result<Vec<BoardFile>, String> {
    let mut board = Board { link, sequence: 0 };
    let files = read_files(&mut board);
    // Leave no file open on the board, whatever happened.
    let closed = board.call(CLOSE, &[]);
    let files = files?;
    closed?;
    if files.is_empty() {
        return Err("The laser has no settings files to read.".into());
    }
    Ok(files)
}

fn read_files(board: &mut Board<'_>) -> Result<Vec<BoardFile>, String> {
    let mut files = Vec::new();
    for (index, name) in NAMES.iter().enumerate() {
        // The software closes before every open, whether or not a file is open.
        board.call(CLOSE, &[])?;
        // A laser without a camera, or with one source, lacks some files.
        if !board.open(index)? {
            continue;
        }
        let bytes = board.read_file().and_then(|data| unpack(&data)).map_err(|error| {
            format!(
                "Beam Bench could not read {name} from the laser: {error}. Check the USB cable, then try again."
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
    status: u8,
    data: Vec<u8>,
}

/// The file answer in a reply frame. `None` for an acknowledgement alone.
fn answer(op: u8, reply: &[u8]) -> Result<Option<Answer>, String> {
    let odd = || {
        format!(
            "The laser sent an unexpected reply ({} bytes).",
            reply.len()
        )
    };
    if reply.len() < 20 || reply[..2] != [0xfe, 0xff] || reply[4..8] != [0x80, 1, 0xaa, 0xc1] {
        return Err(odd());
    }
    let n = usize::from(reply[8]);
    if n == 0 {
        return Ok(None);
    }
    let inner = reply
        .get(10..10 + n)
        .filter(|i| i.len() >= 10)
        .ok_or_else(odd)?;
    let (body, sum) = inner.split_at(inner.len() - 2);
    let len = usize::from(u16::from_le_bytes([body[6], body[7]]));
    if body[..2] != [0xaa, 0x55] || sum != crc16(body).to_be_bytes() || body.len() != 8 + len {
        return Err(odd());
    }
    if body[5] != op {
        return Err(format!(
            "The laser answered a different request ({:#04x}).",
            body[5]
        ));
    }
    Ok(Some(Answer {
        status: body[2],
        data: body[8..].to_vec(),
    }))
}

struct Board<'a> {
    link: &'a mut dyn ControlLink,
    sequence: u8,
}

impl Board<'_> {
    fn send(&mut self, inner: &[u8]) -> Result<Vec<u8>, String> {
        self.sequence = self.sequence.wrapping_add(1);
        let request = frame(self.sequence, inner);
        self.link.exchange(&request)
    }

    /// One request and the answer the board gives to a later poll.
    fn call(&mut self, op: u8, payload: &[u8]) -> Result<Answer, String> {
        if answer(op, &self.send(&inner(op, payload))?)?.is_some() {
            return Err("The laser answered before it was asked.".into());
        }
        for _ in 0..POLLS {
            self.link.pause(POLL_PAUSE);
            if let Some(found) = answer(op, &self.send(&[])?)? {
                return Ok(found);
            }
        }
        Err("The laser did not answer in time.".into())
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
            return Err("not a file the laser's software wrote".into());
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

    /// A made-up board that keeps `files` the way a G3 keeps its own.
    struct FakeBoard {
        streams: Vec<Vec<u8>>,
        reply: Option<Vec<u8>>,
        reading: Option<(usize, usize)>,
        answers_left: Option<usize>,
        slow_polls: usize,
        missing: Vec<usize>,
        sent: Vec<Vec<u8>>,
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
                reply: None,
                reading: None,
                answers_left: None,
                slow_polls: 0,
                missing: Vec::new(),
                sent: Vec::new(),
            }
        }

        fn frame(inner: &[u8]) -> Vec<u8> {
            let mut frame = vec![0xfe, 0xff, 0, 0, 0x80, 1, 0xaa, 0xc1, inner.len() as u8, 0];
            frame.extend(inner);
            frame.resize(frame.len().max(18), 0);
            frame.extend([0, 0]);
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
            let n = request[8] as usize;
            if n == 4 {
                if self.slow_polls > 0 {
                    self.slow_polls -= 1;
                    return Ok(Self::frame(&[]));
                }
                let inner = self.reply.take().unwrap_or_default();
                return Ok(Self::frame(&inner));
            }
            let inner = &request[10..10 + n - 4];
            assert_eq!(
                crc(&inner[..inner.len() - 2]).to_be_bytes(),
                inner[inner.len() - 2..]
            );
            let len = u16::from_le_bytes([inner[6], inner[7]]) as usize;
            let reply = self.answer(inner[5], &inner[8..8 + len].to_vec());
            self.reply = Some(reply);
            Ok(Self::frame(&[]))
        }
        fn pause(&mut self, _: Duration) {}
    }

    const CONTENTS: [&[u8]; 3] = [b"camera calibration", b"camera settings", b"height table"];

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
        // Frames as a G3 accepted them, with their sequence numbers.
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
        let poll = &board.sent[1];
        assert_eq!(poll[..9], hex("feff00148000aac104")[..]);
        assert_eq!(poll[9], board.sent[0][9].wrapping_add(1));
    }
}
