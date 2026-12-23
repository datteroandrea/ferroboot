use std::time::Instant;

use axum::extract::{MatchedPath, Request};
use axum::middleware::Next;
use axum::response::Response;
use tracing::Span;

/// Records request count and latency, labelled by method, route template and status.
/// The route template (`/todos/{id}`) keeps label cardinality bounded.
pub(crate) async fn track_metrics(req: Request, next: Next) -> Response {
    let start = Instant::now();
    let uri = req
        .extensions()
        .get::<MatchedPath>()
        .map(|p| p.as_str().to_owned())
        .unwrap_or_else(|| "UNMATCHED".to_owned());
    let method = req.method().to_string();
    let response = next.run(req).await;
    let labels = [("method", method), ("uri", uri), ("status", response.status().as_u16().to_string())];
    metrics::counter!("http_server_requests_total", &labels).increment(1);
    metrics::histogram!("http_server_request_duration_seconds", &labels)
        .record(start.elapsed().as_secs_f64());
    response
}

/// A request span that carries the request ID, so every log line of a request has it.
pub(crate) fn make_span(req: &Request) -> Span {
    let request_id = req.headers().get("x-request-id").and_then(|v| v.to_str().ok()).unwrap_or("-");
    tracing::info_span!("request", method = %req.method(), uri = %req.uri(), request_id)
}
