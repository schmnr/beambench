use std::sync::Arc;

use axum::extract::State;
use axum::routing::{get, post};
use axum::{Json, Router};
use beambench_common::machine::JobProgress;
use beambench_service::ServiceContext;
use beambench_service::ops::machine;
use beambench_service::ops::planning::SessionJobOptions;
use serde::Deserialize;

use crate::response::{ApiError, confirmation_required, map_service_error};

pub fn router() -> Router<Arc<ServiceContext>> {
    Router::new()
        .route("/preflight", post(run_preflight))
        .route("/review", post(review_layers))
        .route("/result/{id}", get(job_result))
        .route(
            "/start",
            post(start_job).layer(axum::Extension(ReviewedStart(false))),
        )
        .route(
            "/start-reviewed",
            post(start_job).layer(axum::Extension(ReviewedStart(true))),
        )
        .route("/pause", post(pause_job))
        .route("/resume", post(resume_job))
        .route("/cancel", post(cancel_job))
        .route("/frame", post(frame_job))
        .route("/progress", get(get_progress))
}

#[derive(Debug, Default, Deserialize)]
struct FrameJobBody {
    frame_mode: Option<String>,
    selected_object_ids: Option<Vec<String>>,
    laser_on_override: Option<bool>,
    feed_rate: Option<f64>,
    use_visible_source: Option<bool>,
    #[serde(default)]
    confirm_motion: bool,
    #[serde(default)]
    confirm_laser_on: bool,
}

#[derive(Clone)]
struct ReviewedStart(bool);

#[derive(Debug, Default, Deserialize)]
struct StartJobBody {
    review_id: Option<uuid::Uuid>,
    include_disabled: Option<serde_json::Value>,
    review_only: Option<bool>,
    review: Option<serde_json::Value>,
    #[serde(flatten)]
    options: SessionJobOptions,
    #[serde(default)]
    confirm_motion: bool,
    #[serde(default)]
    confirm_laser_on: bool,
    #[serde(default)]
    confirm_advisories: bool,
    diagnostic_ms: Option<i64>,
    #[serde(default)]
    confirm_recording: bool,
}

async fn job_result(
    State(ctx): State<Arc<ServiceContext>>,
    axum::extract::Path(id): axum::extract::Path<uuid::Uuid>,
) -> Result<Json<serde_json::Value>, ApiError> {
    machine::run_result(&ctx, id)
        .map(Json)
        .map_err(map_service_error)
}

#[derive(Deserialize)]
struct ReviewBody {
    #[serde(flatten)]
    options: SessionJobOptions,
    include_disabled: Vec<beambench_core::LayerId>,
}

async fn review_layers(
    axum::Extension(services): axum::Extension<Arc<crate::commands::Integrations>>,
    axum::Extension(policy): axum::Extension<crate::permissions::Policy>,
    State(ctx): State<Arc<ServiceContext>>,
    Json(body): Json<ReviewBody>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let options = body.options;
    if body.include_disabled.is_empty() {
        return Err(map_service_error(
            beambench_service::ServiceError::invalid_input("Specify at least one layer to review"),
        ));
    }
    review(ctx, services, policy, options, body.include_disabled).await
}

async fn run_preflight(
    axum::Extension(services): axum::Extension<Arc<crate::commands::Integrations>>,
    axum::Extension(policy): axum::Extension<crate::permissions::Policy>,
    State(ctx): State<Arc<ServiceContext>>,
    body: Option<Json<SessionJobOptions>>,
) -> Result<Json<serde_json::Value>, ApiError> {
    review(
        ctx,
        services,
        policy,
        body.map(|Json(v)| v).unwrap_or_default(),
        Vec::new(),
    )
    .await
}

