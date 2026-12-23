//! The files of a generated project. Placeholders: `{{name}}` (package name) and
//! `{{crate}}` (the Rust identifier of the library crate).

use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Db {
    Postgres,
    Sqlite,
    MySql,
}

impl Db {
    fn feature(self) -> &'static str {
        match self {
            Db::Postgres => "postgres",
            Db::Sqlite => "sqlite",
            Db::MySql => "mysql",
        }
    }
    fn plugin(self) -> &'static str {
        match self {
            Db::Postgres => "PostgresPlugin",
            Db::Sqlite => "SqlitePlugin",
            Db::MySql => "MySqlPlugin",
        }
    }
    fn pool(self) -> &'static str {
        match self {
            Db::Postgres => "PgPool",
            Db::Sqlite => "SqlitePool",
            Db::MySql => "MySqlPool",
        }
    }
    fn insert_visit(self) -> &'static str {
        match self {
            Db::MySql => "INSERT INTO visits () VALUES ()",
            _ => "INSERT INTO visits DEFAULT VALUES",
        }
    }
    fn migration(self) -> &'static str {
        match self {
            Db::Postgres => "CREATE TABLE visits (\n    id BIGSERIAL PRIMARY KEY,\n    visited_at TIMESTAMPTZ NOT NULL DEFAULT now()\n);\n",
            Db::Sqlite => "CREATE TABLE visits (\n    id INTEGER PRIMARY KEY AUTOINCREMENT,\n    visited_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP\n);\n",
            Db::MySql => "CREATE TABLE visits (\n    id BIGINT AUTO_INCREMENT PRIMARY KEY,\n    visited_at TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP\n);\n",
        }
    }
    fn dev_url(self, name: &str) -> String {
        let db = name.replace('-', "_");
        match self {
            Db::Postgres => format!("postgres://postgres:postgres@localhost:5432/{db}"),
            Db::Sqlite => format!("sqlite://{db}.db?mode=rwc"),
            Db::MySql => format!("mysql://root:root@localhost:3306/{db}"),
        }
    }
}

pub enum Dependency {
    CratesIo,
    Path(PathBuf),
    Git(String),
}

pub struct Project {
    pub name: String,
    pub web: bool,
    pub actuator: bool,
    pub db: Option<Db>,
    pub docker: bool,
    pub ci: bool,
    pub dependency: Dependency,
}

impl Project {
    fn krate(&self) -> String {
        self.name.replace('-', "_")
    }
    fn source(&self, krate: &str) -> String {
        match &self.dependency {
            Dependency::CratesIo => {
                format!("version = \"{}\"", compatible_version(env!("CARGO_PKG_VERSION")))
            }
            Dependency::Path(root) => format!("path = \"{}\"", root.join("crates").join(krate).display()),
            Dependency::Git(url) => format!("git = \"{url}\""),
        }
    }
    /// The database the tests can really use.
    fn testable_db(&self) -> Option<Db> {
        self.db.filter(|d| *d != Db::MySql)
    }
}

/// The Cargo requirement that accepts every release compatible with `version`:
/// `"0.2"` for `0.2.x` and `"1"` for `1.x.y`, so generated projects follow the
/// generator's own release line.
fn compatible_version(version: &str) -> String {
    let mut parts = version.split('.');
    let major = parts.next().unwrap_or("0");
    match major {
        "0" => format!("0.{}", parts.next().unwrap_or("0")),
        _ => major.to_owned(),
    }
}

fn fill(template: &str, p: &Project) -> String {
    template.replace("{{name}}", &p.name).replace("{{crate}}", &p.krate())
}

pub fn render(p: &Project) -> Vec<(String, String)> {
    let mut files = vec![
        ("Cargo.toml".to_owned(), cargo_toml(p)),
        ("src/main.rs".to_owned(), fill(MAIN_RS, p)),
        ("src/lib.rs".to_owned(), lib_rs(p)),
        ("src/greeter.rs".to_owned(), GREETER_RS.to_owned()),
        ("config/app.toml".to_owned(), app_toml(p)),
        ("config/app-dev.toml".to_owned(), fill(APP_DEV_TOML, p)),
        ("config/app-prod.toml".to_owned(), app_prod_toml(p)),
        ("config/app-test.toml".to_owned(), app_test_toml(p)),
        ("tests/app.rs".to_owned(), tests_rs(p)),
        (".gitignore".to_owned(), "/target\n*.db\n*.db-shm\n*.db-wal\n".to_owned()),
        ("README.md".to_owned(), readme(p)),
    ];
    if p.web {
        files.push(("src/routes.rs".to_owned(), routes_rs(p)));
    }
    if let Some(db) = p.db {
        files.push(("migrations/0001_create_visits.sql".to_owned(), db.migration().to_owned()));
    }
    if p.docker {
        files.push(("Dockerfile".to_owned(), dockerfile(p)));
        files.push((".dockerignore".to_owned(), "target\n*.db\n.git\n".to_owned()));
    }
    if p.ci {
        files.push((".github/workflows/ci.yml".to_owned(), CI_YML.to_owned()));
    }
    files
}

