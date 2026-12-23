# ferroboot

<p align="center"><img src="https://raw.githubusercontent.com/datteroandrea/ferroboot/main/assets/social-preview.png" alt="ferroboot: batteries-included backend framework for Rust" width="720"></p>

[![CI](https://github.com/datteroandrea/ferroboot/actions/workflows/ci.yml/badge.svg)](https://github.com/datteroandrea/ferroboot/actions/workflows/ci.yml)
[![crates.io](https://img.shields.io/crates/v/ferroboot.svg)](https://crates.io/crates/ferroboot)
[![docs.rs](https://img.shields.io/docsrs/ferroboot)](https://docs.rs/ferroboot)
[![MSRV 1.94](https://img.shields.io/badge/MSRV-1.94-blue.svg)](Cargo.toml)
[![License: MIT](https://img.shields.io/badge/license-MIT-green.svg)](LICENSE)

**A batteries-included framework for building backend services in Rust, inspired by Spring Boot.**

Go from `cargo ferroboot new` to a production-ready service with configuration, dependency
injection, health checks, Prometheus metrics, database migrations and in-process tests,
without giving up axum, tower or Tokio.

## Why ferroboot

Rust has excellent building blocks for backends, but every new service re-wires the same things:
config loading, connection pools, health endpoints, metrics, graceful shutdown, test harnesses.
ferroboot gives you starters, layered configuration, dependency injection, production
endpoints, test support and a project generator. It builds on axum, tower, sqlx and tracing
rather than replacing them: your routes are axum routers, your middleware is tower, and
anything from those ecosystems keeps working.

> Status: early (0.2). The API may change before 1.0.

```sh
cargo install cargo-ferroboot
cargo ferroboot new my-service --with web,actuator,postgres,docker,ci
cd my-service && cargo run
```

## What it looks like

```rust
use ferroboot::prelude::*;
use serde::Deserialize;

#[derive(Deserialize, Default, ConfigSection)]
#[config(prefix = "todos")]
#[serde(default)]
struct TodoSettings { max_items: i64 }

#[derive(Component)]
struct TodoService {
    #[inject] repo: Arc<dyn TodoRepo>,   // trait objects work
    #[config] settings: TodoSettings,    // bound from [todos] in config/app.toml
}

async fn list(todos: Inject<TodoService>) -> Result<Json<Vec<Todo>>, Problem> {
    Ok(Json(todos.list().await?))        // any error becomes a 500 problem+json
}

#[tokio::main]
async fn main() -> ferroboot::Result<()> {
    App::new()
        .plugin(WebPlugin)
        .plugin(ActuatorPlugin)
        .plugin(PostgresPlugin)
        .factory::<dyn TodoRepo>(|ctx| Ok(Arc::new(PgTodoRepo::build(ctx)?)))
        .component::<TodoService>()
        .router(Router::new().route("/todos", get(list)))
        .run()
        .await
}
```

See [`examples/todo-api`](examples/todo-api) for a complete CRUD service with tests.

## From Spring Boot to ferroboot

| Spring Boot | ferroboot |
|---|---|
| `SpringApplication.run` | `App::new()...run().await` |
| Starters + `@AutoConfiguration` | `Plugin`s, enabled from config (`database.enabled = false`) and ordered by dependencies |
| `application.yml` + `application-{profile}.yml` | `config/app.toml` + `config/app-{profile}.toml`, `FERROBOOT_PROFILE` |
| Relaxed env binding (`SERVER_PORT`) | `APP_SERVER__PORT=9000` |
| `@ConfigurationProperties` | `#[derive(ConfigSection)]` |
| `@Component`, `@Autowired` | `#[derive(Component)]`, `#[inject]` |
| `@Value("${app.name}")` | `#[config("app.name")]` |
| Bean of an interface type | `App::factory::<dyn Trait>(...)`, injected as `Arc<dyn Trait>` |
| `@MockBean` | `App::provide::<dyn Trait>(Arc::new(fake))`. Provided instances always win. |
| `CommandLineRunner`, `@PreDestroy` | `ctx.add_runner`, `ctx.on_start`, `ctx.on_shutdown` |
| Failure analyzers | `APPLICATION FAILED TO START` reports with a suggested action |
| `@RestController` | axum handlers with the `Inject<T>` extractor |
| `ProblemDetail` | `Problem` (RFC 9457 `application/problem+json`) |
| Actuator | `/actuator/health` (+ liveness, readiness), `/info`, `/metrics` (Prometheus), `/env` (masked), `/components` |
| `HealthIndicator` | `HealthIndicator` trait, contributed with `ctx.add_to` |
| `management.server.port` | `actuator.port` |
| `@SpringBootTest` + `MockMvc` | `ferroboot_test::TestApp`: boots the app, sends requests without a socket |
| Testcontainers support | `ferroboot_test::containers::postgres()` (feature `containers`) |
| Spring Initializr | `cargo ferroboot new` |

How it differs from Spring Boot:

* **No reflection or classpath scanning.** Components are registered explicitly in the
  `App` chain. Derives generate the constructors at compile time.
* **The whole graph is checked at startup.** Every component is built before the app reports
  ready. Missing dependencies and cycles stop the app with the full chain, e.g.
  ``No component of type `dyn TodoRepo` is registered (required by `TodoService`)``.
* **No proxies or AOP.** Use tower middleware for cross-cutting concerns.

## Starters

| Feature / plugin | Config section | Provides |
|---|---|---|
| `web` / `WebPlugin` | `[server]` | axum server, graceful shutdown, request IDs, tracing spans, CORS, gzip, timeouts, HTTP metrics, problem+json 404s |
| `actuator` / `ActuatorPlugin` | `[actuator]` | health, liveness, readiness, info, Prometheus metrics, env, components |
| `postgres` / `PostgresPlugin` | `[database]` | `PgPool`, migrations at startup, `db` health check, close on shutdown |
| `sqlite` / `SqlitePlugin` | `[database]` | `SqlitePool`, same as above |
| `mysql` / `MySqlPlugin` | `[database]` | `MySqlPool`, same as above |
| (always) | `[logging]` | `tracing` subscriber, pretty or JSON output, `RUST_LOG` override, banner |

Writing your own starter means implementing one trait:

```rust
#[async_trait]
impl Plugin for RedisPlugin {
    fn name(&self) -> &'static str { "redis" }                  // also the config prefix
    async fn build(&self, ctx: &Context) -> Result<()> {
        let cfg: RedisConfig = ctx.config().bind()?;
        let client = Arc::new(redis::Client::open(cfg.url)?);
        ctx.insert(client.clone());                              // injectable everywhere
        ctx.add_to::<dyn HealthIndicator>(Arc::new(RedisHealth(client)));
        Ok(())
    }
}
```

## Configuration

Sources, from lowest to highest precedence:

1. `config/app.toml`
2. `config/app-{profile}.toml`. The profile comes from `FERROBOOT_PROFILE` and defaults to `dev`.
3. Environment variables: `APP_DATABASE__URL` sets `database.url`.
4. `App::config_toml(...)`, used mostly in tests.

`FERROBOOT_CONFIG_DIR` changes the directory.

## Testing

```rust
#[tokio::test]
async fn failing_repository_gives_a_500() {
    let app = TestApp::start(my_app().provide::<dyn TodoRepo>(Arc::new(BrokenRepo))).await.unwrap();
    app.get("/todos").await.assert_status(StatusCode::INTERNAL_SERVER_ERROR);
}
```

`TestApp` uses the `test` profile, a random port, and no banner. `TestApp::serve` runs a real
server when you need one.

## Repository layout

`crates/ferroboot` is the facade crate. The other crates are covered in
[CONTRIBUTING.md](CONTRIBUTING.md#layout).

## Roadmap

- Request validation extractor (`Valid<Json<T>>`)
- OpenAPI generation (utoipa integration)
- Security starter: JWT / OAuth2 resource server
- Scheduling starter (`cron` jobs with the lifecycle)
- Redis / cache starter
- OpenTelemetry trace export
- `cargo ferroboot add <starter>` for existing projects

## Community

- **Questions, ideas, show and tell:** [GitHub Discussions](https://github.com/datteroandrea/ferroboot/discussions)
- **Bugs and feature requests:** [issues](https://github.com/datteroandrea/ferroboot/issues/new/choose)
- **Contributing:** start with [CONTRIBUTING.md](CONTRIBUTING.md) and issues labeled
  [`good first issue`](https://github.com/datteroandrea/ferroboot/labels/good%20first%20issue).
  Every roadmap item above is open for contributors.
- **Security:** see [SECURITY.md](SECURITY.md).

If ferroboot saves you time, a ⭐ on GitHub helps other Rust developers find it.

## License

Licensed under the [MIT license](LICENSE). Changes are listed in [CHANGELOG.md](CHANGELOG.md).
