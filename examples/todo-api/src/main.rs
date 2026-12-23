#[tokio::main]
async fn main() -> ferroboot::Result<()> {
    todo_api::app().run().await
}