fn cargo_toml(p: &Project) -> String {
    let mut features = Vec::new();
    if p.web {
        features.push("\"web\"");
    }
    if p.actuator {
        features.push("\"actuator\"");
    }
    if let Some(db) = p.db {
        features.push(match db.feature() {
            "postgres" => "\"postgres\"",
            "sqlite" => "\"sqlite\"",
            _ => "\"mysql\"",
        });
    }
    let mut s = format!(
        "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\npublish = false\n\n\
         [dependencies]\n\
         ferroboot = {{ {src}, default-features = false, features = [{features}] }}\n\
         serde = {{ version = \"1\", features = [\"derive\"] }}\n\
         tokio = {{ version = \"1\", features = [\"full\"] }}\n",
        name = p.name,
        src = p.source("ferroboot"),
        features = features.join(", "),
    );
    if p.web {
        let containers = if p.db == Some(Db::Postgres) { ", features = [\"containers\"]" } else { "" };
        s.push_str(&format!(
            "\n[dev-dependencies]\nferroboot-test = {{ {}{containers} }}\n",
            p.source("ferroboot-test")
        ));
    }
    s
}

const MAIN_RS: &str = r#"#[tokio::main]
async fn main() -> ferroboot::Result<()> {
    {{crate}}::app().run().await
}
"#;

fn lib_rs(p: &Project) -> String {
    let mut s = String::from("//! The application, shared by `main` and the tests.\n\npub mod greeter;\n");
    if p.web {
        s.push_str("pub mod routes;\n");
    }
    s.push_str("\nuse ferroboot::prelude::*;\n\npub fn app() -> App {\n    App::new()\n");
    if p.web {
        s.push_str("        .plugin(WebPlugin)\n");
    }
    if p.actuator {
        s.push_str("        .plugin(ActuatorPlugin)\n");
    }
    if let Some(db) = p.db {
        s.push_str(&format!("        .plugin({})\n", db.plugin()));
    }
    s.push_str("        .component::<greeter::Greeter>()\n");
    if p.web {
        s.push_str("        .router(routes::router())\n");
    } else {
        s.push_str(
            "        .setup(|ctx| {\n\
             \x20           ctx.on_start(\"greet\", |ctx| async move {\n\
             \x20               let greeter = ctx.require::<greeter::Greeter>()?;\n\
             \x20               ferroboot::tracing::info!(\"{}\", greeter.greet(\"world\"));\n\
             \x20               Ok(())\n\
             \x20           });\n\
             \x20           Ok(())\n\
             \x20       })\n",
        );
    }
    s.push_str("}\n");
    s
}

const GREETER_RS: &str = r#"use ferroboot::prelude::*;
use serde::Deserialize;

/// The `[greeting]` section of the configuration.
#[derive(Debug, Deserialize, ConfigSection)]
#[config(prefix = "greeting")]
#[serde(default)]
pub struct GreetingSettings {
    /// `{name}` is replaced by the name to greet.
    pub template: String,
}

impl Default for GreetingSettings {
    fn default() -> Self {
        Self { template: "Hello, {name}!".into() }
    }
}

/// A component: built once by the container, injected wherever it is needed.
#[derive(Component)]
pub struct Greeter {
    #[config]
    settings: GreetingSettings,
}

impl Greeter {
    pub fn greet(&self, name: &str) -> String {
        self.settings.template.replace("{name}", name)
    }
}
"#;

