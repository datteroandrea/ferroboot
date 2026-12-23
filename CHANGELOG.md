# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project uses
[Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.1.0]

First public release.

### Added

- `ferroboot-core`: layered TOML + environment configuration with profiles, dependency injection
  container with startup validation, plugins and application lifecycle.
- `ferroboot-macros`: `#[derive(Component)]` and `#[derive(ConfigSection)]`.
- `ferroboot-web`: axum server with graceful shutdown, `Inject<T>` extractor, RFC 9457
  `Problem` responses, request IDs, CORS, compression, timeouts and HTTP metrics.
- `ferroboot-actuator`: health, liveness, readiness, info, Prometheus metrics, env and
  components endpoints.
- `ferroboot-sqlx`: Postgres, SQLite and MySQL starters with migrations and health checks.
- `ferroboot-test`: in-process `TestApp` and Testcontainers helpers.
- `cargo-ferroboot`: project generator (`cargo ferroboot new`).

[Unreleased]: https://github.com/datteroandrea/ferroboot/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/datteroandrea/ferroboot/releases/tag/v0.1.0
