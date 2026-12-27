use super::super::Integrations;
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use beambench_service::ops::camera::{CameraCaptureAgentInput, capture_camera_agent};

#[derive(Default)]
pub struct State {
    watching: bool,
    source: Weak<Source>,
}

fn thumbnail(path: &str, exposure: f64, shadows: f64) -> Result<String, String> {
    let frame = image::open(path).map_err(|e| e.to_string())?.into_rgb8();
    jpeg(frame, exposure, shadows).map(|bytes| STANDARD.encode(bytes))
}
fn jpeg(frame: image::RgbImage, exposure: f64, shadows: f64) -> Result<Vec<u8>, String> {
    let mut frame = if frame.width() > 960 || frame.height() > 720 {
        image::DynamicImage::ImageRgb8(frame)
            .thumbnail(960, 720)
            .into_rgb8()
    } else {
        frame
    };
    let mut lookup = [0u8; 256];
    for (i, l) in lookup.iter_mut().enumerate() {
        *l = ((i as f64 / 255.).powf(1. / (1. + 2.5 * shadows)) * 2f64.powf(2. * exposure) * 255.)
            .round() as u8;
    }
    for byte in frame.as_mut() {
        *byte = lookup[*byte as usize]
    }
    let mut data = std::io::Cursor::new(vec![]);
    frame
        .write_to(&mut data, image::ImageFormat::Jpeg)
        .map_err(|e| e.to_string())?;
    Ok(data.into_inner())
}
/// Only capture on an authorized poll. A forgotten watch cannot keep
/// collecting images once its client goes away.
pub fn run(
    svc: Arc<ServiceContext>,
    services: &Integrations,
    watch: Option<bool>,
    exposure: Option<f64>,
    shadows: Option<f64>,
) -> Result<Value, String> {
    let mut state = services.session.camera.lock().map_err(|e| e.to_string())?;
    let (exposure, shadows) = settings::storage(|data| {
        let old = &data["values"]["tone"];
        let e = exposure
            .or_else(|| old["exposure"].as_f64())
            .unwrap_or_default()
            .clamp(-1., 1.);
        let s = shadows
            .or_else(|| old["shadows"].as_f64())
            .unwrap_or_default()
            .clamp(0., 1.);
        if exposure.is_some() || shadows.is_some() {
            settings::save(data, "tone", json!({"exposure":e,"shadows":s}))
        }
        Ok((e, s))
    })?;
    if let Some(source) = state.source.upgrade() {
        *source.tone.lock().map_err(|e| e.to_string())? = (exposure, shadows);
    }
    let watching = watch.unwrap_or(state.watching);
    let mut result = json!({"tone":{"exposure":exposure,"shadows":shadows},"live":{"watching":watching,"mode":"poll"}});
    state.watching = false;
    if watching {
        let captured = tokio::runtime::Handle::current().block_on(capture_camera_agent(
            svc,
            CameraCaptureAgentInput {
                camera_id: None,
                output_path: None,
            },
        ))?;
        let frame = captured.frame.ok_or("Camera did not return a frame")?;
        result["live"]["jpeg_base64"] = json!(thumbnail(&frame.file_path, exposure, shadows)?);
        result["live"]["frame"] = json!(frame);
        state.watching = true;
    }
    Ok(result)
}

use crate::{
    permissions::Owner,
    response::{ApiError, map_service_error},
};
use axum::{Extension, Json, body::Body, extract::State as AppState, response::Response};
use beambench_service::{ServiceError, ops::camera::stream_camera};

#[derive(serde::Deserialize, Default, Clone, Copy)]
#[serde(rename_all = "snake_case")]
enum Format {
    #[default]
    Multipart,
    Jpeg,
    Ndjson,
}
#[derive(serde::Deserialize, Default)]
pub(crate) struct Feed {
    fps: Option<u16>,
    frames: Option<u64>,
    #[serde(default)]
    format: Format,
}

use axum::body::Bytes;
use std::{
    sync::{Mutex, Weak},
    time::{Duration, Instant},
};
use tokio::sync::watch;

type Frame = Option<Result<Bytes, String>>;

struct Source {
    tone: Mutex<(f64, f64)>,
    latest: watch::Sender<Frame>,
    rates: Mutex<Vec<Weak<u16>>>,
}

fn interval(fps: u16) -> Duration {
    Duration::from_secs_f64(1. / fps as f64)
}

impl Source {
    fn capture(&self, ctx: &ServiceContext, owner: &Owner) {
        let mut due = Instant::now();
        let result = stream_camera(ctx, |image, push| {
            if self.latest.is_closed() || !owner.current().allows("camera") {
                return Ok(false);
            }
            // Continuously drain push sources. Old camera buffers would otherwise
            // pile up when a viewer requests fewer frames than the sensor sends.
            let now = Instant::now();
            if now < due {
                return Ok(true);
            }
            let rate = {
                let mut rates = self.rates.lock().map_err(|e| e.to_string())?;
                rates.retain(|r| r.strong_count() > 0);
                rates
                    .iter()
                    .filter_map(Weak::upgrade)
                    .map(|r| *r)
                    .max()
                    .unwrap_or(1)
            };
            due = now + interval(rate);
            let (exposure, shadows) = *self.tone.lock().map_err(|e| e.to_string())?;
            let data = jpeg(image, exposure, shadows)?;
            if !owner.current().allows("camera") || self.latest.send(Some(Ok(data.into()))).is_err()
            {
                return Ok(false);
            }
            if !push {
                std::thread::sleep(due.saturating_duration_since(Instant::now()));
            }
            Ok(!self.latest.is_closed() && owner.current().allows("camera"))
        });
        if let Err(error) = result {
            let _ = self.latest.send(Some(Err(error.to_string())));
        }
    }
}

