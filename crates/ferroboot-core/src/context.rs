use std::any::{type_name, Any, TypeId};
use std::cell::RefCell;
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use tokio_util::sync::CancellationToken;

use crate::config::Config;
use crate::error::StartupError;
use crate::Result;

/// A component that the container can build from other components and configuration,
/// the equivalent of a Spring `@Component` / `@Service`.
///
/// Usually derived with `#[derive(Component)]`, which fills `#[inject]` fields from the
/// container, `#[config]` fields from configuration, and every other field with `Default`.
pub trait Component: Sized + Send + Sync + 'static {
    fn build(ctx: &Context) -> Result<Self>;
}

pub(crate) type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send>>;
pub(crate) type Hook = Box<dyn FnOnce(Context) -> BoxFuture<Result<()>> + Send>;

/// Holds an `Arc<T>` for some possibly unsized `T`, type-erased.
type Value = Box<dyn Any + Send + Sync>;
type FactoryFn = Arc<dyn Fn(&Context) -> Result<Value> + Send + Sync>;

struct Factory {
    name: &'static str,
    build: FactoryFn,
}

#[derive(Default)]
pub(crate) struct Hooks {
    pub(crate) on_start: Vec<(String, Hook)>,
    pub(crate) on_shutdown: Vec<(String, Hook)>,
    pub(crate) runners: Vec<(String, Hook)>,
}

struct Inner {
    config: Config,
    values: RwLock<HashMap<TypeId, Value>>,
    factories: RwLock<HashMap<TypeId, Factory>>,
    factory_order: Mutex<Vec<TypeId>>,
    multi: RwLock<HashMap<TypeId, Vec<Value>>>,
    hooks: Mutex<Hooks>,
    shutdown: CancellationToken,
    readiness: Readiness,
}

