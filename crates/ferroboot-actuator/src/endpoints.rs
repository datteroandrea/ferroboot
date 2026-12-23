use std::time::Duration;

use axum::extract::{OriginalUri, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use ferroboot_core::health::{Health, HealthIndicator, Status};
use ferroboot_core::Context;
use metrics_exporter_prometheus::PrometheusHandle;
use serde_json::{json, Map, Value};

use crate::ActuatorConfig;

fn config(ctx: &Context) -> std::sync::Arc<ActuatorConfig> {
    ctx.require::<ActuatorConfig>().unwrap_or_default()
}

pub(crate) async fn index(State(ctx): State<Context>, OriginalUri(uri): OriginalUri) -> Json<Value> {
    let cfg = config(&ctx);
    let base = uri.path().trim_end_matches('/');
    let mut links = Map::new();
    links.insert("self".into(), json!({ "href": base }));
    for endpoint in ["health", "info", "metrics", "env", "components"] {
        if cfg.exposes(endpoint) {
            links.insert(endpoint.into(), json!({ "href": format!("{base}/{endpoint}") }));
        }
    }
    Json(json!({ "_links": links }))
}

pub(crate) async fn health(State(ctx): State<Context>) -> Response {
    let cfg = config(&ctx);
    let timeout = Duration::from_millis(cfg.health_timeout_ms);
    let indicators = ctx.collect::<dyn HealthIndicator>();
    let checks = futures::future::join_all(indicators.iter().map(|indicator| async move {
        let health = tokio::time::timeout(timeout, indicator.check())
            .await
            .unwrap_or_else(|_| Health::down(format!("timed out after {timeout:?}")));
        (indicator.name().to_owned(), health)
    }))
    .await;

    let up = checks.iter().all(|(_, h)| h.status == Status::Up);
    let status = if up { Status::Up } else { Status::Down };
    let mut body = json!({ "status": status });
    if cfg.show_details {
        let mut components = Map::new();
        components.insert("ping".into(), json!(Health::up()));
        for (name, health) in checks {
            components.insert(name, json!(health));
        }
        body["components"] = Value::Object(components);
    }
    let code = if up { StatusCode::OK } else { StatusCode::SERVICE_UNAVAILABLE };
    (code, Json(body)).into_response()
}

pub(crate) async fn liveness() -> Json<Value> {
    Json(json!({ "status": Status::Up }))
}

pub(crate) async fn readiness(State(ctx): State<Context>) -> Response {
    if ctx.readiness().is_ready() {
        (StatusCode::OK, Json(json!({ "status": Status::Up }))).into_response()
    } else {
        (StatusCode::SERVICE_UNAVAILABLE, Json(json!({ "status": Status::Down }))).into_response()
    }
}

pub(crate) async fn info(State(ctx): State<Context>) -> Json<Value> {
    let config = ctx.config();
    let mut body = match config.get::<Value>("info") {
        Ok(Value::Object(map)) => map,
        _ => Map::new(),
    };
    body.insert(
        "app".into(),
        json!({
            "name": config.get_or("app.name", "application".to_owned()).unwrap_or_default(),
            "version": config.get_or("app.version", Value::Null).unwrap_or(Value::Null),
            "profile": config.profile(),
        }),
    );
    body.insert("ferroboot".into(), json!({ "version": env!("CARGO_PKG_VERSION") }));
    Json(Value::Object(body))
}

pub(crate) async fn metrics(State(ctx): State<Context>) -> Response {
    match ctx.require::<PrometheusHandle>() {
        Ok(handle) => ([(header::CONTENT_TYPE, "text/plain; version=0.0.4; charset=utf-8")], handle.render())
            .into_response(),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

pub(crate) async fn env(State(ctx): State<Context>) -> Json<Value> {
    Json(json!({
        "activeProfile": ctx.config().profile(),
        "properties": mask(ctx.config().to_json(), false),
    }))
}

pub(crate) async fn components(State(ctx): State<Context>) -> Json<Value> {
    Json(json!({ "components": ctx.component_names() }))
}

const SENSITIVE: &[&str] = &["password", "secret", "token", "key", "credential", "private"];

/// Masks values under sensitive-looking keys, and passwords inside URLs.
pub(crate) fn mask(value: Value, sensitive: bool) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(k, v)| {
                    let lower = k.to_lowercase();
                    let s = sensitive || SENSITIVE.iter().any(|w| lower.contains(w));
                    (k, mask(v, s))
                })
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.into_iter().map(|v| mask(v, sensitive)).collect()),
        _ if sensitive => Value::String("******".into()),
        Value::String(s) => Value::String(mask_url_password(&s)),
        other => other,
    }
}

fn mask_url_password(s: &str) -> String {
    // scheme://user:password@host → scheme://user:******@host
    if let Some(scheme_end) = s.find("://") {
        let rest = &s[scheme_end + 3..];
        if let Some(at) = rest.find('@') {
            if let Some(colon) = rest[..at].find(':') {
                return format!("{}{}:******{}", &s[..scheme_end + 3], &rest[..colon], &rest[at..]);
            }
        }
    }
    s.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_secrets_and_url_passwords() {
        let masked = mask(
            json!({
                "database": { "url": "postgres://app:hunter2@db:5432/app", "max_connections": 5 },
                "auth": { "jwt_secret": "abc", "nested_token": { "a": "b" } },
            }),
            false,
        );
        assert_eq!(masked["database"]["url"], "postgres://app:******@db:5432/app");
        assert_eq!(masked["database"]["max_connections"], 5);
        assert_eq!(masked["auth"]["jwt_secret"], "******");
        assert_eq!(masked["auth"]["nested_token"]["a"], "******");
    }
}
