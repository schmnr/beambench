//! One capture session per focus run. Only the caller can use the laser.
#[cfg(not(windows))]
use super::fresh_frame;
use super::{ServiceContext, Setup};
#[cfg(any(windows, target_os = "macos"))]
use super::{await_frame, mpsc};

#[cfg(any(windows, target_os = "macos"))]
type FrameReply = (
    PilotFrame,
    mpsc::SyncSender<Result<image::RgbImage, String>>,
);
#[derive(Clone, Copy)]
pub(super) enum PilotFrame {
    Normal,
    RedOnly,
    Both,
}

// This worker never owns the laser. The run drops the only request sender
// on exit, including cancellation. No unsolicited frame is ever queued.
#[cfg(any(windows, target_os = "macos"))]
pub(super) struct Worker {
    requests: Option<mpsc::Sender<FrameReply>>,
    finished: mpsc::Receiver<()>,
}

#[cfg(any(windows, target_os = "macos"))]
impl Worker {
    pub(super) fn send(&self, request: FrameReply) -> Result<(), String> {
        self.requests
            .as_ref()
            .expect("active capture")
            .send(request)
            .map_err(|_| "Focus camera stopped responding.".into())
    }
}

#[cfg(any(windows, target_os = "macos"))]
impl Drop for Worker {
    fn drop(&mut self) {
        self.requests.take();
        // Normally a single frame. Never block Stop indefinitely on a hung
        // native read. The stream lease survives on that thread until it exits.
        let _ = self
            .finished
            .recv_timeout(std::time::Duration::from_millis(250));
    }
}

#[cfg(windows)]
pub(super) fn focus_worker(id: String, paired: bool) -> Worker {
    let (requests, rx) = mpsc::channel::<FrameReply>();
    let (done, finished) = mpsc::channel();
    std::thread::spawn(move || {
        // Dropped after the camera on every exit, including early errors.
        let _done = done;
        let Ok(first) = rx.recv() else { return };
        let mut camera = match beambench_camera::FocusCamera::open(&id) {
            Ok(camera) => camera,
            Err(error) => {
                let _ = first.1.send(Err(error));
                return;
            }
        };
        let mut reply = first;
        loop {
            let frame = match (paired, reply.0) {
                (false, PilotFrame::Normal) => camera.read_after_settle(),
                (true, PilotFrame::RedOnly | PilotFrame::Both) => camera
                    .set_pilot_exposure(matches!(reply.0, PilotFrame::RedOnly))
                    .and_then(|_| camera.read_after_settle()),
                _ => Err("Unexpected focus camera mode.".into()),
            };
            let failed = frame.is_err();
            if reply.1.send(frame).is_err() || failed {
                return;
            }
            // Keep draining frames while the lift moves. A request starts
            // a new settling interval, never reusing the last frame.
            loop {
                match rx.try_recv() {
                    Ok(next) => {
                        reply = next;
                        break;
                    }
                    Err(mpsc::TryRecvError::Disconnected) => return,
                    Err(mpsc::TryRecvError::Empty) => {
                        if let Err(error) = camera.discard() {
                            if let Ok(next) = rx.recv() {
                                let _ = next.1.send(Err(error));
                            }
                            return;
                        }
                    }
                }
            }
        }
    });
    Worker {
        requests: Some(requests),
        finished,
    }
}

// One serial stream for the whole run. Do not hold the controller while
// waiting for permission or frames. The worker has no access to the laser.
#[cfg(target_os = "macos")]
fn native_worker(id: String) -> Worker {
    let (tx, rx) = mpsc::channel::<FrameReply>();
    let (done, finished) = mpsc::channel();
    std::thread::spawn(move || {
        let _done = done;
        let mut camera = beambench_camera::macos::Stream::focus(&id);
        while let Ok((_, reply)) = rx.recv() {
            let frame = match &mut camera {
                Ok(stream) => stream.read(),
                Err(e) => Err(e.clone()),
            };
            if reply.send(frame).is_err() {
                break;
            }
        }
    });
    Worker {
        requests: Some(tx),
        finished,
    }
}

#[derive(Default)]
pub(super) struct FocusCapture {
    #[cfg(windows)]
    worker: std::cell::OnceCell<Worker>,
    #[cfg(target_os = "macos")]
    camera: std::cell::OnceCell<super::mac_camera::MacCamera>,
    #[cfg(target_os = "macos")]
    stream: std::cell::OnceCell<Worker>,
}

impl FocusCapture {
    pub(super) fn read(
        &self,
        _ctx: &ServiceContext,
        setup: &Setup,
        kind: PilotFrame,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<image::RgbImage, String> {
        #[cfg(windows)]
        {
            let worker = self.worker.get_or_init(|| {
                focus_worker(setup.camera.clone(), !matches!(kind, PilotFrame::Normal))
            });
            let (tx, rx) = mpsc::sync_channel(1);
            worker.send((kind, tx))?;
            await_frame(&rx, cancelled)
        }
        #[cfg(target_os = "macos")]
        {
            let read = || {
                if cancelled() {
                    return Err(super::STOPPED.into());
                }
                if _ctx
                    .camera_agent_bridge_connected
                    .load(std::sync::atomic::Ordering::Acquire)
                {
                    fresh_frame(_ctx, &setup.camera, true, cancelled)
                } else {
                    let stream = self
                        .stream
                        .get_or_init(|| native_worker(setup.camera.clone()));
                    let (tx, rx) = mpsc::sync_channel(1);
                    stream.send((kind, tx))?;
                    await_frame(&rx, cancelled)
                }
            };
            if matches!(kind, PilotFrame::Normal) {
                return read();
            }
            if self.camera.get().is_none() {
                // Start the stream first. Stream startup can reset device controls.
                drop(read()?);
                if cancelled() {
                    return Err(super::STOPPED.into());
                }
                let camera = super::mac_camera::MacCamera::open(&setup.camera)?;
                self.camera
                    .set(camera)
                    .map_err(|_| "Focus camera already open.")?;
            }
            let camera = self.camera.get().ok_or("Missing focus camera.")?;
            camera.capture(kind, read)
        }
        #[cfg(not(any(windows, target_os = "macos")))]
        {
            if !matches!(kind, PilotFrame::Normal) {
                return Err("Paired focus is unavailable on this platform.".into());
            }
            fresh_frame(_ctx, &setup.camera, false, cancelled)
        }
    }
}
