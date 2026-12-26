//! Desktop starts go through the Laser panel and its existing interlocks.
//! Background hosts use the same preflight and generation checks as a manual job.
//! The arm state belongs to this server instance and is never persisted.
use super::Integrations;
use beambench_service::{
    ServiceContext,
    ops::{galvo_io, machine, planning::SessionJobOptions, profiles},
};
use serde_json::{Value, json};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering::Acquire},
    },
    time::{Duration, Instant},
};

#[derive(Default)]
pub struct Production {
    generation: AtomicU64,
    state: Mutex<State>,
}
#[derive(Default)]
struct State {
    enabled: bool,
    pedal: bool,
    delay: u32,
    deadline: Option<Instant>,
    error: Option<String>,
    // Hold the same exclusion as the arming command through the countdown.
    lease: Option<Arc<tokio::sync::OwnedRwLockReadGuard<()>>>,
}

impl Production {
    pub(crate) fn retain_lease(&self, permit: Arc<tokio::sync::OwnedRwLockReadGuard<()>>) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.enabled || state.pedal {
            state.lease = Some(permit);
        }
    }
    fn cancel(&self) {
        self.generation
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        *self.state.lock().unwrap_or_else(|e| e.into_inner()) = State::default();
    }
    fn status(&self) -> Value {
        let s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        json!({"enabled":s.enabled,"pedal":s.pedal,"delay_secs":s.delay,
            "remaining_ms":s.deadline.map(|end|end.saturating_duration_since(Instant::now()).as_millis()),"error":s.error})
    }
}

/// Inspect automatic starts, countdown and foot pedal arming without starting a job.
pub fn production_status(services: &super::Integrations) -> Result<Value, String> {
    if let Some(ui) = &services.workspace {
        return ui(json!({"kind":"production"}));
    }
    Ok(services.production.status())
}

/// Enable a countdown after each completed part of a counted run. Start the first job separately. Disable to cancel.
pub fn production_auto_start(
    svc: Arc<ServiceContext>,
    services: &super::Integrations,
    enabled: bool,
    delay_secs: Option<u32>,
) -> Result<Value, String> {
    if delay_secs.is_some_and(|d| !(1..=600).contains(&d)) {
        return Err("Use a delay of 1 to 600 seconds".into());
    }
    if let Some(ui) = &services.workspace {
        return ui(json!({"kind":"production","enabled":enabled,"delay":delay_secs}));
    }
    if enabled {
        let remaining = svc
            .project
            .lock()
            .map_err(|e| e.to_string())?
            .as_ref()
            .and_then(|p| p.production)
            .is_some_and(|r| r.parts_wanted > r.parts_done);
        if !remaining {
            return Err("Set a target with remaining parts first".into());
        }
        arm(svc, services, false, delay_secs.unwrap_or(5))?;
    } else if services.production.status()["enabled"] == true {
        services.production.cancel()
    }
    production_status(services)
}

pub(super) fn pedal(
    svc: Arc<ServiceContext>,
    services: &Integrations,
    armed: bool,
) -> Result<bool, String> {
    if let Some(ui) = &services.workspace {
        let result = ui(json!({"kind":"production","pedal":armed}))?;
        return result["pedal"]
            .as_bool()
            .ok_or("Pedal did not report its state".into());
    }
    if armed {
        arm(svc, services, true, 0)?;
    } else {
        if services.production.status()["pedal"] == true {
            services.production.cancel()
        }
        galvo_io::set_galvo_foot_pedal_armed(&svc, false).map_err(String::from)?;
    }
    Ok(armed)
}

fn target_open(counts: Option<(u32, u32)>, pedal: bool) -> bool {
    match counts {
        Some((done, wanted)) if wanted > 0 => done < wanted,
        _ => pedal,
    }
}

fn may_run(ctx: &ServiceContext, pedal: bool) -> bool {
    ctx.project.lock().is_ok_and(|p| {
        p.as_ref().is_some_and(|project| {
            target_open(
                project.production.map(|r| (r.parts_done, r.parts_wanted)),
                pedal,
            )
        })
    })
}

