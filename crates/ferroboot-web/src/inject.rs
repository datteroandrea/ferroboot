use std::ops::Deref;
use std::sync::Arc;

use axum::extract::{FromRef, FromRequestParts};
use axum::http::request::Parts;
use ferroboot_core::Context;

use crate::Problem;

/// Extracts a component from the application context, the handler-side counterpart of
/// `#[inject]`:
///
/// ```ignore
/// async fn list(Inject(todos): Inject<TodoService>) -> Json<Vec<Todo>> { ... }
/// async fn find(todos: Inject<dyn TodoRepo>) -> ... { todos.find(1).await }
/// ```
pub struct Inject<T: ?Sized>(pub Arc<T>);

impl<T: ?Sized> Deref for Inject<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T: ?Sized> Clone for Inject<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<S, T> FromRequestParts<S> for Inject<T>
where
    T: ?Sized + Send + Sync + 'static,
    Context: FromRef<S>,
    S: Send + Sync,
{
    type Rejection = Problem;

    async fn from_request_parts(_parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        Context::from_ref(state).require::<T>().map(Inject).map_err(Problem::from)
    }
}
