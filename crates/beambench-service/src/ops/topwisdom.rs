//! Local USB snapshots and job staging. Position is not an indication of job state.
use nusb::{
    MaybeFuture,
    transfer::{Buffer, Bulk, In, Out},
};
use serde::Serialize;
use std::time::{Duration, Instant};

const USB_ID: (u16, u16) = (0x1fc9, 0x201e);
const SIZE: [u16; 2] = [0x26, 0x36];
const POSITION: [u16; 2] = [0x421, 0x431];

#[derive(Debug, PartialEq, Serialize)]
pub struct TopWisdomSnapshot {
    pub width_mm: f64,
    pub height_mm: f64,
    pub x_mm: f64,
    pub y_mm: f64,
}

fn query(addresses: [u16; 2]) -> [u8; 8] {
    let mut request = [0; 8];
    for (slot, address) in request.as_chunks_mut::<4>().0.iter_mut().zip(addresses) {
        let [hi, lo] = address.to_be_bytes();
        slot.copy_from_slice(&[0xd4, 0, hi, lo]);
    }
    request.map(|byte| byte ^ 0x63)
}

// Each register reply has a four-byte header and five seven-bit digits.
// Accept either reply order, but never reuse a value from a different query.
fn decode(addresses: [u16; 2], bytes: &[u8]) -> Result<[f64; 2], String> {
    if bytes.len() != 18 {
        return Err("Invalid TopWisdom register pair length.".into());
    }
    let mut pair = [None; 2];
    for record in bytes.as_chunks::<9>().0 {
        if record[..2] != [0xd4, 1] || record[4] > 15 || record[5..].iter().any(|v| *v >= 128) {
            return Err("Malformed TopWisdom register reply.".into());
        }
        let register = u16::from_be_bytes([record[2], record[3]]);
        let Some(index) = addresses.iter().position(|&address| address == register) else {
            return Err("Unexpected TopWisdom register.".into());
        };
        let microns = record[4..]
            .iter()
            .fold(0_u32, |v, &digit| (v << 7) | u32::from(digit));
        if pair[index]
            .replace(f64::from(microns as i32) / 1000.)
            .is_some()
        {
            return Err("Repeated TopWisdom register.".into());
        }
    }
    match pair {
        [Some(x), Some(y)] => Ok([x, y]),
        _ => Err("Incomplete TopWisdom register pair.".into()),
    }
}

fn snapshot(
    mut exchange: impl FnMut([u8; 8]) -> Result<Vec<u8>, String>,
) -> Result<TopWisdomSnapshot, String> {
    let [width_mm, height_mm] = decode(SIZE, &exchange(query(SIZE))?)?;
    if ![width_mm, height_mm]
        .iter()
        .all(|v| (1.0..=10000.).contains(v))
    {
        return Err("TopWisdom returned an implausible work area.".into());
    }
    let [x_mm, y_mm] = decode(POSITION, &exchange(query(POSITION))?)?;
    Ok(TopWisdomSnapshot {
        width_mm,
        height_mm,
        x_mm,
        y_mm,
    })
}

/// Read one idle controller by explicit request only. Leave drivers, machine
/// settings, saved profiles and the active session untouched.
pub fn read_topwisdom_usb() -> Result<TopWisdomSnapshot, String> {
    exchange_with_board(None)
}

/// Transfer to controller memory only. There is no documented idle or
/// execution acknowledgement, so this path never issues a start or motion.
pub(super) fn stage(bytes: &[u8], bed: [f64; 2]) -> Result<TopWisdomSnapshot, String> {
    exchange_with_board(Some((bytes, bed)))
}

fn stage_blocks(
    data: &[u8],
    expected: [f64; 2],
    board: &TopWisdomSnapshot,
    mut write: impl FnMut(&[u8]) -> Result<(), String>,
) -> Result<(), String> {
    if data.is_empty()
        || board.width_mm != expected[0]
        || board.height_mm != expected[1]
        || !(0.0..=board.width_mm).contains(&board.x_mm)
        || !(0.0..=board.height_mm).contains(&board.y_mm)
    {
        return Err(
            "Check controller travel, head position and selected TopWisdom profile.".into(),
        );
    }
    for (index, block) in data.chunks(4096).enumerate() {
        write(block).map_err(|e| {
            format!("Incomplete TopWisdom transfer. USB write failed on block {} of {}. Reset the controller before retrying. {e}",index+1,data.len().div_ceil(4096))
        })?;
    }
    Ok(())
}

