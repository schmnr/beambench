//! Continuous frame updates never start a new frame. Only follow the original
//! project and frame ID through the driver's existing checked update path.
use super::*;
use beambench_service::ops::{machine, planning};
use std::{sync::atomic::Ordering::Acquire, time::Duration};

#[derive(Clone)]
pub(super) struct Follow {
    id: Uuid,
    project: Uuid,
    document: u64,
    bsl: bool,
    mode: String,
    ids: Vec<String>,
    speed: Option<f64>,
    revision: u64,
    selection: Vec<String>,
    jog: f64,
}
fn selection(ctx: &ServiceContext, id: Uuid) -> Vec<String> {
    ctx.agent_selection
        .lock()
        .ok()
        .and_then(|s| {
            s.as_ref()
                .filter(|s| s.project_id == Some(id.to_string()))
                .map(|s| s.selected_object_ids.clone())
        })
        .unwrap_or_default()
}
fn jog(session: &Session) -> f64 {
    session
        .settings
        .lock()
        .ok()
        .and_then(|s| s.prefs["jog_feed"].as_f64())
        .unwrap_or(1000.)
}

pub(crate) fn follow(
    ctx: &Arc<ServiceContext>,
    services: &crate::commands::Integrations,
    id: Uuid,
    bsl: bool,
    mode: String,
    ids: Vec<String>,
    speed: Option<f64>,
) {
    if services.workspace.is_some() || (!bsl && !machine::jcz_frame_session(ctx)) {
        return;
    }
    let session = &services.session;
    let Some(project) = ctx
        .project
        .lock()
        .ok()
        .and_then(|p| p.as_ref().map(|p| *p.metadata.project_id.as_uuid()))
    else {
        return;
    };
    let recipe = Follow {
        id,
        project,
        document: ctx.document_epoch.load(Acquire),
        bsl,
        mode,
        ids,
        speed,
        revision: ctx.artwork_epoch.load(Acquire),
        selection: selection(ctx, project),
        jog: jog(session),
    };
    let mut slot = session.follow.lock().unwrap_or_else(|e| e.into_inner());
    let watching = slot.as_ref().is_some_and(|current| current.id == id);
    *slot = Some(recipe);
    if watching {
        return;
    }
    let session = Arc::downgrade(session);
    let ctx = Arc::downgrade(ctx);
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_millis(160)).await;
            let (Some(ctx), Some(session)) = (ctx.upgrade(), session.upgrade()) else {
                return;
            };
            if !tokio::task::spawn_blocking(move || step(&ctx, &session, id))
                .await
                .unwrap_or(false)
            {
                return;
            }
        }
    });
}

fn step(ctx: &ServiceContext, session: &Session, id: Uuid) -> bool {
    let Ok(mut slot) = session.follow.lock() else {
        return false;
    };
    let Some(recipe) = slot.as_mut().filter(|r| r.id == id) else {
        return false;
    };
    if ctx.shutting_down.load(Acquire) {
        *slot = None;
        return false;
    }
    // The guard in the blocking preview owns this watcher, including the
    // time spent loading the grid before the board installs this frame.
    if recipe.bsl && !machine::active_bsl_outline(ctx, id) {
        return true;
    }
    if recipe.document != ctx.document_epoch.load(Acquire) {
        if recipe.bsl {
            machine::stop_bsl_outline(ctx, id)
        } else {
            let _ = machine::finish_framing(ctx, id);
        }
        *slot = None;
        return false;
    }
    if !recipe.bsl
        && let Ok(progress) = machine::job_progress(ctx)
        && !progress
            .and_then(|p| p.continuous_frame)
            .is_some_and(|f| f.id == id && !f.finishing)
    {
        *slot = None;
        return false;
    }
    let revision = ctx.artwork_epoch.load(Acquire);
    let selected = selection(ctx, recipe.project);
    let speed = jog(session);
    let mut changed = recipe.revision != revision;
    if !recipe.ids.is_empty() && !selected.is_empty() && selected != recipe.selection {
        recipe.ids = selected.clone();
        recipe.selection = selected;
        changed = true;
    }
    if !recipe.bsl && speed != recipe.jog {
        recipe.speed = Some(speed);
        recipe.jog = speed;
        changed = true;
    }
    if !changed {
        return true;
    }
    recipe.revision = revision;
    let result = if recipe.bsl {
        planning::update_bsl_frame(
            ctx,
            id,
            recipe.project,
            planning::FrameShape::from_mode(&recipe.mode),
            &recipe.ids,
        )
    } else {
        machine::update_frame(
            ctx,
            id,
            recipe.project,
            &recipe.mode,
            &recipe.ids,
            recipe.speed,
        )
    };
    if let Err(e) = result {
        ctx.emit_event(
            "frame.update_failed",
            json!({"frame_id":id,"message":e.message}),
        );
        if e.message.contains("[frame_not_running]") {
            *slot = None;
            return false;
        }
    }
    true
}

// A completed update can arrive after the preview has ended. Never recreate
// a watcher for it, and never replace the watcher for a newer preview.
pub(crate) fn revise_bsl(
    ctx: &ServiceContext,
    session: &Session,
    id: Uuid,
    mode: String,
    ids: Vec<String>,
) {
    if let Ok(mut slot) = session.follow.lock()
        && let Some(recipe) = slot.as_mut().filter(|r| r.bsl && r.id == id)
    {
        recipe.mode = mode;
        recipe.ids = ids;
        recipe.selection = selection(ctx, recipe.project);
    }
}

pub(crate) struct BslWatch(pub(crate) Arc<Session>, pub(crate) Uuid);

impl Drop for BslWatch {
    fn drop(&mut self) {
        if let Ok(mut slot) = self.0.follow.lock()
            && slot.as_ref().is_some_and(|r| r.bsl && r.id == self.1)
        {
            *slot = None;
        }
    }
}
