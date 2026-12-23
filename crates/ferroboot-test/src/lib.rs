//! Test support, the equivalent of `@SpringBootTest`, `MockMvc` and `@MockBean`.
//!
//! ```ignore
//! #[tokio::test]
//! async fn lists_todos() {
//!     let app = TestApp::start(todo_api::app().provide::<dyn TodoRepo>(Arc::new(FakeRepo::default())))
//!         .await
//!         .unwrap();
//!     let res = app.get("/todos").await;
//!     res.assert_status(StatusCode::OK);
//!     let todos: Vec<Todo> = res.json();
//! }
//! ```
//!
//! [`TestApp::start`] boots the whole application with the `test` profile (so
//! `config/app-test.toml` applies), on a random port, without the banner. Requests go
//! straight to the router, with no socket. Use [`TestApp::serve`] for a real server.

use std::sync::Arc;

use axum::body::{Body, Bytes};
use axum::http::{header, HeaderMap, Method, Request, StatusCode};
use axum::Router;
use ferroboot::web::{build_router, LocalAddr};
use ferroboot::{App, Booted, Context, Result};
use http_body_util::BodyExt;
use serde::de::DeserializeOwned;
use serde::Serialize;
use tower::ServiceExt;

#[cfg(feature = "containers")]
pub mod containers;

const TEST_OVERRIDES: &str = "logging.banner = false\nserver.port = 0\nserver.host = \"127.0.0.1\"\n";

/// An application booted for a test.
pub struct TestApp {
    booted: Booted,
    router: Router,
}

impl TestApp {
    /// Boots the app with the `test` profile.
    pub async fn start(app: App) -> Result<Self> {
        Self::start_with_profile(app, "test").await
    }

    pub async fn start_with_profile(app: App, profile: &str) -> Result<Self> {
        let booted = app.profile(profile).config_toml(TEST_OVERRIDES).build().await?;
        let router = build_router(booted.context())?;
        booted.context().readiness().set(true);
        Ok(Self { booted, router })
    }

    /// Boots the app and runs it on a random local port. Returns once the server accepts connections.
    pub async fn serve(app: App) -> Result<ServedApp> {
        let booted = app.profile("test").config_toml(TEST_OVERRIDES).build().await?;
        let ctx = booted.context().clone();
        let addr = ctx.require::<LocalAddr>()?.0;
        let handle = tokio::spawn(booted.run());
        while !ctx.readiness().is_ready() {
            tokio::task::yield_now().await;
        }
        Ok(ServedApp { base_url: format!("http://{addr}"), ctx, handle })
    }

    pub fn context(&self) -> &Context {
        self.booted.context()
    }

    /// A component from the container. Panics when it is missing.
    pub fn component<T: ?Sized + Send + Sync + 'static>(&self) -> Arc<T> {
        self.context().require::<T>().expect("component is registered")
    }

    pub async fn send(&self, request: Request<Body>) -> TestResponse {
        let response = self.router.clone().oneshot(request).await.expect("router is infallible");
        let status = response.status();
        let headers = response.headers().clone();
        let body = response.into_body().collect().await.expect("body can be read").to_bytes();
        TestResponse { status, headers, body }
    }

    pub async fn get(&self, path: &str) -> TestResponse {
        self.send(request(Method::GET, path, Body::empty(), None)).await
    }

    pub async fn delete(&self, path: &str) -> TestResponse {
        self.send(request(Method::DELETE, path, Body::empty(), None)).await
    }

    pub async fn post_json(&self, path: &str, body: &impl Serialize) -> TestResponse {
        self.send(json_request(Method::POST, path, body)).await
    }

    pub async fn put_json(&self, path: &str, body: &impl Serialize) -> TestResponse {
        self.send(json_request(Method::PUT, path, body)).await
    }

    pub async fn patch_json(&self, path: &str, body: &impl Serialize) -> TestResponse {
        self.send(json_request(Method::PATCH, path, body)).await
    }

    /// Runs shutdown hooks (closes pools, etc.).
    pub async fn shutdown(self) {
        self.booted.shutdown().await;
    }
}

fn request(method: Method, path: &str, body: Body, content_type: Option<&str>) -> Request<Body> {
    let mut builder = Request::builder().method(method).uri(path);
    if let Some(ct) = content_type {
        builder = builder.header(header::CONTENT_TYPE, ct);
    }
    builder.body(body).expect("valid request")
}

fn json_request(method: Method, path: &str, body: &impl Serialize) -> Request<Body> {
    let body = serde_json::to_vec(body).expect("body serializes");
    request(method, path, Body::from(body), Some("application/json"))
}

/// A response with its body already read.
#[derive(Debug, Clone)]
pub struct TestResponse {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Bytes,
}

impl TestResponse {
    /// Panics with the body when the status differs, so failures explain themselves.
    #[track_caller]
    pub fn assert_status(&self, expected: StatusCode) -> &Self {
        assert_eq!(self.status, expected, "unexpected status; body: {}", self.text());
        self
    }

    #[track_caller]
    pub fn json<T: DeserializeOwned>(&self) -> T {
        serde_json::from_slice(&self.body)
            .unwrap_or_else(|e| panic!("body is not the expected JSON ({e}): {}", self.text()))
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).and_then(|v| v.to_str().ok())
    }
}

/// An application running on a real socket.
pub struct ServedApp {
    pub base_url: String,
    pub ctx: Context,
    handle: tokio::task::JoinHandle<Result<()>>,
}

impl ServedApp {
    pub fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base_url)
    }

    /// Triggers a graceful shutdown and waits for it.
    pub async fn shutdown(self) -> Result<()> {
        self.ctx.shutdown_token().cancel();
        self.handle.await?
    }
}
