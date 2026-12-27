use std::sync::Arc;

use axum::{
    Router,
    extract::{Request, State},
    http::{StatusCode, header},
    middleware::{self, Next},
    response::Response,
};
use beambench_service::ServiceContext;
use sha2::{Digest, Sha256};

use crate::config::ApiConfig;
use crate::routes;

/// Local HTTP API server for Beam Bench.
pub struct ApiServer {
    config: ApiConfig,
    ctx: Arc<ServiceContext>,
    desktop: Option<routes::desktop::Desktop>,
    network_automation: bool,
    owner: crate::permissions::Owner,
}

impl ApiServer {
    pub fn new(config: ApiConfig, ctx: Arc<ServiceContext>) -> Self {
        Self {
            config,
            ctx,
            desktop: None,
            owner: Default::default(),
            network_automation: std::env::var("BEAMBENCH_NETWORK_AUTOMATION").as_deref() == Ok("1"),
        }
    }

    pub fn with_permissions(mut self, owner: crate::permissions::Owner) -> Self {
        self.owner = owner;
        self
    }

    pub fn with_desktop(mut self, desktop: Option<routes::desktop::Desktop>) -> Self {
        self.desktop = desktop;
        self
    }

    pub fn with_network_automation(mut self, enabled: bool) -> Self {
        self.network_automation = enabled;
        self
    }

    /// Build the Axum router (useful for testing with `oneshot`).
    pub fn router(&self) -> Router {
        let mut router = routes::build_routes(self.ctx.clone()).layer(
            middleware::from_fn_with_state(self.owner.clone(), crate::permissions::guard),
        );
        if let Some(desktop) = self.desktop.clone() {
            router = router.layer(axum::Extension(desktop));
        }
        router
            .layer(axum::Extension(routes::agent::Listener(
                self.config.port,
                self.config.localhost_only,
            )))
            .layer(middleware::from_fn_with_state(
                (self.config.clone(), self.network_automation),
                guard_request,
            ))
    }

    /// Validate authentication before binding or replacing an active listener.
    pub fn validate_config(&self) -> std::io::Result<()> {
        Self::validate_listener(&self.config)
    }

    pub fn validate_listener(config: &ApiConfig) -> std::io::Result<()> {
        let token = configured_token(config);
        if !config.localhost_only && !valid_token(token) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "Network API requires BEAMBENCH_API_TOKEN with at least 32 ASCII characters and no whitespace",
            ));
        }
        // A token someone set is a token they expect to be enforced. Starting
        // without it because it is too short would leave the listener open
        // while looking protected.
        if token.is_some() && !valid_token(token) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "BEAMBENCH_API_TOKEN must have at least 32 ASCII characters and no whitespace. Unset it to run the local API without a token.",
            ));
        }
        Ok(())
    }

    pub fn listen_addr(&self) -> String {
        if self.config.localhost_only {
            format!("127.0.0.1:{}", self.config.port)
        } else {
            format!("0.0.0.0:{}", self.config.port)
        }
    }

    pub fn bind_std_listener(&self) -> Result<std::net::TcpListener, std::io::Error> {
        self.validate_config()?;
        let listener = std::net::TcpListener::bind(self.listen_addr())?;
        listener.set_nonblocking(true)?;
        Ok(listener)
    }

    pub async fn run_with_listener(
        &self,
        listener: tokio::net::TcpListener,
    ) -> Result<(), Box<dyn std::error::Error>> {
        self.validate_config()?;
        tracing::info!("API server listening on {}", self.listen_addr());
        axum::serve(
            listener,
            self.router()
                .into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await?;
        Ok(())
    }

    /// Start the server. Returns when the server shuts down.
    pub async fn run(&self) -> Result<(), Box<dyn std::error::Error>> {
        self.validate_config()?;
        let listener = tokio::net::TcpListener::bind(self.listen_addr()).await?;
        self.run_with_listener(listener).await
    }
}

/// The token this listener was given. An empty value means none was set.
fn configured_token(config: &ApiConfig) -> Option<&str> {
    config
        .bearer_token
        .as_deref()
        .filter(|token| !token.is_empty())
}

fn valid_token(token: Option<&str>) -> bool {
    token.is_some_and(|token| {
        token.len() >= 32
            && token.is_ascii()
            && !token
                .bytes()
                .any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
    })
}

