use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use serde_json::{Map, Value};

/// An HTTP error rendered as `application/problem+json` (RFC 9457), the equivalent of
/// Spring's `ProblemDetail`.
///
/// Any error that converts into `anyhow::Error` converts into a `Problem` with status 500.
/// The error is logged, and its message is not sent to the client.
///
/// ```ignore
/// async fn find(Path(id): Path<i64>, todos: Inject<TodoService>) -> Result<Json<Todo>, Problem> {
///     todos.find(id).await?.map(Json).ok_or_else(|| Problem::not_found(format!("No todo with id {id}.")))
/// }
/// ```
#[derive(Debug, Clone)]
pub struct Problem(Box<ProblemDetails>);

/// The JSON body of a [`Problem`]. Boxed so that `Result<T, Problem>` stays small.
#[derive(Debug, Clone, Serialize)]
pub struct ProblemDetails {
    #[serde(rename = "type")]
    pub kind: String,
    pub title: String,
    pub status: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instance: Option<String>,
    #[serde(flatten)]
    pub extensions: Map<String, Value>,
}

impl Problem {
    pub fn new(status: StatusCode) -> Self {
        Self(Box::new(ProblemDetails {
            kind: "about:blank".into(),
            title: status.canonical_reason().unwrap_or("Error").into(),
            status: status.as_u16(),
            detail: None,
            instance: None,
            extensions: Map::new(),
        }))
    }

    pub fn bad_request(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST).detail(detail)
    }
    pub fn not_found(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND).detail(detail)
    }
    pub fn conflict(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::CONFLICT).detail(detail)
    }
    pub fn unprocessable(detail: impl Into<String>) -> Self {
        Self::new(StatusCode::UNPROCESSABLE_ENTITY).detail(detail)
    }
    pub fn internal() -> Self {
        Self::new(StatusCode::INTERNAL_SERVER_ERROR).detail("An unexpected error occurred.")
    }

    pub fn detail(mut self, detail: impl Into<String>) -> Self {
        self.0.detail = Some(detail.into());
        self
    }
    /// A URI that identifies the problem type.
    pub fn kind(mut self, kind: impl Into<String>) -> Self {
        self.0.kind = kind.into();
        self
    }
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.0.title = title.into();
        self
    }
    pub fn instance(mut self, instance: impl Into<String>) -> Self {
        self.0.instance = Some(instance.into());
        self
    }
    /// Adds an extension member, e.g. `.with("errors", json!([...]))`.
    pub fn with(mut self, key: impl Into<String>, value: impl Serialize) -> Self {
        self.0.extensions.insert(key.into(), serde_json::to_value(value).unwrap_or(Value::Null));
        self
    }

    pub fn details(&self) -> &ProblemDetails {
        &self.0
    }

    pub fn status(&self) -> StatusCode {
        StatusCode::from_u16(self.0.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR)
    }
}

impl IntoResponse for Problem {
    fn into_response(self) -> Response {
        let status = self.status();
        let body = serde_json::to_vec(&*self.0).unwrap_or_default();
        (status, [(header::CONTENT_TYPE, "application/problem+json")], body).into_response()
    }
}

impl<E: Into<anyhow::Error>> From<E> for Problem {
    fn from(err: E) -> Self {
        let err: anyhow::Error = err.into();
        tracing::error!(error = ?err, "request failed");
        Problem::internal()
    }
}
