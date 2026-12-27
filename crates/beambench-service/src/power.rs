//! Idle-sleep protection. Acquire and release on one dedicated thread because
//! Windows execution-state assertions belong to the calling thread.
//!
//! Also notes when the computer slept anyway, for bug reports.
use std::sync::mpsc;
use std::sync::{Arc, Weak};
use std::thread;
use std::time::Duration;

use beambench_common::feedback::DiagnosticConnectionEvent;
use chrono::{DateTime, Utc};

use crate::context::ServiceContext;

pub(crate) struct SleepGuard {
    stop: Option<mpsc::Sender<()>>,
    worker: Option<thread::JoinHandle<()>>,
}

impl SleepGuard {
    pub(crate) fn acquire() -> Result<Self, String> {
        #[cfg(test)]
        return Ok(Self {
            stop: None,
            worker: None,
        });
        #[cfg(not(test))]
        Self::spawn(native_guard)
    }

    fn spawn<G: 'static>(
        create: impl FnOnce() -> Result<G, String> + Send + 'static,
    ) -> Result<Self, String> {
        let (stop, stopped) = mpsc::channel();
        let (ready, result) = mpsc::sync_channel(1);
        let worker = thread::Builder::new()
            .name("job-sleep-protection".into())
            .spawn(move || match create() {
                Ok(guard) => {
                    if ready.send(Ok(())).is_ok() {
                        let _ = stopped.recv();
                    }
                    drop(guard);
                }
                Err(error) => {
                    let _ = ready.send(Err(error));
                }
            })
            .map_err(|e| e.to_string())?;
        result
            .recv_timeout(Duration::from_secs(5))
            .map_err(|e| e.to_string())??;
        Ok(Self {
            stop: Some(stop),
            worker: Some(worker),
        })
    }
}

impl Drop for SleepGuard {
    fn drop(&mut self) {
        self.stop.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// A stretch of clock time during which Beam Bench did not run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SleepGap {
    pub(crate) from: DateTime<Utc>,
    pub(crate) to: DateTime<Utc>,
}

const SLEEP_CHECK_INTERVAL: Duration = Duration::from_secs(2);
/// A check this late means the process was not running at all. A busy
/// computer delays a check by far less.
const SLEEP_GAP_SECONDS: i64 = 15;

/// Notices sleep from the clock alone, so it needs no operating system power
/// notification: a sleeping computer runs none of our checks, and the first
/// check after it wakes arrives late by the length of the sleep.
pub(crate) struct SleepWatch {
    last_check: DateTime<Utc>,
}

impl SleepWatch {
    pub(crate) fn starting_at(now: DateTime<Utc>) -> Self {
        Self { last_check: now }
    }

