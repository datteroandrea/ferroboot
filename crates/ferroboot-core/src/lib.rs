//! Core building blocks of ferroboot.
//!
//! * [`Config`]: layered configuration (`config/app.toml` → `config/app-{profile}.toml`
//!   → environment variables → programmatic overrides).
//! * [`Context`]: the dependency-injection container. It resolves components lazily and
//!   in dependency order, detects cycles, and supports trait objects (`Arc<dyn Trait>`).
//! * [`Plugin`]: the "starter" / auto-configuration unit. Plugins are switched on or off
//!   from configuration (`<name>.enabled`) and ordered by their declared dependencies.
//! * [`App`]: builds the context, runs plugins and runners, and handles graceful shutdown.

mod app;
mod config;
mod context;
mod error;
pub mod health;
mod logging;
mod plugin;

pub use app::{App, Booted};
pub use config::{Config, ConfigSection};
pub use context::{Component, Context, Readiness};
pub use error::StartupError;
pub use plugin::Plugin;

/// The result type used throughout ferroboot.
pub type Result<T, E = anyhow::Error> = std::result::Result<T, E>;

pub use anyhow;
pub use async_trait::async_trait;
pub use tokio_util::sync::CancellationToken;
