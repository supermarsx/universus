//! Signing up and in over HTTP, as the pages do it.

use std::future::Future;

use serde_json::{json, Value};

/// The body of `POST /api/auth/register`. Tests build it here only, so that a
/// new required field changes one place.
pub fn sign_up_body(username: &str, email: &str, password: &str) -> Value {
    json!({
        "username": username,
        "email": email,
        "password": password,
        "acceptTerms": true,
        "confirmAge": true,
    })
}

/// Sends a form, and when the answer asks for a challenge, solves it and sends
/// the form again. `send` returns the status and the body of the answer.
pub async fn solving_challenges<S, F, Fut>(mut body: Value, mut send: F) -> (S, Value)
where
    F: FnMut(Value) -> Fut,
    Fut: Future<Output = (S, Value)>,
{
    // More than one round only if other requests fail at the same time.
    for _ in 0..20 {
        let (status, answer) = send(body.clone()).await;
        if answer["code"] != "challenge_required" {
            return (status, answer);
        }
        let challenge = answer["challenge"].clone();
        let solved = tokio::task::spawn_blocking(move || solve_challenge(&challenge));
        body["challenge"] = solved.await.expect("challenge solver");
    }
    panic!("the server keeps asking for challenges");
}

/// The proof of work a page does; send it as `challenge`.
pub fn solve_challenge(challenge: &Value) -> Value {
    let token = challenge["token"].as_str().expect("challenge token");
    let bits = challenge["difficulty"].as_u64().expect("difficulty") as u32;
    // `ring` is fast without optimization as well.
    let mut start = ring::digest::Context::new(&ring::digest::SHA256);
    start.update(format!("{token}:").as_bytes());
    let nonce = (0_u64..)
        .map(|number| number.to_string())
        .find(|nonce| {
            let mut work = start.clone();
            work.update(nonce.as_bytes());
            let digest = work.finish();
            let head = u32::from_be_bytes(digest.as_ref()[..4].try_into().expect("four bytes"));
            head.leading_zeros() >= bits
        })
        .expect("a solution");
    json!({ "token": token, "nonce": nonce })
}

/// The player has opened the link in the email: they may trade and write.
pub async fn verify_address(client: &tokio_postgres::Client, user_id: i32) {
    let changed = client
        .execute(
            "UPDATE users SET email_verified = TRUE WHERE id = $1",
            &[&user_id],
        )
        .await
        .expect("verify an address");
    assert_eq!(changed, 1, "no account {user_id}");
}