fn arm(
    ctx: Arc<ServiceContext>,
    services: &Integrations,
    pedal: bool,
    delay: u32,
) -> Result<(), String> {
    let p = &services.production;
    let mut state = p.state.lock().map_err(|e| e.to_string())?;
    if state.enabled || state.pedal {
        return Err("Disarm the previous automatic start first".into());
    }
    let epoch = ctx.session_epoch.load(Acquire);
    let document = ctx.document_epoch.load(Acquire);
    let artwork = ctx.artwork_epoch.load(Acquire);
    if !may_run(&ctx, pedal) {
        return Err("No parts remaining or no project open".into());
    }
    let profile = profiles::get_active_profile_id(&ctx)
        .map_err(String::from)?
        .ok_or("Select a profile first")?;
    let stop = ctx.emergency_stop_generation.load(Acquire);
    let ticket = p.generation.load(Acquire);
    if ctx.project.lock().map_err(|e| e.to_string())?.is_none() {
        return Err("Open a project first".into());
    }
    if ctx.session.lock().map_err(|e| e.to_string())?.is_none() {
        return Err("Connect first".into());
    }
    let mut events = ctx.events.subscribe();
    if pedal && !galvo_io::set_galvo_foot_pedal_armed(&ctx, true).map_err(String::from)? {
        return Err("The pedal could not be armed".into());
    }
    *state = State {
        enabled: !pedal,
        pedal,
        delay,
        ..Default::default()
    };
    let weak = Arc::downgrade(p);
    tokio::spawn(async move {
        let mut deadline = None;
        let mut job_seen = false;
        let mut launch_options = SessionJobOptions::default();
        let mut warnings = false;
        let error = loop {
            let Some(p) = weak.upgrade() else {
                if pedal {
                    galvo_io::disarm_foot_pedal(&ctx)
                }
                return;
            };
            let valid = || {
                p.generation.load(Acquire) == ticket
                    && ctx.session_epoch.load(Acquire) == epoch
                    && ctx.document_epoch.load(Acquire) == document
                    && ctx.artwork_epoch.load(Acquire) == artwork
                    && ctx.emergency_stop_generation.load(Acquire) == stop
                    && !ctx.shutting_down.load(Acquire)
                    && profiles::get_active_profile_id(&ctx).ok().flatten() == Some(profile)
                    && (!pedal || ctx.galvo_io.lock().is_ok_and(|io| io.armed))
            };
            if !valid() {
                break Some(
                    "Automatic start cancelled after session, project or stop state changed"
                        .to_string(),
                );
            }
            let event = tokio::time::timeout(Duration::from_millis(100), events.recv()).await;
            if !valid() {
                break Some(
                    "Automatic start cancelled after session, project or stop state changed"
                        .to_string(),
                );
            }
            let mut trigger = false;
            match event {
                Ok(Ok(raw)) => {
                    let Ok(event) = serde_json::from_str::<Value>(&raw) else {
                        break Some("Invalid machine event".into());
                    };
                    match event["type"].as_str().unwrap_or("") {
                        "job.api.started" => {
                            job_seen = true;
                            let Ok(opts) =
                                serde_json::from_value(event["payload"]["options"].clone())
                            else {
                                break Some("Missing options for repeat job".into());
                            };
                            launch_options = opts;
                            warnings = event["payload"]["advisories"] == true;
                        }
                        "job.completed" if !pedal && job_seen => {
                            job_seen = false;
                            let part = ctx.project.lock().ok().and_then(|g| g.as_ref()?.production);
                            if part.is_none_or(|r| r.parts_done >= r.parts_wanted) {
                                break None;
                            }
                            deadline = Some(Instant::now() + Duration::from_secs(delay.into()));
                            p.state.lock().unwrap_or_else(|e| e.into_inner()).deadline = deadline;
                        }
                        "job.started" if deadline.is_some() => break None,
                        "job.started" if pedal => job_seen = true,
                        "job.completed" if pedal => {
                            job_seen = false;
                            if !may_run(&ctx, true) {
                                break None;
                            }
                        }
                        "job.frame.started" => break None,
                        "job.failed"
                        | "job.cancelled"
                        | "job.tick_failed"
                        | "machine.disconnected" => break None,
                        "galvo.io.foot_pedal_triggered" if pedal && !job_seen => trigger = true,
                        _ => {}
                    }
                }
                Ok(Err(_)) => break Some("Lost machine events".into()),
                Err(_) => {}
            }
            if let Some(end) = deadline
                && Instant::now() >= end
            {
                if end.elapsed() > Duration::from_secs(1) {
                    break Some("Countdown expired while suspended".into());
                }
                trigger = true;
            }
            if !trigger {
                continue;
            }
            deadline = None;
            p.state.lock().unwrap_or_else(|e| e.into_inner()).deadline = None;
            let job = ctx.clone();
            let options = launch_options.clone();
            let permit = weak.clone();
            let result = tokio::task::spawn_blocking(move || {
                let ready = || {
                    permit
                        .upgrade()
                        .is_some_and(|p| p.generation.load(Acquire) == ticket)
                        && job.session_epoch.load(Acquire) == epoch
                        && job.document_epoch.load(Acquire) == document
                        && profiles::get_active_profile_id(&job).ok().flatten() == Some(profile)
                        && job.artwork_epoch.load(Acquire) == artwork
                        && !job.shutting_down.load(Acquire)
                        && may_run(&job, pedal)
                        && (!pedal || job.galvo_io.lock().is_ok_and(|io| io.armed))
                };
                if !ready() {
                    return Err("Automatic start cancelled".to_string());
                }
                machine::start_job_while(&job, &options, warnings, stop, ready)
                    .map_err(String::from)
            })
            .await;
            match result {
                Ok(Ok(_)) => {
                    job_seen = true;
                    machine::spawn_job_tick_loop(ctx.clone());
                }
                Ok(Err(message)) => break Some(message),
                Err(e) => break Some(e.to_string()),
            }
        };
        if let Some(p) = weak.upgrade() {
            let mut state = p.state.lock().unwrap_or_else(|e| e.into_inner());
            if p.generation.load(Acquire) == ticket {
                *state = State {
                    error,
                    ..Default::default()
                };
                if pedal {
                    galvo_io::disarm_foot_pedal(&ctx)
                }
            }
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_pedal_respects_completed_targets_and_only_a_pedal_can_run_uncounted() {
        for pedal in [false, true] {
            assert!(!target_open(Some((2, 2)), pedal));
            assert!(!target_open(Some((3, 2)), pedal));
            assert!(target_open(Some((1, 2)), pedal));
            assert_eq!(target_open(Some((0, 0)), pedal), pedal);
            assert_eq!(target_open(None, pedal), pedal);
        }
    }
}
