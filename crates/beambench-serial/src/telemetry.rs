use std::collections::VecDeque;
#[cfg(not(test))]
use std::sync::LazyLock;
use std::sync::Mutex;
use std::time::SystemTime;

use beambench_common::feedback::DiagnosticSerialTraffic;

// Keep the complete byte trail from a normal multi-baud auto-detection run.
// The service resets this once when a new user-initiated connection starts;
// reopening the same port at another baud must not erase the earlier evidence.
const MAX_RING_BYTES: usize = 16 * 1024;
const SNAPSHOT_BYTES: usize = 8 * 1024;

#[derive(Default)]
struct SerialTrafficRing {
    connection_started: Option<SystemTime>,
    tx: VecDeque<u8>,
    rx: VecDeque<u8>,
}

#[cfg(not(test))]
static SERIAL_TRAFFIC: LazyLock<Mutex<SerialTrafficRing>> =
    LazyLock::new(|| Mutex::new(SerialTrafficRing::default()));
#[cfg(test)]
pub(crate) static SERIAL_TRAFFIC_TEST_LOCK: Mutex<()> = Mutex::new(());

// Unit tests run transports in parallel threads; a per-thread ring keeps one
// test's traffic out of another's assertions. The app uses one shared ring.
#[cfg(test)]
thread_local! {
    static SERIAL_TRAFFIC: std::cell::RefCell<SerialTrafficRing> =
        std::cell::RefCell::new(SerialTrafficRing::default());
}

#[cfg(not(test))]
fn with_ring<R>(f: impl FnOnce(&mut SerialTrafficRing) -> R) -> Option<R> {
    SERIAL_TRAFFIC.lock().ok().map(|mut ring| f(&mut ring))
}

#[cfg(test)]
fn with_ring<R>(f: impl FnOnce(&mut SerialTrafficRing) -> R) -> Option<R> {
    SERIAL_TRAFFIC.with(|ring| Some(f(&mut ring.borrow_mut())))
}

pub fn reset_serial_traffic() {
    with_ring(|ring| {
        ring.connection_started = Some(SystemTime::now());
        ring.tx.clear();
        ring.rx.clear();
    });
}

pub fn record_tx(bytes: &[u8]) {
    record(bytes, Direction::Tx);
}

pub fn record_rx(bytes: &[u8]) {
    record(bytes, Direction::Rx);
}

pub fn recent_serial_traffic() -> DiagnosticSerialTraffic {
    recent_serial_traffic_for_connection_at(SystemTime::now())
}

/// Return the current trace only if it still belongs to the connection
/// active at the time of the event. Check and copy under the same lock.
pub fn recent_serial_traffic_for_connection_at(event: SystemTime) -> DiagnosticSerialTraffic {
    let Some(Some((tx, rx))) = with_ring(|ring| {
        if ring.connection_started.is_some_and(|start| start > event) {
            return None;
        }
        Some((last_bytes(&ring.tx), last_bytes(&ring.rx)))
    }) else {
        return DiagnosticSerialTraffic::default();
    };

    DiagnosticSerialTraffic {
        tx_hex: bytes_to_hex(&tx),
        tx_ascii: bytes_to_ascii(&tx),
        rx_hex: bytes_to_hex(&rx),
        rx_ascii: bytes_to_ascii(&rx),
    }
}

enum Direction {
    Tx,
    Rx,
}

fn record(bytes: &[u8], direction: Direction) {
    with_ring(|ring| {
        let target = match direction {
            Direction::Tx => &mut ring.tx,
            Direction::Rx => &mut ring.rx,
        };
        for byte in bytes {
            target.push_back(*byte);
            while target.len() > MAX_RING_BYTES {
                target.pop_front();
            }
        }
    });
}

fn last_bytes(ring: &VecDeque<u8>) -> Vec<u8> {
    ring.iter()
        .skip(ring.len().saturating_sub(SNAPSHOT_BYTES))
        .copied()
        .collect()
}

fn bytes_to_hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|byte| format!("{byte:02X}"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn bytes_to_ascii(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|byte| {
            if byte.is_ascii_graphic() || *byte == b' ' {
                *byte as char
            } else {
                '.'
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captures_recent_tx_and_rx_as_hex_and_ascii() {
        let _guard = SERIAL_TRAFFIC_TEST_LOCK.lock().unwrap();
        reset_serial_traffic();
        record_tx(b"$I\n");
        record_rx(b"Grbl 1.1h ['$' for help]\r\n");

        let snapshot = recent_serial_traffic();

        assert_eq!(snapshot.tx_hex, "24 49 0A");
        assert_eq!(snapshot.tx_ascii, "$I.");
        assert!(snapshot.rx_hex.contains("47 72 62 6C"));
        assert!(snapshot.rx_ascii.contains("Grbl 1.1h"));
    }

    #[test]
    fn reconnect_excludes_the_new_trace_from_earlier_events() {
        reset_serial_traffic();
        let earlier = SystemTime::now() - std::time::Duration::from_secs(60);
        record_tx(b"$I");
        assert_eq!(
            recent_serial_traffic_for_connection_at(earlier),
            Default::default()
        );
        assert_eq!(recent_serial_traffic().tx_ascii, "$I");
    }

    #[test]
    fn keeps_only_recent_bytes() {
        let _guard = SERIAL_TRAFFIC_TEST_LOCK.lock().unwrap();
        reset_serial_traffic();
        let bytes = vec![b'a'; MAX_RING_BYTES + 20];
        record_tx(&bytes);

        let snapshot = recent_serial_traffic();

        assert_eq!(snapshot.tx_ascii.len(), SNAPSHOT_BYTES);
    }
}
