use serde::Deserialize;
use tracing_subscriber::EnvFilter;

use crate::{Config, ConfigSection, Result};

/// `[logging]` configuration.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub(crate) struct LoggingConfig {
    /// A `tracing` filter directive, e.g. `"info"` or `"info,sqlx=warn"`. `RUST_LOG` overrides it.
    pub level: String,
    /// `"pretty"` (human-readable) or `"json"` (one object per line, for log collectors).
    pub format: String,
    /// Print the startup banner.
    pub banner: bool,
}

impl Default for LoggingConfig {
    fn default() -> Self {
        Self { level: "info".into(), format: "pretty".into(), banner: true }
    }
}

impl ConfigSection for LoggingConfig {
    const PREFIX: &'static str = "logging";
}

/// Installs a global subscriber unless one is already set (e.g. by a test or by the user).
pub(crate) fn init(config: &Config) -> Result<LoggingConfig> {
    let cfg: LoggingConfig = config.bind()?;
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(&cfg.level));
    let builder = tracing_subscriber::fmt().with_env_filter(filter);
    let _ = if cfg.format == "json" { builder.json().try_init() } else { builder.try_init() };
    Ok(cfg)
}
