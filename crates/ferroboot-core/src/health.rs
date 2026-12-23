//! Health indicators. Any plugin or application can contribute one with
//! `ctx.add_to::<dyn HealthIndicator>(Arc::new(...))`. The actuator plugin aggregates them.

use async_trait::async_trait;
use serde::Serialize;

/// The state of a single check or of the whole application.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Status {
    Up,
    Down,
    Unknown,
}

/// The result of a health check.
#[derive(Debug, Clone, Serialize)]
pub struct Health {
    pub status: Status,
    #[serde(skip_serializing_if = "serde_json::Value::is_null")]
    pub details: serde_json::Value,
}

impl Health {
    pub fn up() -> Self {
        Self { status: Status::Up, details: serde_json::Value::Null }
    }
    pub fn down(reason: impl std::fmt::Display) -> Self {
        Self { status: Status::Down, details: serde_json::json!({ "error": reason.to_string() }) }
    }
    pub fn with_details(mut self, details: serde_json::Value) -> Self {
        self.details = details;
        self
    }
}

/// A check of one dependency, such as a database or a downstream service.
#[async_trait]
pub trait HealthIndicator: Send + Sync {
    /// The key under which this check appears in `/actuator/health`.
    fn name(&self) -> &str;
    async fn check(&self) -> Health;
}
