//! The database starter: a configured sqlx pool registered as a component, optional
//! migrations at startup, a health indicator, and a clean close on shutdown.
//!
//! ```toml
//! [database]
//! url = "postgres://app:secret@localhost:5432/app"   # or APP_DATABASE__URL
//! max_connections = 10
//! run_migrations = true
//! ```
//!
//! Handlers then take `Inject<PgPool>` (or `SqlitePool`, `MySqlPool`), and components take
//! `#[inject] pool: Arc<PgPool>`. A pool given with `App::provide` is used as-is, which lets
//! tests point at a test container.

use ferroboot_core::{ConfigSection, Result, StartupError};
use serde::Deserialize;

pub use sqlx;

/// `[database]` configuration.
#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct DatabaseConfig {
    pub url: String,
    pub max_connections: u32,
    pub min_connections: u32,
    pub acquire_timeout_secs: u64,
    /// Idle connections are closed after this long. `0` keeps them.
    pub idle_timeout_secs: u64,
    /// Run the migrations in `migrations_path` at startup.
    pub run_migrations: bool,
    pub migrations_path: String,
}

impl Default for DatabaseConfig {
    fn default() -> Self {
        Self {
            url: String::new(),
            max_connections: 10,
            min_connections: 0,
            acquire_timeout_secs: 5,
            idle_timeout_secs: 600,
            run_migrations: false,
            migrations_path: "migrations".into(),
        }
    }
}

impl ConfigSection for DatabaseConfig {
    const PREFIX: &'static str = "database";
}

#[allow(dead_code)]
fn load_config(ctx: &ferroboot_core::Context) -> Result<DatabaseConfig> {
    let cfg: DatabaseConfig = ctx.config().bind()?;
    if cfg.url.is_empty() {
        return Err(StartupError::new(
            "The database starter is enabled, but `database.url` is not set.",
            "Set `database.url` in config/app.toml, or the environment variable APP_DATABASE__URL, \
             or disable the starter with `database.enabled = false`.",
        )
        .into());
    }
    Ok(cfg)
}

#[allow(dead_code)]
fn redact(url: &str) -> String {
    match (url.find("://"), url.find('@')) {
        (Some(s), Some(at)) if s < at => format!("{}://***@{}", &url[..s], &url[at + 1..]),
        _ => url.to_owned(),
    }
}

macro_rules! sqlx_starter {
    ($feature:literal, $plugin:ident, $health:ident, $db:ty, $pool:ty, $label:literal) => {
        #[cfg(feature = $feature)]
        #[doc = concat!("The ", $label, " starter. Registers a `", stringify!($pool), "`.")]
        pub struct $plugin;

        #[cfg(feature = $feature)]
        #[ferroboot_core::async_trait]
        impl ferroboot_core::Plugin for $plugin {
            fn name(&self) -> &'static str {
                "database"
            }

            async fn build(&self, ctx: &ferroboot_core::Context) -> Result<()> {
                let pool: ::std::sync::Arc<$pool> = match ctx.get::<$pool>()? {
                    Some(provided) => {
                        tracing::info!("using the provided {} pool", $label);
                        provided
                    }
                    None => {
                        let cfg = load_config(ctx)?;
                        let mut options = sqlx::pool::PoolOptions::<$db>::new()
                            .max_connections(cfg.max_connections)
                            .min_connections(cfg.min_connections)
                            .acquire_timeout(::std::time::Duration::from_secs(cfg.acquire_timeout_secs));
                        if cfg.idle_timeout_secs > 0 {
                            options = options.idle_timeout(::std::time::Duration::from_secs(cfg.idle_timeout_secs));
                        }
                        let pool = options.connect(&cfg.url).await.map_err(|e| {
                            StartupError::new(
                                format!("Could not connect to the {} database at {}: {e}", $label, redact(&cfg.url)),
                                "Check that the database is running and that `database.url` is correct.",
                            )
                        })?;
                        tracing::info!(url = %redact(&cfg.url), "connected to {}", $label);
                        if cfg.run_migrations {
                            let migrator = sqlx::migrate::Migrator::new(std::path::Path::new(&cfg.migrations_path))
                                .await
                                .map_err(|e| {
                                    StartupError::new(
                                        format!("Could not read the migrations in '{}': {e}", cfg.migrations_path),
                                        "Create the directory or set `database.migrations_path`.",
                                    )
                                })?;
                            migrator.run(&pool).await?;
                            tracing::info!(path = %cfg.migrations_path, "migrations applied");
                        }
                        let pool = ::std::sync::Arc::new(pool);
                        ctx.insert(pool.clone());
                        pool
                    }
                };

                ctx.add_to::<dyn ferroboot_core::health::HealthIndicator>(::std::sync::Arc::new($health(pool.clone())));
                ctx.on_shutdown("database", move |_| async move {
                    pool.close().await;
                    Ok(())
                });
                Ok(())
            }
        }

        #[cfg(feature = $feature)]
        struct $health(::std::sync::Arc<$pool>);

        #[cfg(feature = $feature)]
        #[ferroboot_core::async_trait]
        impl ferroboot_core::health::HealthIndicator for $health {
            fn name(&self) -> &str {
                "db"
            }
            async fn check(&self) -> ferroboot_core::health::Health {
                use ferroboot_core::health::Health;
                match sqlx::query("SELECT 1").execute(&*self.0).await {
                    Ok(_) => Health::up().with_details(pool_details($label, self.0.size(), self.0.num_idle())),
                    Err(e) => Health::down(e),
                }
            }
        }
    };
}

#[allow(dead_code)]
fn pool_details(database: &str, size: u32, idle: usize) -> serde_json::Value {
    serde_json::json!({ "database": database, "connections": size, "idle": idle })
}

sqlx_starter!("postgres", PostgresPlugin, PostgresHealth, sqlx::Postgres, sqlx::PgPool, "PostgreSQL");
sqlx_starter!("sqlite", SqlitePlugin, SqliteHealth, sqlx::Sqlite, sqlx::SqlitePool, "SQLite");
sqlx_starter!("mysql", MySqlPlugin, MySqlHealth, sqlx::MySql, sqlx::MySqlPool, "MySQL");

#[cfg(test)]
mod tests {
    #[test]
    fn redacts_credentials() {
        assert_eq!(super::redact("postgres://u:p@h:5432/db"), "postgres://***@h:5432/db");
        assert_eq!(super::redact("sqlite::memory:"), "sqlite::memory:");
    }
}
