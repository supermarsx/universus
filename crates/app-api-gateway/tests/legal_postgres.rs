//! Operator disclosures are readable before sign-in and controlled by global settings.
#[path = "support/signed_in.rs"]
mod signed_in;

use axum::{
    body::Body,
    http::{Request, StatusCode},
    Router,
};
use hyper::body::to_bytes;
use platform_db::SettingChangeError;
use platform_testkit::TestDatabase;
use serde_json::Value;
use tower::ServiceExt;

async fn get(app: &Router, path: &str) -> Value {
    let response = app
        .clone()
        .oneshot(Request::get(path).body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let mut body: Value =
        serde_json::from_slice(&to_bytes(response.into_body()).await.unwrap()).unwrap();
    assert_eq!(body["success"], true);
    body["data"].take()
}

#[tokio::test]
async fn disclosures_are_allowlisted_and_https_links_can_be_reset() {
    let db = TestDatabase::create().await;
    let app = signed_in::router(&db);
    let database = db.database();
    let path = "/api/auth/legal";
    let defaults = get(&app, path).await;
    let terms = get(&app, "/api/auth/options").await;
    assert_eq!(defaults.as_object().unwrap().len(), 24);
    for url in ["termsUrl", "privacyUrl"] {
        assert_eq!(defaults[url], terms["terms"][url]);
    }
    assert_eq!(defaults["operator"], "");
    let actor = signed_in::sign_in(&db, "Editor", "player").await;
    let note = Some("Publish operator contact details");
    for (key, value) in [
        ("legal.operator", "Example & Company"),
        (
            "legal.footer_links",
            "Support | https://example.test/support",
        ),
        ("legal.complaints_url", ""),
        ("legal.adr", "Contact the office for mediation."),
        ("legal.returns_url", "https://legal.example.test/returns"),
        ("legal.terms_url", "https://legal.example.test/terms?v=2"),
        ("legal.privacy_url", "https://legal.example.test/privacy"),
    ] {
        database
            .set_setting(key, value, actor.id, note)
            .await
            .unwrap();
    }
    for key in [
        "legal.returns_url",
        "legal.terms_url",
        "legal.privacy_url",
        "legal.complaints_url",
        "legal.footer_links",
    ] {
        for bad in [
            "http://example.test/",
            "//example.test/",
            "javascript:alert(1)",
            "https://user@example.test/",
            "https://example.test/a b",
        ] {
            assert!(matches!(
                database.set_setting(key, bad, actor.id, note).await,
                Err(SettingChangeError::Invalid(_))
            ));
        }
    }
    db.client().await.batch_execute(
        "INSERT INTO config_parameters(category_id,parameter_key,parameter_name,data_type,current_value,default_value,is_public)
         SELECT category_id,'legal.future','Not published','string','hidden','',FALSE FROM config_categories WHERE category_name='legal';
         UPDATE config_parameters SET is_secret=TRUE,current_value='hidden' WHERE parameter_key='legal.phone';"
    ).await.unwrap();
    let shown = get(&app, path).await;
    assert_eq!(shown.as_object().unwrap().len(), 24);
    assert_eq!(shown["complaintsUrl"], "");
    assert_eq!(
        shown["footerLinks"],
        "Support | https://example.test/support"
    );
    assert_eq!(shown["operator"], "Example & Company");
    assert_eq!(shown["adr"], "Contact the office for mediation.");
    assert_eq!(shown["termsUrl"], "https://legal.example.test/terms?v=2");
    assert_eq!(shown["privacyUrl"], "https://legal.example.test/privacy");
    assert!(!shown.to_string().contains("hidden"));
    for (key, field, url, local) in [
        (
            "legal.returns_text",
            "returnsText",
            "returnsUrl",
            "/returns",
        ),
        ("legal.terms_text", "termsText", "termsUrl", "/terms"),
        (
            "legal.privacy_text",
            "privacyText",
            "privacyUrl",
            "/privacy-policy",
        ),
    ] {
        assert_eq!(defaults[field], "");
        let document = format!("Title\r\n\r\n{}\n<script>", "é".repeat(4_000));
        database
            .set_setting(key, &document, actor.id, note)
            .await
            .unwrap();
        let published = get(&app, path).await;
        assert_eq!(published[url], local);
        assert_eq!(published[field], document.replace("\r\n", "\n"));
        for bad in ["bad\u{7}control", &"x".repeat(50_001)] {
            assert!(matches!(
                database.set_setting(key, bad, actor.id, note).await,
                Err(SettingChangeError::Invalid(_))
            ));
        }
        database.reset_setting(key, actor.id, note).await.unwrap();
        assert_eq!(get(&app, path).await[url], shown[url]);
    }
    database
        .reset_setting("legal.terms_url", actor.id, note)
        .await
        .unwrap();
    db.client().await.batch_execute("UPDATE config_parameters SET current_value='javascript:invalid' WHERE parameter_key='legal.privacy_url'").await.unwrap();
    let reset = get(&app, path).await;
    assert_eq!(reset["termsUrl"], defaults["termsUrl"]);
    assert_eq!(reset["privacyUrl"], defaults["privacyUrl"]);
    assert!(!database
        .universe_settings(1)
        .await
        .unwrap()
        .iter()
        .any(|row| row.category == "legal"));
}