// One capture worker per host. Each viewer waits on the latest JPEG, so a
// slow HTTP client can neither stall the camera nor accumulate old frames.
struct Viewer {
    rx: watch::Receiver<Frame>,
    rate: Arc<u16>,
    count: u64,
    feed: Feed,
    owner: Owner,
    next: tokio::time::Instant,
}

impl Viewer {
    fn subscribe(
        ctx: Arc<ServiceContext>,
        services: &Integrations,
        owner: Owner,
        feed: Feed,
    ) -> Result<Self, String> {
        let rate = Arc::new(feed.fps.unwrap_or(10));
        let mut state = services.session.camera.lock().map_err(|e| e.to_string())?;
        let rx = if let Some(source) = state.source.upgrade().filter(|s| !s.latest.is_closed()) {
            source
                .rates
                .lock()
                .map_err(|e| e.to_string())?
                .push(Arc::downgrade(&rate));
            source.latest.subscribe()
        } else {
            let (exposure, shadows) = tone()?;
            let (latest, rx) = watch::channel(None);
            let source = Arc::new(Source {
                tone: Mutex::new((exposure, shadows)),
                latest,
                rates: Mutex::new(vec![Arc::downgrade(&rate)]),
            });
            state.source = Arc::downgrade(&source);
            let policy = owner.clone();
            tokio::task::spawn_blocking(move || source.capture(&ctx, &policy));
            rx
        };
        Ok(Self {
            rx,
            rate,
            count: 0,
            feed,
            owner,
            next: tokio::time::Instant::now(),
        })
    }

    async fn frame(&mut self) -> Result<Option<Bytes>, String> {
        if self.feed.frames == Some(self.count) {
            return Ok(None);
        }
        if self.count > 0 {
            tokio::time::sleep_until(self.next).await;
        }
        if self.rx.changed().await.is_err() || !self.owner.current().allows("camera") {
            return Ok(None);
        }
        let Some(frame) = self.rx.borrow_and_update().clone() else {
            return Ok(None);
        };
        let data = frame?;
        self.next = tokio::time::Instant::now() + interval(*self.rate);
        self.count += 1;
        let count = self.count;
        Ok(Some(match self.feed.format {
            Format::Jpeg => data,
            Format::Ndjson => format!(
                "{}\n",
                json!({"sequence":count,"jpeg_base64":STANDARD.encode(data)})
            )
            .into(),
            Format::Multipart => {
                let mut out=format!("--frame\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\nX-Sequence: {count}\r\n\r\n",data.len()).into_bytes();
                out.extend_from_slice(&data);
                out.extend_from_slice(b"\r\n");
                if self.feed.frames == Some(count) {
                    out.extend_from_slice(b"--frame--\r\n");
                }
                out.into()
            }
        }))
    }
}

pub(crate) async fn stream(
    AppState(ctx): AppState<Arc<ServiceContext>>,
    Extension(services): Extension<Arc<Integrations>>,
    Extension(owner): Extension<Owner>,
    Json(feed): Json<Feed>,
) -> Result<Response, ApiError> {
    if feed.fps == Some(0) || feed.frames == Some(0) {
        return Err(map_service_error(ServiceError::invalid_input(
            "Expected a positive frame rate and count",
        )));
    }
    let format = feed.format;
    let mut viewer = Viewer::subscribe(ctx, &services, owner, feed)
        .map_err(|e| map_service_error(ServiceError::internal(e)))?;
    let first = viewer
        .frame()
        .await
        .map_err(|e| map_service_error(ServiceError::machine(e)))?
        .ok_or_else(|| {
            map_service_error(ServiceError::machine(
                "Camera stream ended before the first frame",
            ))
        })?;
    let output =
        futures_util::stream::try_unfold((Some(first), viewer), |(first, mut viewer)| async move {
            let bytes = match first {
                Some(data) => Some(data),
                None => viewer.frame().await.map_err(std::io::Error::other)?,
            };
            Ok::<_, std::io::Error>(bytes.map(|data| (data, (None, viewer))))
        });
    let content = match format {
        Format::Jpeg => "video/x-motion-jpeg",
        Format::Ndjson => "application/x-ndjson",
        Format::Multipart => "multipart/x-mixed-replace; boundary=frame",
    };
    Ok(Response::builder()
        .header("Content-Type", content)
        .header("Cache-Control", "no-store")
        .body(Body::from_stream(output))
        .expect("static headers"))
}

pub(super) fn tone() -> Result<(f64, f64), String> {
    settings::storage(|data| {
        let old = &data["values"]["tone"];
        Ok((
            old["exposure"].as_f64().unwrap_or_default().clamp(-1., 1.),
            old["shadows"].as_f64().unwrap_or_default().clamp(0., 1.),
        ))
    })
}
