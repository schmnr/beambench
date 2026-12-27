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
    // A status reader must never look like a disarm. The launch gate runs
    // under the machine session lock, so it cannot wait for the state lock.
    pedal_revision: AtomicU64,
    repeat_revision: AtomicU64,
    state: Mutex<State>,
}
#[derive(Default)]
struct State {
    identity: Option<(u64, u64, u64, u64, String)>,
    pedal_generation: u64,
    enabled: bool,
    pedal: bool,
    delay: u32,
    pedal_warnings: bool,
    repeat_warnings: bool,
    deadline: Option<Instant>,
    error: Option<String>,
    // Hold the same exclusion as the arming command through the countdown.
    lease: Option<Arc<tokio::sync::OwnedRwLockReadGuard<()>>>,
}

impl State {
    // One worker consumes both inputs. A press takes precedence when it
    // coincides with a timer and always consumes the pending countdown.
    fn trigger(&mut self, press: bool, now: Instant) -> Result<Option<(bool, bool)>, String> {
        if self.pedal && press {
            self.deadline = None;
            return Ok(Some((true, self.pedal_warnings)));
        }
        if self.enabled
            && let Some(end) = self.deadline
            && now >= end
        {
            self.deadline = None;
            if now.duration_since(end) > Duration::from_secs(1) {
                return Err("Countdown expired while suspended".into());
            }
            return Ok(Some((false, self.repeat_warnings)));
        }
        Ok(None)
    }
}

impl Production {
    pub(crate) fn retain_lease(&self, permit: Arc<tokio::sync::OwnedRwLockReadGuard<()>>) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.enabled || state.pedal {
            state.lease = Some(permit);
        }
    }
    fn disarm(&self, pedal: bool) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        self.revision(pedal)
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        if pedal {
            state.pedal = false;
        } else {
            state.enabled = false;
            state.deadline = None;
        }
        if !state.enabled && !state.pedal {
            self.generation
                .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            *state = State::default();
        }
    }
    fn revision(&self, pedal: bool) -> &AtomicU64 {
        if pedal {
            &self.pedal_revision
        } else {
            &self.repeat_revision
        }
    }
    fn can_launch(&self, ticket: u64, pedal: bool, revision: u64) -> bool {
        self.generation.load(Acquire) == ticket && self.revision(pedal).load(Acquire) == revision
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
    advisories: super::Advisories,
) -> Result<Value, String> {
    let delay_secs = if enabled { delay_secs } else { None };
    if delay_secs.is_some_and(|d| !(1..=600).contains(&d)) {
        return Err("Use a delay of 1 to 600 seconds".into());
    }
    if let Some(ui) = &services.workspace {
        return ui(
            json!({"kind":"production","enabled":enabled,"delay":delay_secs,"advisories":advisories.0}),
        );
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
        arm(svc, services, false, delay_secs.unwrap_or(5), advisories.0)?;
    } else if services.production.status()["enabled"] == true {
        services.production.disarm(false)
    }
    production_status(services)
}