fn routes_rs(p: &Project) -> String {
    let mut s = String::from(
        r#"use ferroboot::prelude::*;
use serde::{Deserialize, Serialize};

use crate::greeter::Greeter;

#[derive(Deserialize)]
pub struct HelloQuery {
    name: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Hello {
    pub message: String,
}
"#,
    );
    if p.db.is_some() {
        s.push_str(
            r#"
#[derive(Debug, Serialize, Deserialize)]
pub struct Visits {
    pub total: i64,
}
"#,
        );
    }
    s.push_str("\npub fn router() -> Router {\n    Router::new()\n        .route(\"/hello\", get(hello))\n");
    if p.db.is_some() {
        s.push_str("        .route(\"/visits\", post(visit))\n");
    }
    s.push_str(
        r#"}

async fn hello(greeter: Inject<Greeter>, Query(query): Query<HelloQuery>) -> Json<Hello> {
    let name = query.name.as_deref().unwrap_or("world");
    Json(Hello { message: greeter.greet(name) })
}
"#,
    );
    if let Some(db) = p.db {
        s.push_str(&format!(
            r#"
/// Records a visit and returns the total. Database errors become a 500 problem+json response.
async fn visit(pool: Inject<ferroboot::db::sqlx::{pool}>) -> Result<Json<Visits>, Problem> {{
    ferroboot::db::sqlx::query("{insert}").execute(&*pool).await?;
    let total: i64 = ferroboot::db::sqlx::query_scalar("SELECT COUNT(*) FROM visits")
        .fetch_one(&*pool)
        .await?;
    Ok(Json(Visits {{ total }}))
}}
"#,
            pool = db.pool(),
            insert = db.insert_visit(),
        ));
    }
    s
}

fn app_toml(p: &Project) -> String {
    let mut s = format!(
        "# Base configuration. config/app-<profile>.toml overrides it, and APP_* environment\n\
         # variables override both (APP_SERVER__PORT=9000 sets server.port).\n\n\
         [app]\nname = \"{}\"\nversion = \"0.1.0\"\n\n\
         [greeting]\ntemplate = \"Hello, {{name}}!\"\n\n\
         [logging]\nlevel = \"info\"\nformat = \"pretty\"\n",
        p.name
    );
    if p.web {
        s.push_str("\n[server]\nhost = \"0.0.0.0\"\nport = 8080\nrequest_timeout_secs = 30\n");
    }
    if p.actuator {
        s.push_str("\n[actuator]\nexpose = [\"health\", \"info\", \"metrics\"]\n");
    }
    if let Some(db) = p.db {
        s.push_str(&format!(
            "\n[database]\nurl = \"{}\"\nmax_connections = 10\nrun_migrations = true\n",
            db.dev_url(&p.name)
        ));
    }
    s
}

const APP_DEV_TOML: &str =
    "# Active by default (FERROBOOT_PROFILE=dev).\n\n[logging]\nlevel = \"info,{{crate}}=debug\"\n";

fn app_prod_toml(p: &Project) -> String {
    let mut s = String::from(
        "# Active with FERROBOOT_PROFILE=prod. Keep secrets out of this file: set them with\n\
         # environment variables, e.g. APP_DATABASE__URL.\n\n[logging]\nformat = \"json\"\nbanner = false\n",
    );
    if p.actuator {
        s.push_str("\n[actuator]\nshow_details = false\n");
    }
    s
}

fn app_test_toml(p: &Project) -> String {
    let mut s = String::from(
        "# Active in tests (ferroboot-test selects the `test` profile).\n\n[logging]\nlevel = \"warn\"\n",
    );
    match p.db {
        Some(Db::Sqlite) => s.push_str(
            "\n# One in-memory database, kept open for the whole test.\n[database]\nurl = \"sqlite::memory:\"\nmax_connections = 1\nmin_connections = 1\nidle_timeout_secs = 0\n",
        ),
        Some(Db::Postgres) => s.push_str("\n# The tests start PostgreSQL in Docker and set database.url themselves.\n"),
        Some(Db::MySql) => s.push_str("\n# The tests do not start MySQL.\n[database]\nenabled = false\n"),
        None => {}
    }
    s
}

fn tests_rs(p: &Project) -> String {
    if !p.web {
        return fill(
            r#"use ferroboot::App;

#[tokio::test]
async fn context_starts_and_greets() {
    let app: App = {{crate}}::app().profile("test").config_toml("logging.banner = false");
    let booted = app.build().await.expect("application starts");
    let greeter = booted.context().require::<{{crate}}::greeter::Greeter>().unwrap();
    assert_eq!(greeter.greet("Ada"), "Hello, Ada!");
    booted.shutdown().await;
}
"#,
            p,
        );
    }

    let start = match p.testable_db() {
        Some(Db::Postgres) => {
            "    let pg = ferroboot_test::containers::postgres().await.expect(\"Docker is running\");\n    \
             let app = TestApp::start({{crate}}::app().config_toml(pg.config_toml())).await.unwrap();\n"
        }
        _ => "    let app = TestApp::start({{crate}}::app()).await.unwrap();\n",
    };

    let mut s = String::from(
        "use ferroboot::web::axum::http::StatusCode;\nuse ferroboot_test::TestApp;\nuse {{crate}}::routes::Hello;\n",
    );
    if p.testable_db().is_some() {
        s.push_str("use {{crate}}::routes::Visits;\n");
    }
    s.push_str(&format!(
        r#"
#[tokio::test]
async fn says_hello() {{
{start}    let res = app.get("/hello?name=Ada").await;
    res.assert_status(StatusCode::OK);
    assert_eq!(res.json::<Hello>().message, "Hello, Ada!");
}}
"#
    ));
    if p.actuator {
        s.push_str(&format!(
            r#"
#[tokio::test]
async fn is_healthy() {{
{start}    let res = app.get("/actuator/health").await;
    res.assert_status(StatusCode::OK);
    assert_eq!(res.json::<ferroboot::serde_json::Value>()["status"], "UP");
}}
"#
        ));
    }
    if p.testable_db().is_some() {
        s.push_str(&format!(
            r#"
#[tokio::test]
async fn counts_visits() {{
{start}    app.post_json("/visits", &()).await.assert_status(StatusCode::OK);
    let res = app.post_json("/visits", &()).await;
    assert_eq!(res.json::<Visits>().total, 2);
    app.shutdown().await;
}}
"#
        ));
    }
    fill(&s, p)
}

fn dockerfile(p: &Project) -> String {
    let migrations = if p.db.is_some() { "COPY migrations ./migrations\n" } else { "" };
    let expose = if p.web { "EXPOSE 8080\n" } else { "" };
    format!(
        r#"# Build: docker build -t {name} .
# Run:   docker run -p 8080:8080 {name}
FROM rust:1-bookworm AS build
WORKDIR /src
COPY . .
RUN cargo build --release

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY --from=build /src/target/release/{name} /app/{name}
COPY config ./config
{migrations}ENV FERROBOOT_PROFILE=prod
{expose}USER nobody
CMD ["/app/{name}"]
"#,
        name = p.name
    )
}

const CI_YML: &str = r#"name: CI

on:
  push:
    branches: [main]
  pull_request:

jobs:
  test:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - uses: dtolnay/rust-toolchain@stable
        with:
          components: rustfmt, clippy
      - uses: Swatinem/rust-cache@v2
      - run: cargo fmt --check
      - run: cargo clippy --all-targets -- -D warnings
      - run: cargo test
"#;

fn readme(p: &Project) -> String {
    let mut s = format!(
        "# {name}\n\nA [ferroboot](https://github.com/datteroandrea/ferroboot) application.\n\n\
         ```sh\ncargo run                          # dev profile\nFERROBOOT_PROFILE=prod cargo run   # prod profile\ncargo test\n```\n\n\
         Configuration lives in `config/`. Environment variables override it: `APP_SERVER__PORT=9000` sets `server.port`.\n",
        name = p.name
    );
    if p.web {
        s.push_str("\n## Endpoints\n\n- `GET /hello?name=Ada`\n");
        if p.db.is_some() {
            s.push_str("- `POST /visits`\n");
        }
        if p.actuator {
            s.push_str("- `GET /actuator/health`, `/actuator/health/liveness`, `/actuator/health/readiness`\n- `GET /actuator/info`\n- `GET /actuator/metrics` (Prometheus)\n");
        }
    }
    if p.db == Some(Db::Postgres) {
        s.push_str("\nThe tests start PostgreSQL with Docker, so Docker must be running.\n");
    }
    s
}

#[cfg(test)]
mod version_tests {
    use super::compatible_version;

    #[test]
    fn requirement_follows_the_release_line() {
        assert_eq!(compatible_version("0.2.0"), "0.2");
        assert_eq!(compatible_version("0.10.3"), "0.10");
        assert_eq!(compatible_version("1.4.2"), "1");
    }
}
