# Contributing

Thanks for helping. Issues and pull requests are welcome.

## Development

```sh
cargo test --workspace --all-features   # Postgres tests via Testcontainers need Docker
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo fmt --all
cargo run -p todo-api                   # the example app, on http://localhost:8080
```

To try the generator against your checkout:

```sh
cargo run -p cargo-ferroboot -- ferroboot new demo --with web,actuator,sqlite --path .
```

## Layout

| Crate | Role |
|---|---|
| `ferroboot` | The facade users depend on. Feature flags pick starters. |
| `ferroboot-core` | Configuration, DI container, plugins, lifecycle. No web dependency. |
| `ferroboot-macros` | `#[derive(Component)]`, `#[derive(ConfigSection)]`. |
| `ferroboot-web` | axum server, `Inject<T>`, `Problem`, middleware. |
| `ferroboot-actuator` | Health, info, metrics, env and component endpoints. |
| `ferroboot-sqlx` | Database pools, migrations, health indicator. |
| `ferroboot-test` | `TestApp`, Testcontainers helpers. |
| `cargo-ferroboot` | The project generator. |

## Principles

1. **Build on the ecosystem, don't replace it.** Routes are axum routers and middleware is tower.
   Anything that works with axum must keep working.
2. **Fail at startup, not on the first request.** Missing components, cycles, bad configuration
   and unreachable databases stop the app with a report that says what to do.
3. **Little magic.** No global registries or link-time tricks. Everything an app uses is
   visible in its `App::new()` chain.
4. **A new starter is a `Plugin`.** It reads its own config section, registers components,
   and contributes health indicators, routes and lifecycle hooks.

## Workflow

1. For anything larger than a small fix, open an issue or discussion first so we can agree on the design.
2. Fork, branch from `main`, and keep each pull request focused on one change.
3. Add tests and update `CHANGELOG.md` under `[Unreleased]`.
4. CI must pass: formatting, clippy with `-D warnings`, tests, docs, and the generator check.

By contributing you agree that your work is licensed under the MIT license and that you follow
the [Code of Conduct](CODE_OF_CONDUCT.md).
