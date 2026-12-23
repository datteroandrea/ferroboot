use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::task::JoinSet;

use crate::context::Hook;
use crate::error::StartupError;
use crate::{logging, Component, Config, Context, Plugin, Result};

type Setup = Box<dyn FnOnce(&Context) -> Result<()> + Send>;

const BANNER: &str = r"
   __                     _                 _
  / _| ___ _ __ _ __ ___ | |__   ___   ___ | |_
 | |_ / _ \ '__| '__/ _ \| '_ \ / _ \ / _ \| __|
 |  _|  __/ |  | | | (_) | |_) | (_) | (_) | |_
 |_|  \___|_|  |_|  \___/|_.__/ \___/ \___/ \__|
";

/// The application builder: the equivalent of `SpringApplication`.
///
/// ```ignore
/// App::new()
///     .plugin(WebPlugin)
///     .plugin(ActuatorPlugin)
///     .component::<TodoService>()
///     .router(routes())
///     .run()
///     .await
/// ```
#[derive(Default)]
#[must_use]
pub struct App {
    plugins: Vec<Box<dyn Plugin>>,
    provided: Vec<Setup>,
    setups: Vec<Setup>,
    profile: Option<String>,
    config_dir: Option<PathBuf>,
    config_overrides: Vec<String>,
}

impl App {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a starter plugin.
    pub fn plugin(mut self, plugin: impl Plugin) -> Self {
        self.plugins.push(Box::new(plugin));
        self
    }

    /// Registers a component type, built from the container.
    pub fn component<T: Component>(self) -> Self {
        self.setup(|ctx| {
            ctx.register::<T>();
            Ok(())
        })
    }

    /// Registers a factory, typically to bind a trait object to an implementation.
    pub fn factory<T: ?Sized + Send + Sync + 'static>(
        self,
        factory: impl Fn(&Context) -> Result<Arc<T>> + Send + Sync + 'static,
    ) -> Self {
        self.setup(move |ctx| {
            ctx.register_factory::<T>(factory);
            Ok(())
        })
    }

    /// Provides a ready-made instance. It replaces whatever a plugin or factory would build
    /// for the same type, which makes it the way to inject mocks in tests.
    pub fn provide<T: ?Sized + Send + Sync + 'static>(mut self, value: Arc<T>) -> Self {
        self.provided.push(Box::new(move |ctx| {
            ctx.insert::<T>(value);
            Ok(())
        }));
        self
    }

    /// Runs arbitrary code against the context before plugins are built.
    pub fn setup(mut self, f: impl FnOnce(&Context) -> Result<()> + Send + 'static) -> Self {
        self.setups.push(Box::new(f));
        self
    }

    /// Sets the active profile, overriding `FERROBOOT_PROFILE`.
    pub fn profile(mut self, profile: impl Into<String>) -> Self {
        self.profile = Some(profile.into());
        self
    }

    /// Sets the configuration directory, overriding `FERROBOOT_CONFIG_DIR`.
    pub fn config_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.config_dir = Some(dir.into());
        self
    }

    /// Adds TOML that takes precedence over every other configuration source.
    pub fn config_toml(mut self, toml: impl Into<String>) -> Self {
        self.config_overrides.push(toml.into());
        self
    }

    /// Loads configuration, builds plugins and components, and runs start hooks, without
    /// starting runners. Tests use this directly.
    pub async fn build(self) -> Result<Booted> {
        let started = Instant::now();
        let config = match &self.config_dir {
            Some(dir) => Config::load_from(dir, self.profile.as_deref(), &self.config_overrides)?,
            None => Config::load(self.profile.as_deref(), &self.config_overrides)?,
        };
        let logging = logging::init(&config)?;
        if logging.banner {
            println!("{BANNER}  :: ferroboot ::  (v{})\n", env!("CARGO_PKG_VERSION"));
        }
        tracing::info!(profile = config.profile(), "starting application");

        let ctx = Context::new(config);
        for provide in self.provided {
            provide(&ctx)?;
        }
        for setup in self.setups {
            setup(&ctx)?;
        }

        for plugin in order_plugins(self.plugins, ctx.config())? {
            tracing::debug!(plugin = plugin.name(), "building plugin");
            plugin
                .build(&ctx)
                .await
                .map_err(|e| e.context(format!("plugin `{}` failed to start", plugin.name())))?;
        }

        ctx.build_all()?;

        let hooks = ctx.take_hooks();
        for (name, hook) in hooks.on_start {
            hook(ctx.clone()).await.map_err(|e| e.context(format!("start hook `{name}` failed")))?;
        }

        Ok(Booted { ctx, runners: hooks.runners, on_shutdown: hooks.on_shutdown, started })
    }

    /// Builds and runs the application until a shutdown signal (Ctrl-C or SIGTERM) arrives
    /// or a runner fails. A startup failure is printed as a report before it is returned.
    pub async fn run(self) -> Result<()> {
        match self.build().await {
            Ok(booted) => booted.run().await,
            Err(e) => {
                match e.chain().find_map(|c| c.downcast_ref::<StartupError>()) {
                    Some(report) => eprintln!("{}", report.report()),
                    None => eprintln!("\nAPPLICATION FAILED TO START\n\n{e:?}\n"),
                }
                Err(e)
            }
        }
    }
}

