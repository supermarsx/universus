//! The three clients against the servers of docker-compose.tls.yml. Started by
//! `scripts/test/tls-stack.sh`, which makes the servers and the certificates.
#![cfg(all(feature = "redis", feature = "amqp"))]

fn setting(name: &str) -> String {
    std::env::var(name)
        .unwrap_or_else(|_| panic!("run scripts/test/tls-stack.sh, which sets {name}"))
}

async fn postgres(url: &str) -> Result<bool, String> {
    let target = platform_tls::postgres(url)?;
    let tls = target.tls.ok_or("the address asks for no TLS")?;
    let (client, connection) = target
        .config
        .connect(tls)
        .await
        .map_err(|error| format!("{error:?}"))?;
    let connection = tokio::spawn(connection);
    let encrypted = client
        .query_one(
            "SELECT ssl FROM pg_stat_ssl WHERE pid = pg_backend_pid()",
            &[],
        )
        .await
        .map_err(|error| error.to_string())?
        .get(0);
    connection.abort();
    Ok(encrypted)
}

async fn redis(url: &str) -> Result<bool, String> {
    let mut connection = platform_tls::redis_client(url)?
        .get_multiplexed_async_connection()
        .await
        .map_err(|error| format!("{error:?}"))?;
    let answer: String = redis::cmd("PING")
        .query_async(&mut connection)
        .await
        .map_err(|error| error.to_string())?;
    Ok(answer == "PONG")
}

async fn broker(url: &str) -> Result<bool, String> {
    let connection = lapin::Connection::connect_with_config(
        url,
        lapin::ConnectionProperties::default(),
        platform_tls::amqp_config()?,
        lapin::runtime::default_runtime().map_err(|error| error.to_string())?,
    )
    .await
    .map_err(|error| format!("{error:?}"))?;
    let is_open = connection.create_channel().await.is_ok();
    Ok(is_open)
}

fn trust(authority: &str) {
    for name in [
        "DATABASE_CA_FILE",
        "CACHE_CA_FILE",
        "MESSAGE_BROKER_CA_FILE",
    ] {
        std::env::set_var(name, authority);
    }
}

#[tokio::test]
#[ignore = "needs the servers that scripts/test/tls-stack.sh starts"]
async fn the_real_servers_are_reached_only_with_the_right_certificate() {
    let (right, wrong) = (setting("TLS_STACK_CA"), setting("TLS_STACK_WRONG_CA"));
    let urls = [
        setting("TLS_STACK_DATABASE_URL"),
        setting("TLS_STACK_CACHE_URL"),
        setting("TLS_STACK_BROKER_URL"),
    ];
    trust(&right);
    assert_eq!(postgres(&urls[0]).await, Ok(true));
    assert_eq!(redis(&urls[1]).await, Ok(true));
    assert_eq!(broker(&urls[2]).await, Ok(true));

    // The right authority, but a name that is not in the certificate.
    let elsewhere = urls.clone().map(|url| {
        url.replace("@localhost", "@127.0.0.1")
            .replace("//localhost", "//127.0.0.1")
    });
    // And a stranger's authority with the right name.
    for (authority, urls) in [(&right, &elsewhere), (&wrong, &urls)] {
        trust(authority);
        for (server, refusal) in [
            ("PostgreSQL", postgres(&urls[0]).await),
            ("cache", redis(&urls[1]).await),
            ("message broker", broker(&urls[2]).await),
        ] {
            let refusal = refusal.expect_err(server);
            // The client of the cache tries every address of a name and reports the last,
            // so for "localhost" it may name the one where nobody listens. That
            // the certificate was the reason shows below: only that changes.
            let is_named = refusal.to_lowercase().contains("certificate");
            assert!(is_named || server == "cache", "{server}: {refusal}");
            println!(
                "{server} refused: {}",
                refusal.chars().take(140).collect::<String>()
            );
        }
        trust(&right);
        let good = [
            setting("TLS_STACK_DATABASE_URL"),
            setting("TLS_STACK_CACHE_URL"),
            setting("TLS_STACK_BROKER_URL"),
        ];
        assert_eq!(postgres(&good[0]).await, Ok(true));
        assert_eq!(redis(&good[1]).await, Ok(true));
        assert_eq!(broker(&good[2]).await, Ok(true));
    }
}
