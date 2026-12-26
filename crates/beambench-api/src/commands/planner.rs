use std::sync::Arc;
use std::time::Instant;

use beambench_planner::{ExecutionPlan, PlanStats};
use beambench_service::ServiceContext;
use beambench_service::ops::planning::{self, SessionJobOptions};

/// Cancel any in-flight preview or job execution plan generation.
pub fn cancel_planning(svc: Arc<ServiceContext>) -> Result<(), String> {
    planning::cancel_planning(&svc).map_err(Into::into)
}

/// What the Laser panel shows beside cylinder correction: the usable reach
/// and how far the open artwork goes.
pub fn cylinder_status(
    svc: Arc<ServiceContext>,
) -> Result<Option<planning::CylinderStatus>, beambench_service::ServiceError> {
    planning::cylinder_status(&svc)
}

/// Generate an execution plan from the current project.
/// Caches the result so subsequent get_plan_stats calls are fast.
pub async fn generate_plan(
    svc: Arc<ServiceContext>,
    job_options: Option<SessionJobOptions>,
) -> Result<ExecutionPlan, String> {
    let job_options = job_options.unwrap_or_default();
    let started_at = Instant::now();
    let plan = tokio::task::spawn_blocking(move || {
        planning::generate_plan_with_options(&svc, &job_options)
    })
    .await
    .map_err(|e| format!("Plan task failed: {e}"))?
    .map_err(|e| e.to_string())?;
    tracing::info!(target: "perf", operation = "generate_plan", duration_ms = started_at.elapsed().as_millis());
    Ok(plan)
}

/// Get stats for the current plan.
/// Returns cached stats only if the cache matches the current project revision.
/// Otherwise generates a fresh plan.
pub async fn get_plan_stats(svc: Arc<ServiceContext>) -> Result<PlanStats, String> {
    let stats = tokio::task::spawn_blocking(move || planning::get_plan_stats(&svc))
        .await
        .map_err(|e| format!("Plan stats task failed: {e}"))?
        .map_err(|e| e.to_string())?;
    Ok(stats)
}