/// Keeps enabled plugins and sorts them so that dependencies come first.
fn order_plugins(plugins: Vec<Box<dyn Plugin>>, config: &Config) -> Result<Vec<Box<dyn Plugin>>> {
    let mut enabled = Vec::new();
    let mut seen = HashSet::new();
    for plugin in plugins {
        if !seen.insert(plugin.name()) {
            return Err(StartupError::new(
                format!("The plugin `{}` was added twice.", plugin.name()),
                "Add each plugin once.",
            )
            .into());
        }
        if plugin.enabled(config)? {
            enabled.push(plugin);
        } else {
            tracing::info!(plugin = plugin.name(), "plugin disabled by configuration");
        }
    }

    let names: HashSet<&str> = enabled.iter().map(|p| p.name()).collect();
    for plugin in &enabled {
        for dep in plugin.dependencies() {
            if !names.contains(dep) {
                return Err(StartupError::new(
                    format!(
                        "The plugin `{}` needs the plugin `{dep}`, which is missing or disabled.",
                        plugin.name()
                    ),
                    format!(
                        "Add `{dep}` to the App, or set `{dep}.enabled = true`, or disable `{}`.",
                        plugin.name()
                    ),
                )
                .into());
            }
        }
    }

    // Kahn's algorithm, keeping the declaration order among independent plugins.
    let mut remaining: Vec<Option<Box<dyn Plugin>>> = enabled.into_iter().map(Some).collect();
    let mut done: HashSet<&'static str> = HashSet::new();
    let mut ordered = Vec::new();
    while ordered.len() < remaining.len() {
        let next = remaining
            .iter()
            .position(|p| p.as_ref().is_some_and(|p| p.dependencies().iter().all(|d| done.contains(d))));
        match next {
            Some(i) => {
                let plugin = remaining[i].take().expect("checked above");
                done.insert(plugin.name());
                ordered.push(plugin);
            }
            None => {
                let stuck: Vec<_> = remaining.iter().flatten().map(|p| p.name()).collect();
                return Err(StartupError::new(
                    format!("The dependencies of the plugins {stuck:?} form a cycle."),
                    "Remove one of the plugin dependencies.",
                )
                .into());
            }
        }
    }
    Ok(ordered)
}

/// A built application, ready to run.
pub struct Booted {
    ctx: Context,
    runners: Vec<(String, Hook)>,
    on_shutdown: Vec<(String, Hook)>,
    started: Instant,
}

impl Booted {
    pub fn context(&self) -> &Context {
        &self.ctx
    }

