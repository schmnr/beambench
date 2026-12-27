use std::sync::Arc;

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use beambench_service::ServiceContext;
use serde::Deserialize;

use crate::response::ApiError;

pub fn router() -> Router<Arc<ServiceContext>> {
    Router::new().route("/", get(get_console_log).post(send_gcode_line_handler))
}

#[derive(Deserialize)]
struct GetConsoleQuery {
    #[serde(default = "default_limit")]
    limit: usize,
}

fn default_limit() -> usize {
    100
}

#[derive(Default, Deserialize)]
#[serde(default)]
pub(super) struct RawConfirmations {
    confirm_raw_gcode: bool,
    pub(super) confirm_air_assist: bool,
    confirm_motion: bool,
    confirm_laser_on: bool,
    confirm_device_write: bool,
    confirm_destructive: bool,
}

impl RawConfirmations {
    pub(super) async fn check<'a>(
        &self,
        ctx: &Arc<ServiceContext>,
        policy: &crate::permissions::Policy,
        lines: impl IntoIterator<Item = &'a str>,
    ) -> Result<(), ApiError> {
        policy.require("raw")?;
        if !self.confirm_raw_gcode && !policy.automatic("raw") {
            return Err(crate::response::confirmation_required(&[
                "confirm_raw_gcode",
            ]));
        }
        let mut missing = Vec::new();
        let mut backup = false;
        for line in lines {
            let e = beambench_service::agent::raw_effects(line);
            backup |= e.grbl_setting;
            if e.unlock {
                policy.require("unlock")?;
            }
            for (applies, key, flag, provided) in [
                (e.air, "air", "confirm_air_assist", self.confirm_air_assist),
                (e.job, "jobs", "confirm_motion", self.confirm_motion),
                (e.job, "jobs", "confirm_laser_on", self.confirm_laser_on),
                (e.home, "home", "confirm_motion", self.confirm_motion),
                (e.movement, "move", "confirm_motion", self.confirm_motion),
                (e.laser, "laser", "confirm_laser_on", self.confirm_laser_on),
                (
                    e.write,
                    "controller",
                    "confirm_device_write",
                    self.confirm_device_write,
                ),
                (
                    e.erase,
                    "erase",
                    "confirm_destructive",
                    self.confirm_destructive,
                ),
            ] {
                if applies {
                    policy.require(key)?;
                    if !provided && !policy.automatic(key) && !missing.contains(&flag) {
                        missing.push(flag)
                    }
                }
            }
        }
        if missing.is_empty() {
            if backup {
                let ctx = Arc::clone(ctx);
                tokio::task::spawn_blocking(move || crate::commands::backups::backup_grbl(&ctx))
                    .await
                    .map_err(|e| {
                        crate::response::map_service_error(
                            beambench_service::ServiceError::internal(e.to_string()),
                        )
                    })?
                    .map_err(|e| {
                        crate::response::map_service_error(
                            beambench_service::ServiceError::invalid_state(e),
                        )
                    })?;
            }
            Ok(())
        } else {
            Err(crate::response::confirmation_required(&missing))
        }
    }
}

#[derive(Deserialize)]
struct SendGcodeBody {
    line: String,
    #[serde(flatten)]
    confirmations: super::console::RawConfirmations,
}

/// Get console log entries (sent/received G-code).
async fn get_console_log(
    State(ctx): State<Arc<ServiceContext>>,
    axum::extract::Query(query): axum::extract::Query<GetConsoleQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let entries = ctx.get_console_log(query.limit).map_err(|e| {
        (
            axum::http::StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"error": e})),
        )
    })?;
    Ok(Json(serde_json::json!({
        "entries": entries,
        "count": entries.len(),
    })))
}

/// Send a G-code line to the active machine session.
async fn send_gcode_line_handler(
    State(ctx): State<Arc<ServiceContext>>,
    axum::Extension(policy): axum::Extension<crate::permissions::Policy>,
    Json(body): Json<SendGcodeBody>,
) -> Result<Json<serde_json::Value>, ApiError> {
    body.confirmations
        .check(&ctx, &policy, [body.line.as_str()])
        .await?;
    ctx.send_gcode_line(&body.line).map_err(|e| {
        (
            axum::http::StatusCode::BAD_REQUEST,
            Json(serde_json::json!({"error": e})),
        )
    })?;
    Ok(Json(serde_json::json!({
        "success": true,
        "line": body.line,
    })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::StatusCode;
    use tower::ServiceExt;

    #[tokio::test]
    async fn get_console_log_returns_empty_when_no_entries() {
        let ctx = Arc::new(ServiceContext::with_settings(Default::default()));
        let router = crate::routes::build_router(ctx.clone());

        let response = router
            .oneshot(
                axum::http::Request::builder()
                    .uri("/api/v1/console")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        use http_body_util::BodyExt;
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json["count"], 0);
        assert!(json["entries"].is_array());
    }

    #[tokio::test]
    async fn send_gcode_line_fails_without_session() {
        let ctx = Arc::new(ServiceContext::with_settings(Default::default()));
        let router = crate::routes::build_router(ctx.clone());

        let response = router
            .oneshot(
                axum::http::Request::builder()
                    .method("POST")
                    .uri("/api/v1/console")
                    .header("content-type", "application/json")
                    .body(axum::body::Body::from(
                        r#"{"line": "G0 X10", "confirm_raw_gcode": true, "confirm_motion": true}"#,
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn send_gcode_line_requires_raw_confirmation_first() {
        let ctx = Arc::new(ServiceContext::with_settings(Default::default()));
        let router = crate::routes::build_router(ctx.clone());

        let response = router
            .oneshot(
                axum::http::Request::builder()
                    .method("POST")
                    .uri("/api/v1/console")
                    .header("content-type", "application/json")
                    .body(axum::body::Body::from(r#"{"line": "M3 S1"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::PRECONDITION_REQUIRED);
        use http_body_util::BodyExt;
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json["error_code"], "CONFIRMATION_REQUIRED");
        assert_eq!(json["missing"][0], "confirm_raw_gcode");
    }
}