fn bearer_matches(request: &Request, token: &str) -> bool {
    let Some(supplied) = request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
    else {
        return false;
    };
    // Compare digests of fixed length, so timing tells nothing about the token.
    let expected = Sha256::digest(token.as_bytes());
    let actual = Sha256::digest(supplied.as_bytes());
    expected
        .iter()
        .zip(actual.iter())
        .fold(0u8, |difference, (a, b)| difference | (a ^ b))
        == 0
}

async fn guard_request(
    State((config, network_automation)): State<(ApiConfig, bool)>,
    mut request: Request,
    next: Next,
) -> Result<Response, StatusCode> {
    let token = configured_token(&config);
    if config.localhost_only {
        // The listener is bound to this computer, and only names that mean
        // this computer are answered: that is what stops a web page from
        // reaching it through a rebound host name.
        let authority = request
            .headers()
            .get(header::HOST)
            .and_then(|v| v.to_str().ok())
            .and_then(|host| host.parse::<axum::http::uri::Authority>().ok())
            .filter(|authority| matches!(authority.host(), "127.0.0.1" | "localhost" | "[::1]"));
        let Some(authority) = authority else {
            return Err(StatusCode::FORBIDDEN);
        };
        match token {
            // A token that was set is required here too. With it, the port in
            // the request may differ from the listener's: a client behind an
            // SSH tunnel or another local forwarder names the forwarded port.
            Some(token) => {
                if !valid_token(Some(token)) || !bearer_matches(&request, token) {
                    return Err(StatusCode::UNAUTHORIZED);
                }
            }
            None => {
                if authority.port_u16().unwrap_or(80) != config.port {
                    return Err(StatusCode::FORBIDDEN);
                }
            }
        }
    } else {
        let Some(token) = token.filter(|token| valid_token(Some(token))) else {
            return Err(StatusCode::UNAUTHORIZED);
        };
        if !bearer_matches(&request, token) {
            return Err(StatusCode::UNAUTHORIZED);
        }
    }
    // Always trust the accepted socket for locality, never a client header.
    if !config.localhost_only
        && !network_automation
        && !request
            .extensions()
            .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
            .is_some_and(|peer| peer.ip().is_loopback())
    {
        if request.uri().path().starts_with("/api/v1/desktop/")
            || request.uri().path() == "/api/v1/camera/stream"
        {
            return Err(StatusCode::FORBIDDEN);
        }
        request
            .extensions_mut()
            .insert(routes::desktop::LocalAutomationOnly);
    }
    Ok(next.run(request).await)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tower::ServiceExt;

    #[tokio::test]
    async fn full_network_access_requires_a_separate_opt_in() {
        let token = "0123456789abcdef0123456789abcdef";
        for (peer, enabled, expected) in [
            ("192.0.2.5:1234", false, 403),
            ("127.0.0.1:1234", false, 200),
            ("192.0.2.5:1234", true, 200),
        ] {
            let server = ApiServer::new(
                ApiConfig {
                    localhost_only: false,
                    bearer_token: Some(token.into()),
                    ..Default::default()
                },
                Arc::new(ServiceContext::new()),
            )
            .with_network_automation(enabled);
            let req = axum::http::Request::builder()
                .uri("/api/v1/desktop/schema")
                .header(header::AUTHORIZATION, format!("Bearer {token}"))
                .header("x-forwarded-for", "127.0.0.1")
                .extension(axum::extract::ConnectInfo(
                    peer.parse::<std::net::SocketAddr>().unwrap(),
                ))
                .body(axum::body::Body::empty())
                .unwrap();
            assert_eq!(
                server
                    .router()
                    .oneshot(req)
                    .await
                    .unwrap()
                    .status()
                    .as_u16(),
                expected
            );
        }
    }

    async fn status(
        config: ApiConfig,
        host: &str,
        token: Option<&str>,
        origin: bool,
    ) -> StatusCode {
        let server = ApiServer::new(config, Arc::new(ServiceContext::new()));
        let mut request = axum::http::Request::builder()
            .uri("/api/v1/app/status")
            .header(header::HOST, host);
        if let Some(token) = token {
            request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
        }
        if origin {
            request = request.header(header::ORIGIN, "https://example.invalid");
        }
        server
            .router()
            .oneshot(request.body(axum::body::Body::empty()).unwrap())
            .await
            .unwrap()
            .status()
    }

    #[tokio::test]
    async fn localhost_rejects_rebinding_hosts_and_wrong_ports() {
        for host in [
            "evil.example:5900",
            "127.0.0.1:9999",
            "localhost.evil:5900",
            "localhost",
            "localhost:5900@evil.example:5900",
        ] {
            assert_eq!(
                status(ApiConfig::default(), host, None, false).await,
                StatusCode::FORBIDDEN,
                "{host}"
            );
        }
        for host in ["localhost:5900", "127.0.0.1:5900", "[::1]:5900"] {
            assert_eq!(
                status(ApiConfig::default(), host, None, false).await,
                StatusCode::OK
            );
        }
    }

    #[tokio::test]
    async fn network_requires_token_and_still_rejects_browser_origins() {
        let token = "0123456789abcdef0123456789abcdef";
        let config = ApiConfig {
            localhost_only: false,
            bearer_token: Some(token.into()),
            ..Default::default()
        };
        assert_eq!(
            status(config.clone(), "192.168.1.2:5900", None, false).await,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            status(config.clone(), "192.168.1.2:5900", Some("wrong"), false).await,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            status(config.clone(), "192.168.1.2:5900", Some(token), false).await,
            StatusCode::OK
        );
        assert_eq!(
            status(config, "192.168.1.2:5900", Some(token), true).await,
            StatusCode::FORBIDDEN
        );
    }

    fn local_with_token(token: &str) -> ApiConfig {
        ApiConfig {
            bearer_token: Some(token.into()),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn a_configured_token_is_required_on_the_local_listener_too() {
        let token = "0123456789abcdef0123456789abcdef";
        let config = local_with_token(token);
        assert_eq!(
            status(config.clone(), "127.0.0.1:5900", None, false).await,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            status(config.clone(), "127.0.0.1:5900", Some("wrong"), false).await,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            status(config, "127.0.0.1:5900", Some(token), false).await,
            StatusCode::OK
        );
    }

    #[tokio::test]
    async fn a_forwarded_local_port_is_accepted_with_the_token() {
        let token = "0123456789abcdef0123456789abcdef";
        let config = local_with_token(token);
        // An SSH tunnel or other local forwarder presents its own port.
        for host in ["127.0.0.1:5901", "localhost:8443", "[::1]:5901"] {
            assert_eq!(
                status(config.clone(), host, Some(token), false).await,
                StatusCode::OK,
                "{host}"
            );
        }
        // The token does not open the listener to other host names or to
        // pages in a browser.
        for host in [
            "evil.example:5900",
            "localhost.evil:5901",
            "192.168.1.2:5900",
        ] {
            assert_eq!(
                status(config.clone(), host, Some(token), false).await,
                StatusCode::FORBIDDEN,
                "{host}"
            );
        }
        assert_eq!(
            status(config, "127.0.0.1:5901", Some(token), true).await,
            StatusCode::FORBIDDEN
        );
        // Without a token the listener answers on its own port only.
        assert_eq!(
            status(ApiConfig::default(), "127.0.0.1:5901", None, false).await,
            StatusCode::FORBIDDEN
        );
    }

    #[test]
    fn a_token_that_cannot_be_used_stops_the_local_listener_from_starting() {
        for token in ["short", "0123456789abcdef0123456789abcdef\n"] {
            let server = ApiServer::new(local_with_token(token), Arc::new(ServiceContext::new()));
            assert!(server.validate_config().is_err(), "{token:?}");
        }
        // An empty value is the same as no token.
        let server = ApiServer::new(local_with_token(""), Arc::new(ServiceContext::new()));
        server.validate_config().unwrap();
    }

    #[test]
    fn unauthenticated_network_config_cannot_bind() {
        for token in [
            None,
            Some("short"),
            Some("0123456789abcdef0123456789abcdef\n"),
        ] {
            let config = ApiConfig {
                localhost_only: false,
                bearer_token: token.map(str::to_owned),
                ..Default::default()
            };
            assert!(
                ApiServer::new(config, Arc::new(ServiceContext::new()))
                    .bind_std_listener()
                    .is_err()
            );
        }
    }
}