    /// Starts the runners and waits for shutdown. With no runners (a command-line app),
    /// it shuts down right after starting.
    pub async fn run(self) -> Result<()> {
        let Booted { ctx, runners, on_shutdown, started } = self;
        let token = ctx.shutdown_token();
        let timeout = Duration::from_secs(ctx.config().get_or("app.shutdown_timeout_secs", 30u64)?);

        let mut tasks = JoinSet::new();
        let has_runners = !runners.is_empty();
        for (name, runner) in runners {
            let c = ctx.clone();
            tasks.spawn(async move { (name, runner(c).await) });
        }
        ctx.readiness().set(true);
        tracing::info!(elapsed_ms = started.elapsed().as_millis() as u64, "application started");

        let mut failure = None;
        if has_runners {
            loop {
                tokio::select! {
                    _ = shutdown_signal() => {
                        tracing::info!("shutdown signal received");
                        break;
                    }
                    _ = token.cancelled() => break,
                    joined = tasks.join_next() => match joined {
                        None => break,
                        Some(Ok((_, Ok(())))) => continue,
                        Some(Ok((name, Err(e)))) => {
                            tracing::error!(runner = %name, error = ?e, "runner failed");
                            failure = Some(e.context(format!("runner `{name}` failed")));
                            break;
                        }
                        Some(Err(join)) => {
                            failure = Some(anyhow::anyhow!("a runner panicked: {join}"));
                            break;
                        }
                    }
                }
            }
        }

        shutdown(&ctx, tasks, on_shutdown, timeout).await;
        failure.map_or(Ok(()), Err)
    }

    /// Shuts down without having run: cancels the token and runs shutdown hooks.
    pub async fn shutdown(self) {
        shutdown(&self.ctx, JoinSet::new(), self.on_shutdown, Duration::from_secs(5)).await;
    }
}

async fn shutdown(
    ctx: &Context,
    mut tasks: JoinSet<(String, Result<()>)>,
    on_shutdown: Vec<(String, Hook)>,
    timeout: Duration,
) {
    ctx.readiness().set(false);
    ctx.shutdown_token().cancel();
    tracing::info!("shutting down");

    let drain = async { while tasks.join_next().await.is_some() {} };
    if tokio::time::timeout(timeout, drain).await.is_err() {
        tracing::warn!(?timeout, "runners did not stop in time; aborting them");
        tasks.abort_all();
    }

    for (name, hook) in on_shutdown.into_iter().rev() {
        if let Err(e) = hook(ctx.clone()).await {
            tracing::warn!(hook = %name, error = ?e, "shutdown hook failed");
        }
    }
    tracing::info!("bye");
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let term = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut s) => {
                s.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();
    tokio::select! { _ = ctrl_c => {}, _ = term => {} }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;

    struct P(&'static str, &'static [&'static str]);
    #[async_trait]
    impl Plugin for P {
        fn name(&self) -> &'static str {
            self.0
        }
        fn dependencies(&self) -> &[&'static str] {
            self.1
        }
        async fn build(&self, ctx: &Context) -> Result<()> {
            ctx.add_to::<str>(Arc::from(self.0));
            Ok(())
        }
    }

    fn app() -> App {
        App::new().config_dir("/nonexistent").config_toml("logging.banner = false")
    }

    #[tokio::test]
    async fn plugins_run_after_their_dependencies() {
        let booted = app().plugin(P("actuator", &["web"])).plugin(P("web", &[])).build().await.unwrap();
        let order: Vec<String> = booted.context().collect::<str>().iter().map(|s| s.to_string()).collect();
        assert_eq!(order, ["web", "actuator"]);
    }

    #[tokio::test]
    async fn disabled_dependency_is_a_startup_error() {
        let err = app()
            .config_toml("web.enabled = false")
            .plugin(P("web", &[]))
            .plugin(P("actuator", &["web"]))
            .build()
            .await
            .err()
            .unwrap();
        assert!(err.downcast_ref::<StartupError>().unwrap().description.contains("`web`"));
    }

    #[tokio::test]
    async fn app_without_runners_runs_to_completion_and_calls_shutdown_hooks() {
        let flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let f = flag.clone();
        app()
            .setup(move |ctx| {
                ctx.on_shutdown("flag", move |_| async move {
                    f.store(true, std::sync::atomic::Ordering::SeqCst);
                    Ok(())
                });
                Ok(())
            })
            .build()
            .await
            .unwrap()
            .run()
            .await
            .unwrap();
        assert!(flag.load(std::sync::atomic::Ordering::SeqCst));
    }
}