async fn review(
    ctx: Arc<ServiceContext>,
    services: Arc<crate::commands::Integrations>,
    policy: crate::permissions::Policy,
    options: SessionJobOptions,
    include: Vec<beambench_core::LayerId>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let value = tokio::task::spawn_blocking(move || {
        let production = crate::commands::production::production_status(&services)
            .unwrap_or(serde_json::Value::Null);
        let mut report = machine::review_job(&ctx, &options, &include, &production)?;
        if include.is_empty() {
            let warnings = report["outcome"] == "pass_with_warnings";
            let mut required = vec!["jobs", "move", "laser"];
            if warnings {
                required.push("advisories");
            }
            required.retain(|key| !policy.allows(key));
            report["review"]["missing_start_permissions"] = serde_json::json!(required);
            if required.is_empty() && report["review"]["review_id"].is_string() {
                let mut flags = policy.start_confirmations(false, false);
                if warnings && !policy.automatic("advisories") {
                    flags.push("confirm_advisories");
                }
                let cli_flags: Vec<_> = flags
                    .iter()
                    .map(|name| format!("--{}", name.replace('_', "-")))
                    .collect();
                report["review"]["required_start_flags"] = serde_json::json!(cli_flags);
                report["review"]["authorization_scope"] =
                    beambench_service::agent::OPERATOR_AUTHORIZATION.into();
            }
        }
        report["review"]["start_permissions"] = serde_json::json!({
            "jobs": policy.rule("jobs"), "move": policy.rule("move"),
            "laser": policy.rule("laser"), "advisories": policy.rule("advisories")
        });
        Ok(report)
    })
    .await
    .map_err(|e| map_service_error(beambench_service::ServiceError::internal(e.to_string())))?
    .map_err(map_service_error)?;
    Ok(Json(value))
}

async fn start_job(
    axum::Extension(ReviewedStart(required)): axum::Extension<ReviewedStart>,
    axum::Extension(services): axum::Extension<Arc<crate::commands::Integrations>>,
    axum::Extension(policy): axum::Extension<crate::permissions::Policy>,
    State(ctx): State<Arc<ServiceContext>>,
    body: Option<Json<StartJobBody>>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let options = body.map(|Json(value)| value).unwrap_or_default();
    if options.include_disabled.is_some()
        || options.review_only.is_some()
        || options.review.is_some()
        || options.review_id.is_some() != required
    {
        return Err(map_service_error(
            beambench_service::ServiceError::invalid_input(
                "Review requests cannot start jobs. Supply a live review_id only on jobs/start-reviewed.",
            ),
        ));
    }
    let missing = policy.start_confirmations(options.confirm_motion, options.confirm_laser_on);
    if !missing.is_empty() {
        return Err(confirmation_required(&missing));
    }
    if options.diagnostic_ms.is_some() {
        policy.require("record")?;
        if !options.confirm_recording && !policy.automatic("record") {
            return Err(confirmation_required(&["confirm_recording"]));
        }
    }
    let job_ctx = ctx.clone();
    let allow_warnings = policy.advisories(options.confirm_advisories);
    let job_options = options.options.clone();
    let (progress, run_id, advisory_count) = tokio::task::spawn_blocking(move || {
        let events = options.diagnostic_ms.map(|_| job_ctx.events.subscribe());
        let _diagnostics = crate::commands::feedback::start_job_diagnostics(options.diagnostic_ms);
        let reviewed = options.review_id.map(|id| {
            let production = crate::commands::production::production_status(&services)
                .unwrap_or(serde_json::Value::Null);
            (id, production)
        });
        let result = machine::start_api_job(&job_ctx, &job_options, allow_warnings, reviewed);
        if let (Some(ms), Some(events)) = (options.diagnostic_ms, events) {
            crate::commands::agent::first::observe(&job_ctx, &services, ms, events, result.is_ok());
        }
        result
    })
    .await
    .map_err(|error| {
        map_service_error(beambench_service::ServiceError::internal(format!(
            "Job start task failed: {error}"
        )))
    })?
    .map_err(map_service_error)?;
    ctx.emit_event(
        "job.api.started",
        serde_json::json!({
            "options":options.options, "advisories":advisory_count > 0, "allow_advisories":allow_warnings,
            "advisory_count":advisory_count,"run_id":run_id,"review_id":options.review_id
        }),
    );
    machine::spawn_job_tick_loop(ctx.clone());
    Ok(Json(serde_json::json!({
        "started": true,"run_id":run_id,"advisory_count":advisory_count,
        "progress": progress,
    })))
}