    pub(crate) fn check(&mut self, now: DateTime<Utc>) -> Option<SleepGap> {
        // Always move on, so a clock set backwards cannot hide a later sleep.
        let from = std::mem::replace(&mut self.last_check, now);
        ((now - from).num_seconds() >= SLEEP_GAP_SECONDS).then_some(SleepGap { from, to: now })
    }
}

/// Adds the gap to the connection timeline that bug reports carry. USB serial
/// adapters often stop working across sleep, so a connection failure that
/// follows one of these is explained by it.
pub(crate) fn record_sleep_gap(ctx: &ServiceContext, gap: &SleepGap) {
    let seconds = (gap.to - gap.from).num_seconds();
    let message = format!(
        "Beam Bench did not run for {seconds} seconds, from {} to {}. The computer was probably asleep.",
        gap.from.to_rfc3339(),
        gap.to.to_rfc3339()
    );
    tracing::info!("{message}");
    ctx.push_connection_event_entry(DiagnosticConnectionEvent {
        ts: gap.to.to_rfc3339(),
        stage: "system_resumed".to_owned(),
        error_code: None,
        port_name: None,
        baud_rate: None,
        transport_kind: None,
        vendor_id: None,
        product_id: None,
        usb_driver: None,
        message: Some(message),
        error: None,
    });
}

/// Ends when the context is dropped.
fn run_sleep_watch(
    ctx: Weak<ServiceContext>,
    interval: Duration,
    mut now: impl FnMut() -> DateTime<Utc>,
) {
    let mut watch = SleepWatch::starting_at(now());
    loop {
        thread::sleep(interval);
        let Some(ctx) = ctx.upgrade() else {
            return;
        };
        if let Some(gap) = watch.check(now()) {
            record_sleep_gap(&ctx, &gap);
        }
    }
}

/// Start noting in the connection timeline when the computer slept. Call once
/// for the context a running app or host serves.
pub fn watch_for_system_sleep(ctx: &Arc<ServiceContext>) {
    let ctx = Arc::downgrade(ctx);
    let spawned = thread::Builder::new()
        .name("sleep-watch".into())
        .spawn(move || run_sleep_watch(ctx, SLEEP_CHECK_INTERVAL, Utc::now));
    if let Err(error) = spawned {
        tracing::warn!(%error, "Could not start watching for computer sleep");
    }
}

#[cfg(not(target_os = "linux"))]
fn native_guard() -> Result<keepawake::KeepAwake, String> {
    keepawake::Builder::default()
        .idle(true)
        .reason("Beam Bench laser job")
        .app_name("Beam Bench")
        .app_reverse_domain("com.beambench.app")
        .create()
        .map_err(|e| e.to_string())
}

// Cinnamon/GNOME manage their own idle timer, independently of logind's.
// Keep the session connection alive for the cookie's entire lifetime.
#[cfg(target_os = "linux")]
enum LinuxGuard {
    Desktop(zbus::blocking::Connection, u32),
    Logind { _guard: keepawake::KeepAwake },
}

#[cfg(target_os = "linux")]
impl Drop for LinuxGuard {
    fn drop(&mut self) {
        if let Self::Desktop(connection, cookie) = self {
            let _ = connection.call_method(
                Some("org.gnome.SessionManager"),
                "/org/gnome/SessionManager",
                Some("org.gnome.SessionManager"),
                "Uninhibit",
                &(*cookie,),
            );
        }
    }
}

#[cfg(target_os = "linux")]
fn native_guard() -> Result<LinuxGuard, String> {
    let desktop = (|| -> Result<LinuxGuard, zbus::Error> {
        let connection = zbus::blocking::connection::Builder::session()?
            .method_timeout(Duration::from_secs(2))
            .build()?;
        let cookie: u32 = connection
            .call_method(
                Some("org.gnome.SessionManager"),
                "/org/gnome/SessionManager",
                Some("org.gnome.SessionManager"),
                "Inhibit",
                &("Beam Bench", 0u32, "Laser job in progress", 8u32),
            )?
            .body()
            .deserialize()?;
        Ok(LinuxGuard::Desktop(connection, cookie))
    })();
    if desktop.is_ok() {
        return desktop.map_err(|e| e.to_string());
    }
    let session = std::env::var("XDG_CURRENT_DESKTOP")
        .unwrap_or_default()
        .to_lowercase();
    if session.contains("gnome") || session.contains("cinnamon") {
        return desktop.map_err(|e| e.to_string());
    }
    keepawake::Builder::default()
        .idle(true)
        .app_name("Beam Bench")
        .reason("Laser job in progress")
        .create()
        .map(|guard| LinuxGuard::Logind { _guard: guard })
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn releases_on_acquiring_thread_even_when_owner_moves() {
        struct Probe(mpsc::Sender<thread::ThreadId>);
        impl Drop for Probe {
            fn drop(&mut self) {
                self.0.send(thread::current().id()).unwrap();
            }
        }
        let (tx, rx) = mpsc::channel();
        let guard = SleepGuard::spawn(move || {
            tx.send(thread::current().id()).unwrap();
            Ok(Probe(tx))
        })
        .unwrap();
        let owner = rx.recv().unwrap();
        assert!(rx.try_recv().is_err());
        thread::spawn(move || drop(guard)).join().unwrap();
        assert_eq!(rx.recv().unwrap(), owner);
    }

    #[test]
    fn acquisition_failure_is_reported() {
        assert!(
            SleepGuard::spawn(|| Err::<(), _>("denied".into()))
                .err()
                .unwrap()
                .contains("denied")
        );
    }

    fn utc(text: &str) -> DateTime<Utc> {
        text.parse().unwrap()
    }

    #[test]
    fn a_late_check_reports_the_stretch_beam_bench_did_not_run() {
        let mut watch = SleepWatch::starting_at(utc("2026-12-07T10:24:16Z"));
        assert_eq!(watch.check(utc("2026-12-07T10:24:18Z")), None);
        assert_eq!(watch.check(utc("2026-12-07T10:24:20Z")), None);
        assert_eq!(
            watch.check(utc("2026-12-07T10:29:32Z")),
            Some(SleepGap {
                from: utc("2026-12-07T10:24:20Z"),
                to: utc("2026-12-07T10:29:32Z"),
            })
        );
        // Reported once: the next on-time check is quiet again.
        assert_eq!(watch.check(utc("2026-12-07T10:29:34Z")), None);
    }

    #[test]
    fn a_check_delayed_by_a_busy_computer_is_not_reported_as_sleep() {
        let mut watch = SleepWatch::starting_at(utc("2026-12-07T10:24:16Z"));
        assert_eq!(watch.check(utc("2026-12-07T10:24:24Z")), None);
        // The short delay is not carried into the next check either.
        assert_eq!(watch.check(utc("2026-12-07T10:24:32Z")), None);
    }

    #[test]
    fn a_clock_set_backwards_is_not_sleep_and_a_later_sleep_is_still_reported() {
        let mut watch = SleepWatch::starting_at(utc("2026-12-07T10:24:16Z"));
        assert_eq!(watch.check(utc("2026-12-07T09:00:00Z")), None);
        assert_eq!(watch.check(utc("2026-12-07T09:00:02Z")), None);
        assert_eq!(
            watch.check(utc("2026-12-07T09:10:00Z")),
            Some(SleepGap {
                from: utc("2026-12-07T09:00:02Z"),
                to: utc("2026-12-07T09:10:00Z"),
            })
        );
    }

    #[test]
    fn a_sleep_gap_joins_the_connection_timeline_with_its_length_and_times() {
        let ctx = ServiceContext::new();
        record_sleep_gap(
            &ctx,
            &SleepGap {
                from: utc("2026-12-07T10:24:20Z"),
                to: utc("2026-12-07T10:29:32Z"),
            },
        );

        let events = ctx.recent_connection_events();
        assert_eq!(events.len(), 1);
        let event = &events[0];
        assert_eq!(event.stage, "system_resumed");
        assert_eq!(event.ts, "2026-12-07T10:29:32+00:00");
        let message = event.message.as_deref().unwrap();
        assert!(message.contains("312 seconds"), "{message}");
        assert!(message.contains("2026-12-07T10:24:20+00:00"), "{message}");
        assert!(message.contains("2026-12-07T10:29:32+00:00"), "{message}");
        // A sleep is context for a later failure, never a failure itself.
        assert_eq!(event.error, None);
        assert_eq!(event.error_code, None);
    }

    #[test]
    fn the_watcher_records_a_gap_and_stops_when_the_app_context_is_gone() {
        let ctx = Arc::new(ServiceContext::new());
        let mut scripted = vec![
            utc("2026-12-07T10:24:18Z"),
            utc("2026-12-07T10:24:20Z"),
            utc("2026-12-07T10:29:32Z"),
        ]
        .into_iter();
        let mut current = utc("2026-12-07T10:24:18Z");
        // After the scripted sleep the clock keeps ticking normally.
        let clock = move || {
            current = scripted
                .next()
                .unwrap_or(current + chrono::Duration::seconds(2));
            current
        };
        let weak = Arc::downgrade(&ctx);
        let watcher = thread::spawn(move || run_sleep_watch(weak, Duration::from_millis(1), clock));

        let deadline = Instant::now() + Duration::from_secs(2);
        while ctx.recent_connection_events().is_empty() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(1));
        }
        let events = ctx.recent_connection_events();
        drop(ctx);
        // Returns only because the watcher noticed the context is gone.
        watcher.join().unwrap();

        assert_eq!(events.len(), 1);
        assert_eq!(events[0].stage, "system_resumed");
        assert_eq!(events[0].ts, "2026-12-07T10:29:32+00:00");
    }

    #[test]
    #[cfg_attr(target_os = "linux", ignore = "requires a desktop or logind on Linux")]
    fn native_idle_sleep_assertion_can_be_acquired_and_released() {
        #[cfg(target_os = "macos")]
        fn assertions() -> usize {
            let output = std::process::Command::new("pmset")
                .args(["-g", "assertions"])
                .output()
                .unwrap();
            assert!(output.status.success());
            let owner = format!("pid {}(", std::process::id());
            String::from_utf8_lossy(&output.stdout)
                .lines()
                .filter(|line| line.contains(&owner) && line.contains("Beam Bench laser job"))
                .count()
        }
        #[cfg(target_os = "macos")]
        let before = assertions();
        let guard = SleepGuard::spawn(native_guard).unwrap();
        #[cfg(target_os = "macos")]
        assert_eq!(assertions(), before + 1);
        drop(guard);
        #[cfg(target_os = "macos")]
        assert_eq!(assertions(), before);
    }
}
