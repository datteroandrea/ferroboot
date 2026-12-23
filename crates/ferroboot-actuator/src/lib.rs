//! Production-ready endpoints, the equivalent of Spring Boot Actuator.
//!
//! | Endpoint (under `actuator.base_path`) | Default | What it returns |
//! |---|---|---|
//! | `/` | on | links to the exposed endpoints |
//! | `/health` | on | every `HealthIndicator`, aggregated; `503` when one is down |
//! | `/health/liveness` | on | `UP` while the process can serve requests |
//! | `/health/readiness` | on | `UP` after startup, `DOWN` during shutdown |
//! | `/info` | on | `app.name`, `app.version`, profile, and the `[info]` section |
//! | `/metrics` | on | Prometheus text format |
//! | `/env` | off | the configuration, with secrets masked |
//! | `/components` | off | the registered component types |
//!
//! Choose endpoints with `actuator.expose = ["health", "info", "metrics", "env", "components"]`,
//! and serve them on a separate port with `actuator.port = 9090`.

mod endpoints;

use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use axum::routing::get;
use axum::Router;
use ferroboot_core::{async_trait, ConfigSection, Context, Plugin, Result};
use metrics_exporter_prometheus::{Matcher, PrometheusBuilder, PrometheusHandle};
use serde::Deserialize;

/// `[actuator]` configuration.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct ActuatorConfig {
    pub base_path: String,
    /// Serve the endpoints on their own port instead of the main server's.
    pub port: Option<u16>,
    pub expose: Vec<String>,
    /// Include each indicator's result in `/health`. Turn off on public servers.
    pub show_details: bool,
    /// Indicators that take longer are reported as `DOWN`.
    pub health_timeout_ms: u64,
}

impl Default for ActuatorConfig {
    fn default() -> Self {
        Self {
            base_path: "/actuator".into(),
            port: None,
            expose: vec!["health".into(), "info".into(), "metrics".into()],
            show_details: true,
            health_timeout_ms: 2000,
        }
    }
}

impl ConfigSection for ActuatorConfig {
    const PREFIX: &'static str = "actuator";
}

impl ActuatorConfig {
    fn exposes(&self, endpoint: &str) -> bool {
        self.expose.iter().any(|e| e == endpoint || e == "*")
    }
}

/// The actuator starter. Needs the web starter.
pub struct ActuatorPlugin;

#[async_trait]
impl Plugin for ActuatorPlugin {
    fn name(&self) -> &'static str {
        "actuator"
    }

    fn dependencies(&self) -> &[&'static str] {
        &["web"]
    }

    async fn build(&self, ctx: &Context) -> Result<()> {
        let cfg: ActuatorConfig = ctx.config().bind()?;
        let base = cfg.base_path.trim_end_matches('/').to_owned();

        let mut router = Router::<Context>::new();
        router = router.route(if base.is_empty() { "/" } else { &base }, get(endpoints::index));
        if cfg.exposes("health") {
            router = router
                .route(&format!("{base}/health"), get(endpoints::health))
                .route(&format!("{base}/health/liveness"), get(endpoints::liveness))
                .route(&format!("{base}/health/readiness"), get(endpoints::readiness));
        }
        if cfg.exposes("info") {
            router = router.route(&format!("{base}/info"), get(endpoints::info));
        }
        if cfg.exposes("metrics") {
            if let Some(handle) = prometheus() {
                ctx.insert(Arc::new(handle.clone()));
                ctx.add_runner("prometheus-upkeep", move |ctx| async move {
                    let token = ctx.shutdown_token();
                    let mut tick = tokio::time::interval(Duration::from_secs(5));
                    loop {
                        tokio::select! {
                            _ = token.cancelled() => return Ok(()),
                            _ = tick.tick() => handle.run_upkeep(),
                        }
                    }
                });
                router = router.route(&format!("{base}/metrics"), get(endpoints::metrics));
            } else {
                tracing::warn!("another metrics recorder is installed; /metrics is not available");
            }
        }
        if cfg.exposes("env") {
            router = router.route(&format!("{base}/env"), get(endpoints::env));
        }
        if cfg.exposes("components") {
            router = router.route(&format!("{base}/components"), get(endpoints::components));
        }

        match cfg.port {
            None => ferroboot_web::contribute_router(ctx, router),
            Some(port) => {
                let host = ctx.config().get_or("server.host", "0.0.0.0".to_owned())?;
                let listener = Mutex::new(Some(ferroboot_web::bind(&host, port).await?));
                ctx.add_runner("actuator-server", move |ctx| async move {
                    let listener = listener.lock().unwrap().take().expect("runner runs once");
                    tracing::info!("actuator listening on http://{}", listener.local_addr()?);
                    axum::serve(listener, router.with_state(ctx.clone()))
                        .with_graceful_shutdown(ctx.shutdown_token().cancelled_owned())
                        .await?;
                    Ok(())
                });
            }
        }
        ctx.insert(Arc::new(cfg));
        Ok(())
    }
}

/// The process-wide Prometheus recorder. `metrics` allows one global recorder, so it is
/// installed once and shared by every app in the process (tests start several).
fn prometheus() -> Option<PrometheusHandle> {
    static HANDLE: OnceLock<Option<PrometheusHandle>> = OnceLock::new();
    HANDLE
        .get_or_init(|| {
            let recorder = PrometheusBuilder::new()
                .set_buckets_for_metric(
                    Matcher::Suffix("duration_seconds".into()),
                    &[0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0],
                )
                .ok()?
                .build_recorder();
            let handle = recorder.handle();
            metrics::set_global_recorder(recorder).ok()?;
            Some(handle)
        })
        .clone()
}
