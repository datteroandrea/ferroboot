//! The web starter: an axum server wired into the ferroboot lifecycle.
//!
//! * Routes are plain `axum::Router<Context>`s, added with [`WebAppExt::router`]. Any
//!   other tower/axum middleware or extractor works as usual.
//! * Handlers get components with the [`Inject`] extractor.
//! * Errors become RFC 9457 `application/problem+json` responses through [`Problem`].
//! * Request IDs, tracing, CORS, compression, timeouts and HTTP metrics are configured
//!   from the `[server]` section.

mod inject;
mod middleware;
mod problem;

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::http::{HeaderName, HeaderValue, Method, StatusCode};
use axum::Router;
use ferroboot_core::{async_trait, App, ConfigSection, Context, Plugin, Result, StartupError};
use serde::Deserialize;
use tower_http::compression::CompressionLayer;
use tower_http::cors::{AllowOrigin, Any, CorsLayer};
use tower_http::request_id::{MakeRequestUuid, PropagateRequestIdLayer, SetRequestIdLayer};
use tower_http::timeout::TimeoutLayer;
use tower_http::trace::TraceLayer;

pub use inject::Inject;
pub use problem::{Problem, ProblemDetails};

/// `[server]` configuration.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct ServerConfig {
    pub host: String,
    /// `0` picks a free port, which tests use.
    pub port: u16,
    /// Requests that take longer get `408 Request Timeout`. `0` disables the timeout.
    pub request_timeout_secs: u64,
    pub compression: bool,
    /// Sets `x-request-id` when missing and echoes it in the response.
    pub request_id: bool,
    /// Logs a span for every request.
    pub trace: bool,
    /// Records `http_server_requests_total` and `http_server_request_duration_seconds`.
    pub metrics: bool,
    pub cors: CorsConfig,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            host: "0.0.0.0".into(),
            port: 8080,
            request_timeout_secs: 30,
            compression: true,
            request_id: true,
            trace: true,
            metrics: true,
            cors: CorsConfig::default(),
        }
    }
}

impl ConfigSection for ServerConfig {
    const PREFIX: &'static str = "server";
}

/// `[server.cors]` configuration. Off by default.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct CorsConfig {
    pub enabled: bool,
    /// `["*"]` allows any origin.
    pub allowed_origins: Vec<String>,
    pub allowed_methods: Vec<String>,
    /// `["*"]` allows any header.
    pub allowed_headers: Vec<String>,
    pub allow_credentials: bool,
    pub max_age_secs: u64,
}

impl Default for CorsConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            allowed_origins: vec!["*".into()],
            allowed_methods: ["GET", "POST", "PUT", "PATCH", "DELETE", "OPTIONS"].map(String::from).to_vec(),
            allowed_headers: vec!["*".into()],
            allow_credentials: false,
            max_age_secs: 3600,
        }
    }
}

/// A router contributed by the application or by a plugin. Every contribution is merged
/// into the main router when the server starts.
pub struct RouterContribution(pub Router<Context>);

/// The address the HTTP server is bound to. Useful with `server.port = 0`.
#[derive(Debug, Clone, Copy)]
pub struct LocalAddr(pub SocketAddr);

/// Adds routes to an [`App`].
pub trait WebAppExt {
    fn router(self, router: Router<Context>) -> Self;
}

impl WebAppExt for App {
    fn router(self, router: Router<Context>) -> Self {
        self.setup(move |ctx| {
            contribute_router(ctx, router);
            Ok(())
        })
    }
}

/// Adds routes from inside a plugin.
pub fn contribute_router(ctx: &Context, router: Router<Context>) {
    ctx.add_to(Arc::new(RouterContribution(router)));
}

/// The web starter. Disable it with `web.enabled = false`.
pub struct WebPlugin;