thread_local! {
    // Resolution is synchronous, so a per-thread stack tracks the current dependency chain.
    static BUILDING: RefCell<Vec<(TypeId, &'static str)>> = const { RefCell::new(Vec::new()) };
}

/// The application context: configuration, components, contributions and lifecycle hooks.
///
/// It is cheap to clone (an `Arc`), and it is the state of the web router, so handlers
/// can reach any component through the `Inject<T>` extractor.
#[derive(Clone)]
pub struct Context {
    inner: Arc<Inner>,
}

impl Context {
    pub fn new(config: Config) -> Self {
        Self {
            inner: Arc::new(Inner {
                config,
                values: RwLock::default(),
                factories: RwLock::default(),
                factory_order: Mutex::default(),
                multi: RwLock::default(),
                hooks: Mutex::default(),
                shutdown: CancellationToken::new(),
                readiness: Readiness::default(),
            }),
        }
    }

    pub fn config(&self) -> &Config {
        &self.inner.config
    }

    // ----- single components -------------------------------------------------------

    /// Stores a ready-made component. Returns `false` and keeps the existing one when the
    /// type is already present, so overrides made with `App::provide` (for example mocks in
    /// tests) always win over what plugins register.
    pub fn insert<T: ?Sized + Send + Sync + 'static>(&self, value: Arc<T>) -> bool {
        let mut values = self.inner.values.write().unwrap();
        if values.contains_key(&TypeId::of::<T>()) {
            tracing::debug!(component = type_name::<T>(), "already provided; keeping the existing instance");
            return false;
        }
        values.insert(TypeId::of::<T>(), Box::new(value));
        true
    }

    /// Registers a [`Component`]: it is built on first use, or eagerly at startup.
    pub fn register<T: Component>(&self) {
        self.register_factory::<T>(|ctx| Ok(Arc::new(T::build(ctx)?)));
    }

    /// Registers a factory. This is the way to bind a trait object:
    ///
    /// ```ignore
    /// ctx.register_factory::<dyn TodoRepo>(|ctx| Ok(Arc::new(SqlTodoRepo::build(ctx)?)));
    /// ```
    pub fn register_factory<T: ?Sized + Send + Sync + 'static>(
        &self,
        factory: impl Fn(&Context) -> Result<Arc<T>> + Send + Sync + 'static,
    ) {
        let id = TypeId::of::<T>();
        let build: FactoryFn = Arc::new(move |ctx| Ok(Box::new(factory(ctx)?) as Value));
        let previous =
            self.inner.factories.write().unwrap().insert(id, Factory { name: type_name::<T>(), build });
        if previous.is_some() {
            tracing::warn!(
                component = type_name::<T>(),
                "component registered twice; the last registration wins"
            );
        } else {
            self.inner.factory_order.lock().unwrap().push(id);
        }
    }

    /// Returns the component, building it (and its dependencies) if needed.
    pub fn require<T: ?Sized + Send + Sync + 'static>(&self) -> Result<Arc<T>> {
        if let Some(v) = self.lookup::<T>() {
            return Ok(v);
        }
        self.resolve(TypeId::of::<T>(), type_name::<T>())?;
        Ok(self.lookup::<T>().expect("resolved component must be present"))
    }

    /// Like [`require`](Self::require), but `None` when nothing provides the type.
    pub fn get<T: ?Sized + Send + Sync + 'static>(&self) -> Result<Option<Arc<T>>> {
        if !self.has::<T>() {
            return Ok(None);
        }
        self.require::<T>().map(Some)
    }

    /// Whether a value or a factory exists for the type.
    pub fn has<T: ?Sized + 'static>(&self) -> bool {
        let id = TypeId::of::<T>();
        self.inner.values.read().unwrap().contains_key(&id)
            || self.inner.factories.read().unwrap().contains_key(&id)
    }

    fn lookup<T: ?Sized + Send + Sync + 'static>(&self) -> Option<Arc<T>> {
        self.inner
            .values
            .read()
            .unwrap()
            .get(&TypeId::of::<T>())
            .and_then(|v| v.downcast_ref::<Arc<T>>())
            .cloned()
    }

    fn resolve(&self, id: TypeId, name: &'static str) -> Result<()> {
        if self.inner.values.read().unwrap().contains_key(&id) {
            return Ok(());
        }
        let factory = self.inner.factories.read().unwrap().get(&id).map(|f| (f.name, f.build.clone()));
        let chain = BUILDING.with(|b| b.borrow().iter().map(|(_, n)| *n).collect::<Vec<_>>());

        let Some((name, build)) = factory else {
            let required_by = if chain.is_empty() {
                String::new()
            } else {
                format!(
                    " (required by {})",
                    chain.iter().rev().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(" ← ")
                )
            };
            return Err(StartupError::new(
                format!("No component of type `{name}` is registered{required_by}."),
                format!(
                    "Register it with `App::component::<T>()`, `App::factory`, or `App::provide`, \
                     or enable the plugin that provides `{name}`."
                ),
            )
            .into());
        };

        if BUILDING.with(|b| b.borrow().iter().any(|(i, _)| *i == id)) {
            let mut cycle: Vec<&str> = chain.clone();
            cycle.push(name);
            return Err(StartupError::new(
                format!("The dependencies of some components form a cycle: {}", cycle.join(" → ")),
                "Break the cycle, for example by moving the shared logic into a third component.",
            )
            .into());
        }

        BUILDING.with(|b| b.borrow_mut().push((id, name)));
        let built = build(self);
        BUILDING.with(|b| b.borrow_mut().pop());

        let value = built.map_err(|e| e.context(format!("failed to build component `{name}`")))?;
        self.inner.values.write().unwrap().entry(id).or_insert(value);
        Ok(())
    }

    /// Builds every registered component now, so missing dependencies and cycles fail at
    /// startup rather than on the first request.
    pub fn build_all(&self) -> Result<()> {
        let order = self.inner.factory_order.lock().unwrap().clone();
        for id in order {
            let name = self.inner.factories.read().unwrap().get(&id).map(|f| f.name);
            if let Some(name) = name {
                self.resolve(id, name)?;
            }
        }
        Ok(())
    }

    /// The type names of every built component, for diagnostics.
    pub fn component_names(&self) -> Vec<&'static str> {
        let factories = self.inner.factories.read().unwrap();
        let mut names: Vec<_> = factories.values().map(|f| f.name).collect();
        names.sort_unstable();
        names
    }

    // ----- multi-bindings ----------------------------------------------------------

    /// Adds a contribution to a collection, e.g. a health indicator or a router.
    pub fn add_to<T: ?Sized + Send + Sync + 'static>(&self, value: Arc<T>) {
        self.inner.multi.write().unwrap().entry(TypeId::of::<T>()).or_default().push(Box::new(value));
    }

    /// Every contribution of type `T`, in the order they were added.
    pub fn collect<T: ?Sized + Send + Sync + 'static>(&self) -> Vec<Arc<T>> {
        self.inner
            .multi
            .read()
            .unwrap()
            .get(&TypeId::of::<T>())
            .map(|vs| vs.iter().filter_map(|v| v.downcast_ref::<Arc<T>>().cloned()).collect())
            .unwrap_or_default()
    }

    // ----- lifecycle ---------------------------------------------------------------

    /// Runs after every component is built, before runners start, in registration order.
    pub fn on_start<F, Fut>(&self, name: impl Into<String>, f: F)
    where
        F: FnOnce(Context) -> Fut + Send + 'static,
        Fut: Future<Output = Result<()>> + Send + 'static,
    {
        self.inner.hooks.lock().unwrap().on_start.push((name.into(), Box::new(move |c| Box::pin(f(c)))));
    }

    /// Runs on shutdown, in reverse registration order (like closing resources in a stack).
    pub fn on_shutdown<F, Fut>(&self, name: impl Into<String>, f: F)
    where
        F: FnOnce(Context) -> Fut + Send + 'static,
        Fut: Future<Output = Result<()>> + Send + 'static,
    {
        self.inner.hooks.lock().unwrap().on_shutdown.push((name.into(), Box::new(move |c| Box::pin(f(c)))));
    }

    /// Adds a long-running task, such as an HTTP server or a queue consumer. A runner must
    /// return once [`shutdown_token`](Self::shutdown_token) is cancelled. When any runner
    /// returns an error, the application shuts down.
    pub fn add_runner<F, Fut>(&self, name: impl Into<String>, f: F)
    where
        F: FnOnce(Context) -> Fut + Send + 'static,
        Fut: Future<Output = Result<()>> + Send + 'static,
    {
        self.inner.hooks.lock().unwrap().runners.push((name.into(), Box::new(move |c| Box::pin(f(c)))));
    }

    pub(crate) fn take_hooks(&self) -> Hooks {
        std::mem::take(&mut *self.inner.hooks.lock().unwrap())
    }

    /// Cancelled when the application begins shutting down.
    pub fn shutdown_token(&self) -> CancellationToken {
        self.inner.shutdown.clone()
    }

    /// Readiness state, exposed by the actuator as `/actuator/health/readiness`.
    pub fn readiness(&self) -> &Readiness {
        &self.inner.readiness
    }
}