async fn pause_job(
    State(ctx): State<Arc<ServiceContext>>,
) -> Result<Json<serde_json::Value>, ApiError> {
    machine::pause_job(&ctx).map_err(map_service_error)?;
    Ok(Json(serde_json::json!({ "paused": true })))
}

async fn resume_job(
    axum::Extension(policy): axum::Extension<crate::permissions::Policy>,
    State(ctx): State<Arc<ServiceContext>>,
    body: Option<Json<StartJobBody>>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let options = body.map(|Json(value)| value).unwrap_or_default();
    let missing = policy.start_confirmations(options.confirm_motion, options.confirm_laser_on);
    if !missing.is_empty() {
        return Err(confirmation_required(&missing));
    }
    machine::resume_job(&ctx).map_err(map_service_error)?;
    Ok(Json(serde_json::json!({ "resumed": true })))
}

async fn cancel_job(
    State(ctx): State<Arc<ServiceContext>>,
) -> Result<Json<serde_json::Value>, ApiError> {
    machine::cancel_job(&ctx).map_err(map_service_error)?;
    Ok(Json(serde_json::json!({ "cancelled": true })))
}

async fn frame_job(
    axum::Extension(services): axum::Extension<Arc<crate::commands::Integrations>>,
    axum::Extension(policy): axum::Extension<crate::permissions::Policy>,
    State(ctx): State<Arc<ServiceContext>>,
    body: Option<Json<FrameJobBody>>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let body = body.map(|Json(body)| body).unwrap_or_default();
    if !body.confirm_motion && !(policy.automatic("frame") && policy.automatic("move")) {
        return Err(confirmation_required(&["confirm_motion"]));
    }
    // The machine profile can turn the laser on for framing too.
    let fires = machine::framing_fires_laser(&ctx, body.laser_on_override.unwrap_or(false))
        .unwrap_or(false);
    if fires {
        policy.require("laser")?;
    }
    if fires && !body.confirm_laser_on && !(policy.automatic("laser") && policy.automatic("frame"))
    {
        return Err(confirmation_required(&["confirm_laser_on"]));
    }
    let frame_mode = body.frame_mode.unwrap_or_else(|| "rectangular".to_string());
    let selected_object_ids =
        machine::frame_selection(body.selected_object_ids).map_err(map_service_error)?;
    let follow = (frame_mode.clone(), selected_object_ids.clone());
    let frame_ctx = ctx.clone();
    let laser_on_override = body.laser_on_override.unwrap_or(false);
    let feed_rate = body.feed_rate;
    let use_visible_source = body.use_visible_source;
    let progress = tokio::task::spawn_blocking(move || {
        machine::with_automation_output(fires, false, || {
            machine::frame_job_with_visible_source(
                &frame_ctx,
                &frame_mode,
                &selected_object_ids,
                laser_on_override,
                feed_rate,
                use_visible_source,
            )
        })
    })
    .await
    .map_err(|error| {
        map_service_error(beambench_service::ServiceError::internal(format!(
            "Frame start task failed: {error}"
        )))
    })?
    .map_err(map_service_error)?;
    if let Some(frame) = &progress.continuous_frame {
        crate::commands::agent::framing::follow(
            &ctx, &services, frame.id, false, follow.0, follow.1, feed_rate,
        );
    }
    machine::spawn_job_tick_loop(ctx.clone());
    Ok(Json(serde_json::json!({
        "framing": true,
        "progress": progress,
    })))
}