#[async_trait]
impl Plugin for WebPlugin {
    fn name(&self) -> &'static str {
        "web"
    }

    async fn build(&self, ctx: &Context) -> Result<()> {
        let cfg: ServerConfig = ctx.config().bind()?;
        let listener = bind(&cfg.host, cfg.port).await?;
        let addr = listener.local_addr()?;
        ctx.insert(Arc::new(LocalAddr(addr)));
        ctx.insert(Arc::new(cfg));

        let listener = Mutex::new(Some(listener));
        ctx.add_runner("http-server", move |ctx| async move {
            let listener = listener.lock().unwrap().take().expect("runner runs once");
            let app = build_router(&ctx)?;
            tracing::info!("HTTP server listening on http://{addr}");
            axum::serve(listener, app).with_graceful_shutdown(ctx.shutdown_token().cancelled_owned()).await?;
            Ok(())
        });
        Ok(())
    }
}

/// Binds a TCP listener, turning "address in use" into a readable startup report.
pub async fn bind(host: &str, port: u16) -> Result<tokio::net::TcpListener> {
    tokio::net::TcpListener::bind((host, port)).await.map_err(|e| {
        StartupError::new(
            format!("The web server could not listen on {host}:{port}: {e}."),
            format!(
                "Stop the process that uses port {port}, or pick another port with `server.port` \
                 (or the environment variable APP_SERVER__PORT)."
            ),
        )
        .into()
    })
}

/// Assembles the application router: every contribution plus the configured middleware.
/// The test harness calls this to send requests without opening a socket.
pub fn build_router(ctx: &Context) -> Result<Router> {
    let cfg: ServerConfig = ctx.config().bind()?;
    let mut router = Router::<Context>::new();
    for contribution in ctx.collect::<RouterContribution>() {
        router = router.merge(contribution.0.clone());
    }
    router = router.fallback(|| async { Problem::not_found("No route matches this path.") });

    if cfg.metrics {
        router = router.layer(axum::middleware::from_fn(middleware::track_metrics));
    }
    if cfg.request_timeout_secs > 0 {
        router = router.layer(TimeoutLayer::with_status_code(
            StatusCode::REQUEST_TIMEOUT,
            Duration::from_secs(cfg.request_timeout_secs),
        ));
    }
    if cfg.compression {
        router = router.layer(CompressionLayer::new());
    }
    if cfg.cors.enabled {
        router = router.layer(cors_layer(&cfg.cors)?);
    }
    if cfg.request_id {
        router = router.layer(PropagateRequestIdLayer::x_request_id());
    }
    if cfg.trace {
        router = router.layer(TraceLayer::new_for_http().make_span_with(middleware::make_span));
    }
    if cfg.request_id {
        router = router.layer(SetRequestIdLayer::x_request_id(MakeRequestUuid));
    }
    Ok(router.with_state(ctx.clone()))
}

fn cors_layer(cfg: &CorsConfig) -> Result<CorsLayer> {
    let mut layer = CorsLayer::new().max_age(Duration::from_secs(cfg.max_age_secs));
    layer = if cfg.allowed_origins.iter().any(|o| o == "*") {
        layer.allow_origin(Any)
    } else {
        let origins =
            cfg.allowed_origins.iter().map(|o| HeaderValue::from_str(o)).collect::<Result<Vec<_>, _>>()?;
        layer.allow_origin(AllowOrigin::list(origins))
    };
    let methods = cfg.allowed_methods.iter().map(|m| m.parse::<Method>()).collect::<Result<Vec<_>, _>>()?;
    layer = layer.allow_methods(methods);
    layer = if cfg.allowed_headers.iter().any(|h| h == "*") {
        layer.allow_headers(Any)
    } else {
        let headers =
            cfg.allowed_headers.iter().map(|h| h.parse::<HeaderName>()).collect::<Result<Vec<_>, _>>()?;
        layer.allow_headers(headers)
    };
    if cfg.allow_credentials {
        layer = layer.allow_credentials(true);
    }
    Ok(layer)
}