fn exchange_with_board(job: Option<(&[u8], [f64; 2])>) -> Result<TopWisdomSnapshot, String> {
    static USB: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _usb = USB.try_lock().map_err(|_| "TopWisdom USB is busy.")?;
    let mut devices = nusb::list_devices()
        .wait()
        .map_err(|e| e.to_string())?
        .filter(|d| (d.vendor_id(), d.product_id()) == USB_ID);
    let info = devices.next().ok_or("No TopWisdom USB controller found.")?;
    if devices.next().is_some() {
        return Err("Connect only one TopWisdom controller before reading its settings.".into());
    }
    let device = info
        .open()
        .wait()
        .map_err(|e| format!("Cannot open TopWisdom USB device. {e}"))?;
    let interface = device
        .claim_interface(0)
        .wait()
        .map_err(|e| format!("Cannot claim TopWisdom USB interface. {e}"))?;
    let mut input = interface
        .endpoint::<Bulk, In>(0x82)
        .map_err(|e| e.to_string())?;
    let mut output = interface
        .endpoint::<Bulk, Out>(0x02)
        .map_err(|e| e.to_string())?;
    let packet = input.max_packet_size();
    if packet == 0 {
        return Err("Invalid TopWisdom USB packet size.".into());
    }
    let mut read = |output: &mut nusb::Endpoint<Bulk, Out>| {
        snapshot(|request| {
            let deadline = Instant::now() + Duration::from_secs(2);
            let sent = output
                .transfer_blocking(Buffer::from(request.as_slice()), Duration::from_millis(500));
            sent.status
                .map_err(|e| format!("TopWisdom USB query failed. {e}"))?;
            if sent.actual_len != request.len() {
                return Err("Short TopWisdom USB query.".into());
            }
            read_pair(deadline, |timeout| {
                let reply = input.transfer_blocking(Buffer::new(packet), timeout);
                reply
                    .status
                    .map_err(|e| format!("TopWisdom USB read failed. {e}"))?;
                let mut chunk = reply.buffer.into_vec();
                chunk.truncate(reply.actual_len);
                Ok(chunk)
            })
        })
    };
    let first = read(&mut output)?;
    if let Some((bytes, bed)) = job {
        std::thread::sleep(Duration::from_millis(350));
        let second = read(&mut output)?;
        if first != second {
            return Err(
                "TopWisdom position or travel changed. Wait for the machine to stop.".into(),
            );
        }
        stage_blocks(bytes, bed, &second, |block| {
            let result = output.transfer_blocking(Buffer::from(block), Duration::from_secs(10));
            result.status.map_err(|e| e.to_string())?;
            if result.actual_len != block.len() {
                return Err("Short USB write.".into());
            }
            Ok(())
        })?;
        // Re-query on the same interface. A stable readback proves communication
        // survived the write but cannot establish job acceptance.
        let after = read(&mut output);
        verify_readback(&second, after)?;
    }
    Ok(first)
}

fn verify_readback(
    before: &TopWisdomSnapshot,
    after: Result<TopWisdomSnapshot, String>,
) -> Result<(), String> {
    match after {
        Ok(board) if before == &board => Ok(()),
        Ok(_) => Err("TopWisdom readings changed during transfer. Check the panel before running or resending.".into()),
        Err(e) => Err(format!("TopWisdom transfer unconfirmed. Check the panel before running or resending. {e}")),
    }
}

