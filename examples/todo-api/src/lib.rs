//! A todo REST API: the ferroboot features in one small application.
//!
//! * `todos::repo`: a repository trait, implemented on SQLite, bound with `App::factory`.
//! * `todos::service`: a component that gets the repository and a config section injected.
//! * `todos::routes`: axum handlers using `Inject<T>` and `Problem`.
//! * `CapacityHealth`: a custom health indicator shown in `/actuator/health`.

pub mod todos;

use ferroboot::prelude::*;

use todos::{CapacityHealth, SqlTodoRepo, TodoRepo, TodoService};

pub fn app() -> App {
    App::new()
        .plugin(WebPlugin)
        .plugin(ActuatorPlugin)
        .plugin(SqlitePlugin)
        .factory::<dyn TodoRepo>(|ctx| Ok(Arc::new(SqlTodoRepo::build(ctx)?)))
        .component::<TodoService>()
        .router(todos::router())
        .setup(|ctx| {
            ctx.add_to::<dyn HealthIndicator>(Arc::new(CapacityHealth(ctx.clone())));
            Ok(())
        })
}