pub(super) fn pedal(
    svc: Arc<ServiceContext>,
    services: &Integrations,
    armed: bool,
    warnings: bool,
) -> Result<bool, String> {
    if let Some(ui) = &services.workspace {
        let result = ui(json!({"kind":"production","pedal":armed,"advisories":warnings}))?;
        return result["pedal"]
            .as_bool()
            .ok_or("Pedal did not report its state".into());
    }
    if armed {
        arm(svc, services, true, 0, warnings)?;
    } else {
        if services.production.status()["pedal"] == true {
            services.production.disarm(true)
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
    warnings: bool,
) -> Result<(), String> {
    let p = &services.production;
    let mut state = p.state.lock().map_err(|e| e.to_string())?;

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
    let identity = (epoch, document, artwork, stop, profile.to_string());
    if state
        .identity
        .as_ref()
        .is_some_and(|prior| prior != &identity)
    {
        p.generation
            .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        if state.pedal {
            galvo_io::disarm_foot_pedal(&ctx);
        }
        *state = State::default();
    }
    let watching = state.enabled || state.pedal;
    let ticket = p.generation.load(Acquire);
    if ctx.project.lock().map_err(|e| e.to_string())?.is_none() {
        return Err("Open a project first".into());
    }
    if ctx.session.lock().map_err(|e| e.to_string())?.is_none() {
        return Err("Connect first".into());
    }
    let mut events = ctx.events.subscribe();
    let session = services.session.clone();
    let current = if watching {
        None
    } else {
        machine::active_repeat_options(&ctx)
    };
    if pedal && !galvo_io::set_galvo_foot_pedal_armed(&ctx, true).map_err(String::from)? {
        return Err("The pedal could not be armed".into());
    }
    state.identity = Some(identity);
    p.revision(pedal)
        .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    if pedal {
        state.pedal_generation = ctx
            .galvo_io
            .lock()
            .map_err(|e| e.to_string())?
            .arm_generation;
        state.pedal = true;
        state.pedal_warnings = warnings;
    } else {
        state.enabled = true;
        state.delay = delay;
        state.repeat_warnings = warnings;
    }
    state.error = None;
    if watching {
        return Ok(());
    }
    let weak = Arc::downgrade(p);
    tokio::spawn(async move {
        let mut job_seen = current.is_some();
        let mut launch_options = current;
        let error = loop {
            let Some(p) = weak.upgrade() else {
                galvo_io::disarm_foot_pedal(&ctx);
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
            let (pedal, warnings, revision, arm_generation) = {
                let mut mode = p.state.lock().unwrap_or_else(|e| e.into_inner());
                if p.generation.load(Acquire) != ticket {
                    return;
                }
                if mode.pedal
                    && !ctx
                        .galvo_io
                        .lock()
                        .is_ok_and(|io| io.armed && io.arm_generation == mode.pedal_generation)
                {
                    break Some("Pedal disarmed".into());
                }
                let mut press = false;
                match event {
                    Ok(Ok(raw)) => {
                        let Ok(event) = serde_json::from_str::<Value>(&raw) else {
                            break Some("Invalid machine event".into());
                        };
                        match event["type"].as_str().unwrap_or("") {
                            "job.completed" if job_seen => {
                                job_seen = false;
                                if !may_run(&ctx, mode.pedal) {
                                    break None;
                                }
                                if mode.enabled && launch_options.is_some() {
                                    mode.deadline = Some(
                                        Instant::now() + Duration::from_secs(mode.delay.into()),
                                    );
                                }
                            }
                            "job.started" => {
                                mode.deadline = None;
                                job_seen = true;
                                launch_options = serde_json::from_value(
                                    event["payload"]["repeat_options"].clone(),
                                )
                                .ok();
                            }
                            "job.frame.started" => break None,
                            "job.failed"
                            | "job.cancelled"
                            | "job.tick_failed"
                            | "machine.disconnected" => break None,
                            "galvo.io.foot_pedal_triggered" if mode.pedal && !job_seen => {
                                press = event["payload"]["session_epoch"] == epoch
                                    && event["payload"]["arm_generation"] == mode.pedal_generation;
                            }
                            _ => {}
                        }
                    }
                    Ok(Err(_)) => break Some("Lost machine events".into()),
                    Err(_) => {}
                }
                match mode.trigger(press, Instant::now()) {
                    Ok(Some((pedal, warnings))) => (
                        pedal,
                        warnings,
                        p.revision(pedal).load(Acquire),
                        mode.pedal_generation,
                    ),
                    Ok(None) => continue,
                    Err(e) => break Some(e),
                }
            };
            let job = ctx.clone();
            let options: SessionJobOptions = if pedal {
                match super::agent::pedal_options(&session, &ctx) {
                    Ok(o) => o,
                    Err(e) => break Some(e),
                }
            } else if let Some(o) = launch_options.clone() {
                o
            } else {
                break Some("Missing options for repeat job".into());
            };
            launch_options = Some(options.clone());
            let armed_session = session.clone();
            let permit = weak.clone();
            let result = tokio::task::spawn_blocking(move || {
                let ready = || {
                    job.session_epoch.load(Acquire) == epoch
                        && job.document_epoch.load(Acquire) == document
                        // Profile edits can hold settings while awaiting the machine.
                        // Never wait in the opposite order under the launch gate.
                        && job.settings.try_lock().is_ok_and(|s| s.active_profile_id == Some(profile))
                        && job.artwork_epoch.load(Acquire) == artwork
                        && !job.shutting_down.load(Acquire)
                        && may_run(&job, pedal)
                        && (!pedal
                            || super::agent::pedal_options(&armed_session, &job).as_ref()
                                == Ok(&options))
                        && (!pedal
                            || job
                                .galvo_io
                                .lock()
                                .is_ok_and(|io| io.armed && io.arm_generation == arm_generation))
                        && permit
                            .upgrade()
                            .is_some_and(|p| p.can_launch(ticket, pedal, revision))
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
                // A revised or disarmed trigger must not erase the other
                // mode, or a newer authorization for the same mode.
                Ok(Err(_)) if !p.can_launch(ticket, pedal, revision) => continue,
                Ok(Err(message)) => break Some(message),
                Err(e) => break Some(e.to_string()),
            }
        };
        if let Some(p) = weak.upgrade() {
            let mut state = p.state.lock().unwrap_or_else(|e| e.into_inner());
            if p.generation.load(Acquire) == ticket {
                let pedal = state.pedal;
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
    fn checking_status_does_not_cancel_a_start_but_disarming_does() {
        let p = Production::default();
        let mut state = p.state.lock().unwrap();
        state.pedal = true;
        state.enabled = true;
        assert!(p.can_launch(0, true, 0));
        assert!(p.can_launch(0, false, 0));
        drop(state);
        p.disarm(true);
        assert!(!p.can_launch(0, true, 0));
        assert!(p.can_launch(0, false, 0));
        p.disarm(false);
        assert!(!p.can_launch(0, false, 0));
    }
    #[test]
    fn a_pedal_press_and_timer_share_one_start_and_separate_warning_policies() {
        let now = Instant::now();
        let mut mode = State {
            pedal: true,
            enabled: true,
            deadline: Some(now),
            repeat_warnings: true,
            ..Default::default()
        };
        assert_eq!(mode.trigger(true, now).unwrap(), Some((true, false)));
        assert_eq!(mode.trigger(false, now).unwrap(), None);
        mode.deadline = Some(now);
        assert_eq!(mode.trigger(false, now).unwrap(), Some((false, true)));
        mode.deadline = Some(now);
        assert!(mode.trigger(false, now + Duration::from_secs(2)).is_err());
    }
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