async fn get_progress(
    State(ctx): State<Arc<ServiceContext>>,
) -> Result<Json<serde_json::Value>, ApiError> {
    // Read-only: streaming is driven by the background tick loop. A GET must
    // not advance the job (a stalled poller would stall G-code delivery, and
    // a fast poller would race the tick loop).
    let progress: Option<JobProgress> = {
        let job_lock = ctx.job.lock().map_err(|e| {
            map_service_error(beambench_service::ServiceError::internal(format!(
                "lock: {e}"
            )))
        })?;
        job_lock.as_ref().map(|job| job.progress())
    };
    let progress = match progress {
        Some(progress) => Some(progress),
        None => ctx
            .last_job_progress
            .lock()
            .map_err(|e| {
                map_service_error(beambench_service::ServiceError::internal(format!(
                    "lock: {e}"
                )))
            })?
            .clone(),
    };
    match progress {
        Some(progress) => Ok(Json(serde_json::to_value(progress).unwrap_or_default())),
        None => Ok(Json(
            serde_json::to_value(JobProgress::default()).unwrap_or_default(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::StatusCode;
    use tower::ServiceExt;

    async fn collect_body(response: axum::http::Response<axum::body::Body>) -> Vec<u8> {
        use http_body_util::BodyExt;
        let body = response.into_body();
        let collected = body.collect().await.unwrap();
        collected.to_bytes().to_vec()
    }

    #[tokio::test]
    async fn get_progress_no_job() {
        let ctx = Arc::new(ServiceContext::new());
        let app = crate::routes::build_router(ctx);

        let response = app
            .oneshot(
                axum::http::Request::builder()
                    .uri("/api/v1/jobs/progress")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);

        let body = collect_body(response).await;
        let progress: JobProgress = serde_json::from_slice(&body).unwrap();
        assert_eq!(progress, JobProgress::default());
    }

    #[tokio::test]
    async fn preflight_without_project_returns_error() {
        let ctx = Arc::new(ServiceContext::new());
        let app = crate::routes::build_router(ctx);

        let response = app
            .oneshot(
                axum::http::Request::builder()
                    .method("POST")
                    .uri("/api/v1/jobs/preflight")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        // No project loaded → should return error status
        assert_ne!(response.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn start_job_without_project_returns_error() {
        let ctx = Arc::new(ServiceContext::new());
        let app = crate::routes::build_router(ctx);

        let response = app
            .oneshot(
                axum::http::Request::builder()
                    .method("POST")
                    .uri("/api/v1/jobs/start")
                    .header("content-type", "application/json")
                    .body(axum::body::Body::from(
                        r#"{"confirm_motion":true,"confirm_laser_on":true}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_ne!(response.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn framing_needs_laser_confirmation_when_the_profile_frames_with_the_laser_on() {
        let profile = beambench_core::MachineProfile {
            laser_on_when_framing: true,
            ..beambench_core::MachineProfile::default()
        };
        let ctx = Arc::new(ServiceContext::with_settings(beambench_core::AppSettings {
            active_profile_id: Some(profile.id),
            machine_profiles: vec![profile],
            ..beambench_core::AppSettings::default()
        }));
        let app = crate::routes::build_router(ctx);

        let response = app
            .oneshot(
                axum::http::Request::builder()
                    .method("POST")
                    .uri("/api/v1/jobs/frame")
                    .header("content-type", "application/json")
                    .body(axum::body::Body::from(r#"{"confirm_motion":true}"#))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::PRECONDITION_REQUIRED);
        let body = collect_body(response).await;
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json["missing"][0], "confirm_laser_on");
    }

    #[tokio::test]
    async fn start_job_reports_both_hardware_confirmations_at_once() {
        let ctx = Arc::new(ServiceContext::new());
        let app = crate::routes::build_router(ctx);

        let response = app
            .oneshot(
                axum::http::Request::builder()
                    .method("POST")
                    .uri("/api/v1/jobs/start")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::PRECONDITION_REQUIRED);
        let body = collect_body(response).await;
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json["error_code"], "CONFIRMATION_REQUIRED");
        assert_eq!(
            json["missing"],
            serde_json::json!(["confirm_motion", "confirm_laser_on"])
        );
    }

    #[tokio::test]
    async fn preflight_with_project_but_no_session_returns_error() {
        use beambench_common::{Bounds, Point2D};
        use beambench_core::Project;
        use beambench_core::object::{ObjectData, ShapeKind};

        let ctx = Arc::new(ServiceContext::new());
        let mut project = Project::new("Preflight Test");
        let layer_id = project.ensure_default_layer();
        project.add_object(beambench_core::object::ProjectObject::new(
            "Rect",
            layer_id,
            Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(10.0, 10.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 10.0,
                height: 10.0,
                corner_radius: 0.0,
            },
        ));
        ctx.project.lock().unwrap().replace(project);

        let app = crate::routes::build_router(ctx);

        let response = app
            .oneshot(
                axum::http::Request::builder()
                    .method("POST")
                    .uri("/api/v1/jobs/preflight")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        // With a project loaded but no machine session, preflight returns an error
        // (PRECONDITION_FAILED for "Not connected")
        assert_ne!(response.status(), StatusCode::OK);
        let body = collect_body(response).await;
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        // The error response should contain an error object
        assert!(json.get("error").is_some());
    }

    #[tokio::test]
    async fn framing_is_offered_only_as_a_job() {
        // A frame is a job: it is prepared off the request thread and needs
        // the job tick loop to move the machine. Only the jobs route does both.
        let frame_request = |uri: &str| {
            axum::http::Request::builder()
                .method("POST")
                .uri(uri)
                .header("content-type", "application/json")
                .body(axum::body::Body::from(r#"{"confirm_motion":true}"#))
                .unwrap()
        };
        let router = || {
            let ctx = Arc::new(ServiceContext::new());
            ctx.project
                .lock()
                .unwrap()
                .replace(beambench_core::Project::new("Empty"));
            crate::routes::build_router(ctx)
        };

        let elsewhere = router()
            .oneshot(frame_request("/api/v1/machine/frame"))
            .await
            .unwrap();
        assert_eq!(elsewhere.status(), StatusCode::NOT_FOUND);

        // Reached, and refused only because the project has nothing to frame.
        let as_a_job = router()
            .oneshot(frame_request("/api/v1/jobs/frame"))
            .await
            .unwrap();
        assert_eq!(as_a_job.status(), StatusCode::PRECONDITION_FAILED);
    }

    #[tokio::test]
    async fn frame_job_uses_selected_object_ids_from_request_body() {
        use beambench_common::{Bounds, Point2D};
        use beambench_core::Project;
        use beambench_core::object::{ObjectData, ShapeKind};

        let ctx = Arc::new(ServiceContext::new());
        let mut project = Project::new("Frame Test");
        let layer_id = project.ensure_default_layer();
        project.add_object(beambench_core::object::ProjectObject::new(
            "Rect",
            layer_id,
            Bounds::new(Point2D::new(0.0, 0.0), Point2D::new(10.0, 10.0)),
            ObjectData::Shape {
                kind: ShapeKind::Rectangle,
                width: 10.0,
                height: 10.0,
                corner_radius: 0.0,
            },
        ));
        ctx.project.lock().unwrap().replace(project);

        let app = crate::routes::build_router(ctx);

        let response = app
            .oneshot(
                axum::http::Request::builder()
                    .method("POST")
                    .uri("/api/v1/jobs/frame")
                    .header("content-type", "application/json")
                    .body(axum::body::Body::from(
                        r#"{"frame_mode":"rubber_band","selected_object_ids":["missing-object"],"confirm_motion":true}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::PRECONDITION_FAILED);

        let body = collect_body(response).await;
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert!(
            json["error"]["message"]
                .as_str()
                .unwrap()
                .starts_with("[frame_no_artwork] ")
        );
    }

    #[test]
    fn frame_job_body_deserializes_laser_on_override() {
        let body: FrameJobBody = serde_json::from_str(
            r#"{"frame_mode":"rectangular","selected_object_ids":["obj-1"],"laser_on_override":true}"#,
        )
        .unwrap();
        assert_eq!(body.frame_mode.as_deref(), Some("rectangular"));
        assert_eq!(
            body.selected_object_ids.as_deref(),
            Some(&["obj-1".to_string()][..])
        );
        assert_eq!(body.laser_on_override, Some(true));
    }
}
