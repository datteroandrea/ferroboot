# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project uses
[Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.2.0]

### Changed

- **Breaking:** upgraded the dependencies that are part of ferroboot's public API: sqlx 0.9
  (pools re-exported as `ferroboot::db::sqlx`), tower-http 0.7, metrics 0.25 and
  metrics-exporter-prometheus 0.19. Also toml 1.2, syn 3 and testcontainers-modules 0.16.
- Minimum supported Rust version is now **1.94** (required by sqlx 0.9), checked in CI.

### Fixed

- `cargo ferroboot new` now writes a dependency on the generator's own release line
  (`ferroboot = "0.2"`) instead of a hardcoded `"0.1"`.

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

[Unreleased]: https://github.com/datteroandrea/ferroboot/compare/v0.2.0...HEAD
[0.2.0]: https://github.com/datteroandrea/ferroboot/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/datteroandrea/ferroboot/releases/tag/v0.1.0
