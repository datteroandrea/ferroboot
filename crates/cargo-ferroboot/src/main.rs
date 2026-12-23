//! `cargo ferroboot`: creates ferroboot projects, like Spring Initializr on the command line.

mod templates;

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use clap::{Args, Parser, Subcommand};

use templates::{Db, Dependency, Project};

#[derive(Parser)]
#[command(name = "cargo", bin_name = "cargo")]
enum CargoCli {
    /// ferroboot project tools.
    Ferroboot(FerrobootCli),
}

#[derive(Args)]
#[command(version, about = "Create and inspect ferroboot projects")]
struct FerrobootCli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Create a new project.
    New(NewArgs),
    /// List the available starters.
    Starters,
}

#[derive(Args)]
struct NewArgs {
    /// Project (and crate) name.
    name: String,
    /// Comma-separated starters. See `cargo ferroboot starters`.
    #[arg(long, value_delimiter = ',', default_value = "web,actuator,docker,ci")]
    with: Vec<String>,
    /// Directory to create the project in. Defaults to `./<name>`.
    #[arg(long)]
    dir: Option<PathBuf>,
    /// Depend on a local ferroboot checkout instead of crates.io.
    #[arg(long, conflicts_with = "git")]
    path: Option<PathBuf>,
    /// Depend on a ferroboot git repository instead of crates.io.
    #[arg(long)]
    git: Option<String>,
}

const STARTERS: &[(&str, &str)] = &[
    ("web", "HTTP server on axum, with Inject<T>, problem+json errors and configurable middleware"),
    ("actuator", "/actuator/health, liveness, readiness, info and Prometheus metrics (needs web)"),
    ("postgres", "PostgreSQL pool, migrations and health check; tests use a Testcontainers database"),
    ("sqlite", "SQLite pool, migrations and health check; tests use an in-memory database"),
    ("mysql", "MySQL pool, migrations and health check"),
    ("docker", "Multi-stage Dockerfile producing a small runtime image"),
    ("ci", "GitHub Actions workflow: fmt, clippy, tests"),
];

fn main() -> Result<()> {
    let CargoCli::Ferroboot(cli) = CargoCli::parse();
    match cli.command {
        Command::Starters => {
            println!("Available starters:\n");
            for (name, about) in STARTERS {
                println!("  {name:<10} {about}");
            }
            Ok(())
        }
        Command::New(args) => new_project(args),
    }
}

fn new_project(args: NewArgs) -> Result<()> {
    validate_name(&args.name)?;
    for s in &args.with {
        if !STARTERS.iter().any(|(n, _)| n == s) {
            bail!("unknown starter `{s}`; run `cargo ferroboot starters` to list them");
        }
    }
    let has = |s: &str| args.with.iter().any(|w| w == s);
    let dbs: Vec<_> = ["postgres", "sqlite", "mysql"].into_iter().filter(|d| has(d)).collect();
    if dbs.len() > 1 {
        bail!("choose one database starter, not {}", dbs.join(" and "));
    }
    if has("actuator") && !has("web") {
        bail!("the `actuator` starter needs `web`");
    }

    let dependency = match (&args.path, &args.git) {
        (Some(p), _) => {
            let abs = std::fs::canonicalize(p).with_context(|| format!("{} does not exist", p.display()))?;
            if !abs.join("crates/ferroboot/Cargo.toml").exists() {
                bail!("{} is not a ferroboot checkout (crates/ferroboot is missing)", abs.display());
            }
            Dependency::Path(abs)
        }
        (None, Some(g)) => Dependency::Git(g.clone()),
        (None, None) => Dependency::CratesIo,
    };

    let project = Project {
        name: args.name.clone(),
        web: has("web"),
        actuator: has("actuator"),
        db: match dbs.first() {
            Some(&"postgres") => Some(Db::Postgres),
            Some(&"sqlite") => Some(Db::Sqlite),
            Some(&"mysql") => Some(Db::MySql),
            _ => None,
        },
        docker: has("docker"),
        ci: has("ci"),
        dependency,
    };

    let dir = args.dir.unwrap_or_else(|| PathBuf::from(&args.name));
    if dir.exists() && std::fs::read_dir(&dir)?.next().is_some() {
        bail!("{} already exists and is not empty", dir.display());
    }
    let files = templates::render(&project);
    for (path, content) in &files {
        write(&dir.join(path), content)?;
    }
    format_sources(&dir, &files);

    println!("Created {} in {} with: {}", project.name, dir.display(), args.with.join(", "));
    println!();
    println!("  cd {}", dir.display());
    println!("  cargo run          # http://localhost:8080/hello");
    println!("  cargo test");
    Ok(())
}

/// Runs rustfmt on the generated Rust files, so `cargo fmt --check` passes from the start.
/// Skipped quietly when rustfmt is not installed.
fn format_sources(dir: &Path, files: &[(String, String)]) {
    let sources: Vec<PathBuf> =
        files.iter().filter(|(p, _)| p.ends_with(".rs")).map(|(p, _)| dir.join(p)).collect();
    let status = std::process::Command::new("rustfmt").arg("--edition").arg("2021").args(&sources).status();
    if !matches!(status, Ok(s) if s.success()) {
        eprintln!("note: rustfmt is not available; run `cargo fmt` in the new project");
    }
}

fn validate_name(name: &str) -> Result<()> {
    let ok = !name.is_empty()
        && name.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !ok {
        bail!("`{name}` is not a valid crate name: use letters, digits, `-` and `_`, starting with a letter");
    }
    Ok(())
}

fn write(path: &Path, content: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, content).with_context(|| format!("writing {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_bad_names() {
        assert!(validate_name("my-app").is_ok());
        assert!(validate_name("1app").is_err());
        assert!(validate_name("my app").is_err());
    }

    #[test]
    fn renders_every_combination_without_leftover_placeholders() {
        for db in [None, Some(Db::Postgres), Some(Db::Sqlite), Some(Db::MySql)] {
            for web in [false, true] {
                let p = Project {
                    name: "demo-app".into(),
                    web,
                    actuator: web,
                    db,
                    docker: true,
                    ci: true,
                    dependency: Dependency::CratesIo,
                };
                for (path, content) in templates::render(&p) {
                    assert!(!content.contains("{{"), "placeholder left in {path}");
                }
            }
        }
    }
}
