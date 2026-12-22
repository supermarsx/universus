#[tokio::main]
async fn main() -> Result<(), String> {
    app_bot_api::serve().await
}
