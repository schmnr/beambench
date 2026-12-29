//! A local handoff has no controller job ID. Keep a single, short-lived
//! monitor bound to the upload destination. Never infer completion from Idle.
use super::{Lumos, ServiceContext};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    net::Ipv4Addr,
    sync::{Arc, Mutex},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Phase {
    Uncertain,
    Waiting,
    StartingFrame,
    Framing,
    Running,
    Paused,
    Finished,
    Inactive,
    Stopped,
}

#[derive(Clone, Serialize)]
pub struct MonitorView {
    token: String,
    address: Ipv4Addr,
    fiber: bool,
    frame: bool,
    confirmed: bool,
    transfer_error: Option<String>,
    controls: bool,
    started: bool,
    phase: Phase,
}

#[derive(Clone)]
pub(crate) struct Monitor {
    generation: u64,
    controlling: bool,
    write_gate: Arc<Mutex<()>>,
    view: MonitorView,
    identity: Value,
}

#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Action {
    Current,
    Poll,
    Pause,
    Resume,
    Stop,
    Dismiss,
    ReleaseAfterCheck,
}

#[derive(Deserialize)]
pub struct MonitorRequest {
    token: Option<String>,
    action: Action,
}

pub fn monitor_lumos(
    ctx: &ServiceContext,
    req: MonitorRequest,
) -> Result<Option<MonitorView>, String> {
    let mut slot = ctx
        .lumos_monitor
        .lock()
        .map_err(|_| "Lumos monitor unavailable.")?;
    if req.action == Action::Current {
        return Ok(slot.as_ref().map(Monitor::view));
    }
    let session = slot
        .as_mut()
        .filter(|s| Some(&s.view.token) == req.token.as_ref())
        .ok_or("This Lumos monitor is no longer active.")?;
    if session.controlling && req.action != Action::Stop {
        return Err("A Lumos command is in progress.".into());
    }
    if req.action == Action::Dismiss
        && !matches!(
            session.view.phase,
            Phase::Finished | Phase::Inactive | Phase::Stopped
        )
    {
        return Err("Check the laser and confirm it is safe before closing the monitor.".into());
    }
    if matches!(req.action, Action::Dismiss | Action::ReleaseAfterCheck) {
        *slot = None;
        return Ok(None);
    }
    let mut device = Lumos::new(session.view.address)?;
    device.monitoring = true;
    session.generation = session.generation.wrapping_add(1);
    // Stop can supersede slow status checks and unconfirmed Pause or Resume.
    // The monitor stays available during network I/O. Order control writes
    // separately so a previously queued Resume cannot arrive after Stop.
    session.controlling = req.action != Action::Poll;
    let mut sample = session.clone();
    drop(slot);
    let token = sample.view.token.clone();
    let generation = sample.generation;
    let write_gate = Arc::clone(&sample.write_gate);
    let result = sample.execute(&device, req.action, |route| {
        let _write = write_gate.lock().map_err(|_| "Lumos write unavailable.")?;
        let guard = ctx
            .lumos_monitor
            .lock()
            .map_err(|_| "Lumos monitor unavailable.")?;
        if !guard
            .as_ref()
            .is_some_and(|m| m.view.token == token && m.generation == generation)
        {
            return Err("Lumos operation superseded.".into());
        }
        drop(guard);
        device.request(route, None).map(|_| ())
    });
    let mut slot = ctx
        .lumos_monitor
        .lock()
        .map_err(|_| "Lumos monitor unavailable.")?;
    if let Some(active) = slot.as_mut()
        && active.view.token == token
        && active.generation == generation
    {
        active.controlling = false;
        result?;
        sample.controlling = false;
        *active = sample;
    }
    Ok(slot.as_ref().map(Monitor::view))
}

impl Monitor {
    pub(super) fn new(address: Ipv4Addr, identity: Value, frame: bool, fiber: bool) -> Self {
        let controls = super::identified(&identity);
        Self {
            generation: 0,
            controlling: false,
            write_gate: Default::default(),
            identity,
            view: MonitorView {
                token: uuid::Uuid::new_v4().to_string(),
                address,
                frame,
                fiber,
                confirmed: false,
                transfer_error: None,
                controls,
                started: false,
                phase: Phase::Uncertain,
            },
        }
    }
    pub(super) fn receipt_error(&mut self, error: String) {
        self.view.transfer_error = Some(error);
    }
    pub(super) fn confirm(&mut self) {
        self.view.confirmed = true;
        self.view.phase = if self.view.frame {
            Phase::StartingFrame
        } else {
            Phase::Waiting
        };
    }
    pub(super) fn view(&self) -> MonitorView {
        self.view.clone()
    }

    fn observe(&mut self, status: i64) -> Result<(), String> {
        use Phase::*;
        let previous = self.view.phase;
        self.view.phase = match (self.view.frame, status) {
            (true, 6) => Framing,
            (true, 4) if previous == Framing => Inactive,
            (true, 3) => Inactive,
            (true, 4) => previous,
            (false, 2) => {
                self.view.started = true;
                Running
            }
            (false, 0) => Paused,
            (false, 3) if self.view.confirmed || self.view.started => Finished,
            (false, 4) if matches!(previous, Running | Paused) => Inactive,
            (false, 4) => previous,
            _ => return Err("Unexpected Lumos state. Check the machine.".into()),
        };
        Ok(())
    }

