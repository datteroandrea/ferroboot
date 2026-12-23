//! # ferroboot
//!
//! A batteries-included application framework for Rust, inspired by Spring Boot, built on
//! axum, tower, sqlx and tracing rather than replacing them.
//!
//! ```no_run
//! use ferroboot::prelude::*;
//!
//! #[derive(Component)]
//! struct Greeter {
//!     #[config("app.greeting")]
//!     greeting: String,
//! }
//!
//! async fn hello(greeter: Inject<Greeter>) -> String {
//!     greeter.greeting.clone()
//! }
//!
//! #[tokio::main]
//! async fn main() -> ferroboot::Result<()> {
//!     App::new()
//!         .plugin(WebPlugin)
//!         .plugin(ActuatorPlugin)
//!         .component::<Greeter>()
//!         .router(Router::new().route("/", get(hello)))
//!         .run()
//!         .await
//! }
//! ```
//!
//! ## Features
//!
//! | Feature | Default | Adds |
//! |---|---|---|
//! | `web` | yes | [`web::WebPlugin`], [`web::Inject`], [`web::Problem`] |
//! | `actuator` | yes | [`actuator::ActuatorPlugin`] |
//! | `postgres`, `sqlite`, `mysql` | no | [`db`] starters |

// Lets the derive macros, which refer to `::ferroboot`, work inside this crate's own tests.
extern crate self as ferroboot;

pub use ferroboot_core::*;
pub use ferroboot_macros::{Component, ConfigSection};

pub use serde;
pub use serde_json;
pub use tokio;
pub use tracing;

/// The web starter and axum re-exports.
#[cfg(feature = "web")]
pub mod web {
    pub use axum;
    pub use ferroboot_web::*;
}

/// The actuator starter.
#[cfg(feature = "actuator")]
pub mod actuator {
    pub use ferroboot_actuator::*;
}

/// Database starters.
#[cfg(any(feature = "postgres", feature = "sqlite", feature = "mysql"))]
pub mod db {
    pub use ferroboot_sqlx::*;
}

/// Everything most applications need, in one import.
pub mod prelude {
    pub use std::sync::Arc;

    pub use ferroboot_core::health::{Health, HealthIndicator, Status};
    pub use ferroboot_core::{async_trait, App, Component, Config, ConfigSection, Context, Plugin, Result};
    pub use ferroboot_macros::{Component, ConfigSection};

    #[cfg(feature = "web")]
    pub use axum::{
        extract::{Path, Query, State},
        http::StatusCode,
        routing::{delete, get, patch, post, put},
        Json,
    };
    #[cfg(feature = "web")]
    pub use ferroboot_web::{Inject, Problem, WebAppExt, WebPlugin};
    /// `Router<Context>`: the router type routes are written against.
    #[cfg(feature = "web")]
    pub type Router = axum::Router<ferroboot_core::Context>;

    #[cfg(feature = "actuator")]
    pub use ferroboot_actuator::ActuatorPlugin;

    #[cfg(feature = "mysql")]
    pub use ferroboot_sqlx::MySqlPlugin;
    #[cfg(feature = "postgres")]
    pub use ferroboot_sqlx::PostgresPlugin;
    #[cfg(feature = "sqlite")]
    pub use ferroboot_sqlx::SqlitePlugin;
}

#[cfg(test)]
mod tests {
    use super::prelude::*;
    use serde::Deserialize;

    trait Clock: Send + Sync {
        fn now(&self) -> u64;
    }
    struct Fixed;
    impl Clock for Fixed {
        fn now(&self) -> u64 {
            42
        }
    }

    #[derive(Deserialize, Default, ConfigSection)]
    #[config(prefix = "limits")]
    #[serde(default)]
    struct Limits {
        max: usize,
    }

    #[derive(Component)]
    struct Service {
        #[inject]
        clock: Arc<dyn Clock>,
        #[inject]
        optional: Option<Arc<String>>,
        #[config]
        limits: Limits,
        #[config("app.name")]
        name: String,
        #[config("app.missing")]
        missing: Option<String>,
        #[context]
        ctx: Context,
        counter: std::sync::atomic::AtomicUsize,
    }

    #[test]
    fn derive_component_fills_every_kind_of_field() {
        let ctx = Context::new(Config::from_toml("[app]\nname = \"demo\"\n[limits]\nmax = 3").unwrap());
        ctx.register_factory::<dyn Clock>(|_| Ok(Arc::new(Fixed)));
        ctx.register::<Service>();
        let s = ctx.require::<Service>().unwrap();
        assert_eq!(s.clock.now(), 42);
        assert!(s.optional.is_none());
        assert_eq!(s.limits.max, 3);
        assert_eq!(s.name, "demo");
        assert!(s.missing.is_none());
        assert_eq!(s.ctx.config().profile(), "test");
        assert_eq!(s.counter.load(std::sync::atomic::Ordering::SeqCst), 0);
    }
}
