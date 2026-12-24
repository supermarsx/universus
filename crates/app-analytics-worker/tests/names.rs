//! The setting of before still works, and two different ones stop the program.

use std::process::Command;

fn said(settings: &[(&str, &str)]) -> (bool, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_app-analytics-worker"));
    for name in ["MESSAGE_BROKER_URL", "RABBITMQ_URL", "DATABASE_URL"] {
        command.env_remove(name);
    }
    let output = command.envs(settings.iter().copied()).output().unwrap();
    let text = [output.stdout, output.stderr].concat();
    (
        output.status.success(),
        String::from_utf8_lossy(&text).into_owned(),
    )
}

#[test]
fn the_name_of_before_warns_and_a_contradiction_stops() {
    let (old, new) = ("amqp://u:hunter2@one", "amqp://u:hunter3@two");
    // Nothing to do is a success, so these three show that the address was read:
    // the program goes on and misses its database.
    let (is_fine, text) = said(&[]);
    assert!(is_fine, "{text}");
    let (is_fine, text) = said(&[("MESSAGE_BROKER_URL", new)]);
    assert!(!is_fine && !text.contains("RABBITMQ_URL"), "{text}");
    let (is_fine, text) = said(&[("RABBITMQ_URL", old)]);
    assert!(!is_fine && text.contains("is now called"), "{text}");
    assert!(text.contains("DATABASE_URL"), "{text}");

    let (is_fine, text) = said(&[("RABBITMQ_URL", old), ("MESSAGE_BROKER_URL", new)]);
    assert!(!is_fine && text.contains("both set and differ"), "{text}");
    assert!(!text.contains("hunter"), "{text}");
}