    fn sample(&mut self, device: &Lumos, stopping: bool) -> Result<(), String> {
        if device.identity()? != self.identity {
            return Err("Lumos identity changed. Check the machine in person.".into());
        }
        if !stopping && device.request("/error/get_error_status", None)?["status"] != 0 {
            return Err("Lumos reports an error. Check the machine.".into());
        }
        let status = device.request("/process/status", None)?["status"]
            .as_i64()
            .ok_or("Missing Lumos state.")?;
        self.observe(status)
    }

    fn execute(
        &mut self,
        device: &Lumos,
        action: Action,
        dispatch: impl FnOnce(&str) -> Result<(), String>,
    ) -> Result<(), String> {
        use Phase::*;
        if matches!(self.view.phase, Finished | Stopped | Inactive) {
            return if action == Action::Poll {
                Ok(())
            } else {
                Err("Lumos operation ended.".into())
            };
        }
        if action != Action::Poll && !self.view.controls {
            return Err("No stable Lumos ID. Use the controls on the machine.".into());
        }
        self.sample(device, action == Action::Stop)?;
        if action == Action::Poll || matches!(self.view.phase, Inactive | Finished) {
            return Ok(());
        }
        let (route, expected) = match (action, self.view.phase) {
            (Action::Stop, StartingFrame | Framing | Uncertain) if self.view.frame => {
                ("/lumos/dev/framing_preview_stop", 4)
            }
            (Action::Stop, Running | Paused) => ("/process/control?action=2", 4),
            (Action::Pause, Running) => ("/process/control?action=0", 0),
            (Action::Resume, Paused) if self.view.confirmed && self.view.started => {
                ("/process/control?action=3", 2)
            }
            _ => {
                return Err(
                    "Lumos state changed or command unavailable. Check the machine.".into(),
                );
            }
        };
        // Never retry a command. A successful HTTP write isn't a state transition.
        dispatch(route)?;
        // Preview may have started and stopped between polls. Only an idle
        // sample after the dedicated preview stop can confirm that request.
        if self.view.frame {
            self.view.phase = Framing;
        }
        for attempt in 0..3 {
            if attempt > 0 {
                std::thread::sleep(std::time::Duration::from_millis(150));
            }
            self.sample(device, action == Action::Stop)?;
            if self.view.phase == Finished {
                return Ok(());
            }
            if expected == 4 && self.view.phase == Inactive {
                self.view.phase = Stopped;
                return Ok(());
            }
            if matches!((expected, self.view.phase), (0, Paused) | (2, Running)) {
                return Ok(());
            }
            if self.view.phase == Inactive {
                return Ok(());
            }
        }
        Err("Lumos command unconfirmed. Check the machine and use its physical controls.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
    };

    fn session(frame: bool) -> Monitor {
        let mut m = Monitor::new(
            Ipv4Addr::LOCALHOST,
            json!({"dev_type":"PL2650","app_version":"1","name":null,"sn":null,"mac":null,"id":42}),
            frame,
            true,
        );
        m.confirm();
        m
    }

    #[test]
    fn waiting_and_idle_are_not_job_completion() {
        let mut m = session(false);
        m.observe(4).unwrap();
        assert_eq!(m.view.phase, Phase::Waiting);
        assert!(m.observe(6).is_err());
        m.observe(0).unwrap();
        assert!(!m.view.started);
        m.observe(2).unwrap();
        assert!(m.view.started);
        m.observe(4).unwrap();
        assert_eq!(m.view.phase, Phase::Inactive);
        let mut fast = session(false);
        fast.observe(3).unwrap();
        assert_eq!(fast.view.phase, Phase::Finished);
        let mut frame = session(true);
        assert!(frame.observe(2).is_err());
        frame.observe(4).unwrap();
        assert_eq!(frame.view.phase, Phase::StartingFrame);
    }

    fn drive(
        session: &mut Monitor,
        action: Action,
        replies: Vec<(&'static str, Value)>,
    ) -> Result<(), String> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        let mut device = Lumos::new(Ipv4Addr::LOCALHOST).unwrap();
        device.http_port = listener.local_addr().unwrap().port();
        let worker = std::thread::spawn(move || {
            for (path, body) in replies {
                let start = std::time::Instant::now();
                let mut socket = loop {
                    if let Ok((s, _)) = listener.accept() {
                        break s;
                    }
                    assert!(start.elapsed().as_secs() < 4, "missing {path}");
                    std::thread::sleep(std::time::Duration::from_millis(2));
                };
                let mut request = String::new();
                socket.set_nonblocking(false).unwrap();
                socket
                    .set_read_timeout(Some(std::time::Duration::from_secs(3)))
                    .unwrap();
                let mut incoming = BufReader::new(&socket);
                incoming.read_line(&mut request).unwrap();
                assert!(request.starts_with(&format!("{path} HTTP/")), "{request}");
                loop {
                    request.clear();
                    assert_ne!(incoming.read_line(&mut request).unwrap(), 0);
                    if request == "\r\n" {
                        break;
                    }
                }
                write!(
                    socket,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.to_string().len()
                )
                .unwrap();
            }
        });
        let result = session.execute(&device, action, |path| {
            device.request(path, None).map(|_| ())
        });
        worker.join().unwrap();
        result
    }

    fn sample(status: i64, stop: bool) -> Vec<(&'static str, Value)> {
        let mut frames = vec![(
            "GET /device/info",
            json!({"dev_type":"PL2650","app_version":"1","id":42}),
        )];
        if !stop {
            frames.push(("POST /error/get_error_status", json!({"status":0})));
        }
        frames.push(("POST /process/status", json!({"status":status})));
        frames
    }

    #[test]
    fn only_confirm_transition_after_controller_reports_it() {
        use Action::*;
        for (action, from, to, path, expected) in [
            (Pause, 2, 0, "POST /process/control?action=0", Phase::Paused),
            (
                Resume,
                0,
                2,
                "POST /process/control?action=3",
                Phase::Running,
            ),
            (Stop, 2, 4, "POST /process/control?action=2", Phase::Stopped),
            (Stop, 0, 4, "POST /process/control?action=2", Phase::Stopped),
            (
                Stop,
                6,
                4,
                "GET /lumos/dev/framing_preview_stop",
                Phase::Stopped,
            ),
        ] {
            let mut m = session(from == 6);
            if from == 0 {
                m.observe(2).unwrap();
            }
            let mut replies = sample(from, action == Stop);
            replies.push((path, json!({"result":"ok"})));
            replies.extend(sample(to, action == Stop));
            drive(&mut m, action, replies).unwrap();
            assert_eq!(m.view.phase, expected);
        }
        let mut starting = session(true);
        let mut early = sample(4, true);
        early.push((
            "GET /lumos/dev/framing_preview_stop",
            json!({"result":"ok"}),
        ));
        early.extend(sample(4, true));
        drive(&mut starting, Stop, early).unwrap();
        assert_eq!(starting.view.phase, Phase::Stopped);
        let mut replies = sample(2, true);
        replies.push(("POST /process/control?action=2", json!({"code":0})));
        for _ in 0..3 {
            replies.extend(sample(2, true));
        }
        assert!(
            drive(&mut session(false), Stop, replies)
                .unwrap_err()
                .contains("unconfirmed")
        );
    }

    #[test]
    fn anonymous_devices_cannot_receive_controls_and_active_sessions_need_explicit_release() {
        let mut m = Monitor::new(
            Ipv4Addr::LOCALHOST,
            json!({"name":"Lumos","mac":"00:00:00:00:00:00"}),
            false,
            true,
        );
        m.confirm();
        m.observe(2).unwrap();
        assert!(!m.view.controls);
        assert!(
            drive(&mut m, Action::Stop, vec![])
                .unwrap_err()
                .contains("stable")
        );
        let ctx = ServiceContext::with_settings(Default::default());
        let token = Some(m.view.token.clone());
        *ctx.lumos_monitor.lock().unwrap() = Some(m);
        assert!(
            monitor_lumos(
                &ctx,
                MonitorRequest {
                    token: token.clone(),
                    action: Action::Dismiss
                }
            )
            .is_err()
        );
        assert!(super::super::require_no_monitor(&ctx).is_err());
        monitor_lumos(
            &ctx,
            MonitorRequest {
                token,
                action: Action::ReleaseAfterCheck,
            },
        )
        .unwrap();
        super::super::require_no_monitor(&ctx).unwrap();
    }

    #[test]
    fn no_controls_for_another_laser_or_unstarted_file() {
        let mut m = session(false);
        let changed = vec![(
            "GET /device/info",
            json!({"dev_type":"PL2650","app_version":"1","id":76}),
        )];
        assert!(
            drive(&mut m, Action::Pause, changed)
                .unwrap_err()
                .contains("identity changed")
        );
        assert!(
            drive(&mut m, Action::Stop, sample(4, true))
                .unwrap_err()
                .contains("unavailable")
        );
        assert!(
            drive(&mut m, Action::Resume, sample(0, false))
                .unwrap_err()
                .contains("unavailable")
        );
        let ctx = ServiceContext::with_settings(Default::default());
        *ctx.lumos_monitor.lock().unwrap() = Some(m);
        assert!(super::super::require_no_monitor(&ctx).is_err());
        assert!(
            monitor_lumos(
                &ctx,
                MonitorRequest {
                    token: Some("stale".into()),
                    action: Action::Dismiss
                }
            )
            .is_err()
        );
        let view = monitor_lumos(
            &ctx,
            MonitorRequest {
                token: None,
                action: Action::Current,
            },
        )
        .unwrap()
        .unwrap();
        monitor_lumos(
            &ctx,
            MonitorRequest {
                token: Some(view.token),
                action: Action::ReleaseAfterCheck,
            },
        )
        .unwrap();
        super::super::require_no_monitor(&ctx).unwrap();
    }
}