/// Whether the application is ready to receive traffic.
#[derive(Clone, Default)]
pub struct Readiness(Arc<AtomicBool>);

impl Readiness {
    pub fn is_ready(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
    pub fn set(&self, ready: bool) {
        self.0.store(ready, Ordering::SeqCst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    trait Greeter: Send + Sync {
        fn greet(&self) -> String;
    }
    struct English;
    impl Greeter for English {
        fn greet(&self) -> String {
            "hello".into()
        }
    }

    struct Service {
        greeter: Arc<dyn Greeter>,
    }
    impl Component for Service {
        fn build(ctx: &Context) -> Result<Self> {
            Ok(Self { greeter: ctx.require::<dyn Greeter>()? })
        }
    }

    fn ctx() -> Context {
        Context::new(Config::from_toml("").unwrap())
    }

    #[test]
    fn resolves_in_any_registration_order_with_trait_objects() {
        let ctx = ctx();
        ctx.register::<Service>();
        ctx.register_factory::<dyn Greeter>(|_| Ok(Arc::new(English)));
        ctx.build_all().unwrap();
        assert_eq!(ctx.require::<Service>().unwrap().greeter.greet(), "hello");
    }

    #[test]
    fn provided_values_win_over_factories() {
        struct French;
        impl Greeter for French {
            fn greet(&self) -> String {
                "bonjour".into()
            }
        }
        let ctx = ctx();
        ctx.insert::<dyn Greeter>(Arc::new(French));
        ctx.register_factory::<dyn Greeter>(|_| Ok(Arc::new(English)));
        ctx.register::<Service>();
        ctx.build_all().unwrap();
        assert_eq!(ctx.require::<Service>().unwrap().greeter.greet(), "bonjour");
    }

    #[test]
    fn missing_dependency_names_the_chain() {
        let ctx = ctx();
        ctx.register::<Service>();
        let err = ctx.build_all().unwrap_err();
        let startup = err.chain().find_map(|e| e.downcast_ref::<StartupError>()).unwrap();
        assert!(startup.description.contains("dyn"), "{}", startup.description);
        assert!(startup.description.contains("required by"), "{}", startup.description);
    }

    #[test]
    fn cycles_are_reported() {
        struct A;
        struct B;
        impl Component for A {
            fn build(ctx: &Context) -> Result<Self> {
                ctx.require::<B>()?;
                Ok(A)
            }
        }
        impl Component for B {
            fn build(ctx: &Context) -> Result<Self> {
                ctx.require::<A>()?;
                Ok(B)
            }
        }
        let ctx = ctx();
        ctx.register::<A>();
        ctx.register::<B>();
        let err = ctx.build_all().unwrap_err();
        let startup = err.chain().find_map(|e| e.downcast_ref::<StartupError>()).unwrap();
        assert!(startup.description.contains("cycle"), "{}", startup.description);
    }

    #[test]
    fn multi_bindings_keep_order() {
        let ctx = ctx();
        ctx.add_to::<dyn Greeter>(Arc::new(English));
        ctx.add_to::<str>(Arc::from("a"));
        ctx.add_to::<str>(Arc::from("b"));
        assert_eq!(ctx.collect::<dyn Greeter>().len(), 1);
        let strs: Vec<String> = ctx.collect::<str>().iter().map(|s| s.to_string()).collect();
        assert_eq!(strs, ["a", "b"]);
    }
}
