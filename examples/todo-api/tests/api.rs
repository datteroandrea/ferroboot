use std::sync::Arc;

use ferroboot::prelude::{async_trait, Result};
use ferroboot::serde_json::{json, Value};
use ferroboot::web::axum::http::StatusCode;
use ferroboot_test::TestApp;
use todo_api::todos::{NewTodo, Todo, TodoRepo, UpdateTodo};

async fn start() -> TestApp {
    TestApp::start(todo_api::app()).await.expect("application starts")
}

#[tokio::test]
async fn crud_round_trip() {
    let app = start().await;

    let res = app.post_json("/todos", &NewTodo { title: "  write docs  ".into() }).await;
    res.assert_status(StatusCode::CREATED);
    let created: Todo = res.json();
    assert_eq!(created.title, "write docs");
    assert!(!created.done);
    assert_eq!(res.header("location"), Some(format!("/todos/{}", created.id).as_str()));

    let res = app
        .patch_json(&format!("/todos/{}", created.id), &UpdateTodo { done: Some(true), ..Default::default() })
        .await;
    res.assert_status(StatusCode::OK);
    assert!(res.json::<Todo>().done);

    let list: Vec<Todo> = app.get("/todos").await.json();
    assert_eq!(list.len(), 1);

    app.delete(&format!("/todos/{}", created.id)).await.assert_status(StatusCode::NO_CONTENT);
    let res = app.get(&format!("/todos/{}", created.id)).await;
    res.assert_status(StatusCode::NOT_FOUND);
    assert_eq!(res.header("content-type"), Some("application/problem+json"));
    assert_eq!(res.json::<Value>()["status"], 404);

    app.shutdown().await;
}

#[tokio::test]
async fn validation_and_limits_are_problems() {
    let app = start().await;

    let res = app.post_json("/todos", &NewTodo { title: " ".into() }).await;
    res.assert_status(StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(res.json::<Value>()["field"], "title");

    // app-test.toml sets todos.max_items = 3.
    for i in 0..3 {
        app.post_json("/todos", &NewTodo { title: format!("item {i}") })
            .await
            .assert_status(StatusCode::CREATED);
    }
    app.post_json("/todos", &NewTodo { title: "one too many".into() })
        .await
        .assert_status(StatusCode::CONFLICT);
}

#[tokio::test]
async fn config_overrides_apply_per_test() {
    let app = TestApp::start(todo_api::app().config_toml("todos.max_items = 0")).await.unwrap();
    app.post_json("/todos", &NewTodo { title: "nope".into() }).await.assert_status(StatusCode::CONFLICT);
}

/// A repository that always fails, swapped in with `provide`, like `@MockBean`.
struct BrokenRepo;

#[async_trait]
impl TodoRepo for BrokenRepo {
    async fn list(&self) -> Result<Vec<Todo>> {
        Err(ferroboot::anyhow::anyhow!("disk on fire"))
    }
    async fn find(&self, _: i64) -> Result<Option<Todo>> {
        unimplemented!()
    }
    async fn create(&self, _: &str) -> Result<Todo> {
        unimplemented!()
    }
    async fn update(&self, _: i64, _: Option<&str>, _: Option<bool>) -> Result<Option<Todo>> {
        unimplemented!()
    }
    async fn delete(&self, _: i64) -> Result<bool> {
        unimplemented!()
    }
    async fn count(&self) -> Result<i64> {
        Err(ferroboot::anyhow::anyhow!("disk on fire"))
    }
}

#[tokio::test]
async fn provided_mock_replaces_the_real_repository() {
    let app = TestApp::start(todo_api::app().provide::<dyn TodoRepo>(Arc::new(BrokenRepo))).await.unwrap();

    let res = app.get("/todos").await;
    res.assert_status(StatusCode::INTERNAL_SERVER_ERROR);
    let body: Value = res.json();
    assert_eq!(body["detail"], "An unexpected error occurred.");
    assert!(!res.text().contains("disk on fire"), "internal errors must not leak");

    // The custom indicator now fails, so the whole application reports DOWN.
    let res = app.get("/actuator/health").await;
    res.assert_status(StatusCode::SERVICE_UNAVAILABLE);
    let health: Value = res.json();
    assert_eq!(health["components"]["todos"]["status"], "DOWN");
    assert_eq!(health["components"]["db"]["status"], "UP");
}

#[tokio::test]
async fn actuator_endpoints() {
    let app = start().await;

    let health: Value = app.get("/actuator/health").await.assert_status(StatusCode::OK).json();
    assert_eq!(health["status"], "UP");
    assert_eq!(health["components"]["todos"], json!({ "status": "UP", "details": { "count": 0, "max": 3 } }));

    app.get("/actuator/health/readiness").await.assert_status(StatusCode::OK);

    let info: Value = app.get("/actuator/info").await.json();
    assert_eq!(info["app"]["name"], "todo-api");
    assert_eq!(info["app"]["profile"], "test");
    assert_eq!(info["description"], "A todo REST API built with ferroboot");

    app.get("/todos").await.assert_status(StatusCode::OK);
    let metrics = app.get("/actuator/metrics").await.assert_status(StatusCode::OK).text();
    assert!(metrics.contains("http_server_requests_total"), "{metrics}");
    assert!(metrics.contains("uri=\"/todos\""), "{metrics}");

    let env: Value = app.get("/actuator/env").await.json();
    assert_eq!(env["activeProfile"], "test");

    let components: Value = app.get("/actuator/components").await.json();
    assert!(components["components"].to_string().contains("TodoService"));
}

#[tokio::test]
async fn unknown_routes_are_problems_and_requests_get_an_id() {
    let app = start().await;
    let res = app.get("/nope").await;
    res.assert_status(StatusCode::NOT_FOUND);
    assert_eq!(res.header("content-type"), Some("application/problem+json"));
    assert!(res.header("x-request-id").is_some());
}

#[tokio::test]
async fn serves_on_a_real_socket_and_shuts_down_gracefully() {
    let served = TestApp::serve(todo_api::app()).await.unwrap();
    let addr = served.base_url.trim_start_matches("http://").to_owned();

    // A bare HTTP/1.1 request, to avoid pulling an HTTP client into the example.
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = tokio::net::TcpStream::connect(&addr).await.unwrap();
    stream
        .write_all(b"GET /actuator/health/liveness HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).await.unwrap();
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");

    served.shutdown().await.unwrap();
}
