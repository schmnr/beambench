use std::sync::Arc;

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use beambench_service::{ServiceContext, agent};

use crate::response::{ApiError, map_service_error};

pub fn router() -> Router<Arc<ServiceContext>> {
    Router::new()
        .route(
            "/permissions",
            get(
                |axum::Extension(policy): axum::Extension<crate::permissions::Policy>| async move {
                    Json(policy.describe())
                },
            ),
        )
        .route("/capabilities", get(get_capabilities))
        .route("/state", get(get_state))
        .route("/guide", get(get_guide))
}

async fn get_capabilities(
    axum::Extension(policy): axum::Extension<crate::permissions::Policy>,
    desktop: Option<axum::Extension<super::desktop::Desktop>>,
    network: Option<axum::Extension<super::desktop::NetworkClient>>,
    local_only: Option<axum::Extension<super::desktop::LocalAutomationOnly>>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let mut result = agent::capabilities_response();
    result["permissions"] = policy.describe();
    // The offline guide describes the product. Live discovery describes this host.
    for capability in result["capabilities"].as_array_mut().into_iter().flatten() {
        let id = capability["id"].as_str().unwrap_or_default();
        if id == "camera.overlay" && desktop.is_none() {
            capability["status"] = "partial".into();
            capability["notes"] = serde_json::json!([
                "Use host serve --workspace for the exact canvas view. Native cameras, network cameras, saved frames and alignment work without a window."
            ]);
            continue;
        }
        if id == "edit.selection_and_clipboard" && desktop.is_none() && local_only.is_none() {
            capability["status"] = "partial".into();
            capability["notes"] = serde_json::json!([
                "Use workspace_state for available actions. Use workspace_canvas for direct drawing. System clipboard access requires a host clipboard."
            ]);
            continue;
        }
        if matches!(id, "window.view_controls" | "view.canvas_controls")
            && desktop.is_none()
            && local_only.is_none()
        {
            capability["status"] = "partial".into();
            capability["notes"] = serde_json::json!([
                "Use workspace_layout, workspace_view and workspace_canvas. Showing windows and interactive tools require --workspace."
            ]);
            continue;
        }
        let window = matches!(
            id,
            "edit.selection_and_clipboard"
                | "window.view_controls"
                | "view.canvas_controls"
                | "help.menu"
        );
        if (window && desktop.is_none())
            || (local_only.is_some() && (window || id == "desktop.schema"))
        {
            capability["status"] = "unavailable".into();
            capability["notes"] = serde_json::json!([if window && desktop.is_none() {
                "Use host serve --workspace or the desktop for this operation."
            } else {
                "Network automation is disabled on this host."
            }]);
            capability["cli"] = serde_json::Value::Null;
            capability["api"] = serde_json::Value::Null;
        }
    }
    if let Some(values) = result["status_values"].as_array_mut() {
        values.push("unavailable".into());
    }
    let mut groups = std::collections::BTreeMap::<_, usize>::new();
    if local_only.is_none() {
        for op in super::desktop::shared_operations()
            .iter()
            .chain(desktop.iter().flat_map(|d| d.operations))
        {
            if network.is_some() && super::desktop::local_device_only(op.name) {
                continue;
            }
            *groups.entry(op.group).or_default() += 1;
        }
    }
    result["automation"] = serde_json::json!({
        "host_mode":super::desktop::host_mode(desktop.as_ref().map(|ext|&ext.0)),
        "available":local_only.is_none(),"desktop":desktop.is_some(),"groups":groups,
        "schema":"/api/v1/desktop/schema","cli":"beambench-cli desktop schema --json",
        "platform":std::env::consts::OS,
    });
    Ok(Json(result))
}

#[derive(Clone)]
pub(crate) struct Listener(pub u16, pub bool);

async fn get_state(
    desktop: Option<axum::Extension<super::desktop::Desktop>>,
    State(ctx): State<Arc<ServiceContext>>,
    listener: Option<axum::Extension<Listener>>,
) -> Result<Json<serde_json::Value>, ApiError> {
    let mut state = agent::agent_state_for_listener(
        &ctx,
        listener.map(|axum::Extension(Listener(port, local))| (port, local)),
    )
    .map_err(map_service_error)?;
    state["host_mode"] =
        serde_json::json!(super::desktop::host_mode(desktop.as_ref().map(|d| &d.0)));
    Ok(Json(state))
}

