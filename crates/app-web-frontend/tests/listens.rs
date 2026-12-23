//! A service that a test or a developer starts is for this machine only, its port
//! for metrics too. The other services are checked where they are told to stop
//! (`stop` and `stop_postgres`), which is on Unix.

use platform_testkit::{free_port, Program, Upstream};

#[tokio::test(flavor = "multi_thread")]
async fn nobody_else_reaches_a_service_outside_of_a_container() {
    let gateway = Upstream::start(r#"{"success":true}"#).await;
    let (port, metrics) = (free_port(), free_port());
    let mut program = Program::start(
        env!("CARGO_BIN_EXE_app-web-frontend"),
        &[
            ("PORT", &port.to_string()),
            ("METRICS_PORT", &metrics.to_string()),
            ("API_GATEWAY_URL", &gateway.url),
            ("REALTIME_GATEWAY_URL", &gateway.url),
        ],
    );
    program.listens(port).await;
    program.listens(metrics).await;
    program.is_only_for_this_machine();
}
