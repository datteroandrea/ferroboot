use ferroboot::db::sqlx::SqlitePool;
use ferroboot::prelude::*;
use ferroboot::web::axum::http::header;
use ferroboot::web::axum::response::IntoResponse;
use serde::{Deserialize, Serialize};

// ----- model ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, sqlx::FromRow)]
pub struct Todo {
    pub id: i64,
    pub title: String,
    pub done: bool,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct NewTodo {
    pub title: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct UpdateTodo {
    pub title: Option<String>,
    pub done: Option<bool>,
}

// ----- repository ----------------------------------------------------------------------

/// Storage for todos. The application binds it to [`SqlTodoRepo`]; tests can provide a fake.
#[async_trait]
pub trait TodoRepo: Send + Sync {
    async fn list(&self) -> Result<Vec<Todo>>;
    async fn find(&self, id: i64) -> Result<Option<Todo>>;
    async fn create(&self, title: &str) -> Result<Todo>;
    async fn update(&self, id: i64, title: Option<&str>, done: Option<bool>) -> Result<Option<Todo>>;
    async fn delete(&self, id: i64) -> Result<bool>;
    async fn count(&self) -> Result<i64>;
}

#[derive(Component)]
pub struct SqlTodoRepo {
    #[inject]
    pool: Arc<SqlitePool>,
}

#[async_trait]
impl TodoRepo for SqlTodoRepo {
    async fn list(&self) -> Result<Vec<Todo>> {
        Ok(sqlx::query_as("SELECT id, title, done FROM todos ORDER BY id").fetch_all(&*self.pool).await?)
    }

    async fn find(&self, id: i64) -> Result<Option<Todo>> {
        Ok(sqlx::query_as("SELECT id, title, done FROM todos WHERE id = ?")
            .bind(id)
            .fetch_optional(&*self.pool)
            .await?)
    }

    async fn create(&self, title: &str) -> Result<Todo> {
        Ok(sqlx::query_as("INSERT INTO todos (title) VALUES (?) RETURNING id, title, done")
            .bind(title)
            .fetch_one(&*self.pool)
            .await?)
    }

    async fn update(&self, id: i64, title: Option<&str>, done: Option<bool>) -> Result<Option<Todo>> {
        Ok(sqlx::query_as(
            "UPDATE todos SET title = COALESCE(?, title), done = COALESCE(?, done) \
             WHERE id = ? RETURNING id, title, done",
        )
        .bind(title)
        .bind(done)
        .bind(id)
        .fetch_optional(&*self.pool)
        .await?)
    }

    async fn delete(&self, id: i64) -> Result<bool> {
        let result = sqlx::query("DELETE FROM todos WHERE id = ?").bind(id).execute(&*self.pool).await?;
        Ok(result.rows_affected() > 0)
    }

    async fn count(&self) -> Result<i64> {
        Ok(sqlx::query_scalar("SELECT COUNT(*) FROM todos").fetch_one(&*self.pool).await?)
    }
}

// ----- service -------------------------------------------------------------------------

/// The `[todos]` configuration section.
#[derive(Debug, Deserialize, ConfigSection)]
#[config(prefix = "todos")]
#[serde(default)]
pub struct TodoSettings {
    pub max_items: i64,
    pub max_title_len: usize,
}

impl Default for TodoSettings {
    fn default() -> Self {
        Self { max_items: 100, max_title_len: 200 }
    }
}

/// Business rules. The repository and the settings are injected.
#[derive(Component)]
pub struct TodoService {
    #[inject]
    repo: Arc<dyn TodoRepo>,
    #[config]
    settings: TodoSettings,
}

impl TodoService {
    pub async fn list(&self) -> Result<Vec<Todo>> {
        self.repo.list().await
    }

    pub async fn find(&self, id: i64) -> Result<Todo, Problem> {
        self.repo.find(id).await?.ok_or_else(|| not_found(id))
    }

    pub async fn create(&self, new: NewTodo) -> Result<Todo, Problem> {
        let title = self.validate_title(&new.title)?;
        if self.repo.count().await? >= self.settings.max_items {
            return Err(Problem::conflict(format!(
                "The list is full: it already holds {} todos.",
                self.settings.max_items
            )));
        }
        Ok(self.repo.create(title).await?)
    }

    pub async fn update(&self, id: i64, change: UpdateTodo) -> Result<Todo, Problem> {
        let title = change.title.as_deref().map(|t| self.validate_title(t)).transpose()?;
        self.repo.update(id, title, change.done).await?.ok_or_else(|| not_found(id))
    }

    pub async fn delete(&self, id: i64) -> Result<(), Problem> {
        if self.repo.delete(id).await? {
            Ok(())
        } else {
            Err(not_found(id))
        }
    }

    pub async fn usage(&self) -> Result<(i64, i64)> {
        Ok((self.repo.count().await?, self.settings.max_items))
    }

    fn validate_title<'a>(&self, title: &'a str) -> Result<&'a str, Problem> {
        let title = title.trim();
        if title.is_empty() {
            return Err(Problem::unprocessable("The title must not be empty.").with("field", "title"));
        }
        if title.chars().count() > self.settings.max_title_len {
            return Err(Problem::unprocessable(format!(
                "The title must be at most {} characters long.",
                self.settings.max_title_len
            ))
            .with("field", "title"));
        }
        Ok(title)
    }
}

fn not_found(id: i64) -> Problem {
    Problem::not_found(format!("There is no todo with id {id}.")).instance(format!("/todos/{id}"))
}

// ----- routes --------------------------------------------------------------------------

pub fn router() -> Router {
    Router::new()
        .route("/todos", get(list).post(create))
        .route("/todos/{id}", get(find).patch(update).delete(remove))
}

async fn list(todos: Inject<TodoService>) -> Result<Json<Vec<Todo>>, Problem> {
    Ok(Json(todos.list().await?))
}

async fn find(todos: Inject<TodoService>, Path(id): Path<i64>) -> Result<Json<Todo>, Problem> {
    Ok(Json(todos.find(id).await?))
}

async fn create(todos: Inject<TodoService>, Json(new): Json<NewTodo>) -> Result<impl IntoResponse, Problem> {
    let todo = todos.create(new).await?;
    let location = format!("/todos/{}", todo.id);
    Ok((StatusCode::CREATED, [(header::LOCATION, location)], Json(todo)))
}

async fn update(
    todos: Inject<TodoService>,
    Path(id): Path<i64>,
    Json(change): Json<UpdateTodo>,
) -> Result<Json<Todo>, Problem> {
    Ok(Json(todos.update(id, change).await?))
}

async fn remove(todos: Inject<TodoService>, Path(id): Path<i64>) -> Result<StatusCode, Problem> {
    todos.delete(id).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ----- health --------------------------------------------------------------------------

/// Reports how full the list is under `components.todos` in `/actuator/health`.
pub struct CapacityHealth(pub Context);

#[async_trait]
impl HealthIndicator for CapacityHealth {
    fn name(&self) -> &str {
        "todos"
    }

    async fn check(&self) -> Health {
        let usage = match self.0.require::<TodoService>() {
            Ok(service) => service.usage().await,
            Err(e) => Err(e),
        };
        match usage {
            Ok((count, max)) => {
                Health::up().with_details(ferroboot::serde_json::json!({ "count": count, "max": max }))
            }
            Err(e) => Health::down(e),
        }
    }
}
