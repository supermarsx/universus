//! The worker is told to stop while the bot API plays (WRK-005).
#![cfg(unix)] // the signal exists nowhere else

use std::time::Duration;

use platform_testkit::{Program, Upstream};
use tokio::time::sleep;

async fn playing() -> (Upstream, Program) {
    // More bots wait, so without the signal it would ask again at once.
    let api =
        Upstream::start(r#"{"success":true,"data":{"processedCount":3,"remaining":9}}"#).await;
    api.hold("process-all");
    let program = Program::start(
        env!("CARGO_BIN_EXE_app-bot-worker"),
        &[
            ("BOT_API_URL", &api.url),
            ("BOT_WORKER_SERVICE_TOKEN", "for-the-test"),
        ],
    );
    api.somebody_waits().await;
    (api, program)
}

#[tokio::test(flavor = "multi_thread")]
async fn wrk_005_the_turns_under_way_are_finished_and_no_others_begun() {
    let (api, mut program) = playing().await;
    program.tell_to_stop();
    sleep(Duration::from_secs(2)).await;
    assert!(program.runs(), "it left its work");
    api.release();
    program.ends_within(Duration::from_secs(3)).await;
    let log = program.log();
    assert_eq!(log.matches("processing cycle started").count(), 1, "{log}");
    assert_eq!(
        log.matches("processing cycle completed").count(),
        1,
        "{log}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn wrk_005_an_api_that_does_not_answer_holds_it_up_for_ten_seconds() {
    let (_api, mut program) = playing().await;
    program.tell_to_stop();
    program.ends_within(Duration::from_secs(12)).await;
}
