pub mod agent;
pub mod app;
pub mod assets;
pub mod camera;
pub mod console;
pub mod design;
pub mod desktop;
pub mod events;
pub mod export;
pub mod imports;
pub mod jobs;
pub mod machine;
pub mod macros;
pub mod materials;
pub mod preview;
pub mod profiles;
pub mod projects;
pub mod remote;
pub mod vector;
pub mod workflows;

#[cfg(test)]
mod parity_scenarios;
#[cfg(test)]
mod remote_tests;
#[cfg(test)]
mod workflow_tests;

use std::sync::Arc;

use axum::Router;
use axum::extract::Request;
use axum::http::StatusCode;
use axum::middleware::{self, Next};
use axum::response::Response;
use beambench_service::ServiceContext;

/// Reject requests that carry a browser `Origin` header. The API can move the
/// laser and start jobs; non-browser clients (CLI, scripts) never send Origin,
/// while a cross-site `fetch` from any web page always does — so this blocks
/// drive-by requests from websites without affecting legitimate API consumers.
async fn reject_browser_origins(request: Request, next: Next) -> Result<Response, StatusCode> {
    if request.headers().contains_key(axum::http::header::ORIGIN) {
        return Err(StatusCode::FORBIDDEN);
    }
    Ok(next.run(request).await)
}

// Dedicated API mutations do not go through the webview stores that normally
// update the canvas, document path and undo history. Notify only for API writes.
async fn refresh_desktop(
    axum::extract::State(ctx): axum::extract::State<Arc<ServiceContext>>,
    request: Request,
    next: Next,
) -> Response {
    let path = request.uri().path().trim_end_matches('/').to_owned();
    let writing = request.method() != axum::http::Method::GET;
    let response = next.run(request).await;
    if writing && response.status().is_success() {
        match path.as_str() {
            "/api/v1/projects"
            | "/api/v1/projects/open"
            | "/api/v1/projects/close"
            | "/api/v1/projects/recovery/restore"
            | "/api/v1/projects/replace" => desktop::document_changed(&ctx, true),
            "/api/v1/projects/save" | "/api/v1/projects/save-as" => {
                desktop::document_changed(&ctx, false)
            }
            p if matches!(
                p,
                "/api/v1/machine/set-origin" | "/api/v1/machine/reset-origin"
            ) || p.starts_with("/api/v1/projects/")
                || p.starts_with("/api/v1/vector/")
                || (p.starts_with("/api/v1/materials/") && p.ends_with("/apply")) =>
            {
                ctx.emit_event(
                    "project.workflow.applied",
                    serde_json::json!({"operation":path}),
                );
            }
            _ => (),
        }
    }
    response
}

/// Build the full API router with all endpoint groups.
#[cfg(test)]
pub fn build_router(ctx: Arc<ServiceContext>) -> Router {
    // Exercise handler-level checks independently of owner policy.
    let policy = crate::permissions::Policy::interactive();
    build_routes(ctx).layer(axum::Extension(policy))
}

pub(crate) fn build_routes(ctx: Arc<ServiceContext>) -> Router {
    routes_with(ctx, Default::default())
}

pub(crate) fn routes_with(
    ctx: Arc<ServiceContext>,
    services: crate::commands::Integrations,
) -> Router {
    let remote = remote::RemoteControl::new(ctx.clone());
    Router::new()
        .nest("/api/v1/remote", remote::router())
        .nest("/api/v1/app", app::router())
        .nest("/api/v1/agent", agent::router())
        .nest("/api/v1/desktop", desktop::router())
        .nest("/api/v1/camera", camera::router())
        .nest("/api/v1/projects", projects::router())
        .nest("/api/v1/projects/import", imports::router())
        .nest("/api/v1/machine", machine::router())
        .nest("/api/v1/jobs", jobs::router())
        .nest("/api/v1/preview", preview::router())
        .nest("/api/v1/vector", vector::router())
        .nest("/api/v1/design", design::router())
        .nest("/api/v1/events", events::router())
        .nest("/api/v1/assets", assets::router())
        .nest("/api/v1/profiles", profiles::router())
        .nest("/api/v1/console", console::router())
        .nest("/api/v1/materials", materials::router())
        .nest("/api/v1/macros", macros::router())
        .nest("/api/v1/export", export::router())
        .nest("/api/v1/workflows", workflows::router())
        .layer(axum::Extension(Arc::new(services)))
        .layer(middleware::from_fn_with_state(ctx.clone(), refresh_desktop))
        .layer(middleware::from_fn_with_state(
            remote.clone(),
            remote::guard,
        ))
        .layer(axum::Extension(remote))
        .layer(middleware::from_fn(reject_browser_origins))
        .with_state(ctx)
}

#[cfg(test)]
mod origin_guard_tests {
    use std::sync::Arc;

    use axum::http::StatusCode;
    use beambench_service::ServiceContext;
    use tower::ServiceExt;

    #[tokio::test]
    async fn requests_with_browser_origin_are_rejected() {
        let ctx = Arc::new(ServiceContext::new());
        let app = super::build_router(ctx);

        let response = app
            .oneshot(
                axum::http::Request::builder()
                    .uri("/api/v1/app/status")
                    .header("Origin", "https://evil.example")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn requests_without_origin_pass_through() {
        let ctx = Arc::new(ServiceContext::new());
        let app = super::build_router(ctx);

        let response = app
            .oneshot(
                axum::http::Request::builder()
                    .uri("/api/v1/app/status")
                    .body(axum::body::Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
    }
}
