//! One test process, one loopback model, no real provider or API key.
#[path = "support/signed_in.rs"]
mod signed_in;

use axum::{routing::post, Json, Router};
use platform_testkit::TestDatabase;
use serde_json::{json, Value};
use signed_in::{call, router, sign_in};

#[tokio::test]
async fn only_enabled_help_can_choose_a_private_guide_excerpt() {
    let (tx, mut rx) = tokio::sync::mpsc::channel(4);
    let server = axum::Server::bind(&([127, 0, 0, 1], 0).into());
    let endpoint = format!("http://{}/model", server.local_addr());
    let fake = Router::new().route("/model",post(move |Json(input): Json<Value>| async move {
        tx.send(input).await.unwrap();
        Json(json!({"choices":[{"finish_reason":"stop","message":{"content":r#"{"index":0}"#}}]}))
    }));
    for (name, value) in [
        ("PROVIDER", "generic"),
        ("ENDPOINT", endpoint.as_str()),
        ("MODEL", "test"),
        ("ALLOW_PRIVATE", "true"),
        ("API_KEY", ""),
        ("API_KEY_FILE", ""),
    ] {
        std::env::set_var(format!("HELPBOT_LLM_{name}"), value);
    }
    let handle = tokio::spawn(server.serve(fake.into_make_service()));
    let db = TestDatabase::create().await;
    let app = router(&db);
    let actor = sign_in(&db, "QuietReader", "player").await;
    let channels = "/api/chat/channels";
    let (_, before) = call(&app, "GET", channels, &actor, None).await;
    let help = before["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["kind"] == "help")
        .unwrap();
    assert!(help.get("helpBotMaxChars").is_none());
    let path = format!("{channels}/{}/helpbot", help["id"]);
    let question = "How do I upgrade the research laboratory?";
    let ask = || {
        call(
            &app,
            "POST",
            &path,
            &actor,
            Some(json!({"question":question,"locale":"en-US"})),
        )
    };
    assert_eq!(ask().await.0, 404);
    assert!(rx.try_recv().is_err());
    let sql = db.client().await;
    sql.batch_execute("UPDATE universes SET game_settings=game_settings||jsonb_build_object('gameplay.helpbot_enabled','true') WHERE id=1").await.unwrap();
    let (_, after) = call(&app, "GET", channels, &actor, None).await;
    for row in after["data"].as_array().unwrap() {
        assert_eq!(row["helpBotMaxChars"] == 350, row["kind"] == "help");
    }
    let (status, response) = ask().await;
    assert_eq!(status, 200, "{response}");
    let request = rx.try_recv().unwrap();
    assert!(!request.to_string().contains("QuietReader"));
    let content: Value =
        serde_json::from_str(request["messages"][1]["content"].as_str().unwrap()).unwrap();
    assert_eq!(content["question"], question);
    let data = &response["data"];
    assert_eq!(
        content["passages"][0],
        format!(
            "{} · {}",
            data["title"].as_str().unwrap(),
            data["answer"].as_str().unwrap()
        )
    );
    assert_eq!(ask().await.0, 429);
    assert!(rx.try_recv().is_err());
    assert_eq!(
        sql.query_one(
            "SELECT COUNT(*) FROM chat_messages WHERE user_id=$1",
            &[&actor.id]
        )
        .await
        .unwrap()
        .get::<_, i64>(0),
        0
    );
    handle.abort();
}