fn read_pair(
    deadline: Instant,
    mut read: impl FnMut(Duration) -> Result<Vec<u8>, String>,
) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::with_capacity(18);
    while bytes.len() < 18 {
        let timeout = deadline.saturating_duration_since(Instant::now());
        if timeout.is_zero() {
            return Err("Timed out reading TopWisdom USB.".into());
        }
        let reply = read(timeout)?;
        if reply.is_empty() || reply.len() > 18 - bytes.len() {
            return Err("Unexpected TopWisdom USB reply length.".into());
        }
        bytes.extend_from_slice(&reply);
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn staging_does_not_retry_unknown_writes_or_send_start() {
        let board = TopWisdomSnapshot {
            width_mm: 400.,
            height_mm: 300.,
            x_mm: 1.,
            y_mm: 1.,
        };
        let data = vec![42; 8194];
        let mut sizes = vec![];
        stage_blocks(&data, [400., 300.], &board, |chunk| {
            sizes.push(chunk.len());
            Ok(())
        })
        .unwrap();
        assert_eq!(sizes, [4096, 4096, 2]);
        assert!(stage_blocks(&data, [600., 400.], &board, |_| panic!()).is_err());
        let mut writes = 0;
        assert!(
            stage_blocks(&data, [400., 300.], &board, |_| {
                writes += 1;
                Err("lost".into())
            })
            .is_err()
        );
        assert_eq!(writes, 1);
        assert!(verify_readback(&board, Err("disconnect".into())).is_err());
        assert!(verify_readback(&board, Ok(TopWisdomSnapshot { x_mm: 2., ..board })).is_err());
        assert!(verify_readback(&board, Ok(TopWisdomSnapshot { ..board })).is_ok());
    }

    fn pair(addresses: [u16; 2], xy: [i32; 2]) -> Vec<u8> {
        let mut out = Vec::new();
        for (register, value) in addresses.into_iter().zip(xy) {
            out.extend([0xd4, 1]);
            out.extend(register.to_be_bytes());
            out.extend([28, 21, 14, 7, 0].map(|shift| ((value as u32 >> shift) & 127) as u8));
        }
        out
    }

    #[test]
    fn packet_boundaries_do_not_change_registers_or_extend_the_deadline() {
        let bytes = pair(SIZE, [400_000, 300_000]);
        let deadline = Instant::now() + Duration::from_secs(1);
        for split in 1..bytes.len() {
            let (a, b) = bytes.split_at(split);
            let mut chunks = [a, b].into_iter();
            assert_eq!(
                read_pair(deadline, |_| Ok(chunks.next().unwrap().to_vec())).unwrap(),
                bytes
            );
        }
        assert!(read_pair(deadline, |_| Ok(vec![])).is_err());
        assert!(read_pair(deadline, |_| Ok(vec![0; 10])).is_err());
        assert!(read_pair(Instant::now(), |_| panic!("expired")).is_err());
        let mut bad = bytes.clone();
        bad[4] = 16;
        assert!(decode(SIZE, &bad).is_err());
    }

    #[test]
    fn only_queries_size_then_position_and_preserves_signed_microns() {
        let mut requests = Vec::new();
        let result = snapshot(|request| {
            requests.push(request);
            Ok(match requests.len() {
                1 => pair([0x36, 0x26], [300_000, 400_000]),
                2 => pair(POSITION, [-125, 23001]),
                _ => panic!("unexpected request"),
            })
        })
        .unwrap();
        assert_eq!(
            requests,
            [
                [0xb7, 0x63, 0x63, 0x45, 0xb7, 0x63, 0x63, 0x55],
                [0xb7, 0x63, 0x67, 0x42, 0xb7, 0x63, 0x67, 0x52]
            ]
        );
        assert_eq!(
            (result.width_mm, result.height_mm, result.x_mm, result.y_mm),
            (400., 300., -0.125, 23.001)
        );
    }

    #[test]
    fn rejects_unrelated_duplicate_truncated_or_invalid_replies() {
        let valid = pair(SIZE, [500_000, 300_000]);
        for length in 0..18 {
            assert!(decode(SIZE, &valid[..length]).is_err());
        }
        assert!(decode(POSITION, &valid).is_err());
        assert!(decode(SIZE, &[valid.as_slice(), &[0]].concat()).is_err());
        assert!(decode(SIZE, &pair([0x26, 0x26], [1, 2])).is_err());
        for bad_index in [0, 1, 4, 5, 8, 9, 17] {
            let mut corrupt = valid.clone();
            corrupt[bad_index] = 255;
            assert!(decode(SIZE, &corrupt).is_err());
        }
        for bad in [-1, 0, 10_000_001] {
            assert!(
                snapshot(|request| {
                    assert_eq!(request, query(SIZE));
                    Ok(pair(SIZE, [bad, 300_000]))
                })
                .is_err()
            );
        }
    }
}