async fn get_guide() -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(agent::guide_response()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::{Method, StatusCode};
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    async fn read_json(response: axum::http::Response<axum::body::Body>) -> serde_json::Value {
        let body = response.into_body().collect().await.unwrap().to_bytes();
        serde_json::from_slice(&body).unwrap()
    }

    #[tokio::test]
    async fn agent_capabilities_returns_registry_shape() {
        let ctx = Arc::new(ServiceContext::new());
        let app = crate::routes::build_router(ctx);

        let response = app
            .oneshot(
                axum::http::Request::builder()
                    .uri("/api/v1/agent/capabilities")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        let json = read_json(response).await;
        assert_eq!(json["schema_version"], 1);
        assert!(json["app_version"].as_str().is_some());
        assert_eq!(json["git_sha"], beambench_buildinfo::GIT_SHA);
        for &id in agent::JOB_SETUP_FEATURES {
            assert!(
                json["capabilities"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|cap| cap["id"] == id
                        && cap["status"] == "supported"
                        && cap["api"]["path"].is_string()),
                "missing {id}"
            );
        }
        assert!(json["generated_at"].as_str().is_some());
        assert!(json["capabilities"].as_array().unwrap().len() > 10);
        assert!(
            json["warning_codes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|code| code == "SELECTION_STALE")
        );
    }

    #[tokio::test]
    async fn agent_state_returns_warning_array_without_project() {
        let ctx = Arc::new(ServiceContext::new());
        let app = crate::routes::build_router(ctx);

        let response = app
            .oneshot(
                axum::http::Request::builder()
                    .uri("/api/v1/agent/state")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        let json = read_json(response).await;
        assert_eq!(json["schema_version"], 1);
        assert_eq!(json["git_sha"], beambench_buildinfo::GIT_SHA);
        assert_eq!(
            json["job_setup_features"],
            serde_json::json!(agent::JOB_SETUP_FEATURES)
        );
        assert!(
            json["warnings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|warning| { warning["code"] == "NO_ACTIVE_PROJECT" })
        );
    }

    #[tokio::test]
    async fn agent_guide_returns_bootstrap_and_safety_summary() {
        let ctx = Arc::new(ServiceContext::new());
        let app = crate::routes::build_router(ctx);

        let response = app
            .oneshot(
                axum::http::Request::builder()
                    .uri("/api/v1/agent/guide")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        let json = read_json(response).await;
        assert_eq!(json["schema_version"], 1);
        assert_eq!(json["safety_summary"]["motion_flag"], "--confirm-motion");
        assert_eq!(json["polling"]["state_ms"], 1000);
        assert!(json["bootstrap"].as_array().unwrap().len() >= 3);
    }

    #[tokio::test]
    async fn supported_capability_api_refs_resolve_against_router() {
        let ctx = Arc::new(ServiceContext::new());
        let app = crate::routes::build_router(ctx);

        for cap in agent::capabilities() {
            let Some(api) = cap.api else {
                continue;
            };
            let method: Method = api
                .method
                .parse()
                .unwrap_or_else(|_| panic!("invalid method for {}", cap.id));
            let response = app
                .clone()
                .oneshot(
                    axum::http::Request::builder()
                        .method(method)
                        .uri(api.path)
                        .header("content-type", "application/json")
                        .body(axum::body::Body::from("{}"))
                        .unwrap(),
                )
                .await
                .unwrap();
            let status = response.status();
            let body = response.into_body().collect().await.unwrap().to_bytes();

            assert_ne!(
                status,
                StatusCode::METHOD_NOT_ALLOWED,
                "capability {} points at route with wrong method {} {}",
                cap.id,
                api.method,
                api.path
            );
            if status == StatusCode::NOT_FOUND {
                let body_json = serde_json::from_slice::<serde_json::Value>(&body);
                assert!(
                    body_json
                        .as_ref()
                        .is_ok_and(|value| value.get("error").is_some()),
                    "capability {} points at missing route {} {}",
                    cap.id,
                    api.method,
                    api.path
                );
            }
        }
    }
}
