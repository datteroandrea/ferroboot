//! Throwaway databases in Docker, like Spring Boot's Testcontainers support.
//!
//! ```ignore
//! let pg = containers::postgres().await?;
//! let app = TestApp::start(my_app().config_toml(pg.config_toml())).await?;
//! ```
//!
//! The container stops when the returned value is dropped.

use ferroboot::Result;
use testcontainers_modules::postgres::Postgres;
use testcontainers_modules::testcontainers::runners::AsyncRunner;
use testcontainers_modules::testcontainers::ContainerAsync;

/// A running PostgreSQL container.
pub struct PostgresContainer {
    pub url: String,
    _container: ContainerAsync<Postgres>,
}

impl PostgresContainer {
    /// TOML that points the database starter at this container.
    pub fn config_toml(&self) -> String {
        format!("[database]\nurl = \"{}\"\n", self.url)
    }
}

/// Starts PostgreSQL in Docker and returns its connection URL.
pub async fn postgres() -> Result<PostgresContainer> {
    let container = Postgres::default().start().await?;
    let host = container.get_host().await?;
    let port = container.get_host_port_ipv4(5432).await?;
    Ok(PostgresContainer {
        url: format!("postgres://postgres:postgres@{host}:{port}/postgres"),
        _container: container,
    })
}
