use std::path::{Path, PathBuf};

fn repo_file(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join(name)
}

/// Read with LF line endings, which a Windows checkout may not have.
fn read_repo_file(name: &str) -> String {
    let path = repo_file(name);
    std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("read {}: {error}", path.display()))
        .replace("\r\n", "\n")
}

fn service_block(compose: &str, service: &str) -> String {
    let marker = format!("  {service}:");
    let mut block = String::new();
    let mut in_service = false;
    for line in compose.lines() {
        if line == marker {
            in_service = true;
            continue;
        }
        if in_service && (line.trim().is_empty() || line.starts_with("    ")) {
            block.push_str(line);
            block.push('\n');
        } else if in_service {
            break;
        }
    }
    assert!(in_service, "missing compose service {service}");
    block
}

/// Whether the service merges this shared block, alone or in a list.
fn inherits(block: &str, anchor: &str) -> bool {
    block.lines().any(|line| {
        line.trim_start().strip_prefix("<<:").is_some_and(|merged| {
            merged
                .split([' ', ',', '[', ']'])
                .any(|name| name.strip_prefix('*') == Some(anchor))
        })
    })
}

/// The keys of the payment providers stay with those who talk to them.
#[test]
fn only_three_services_get_the_keys_of_the_payment_providers() {
    let compose = read_repo_file("docker-compose.yml");
    let with_keys: Vec<_> = compose
        .lines()
        .filter_map(|line| line.strip_prefix("  ")?.strip_suffix(':'))
        .filter(|name| !name.starts_with(' ') && name.starts_with("rust-"))
        .filter(|name| inherits(&service_block(&compose, name), "payments-environment"))
        .collect();
    assert_eq!(
        with_keys,
        [
            "rust-api-gateway",
            "rust-admin-api",
            "rust-scheduler-worker"
        ]
    );
    let secrets = |text: &str| text.matches("STRIPE_SECRET_KEY: ").count();
    assert_eq!(secrets(&compose), 1, "nowhere outside the shared block");
}

#[test]
fn compose_separates_the_only_signer_from_audience_bound_verifiers() {
    let compose = read_repo_file("docker-compose.yml");

    assert!(
        compose.contains("x-runtime-environment: &runtime-environment")
            && compose.contains("UNIVERSUS_ENV: production"),
        "compose must activate production auth validation"
    );
    assert!(
        compose.contains("x-auth-verifier-environment: &auth-verifier-environment")
            && compose.contains("AUTH_ALLOW_LEGACY_HS256: \"false\"")
            && compose.contains("AUTH_JWT_VERIFICATION_KEYS: ${AUTH_JWT_VERIFICATION_KEYS:?"),
        "production verifiers must use the fail-closed public-key contract"
    );
    assert!(
        !compose
            .lines()
            .any(|line| line.trim_start().starts_with("JWT_SECRET:")),
        "production compose must not distribute a symmetric signing secret"
    );

    let verifier_services = [
        ("rust-api-gateway", "app-api-gateway"),
        ("rust-web-frontend", "app-web-frontend"),
        ("rust-admin-api", "app-admin-api"),
        ("rust-admin-web", "app-admin-web"),
        ("rust-bot-api", "app-bot-api"),
        ("rust-realtime-gateway", "app-realtime-gateway"),
        ("rust-email-worker", "app-email-worker"),
        ("rust-sms-api", "app-sms-api"),
        ("rust-privacy-worker", "app-privacy-worker"),
    ];
    for (service, audience) in verifier_services {
        let block = service_block(&compose, service);
        assert!(
            inherits(&block, "auth-verifier-environment"),
            "{service} must inherit public verification keys"
        );
        assert!(
            block.contains(&format!("AUTH_EXPECTED_AUDIENCE: {audience}")),
            "{service} must reject tokens for other services"
        );
    }

    let gateway = service_block(&compose, "rust-api-gateway");
    for required in [
        "AUTH_TOKEN_ISSUER: \"true\"",
        "AUTH_TOKEN_AUDIENCES: app-api-gateway,app-web-frontend,app-bot-api,app-realtime-gateway,app-privacy-worker\n",
        "AUTH_STAFF_TOKEN_AUDIENCES: app-api-gateway,app-admin-api,app-admin-web,app-bot-api\n",
        "AUTH_JWT_SIGNING_KEY_ID: ${AUTH_JWT_SIGNING_KEY_ID:?",
        "AUTH_JWT_PRIVATE_KEY_BASE64: ${AUTH_JWT_PRIVATE_KEY_BASE64:?",
    ] {
        assert!(gateway.contains(required), "gateway issuer missing {required}");
    }

    for verifier in [
        "rust-web-frontend",
        "rust-admin-api",
        "rust-admin-web",
        "rust-bot-api",
        "rust-realtime-gateway",
        "rust-email-worker",
        "rust-sms-api",
        "rust-privacy-worker",
    ] {
        let block = service_block(&compose, verifier);
        assert!(
            !block.contains("AUTH_TOKEN_ISSUER")
                && !block.contains("AUTH_JWT_SIGNING_KEY_ID")
                && !block.contains("AUTH_JWT_PRIVATE_KEY_BASE64"),
            "{verifier} must never receive private signing capability"
        );
    }

    assert_eq!(
        compose
            .lines()
            .filter(|line| {
                line.trim_start()
                    .starts_with("AUTH_JWT_PRIVATE_KEY_BASE64:")
            })
            .count(),
        1,
        "exactly one service may receive private signing material"
    );
}

#[test]
fn compose_provisions_distinct_least_privilege_worker_credentials() {
    let compose = read_repo_file("docker-compose.yml");

    let bot = service_block(&compose, "rust-bot-worker");
    assert!(
        bot.contains("BOT_WORKER_SERVICE_TOKEN: ${BOT_WORKER_SERVICE_TOKEN:?")
            && bot.contains("PLATFORM_EVENTS_SERVICE_TOKEN: ${BOT_WORKER_REALTIME_PUBLISH_TOKEN:?"),
        "bot processing and realtime publishing need separate audience-bound credentials"
    );

    for (service, token_name) in [
        ("rust-api-gateway", "API_GATEWAY_REALTIME_PUBLISH_TOKEN"),
        (
            "rust-analytics-worker",
            "ANALYTICS_WORKER_REALTIME_PUBLISH_TOKEN",
        ),
        (
            "rust-notifications-worker",
            "NOTIFICATIONS_WORKER_REALTIME_PUBLISH_TOKEN",
        ),
        ("rust-chat-worker", "CHAT_WORKER_REALTIME_PUBLISH_TOKEN"),
        (
            "rust-scheduler-worker",
            "SCHEDULER_WORKER_REALTIME_PUBLISH_TOKEN",
        ),
        (
            "rust-sharding-worker",
            "SHARDING_WORKER_REALTIME_PUBLISH_TOKEN",
        ),
    ] {
        let block = service_block(&compose, service);
        assert!(
            block.contains(&format!("PLATFORM_EVENTS_SERVICE_TOKEN: ${{{token_name}:?")),
            "{service} must use its own realtime.publish credential"
        );
    }

    let realtime = service_block(&compose, "rust-realtime-gateway");
    assert!(
        realtime.contains("CACHE_URL: redis://cache:6379")
            && realtime.contains("cache:\n        condition: service_healthy")
            && realtime.contains("REALTIME_ALLOWED_ORIGINS: ${REALTIME_ALLOWED_ORIGINS:?"),
        "realtime production fanout and browser origins must remain explicit"
    );

    let frontend = service_block(&compose, "rust-web-frontend");
    assert!(
        frontend.contains("COOKIE_SECURE: ${COOKIE_SECURE:-true}")
            && frontend.contains(
                "UNIVERSUS_ALLOW_INSECURE_LOCAL_HTTP_COOKIE: ${UNIVERSUS_ALLOW_INSECURE_LOCAL_HTTP_COOKIE:-false}"
            ),
        "production cookies must remain Secure by default"
    );
    assert!(
        frontend.contains("REALTIME_GATEWAY_URL: http://rust-realtime-gateway:4004\n"),
        "the site passes live updates on from the realtime gateway"
    );
}

#[test]
fn compose_runs_durable_communications_without_legacy_queue_dependencies() {
    let compose = read_repo_file("docker-compose.yml");
    let email = service_block(&compose, "rust-email-worker");
    let sms = service_block(&compose, "rust-sms-api");

    for (service, block, audience) in [
        ("rust-email-worker", &email, "app-email-worker"),
        ("rust-sms-api", &sms, "app-sms-api"),
    ] {
        assert!(
            block.contains("<<: *database-dependencies")
                && inherits(block, "auth-verifier-environment")
                && block.contains(&format!("AUTH_EXPECTED_AUDIENCE: {audience}"))
                && block.contains("DATABASE_URL: *service-database-url\n"),
            "{service} must be migration-gated, PostgreSQL-backed, and audience-bound"
        );
        for obsolete in [
            "CACHE_URL:",
            "MESSAGE_BROKER_URL:",
            "REDIS_URL:",
            "RABBITMQ_URL:",
            "EMAIL_QUEUE_NAME:",
            "EMAIL_DLQ_NAME:",
            "REALTIME_GATEWAY_URL:",
            "PLATFORM_EVENTS_SERVICE_TOKEN:",
        ] {
            assert!(
                !block.contains(obsolete),
                "{service} still contains obsolete communication setting {obsolete}"
            );
        }
    }

    for required in [
        "COMMUNICATION_EVIDENCE_HMAC_KEY_BASE64: ${COMMUNICATION_EVIDENCE_HMAC_KEY_BASE64:?",
        "COMMUNICATION_SERVICE_TOKEN_FILE: /run/secrets/email_worker_communication_token",
        "AUTH_ACTION_TOKEN_KEY: ${AUTH_ACTION_TOKEN_KEY:?",
        "PUBLIC_SITE_URL: ${PUBLIC_SITE_URL:-}",
        // Optional: without a provider email is off.
        "EMAIL_PROVIDER_URL: ${EMAIL_PROVIDER_URL:-}",
        "EMAIL_PROVIDER_BEARER_TOKEN: ${EMAIL_PROVIDER_BEARER_TOKEN:-}",
        "EMAIL_FROM: ${EMAIL_FROM:-}",
        "EMAIL_PROVIDER_TIMEOUT_SECONDS: ${EMAIL_PROVIDER_TIMEOUT_SECONDS:-15}",
        "EMAIL_WORKER_UNIVERSE_ID: ${EMAIL_WORKER_UNIVERSE_ID:-}",
        "EMAIL_WORKER_LEASE_SECONDS: ${EMAIL_WORKER_LEASE_SECONDS:-90}",
        "EMAIL_WORKER_HEALTH_PORT: ${EMAIL_WORKER_HEALTH_PORT:-3002}",
        "EMAIL_READINESS_MAX_STALENESS_SECONDS: ${EMAIL_READINESS_MAX_STALENESS_SECONDS:-30}",
        "source: email_worker_communication_token",
        "$${EMAIL_WORKER_HEALTH_PORT}",
        "GET /health HTTP/1.1",
        "stop_signal: SIGINT",
        "stop_grace_period: 130s",
    ] {
        assert!(
            email.contains(required),
            "email deployment missing {required}"
        );
    }

    for required in [
        "COMMUNICATION_EVIDENCE_HMAC_KEY_BASE64: ${COMMUNICATION_EVIDENCE_HMAC_KEY_BASE64:?",
        "COMMUNICATION_SERVICE_TOKEN_FILE: /run/secrets/sms_worker_communication_token",
        "COMMUNICATION_PHONE_CODE_KEY: ${COMMUNICATION_PHONE_CODE_KEY:-}",
        "SMS_PROVIDER_URL: ${SMS_PROVIDER_URL:-}",
        "SMS_PROVIDER_BEARER_TOKEN: ${SMS_PROVIDER_BEARER_TOKEN:-}",
        "SMS_PROVIDER_TIMEOUT_SECONDS: ${SMS_PROVIDER_TIMEOUT_SECONDS:-15}",
        "SMS_WORKER_UNIVERSE_IDS: ${SMS_WORKER_UNIVERSE_IDS:-}",
        "SMS_DISPATCH_LEASE_SECONDS: ${SMS_DISPATCH_LEASE_SECONDS:-90}",
        "SMS_READINESS_MAX_STALENESS_SECONDS: ${SMS_READINESS_MAX_STALENESS_SECONDS:-30}",
        "source: sms_worker_communication_token",
        "${SMS_PORT:-4303}:3003",
        "GET /health HTTP/1.1",
        "stop_signal: SIGINT",
        "stop_grace_period: 130s",
    ] {
        assert!(sms.contains(required), "SMS deployment missing {required}");
    }
    // The key of the emailed links goes to the gateway and the email worker.
    assert_eq!(
        compose.matches("\n      AUTH_ACTION_TOKEN_KEY:").count(),
        2,
        "no other service may be able to make links"
    );
    assert!(!sms.contains("\n      AUTH_ACTION_TOKEN_KEY:"));

    assert!(
        compose.contains("email_worker_communication_token:\n    file: ${EMAIL_WORKER_COMMUNICATION_TOKEN_FILE:?")
            && compose.contains("sms_worker_communication_token:\n    file: ${SMS_WORKER_COMMUNICATION_TOKEN_FILE:?"),
        "communication JWTs must be mounted as distinct Compose secrets"
    );
}

#[test]
fn example_environment_documents_asymmetric_keys_and_scoped_tokens() {
    let example = read_repo_file(".env.example");

    assert!(
        !example
            .lines()
            .any(|line| line.trim_start().starts_with("JWT_SECRET=")),
        "the production example must not assign a shared JWT secret"
    );
    for required in [
        "AUTH_JWT_ISSUER=",
        "AUTH_JWT_SIGNING_KEY_ID=",
        "AUTH_JWT_PRIVATE_KEY_BASE64=",
        "AUTH_JWT_VERIFICATION_KEYS=",
        "API_GATEWAY_REALTIME_PUBLISH_TOKEN=",
        "BOT_WORKER_SERVICE_TOKEN=",
        "BOT_WORKER_REALTIME_PUBLISH_TOKEN=",
        "ANALYTICS_WORKER_REALTIME_PUBLISH_TOKEN=",
        "NOTIFICATIONS_WORKER_REALTIME_PUBLISH_TOKEN=",
        "CHAT_WORKER_REALTIME_PUBLISH_TOKEN=",
        "SCHEDULER_WORKER_REALTIME_PUBLISH_TOKEN=",
        "SHARDING_WORKER_REALTIME_PUBLISH_TOKEN=",
    ] {
        assert!(
            example.lines().any(|line| line.starts_with(required)),
            "missing production example {required}"
        );
    }
    assert!(
        !example.contains("CORE_ENGINE_REALTIME_PUBLISH_TOKEN"),
        "the core engine publishes nothing, so no credential may be issued for it"
    );
    assert!(
        example.contains("expose it only to rust-api-gateway")
            && example.contains("never reuse one token"),
        "private-key separation and per-worker credentials must be prominent"
    );
    assert!(
        example.lines().any(|line| line == "COOKIE_SECURE=true")
            && example
                .lines()
                .any(|line| line == "# UNIVERSUS_ALLOW_INSECURE_LOCAL_HTTP_COOKIE=true"),
        "production cookie safety and its local-only override must remain documented"
    );
}

#[test]
fn example_environment_documents_fail_closed_communication_runtime() {
    let example = read_repo_file(".env.example");

    for required in [
        "COMMUNICATION_EVIDENCE_HMAC_KEY_BASE64=",
        "EMAIL_WORKER_COMMUNICATION_TOKEN_FILE=",
        "SMS_WORKER_COMMUNICATION_TOKEN_FILE=",
        "EMAIL_PROVIDER_URL=",
        "EMAIL_PROVIDER_BEARER_TOKEN=",
        "EMAIL_PROVIDER_TIMEOUT_SECONDS=",
        "EMAIL_WORKER_UNIVERSE_ID=",
        "EMAIL_WORKER_LEASE_SECONDS=",
        "EMAIL_WORKER_HEALTH_PORT=",
        "EMAIL_READINESS_MAX_STALENESS_SECONDS=",
        "SMS_PROVIDER_URL=",
        "SMS_PROVIDER_BEARER_TOKEN=",
        "SMS_PROVIDER_TIMEOUT_SECONDS=",
        "SMS_WORKER_UNIVERSE_IDS=",
        "SMS_DISPATCH_LEASE_SECONDS=",
        "SMS_READINESS_MAX_STALENESS_SECONDS=",
    ] {
        assert!(
            example.lines().any(|line| line.starts_with(required)),
            "missing communication example setting {required}"
        );
    }
    assert!(
        example.contains("openssl rand -base64 32")
            && example.contains("Never put\n# the JWT itself in this environment file")
            && example
                .contains("Callers of the SMS HTTP API need their own audience-bound service JWTs")
            && example.contains("not reuse the background token")
            && !example.contains("EMAIL_WORKER_REALTIME_PUBLISH_TOKEN="),
        "communication examples must document generated secrets and distinct scoped credentials"
    );
}

#[test]
fn identity_secrets_are_required_and_only_the_site_may_name_clients() {
    let compose = read_repo_file("docker-compose.yml");
    let gateway = service_block(&compose, "rust-api-gateway");
    for secret in [
        "AUTH_SESSION_DIGEST_KEY",
        platform_auth::ACTION_TOKEN_KEY_ENV,
        "AUTH_SECOND_FACTOR_KEYS",
        "COMMUNICATION_EVIDENCE_HMAC_KEY_BASE64",
    ] {
        assert!(
            gateway.contains(&format!("{secret}: ${{{secret}:?")),
            "{secret} must have no default"
        );
    }
    assert!(gateway.contains("TRUSTED_PROXIES: rust-web-frontend,rust-admin-web\n"));
    let frontend = service_block(&compose, "rust-web-frontend");
    assert!(frontend.contains("TRUSTED_PROXIES: ${TRUSTED_PROXIES:-}\n"));

    // Copied placeholders must not start the gateway.
    let example = read_repo_file(".env.example");
    let value = |name: &str| {
        example
            .lines()
            .find_map(|line| line.strip_prefix(&format!("{name}=")))
            .unwrap_or_else(|| panic!("{name} is not documented"))
            .to_string()
    };
    let action_key = value(platform_auth::ACTION_TOKEN_KEY_ENV).into_bytes();
    assert!(platform_auth::ActionTokenKey::new(action_key).is_err());
    assert!(platform_auth::SecretKeyring::parse(&value("AUTH_SECOND_FACTOR_KEYS")).is_err());
    assert!(
        platform_auth::TrustedProxies::parse(&value("TRUSTED_PROXIES"))
            .unwrap()
            .is_empty()
    );
}

#[test]
fn services_sign_in_as_a_role_that_owns_nothing() {
    let compose = read_repo_file("docker-compose.yml");
    assert!(compose.contains(
        "&service-database-url \"postgres://universus_service:${DATABASE_SERVICE_PASSWORD:?"
    ));
    for line in compose.lines() {
        if let Some(url) = line.trim().strip_prefix("DATABASE_URL: ") {
            assert_eq!(url, "*service-database-url");
        }
    }
    // The password of the owner stays with the database and the migrations.
    let service_at = |at: usize| {
        compose[..at]
            .lines()
            .rev()
            .find(|line| line.starts_with("  ") && !line.starts_with("   ") && line.ends_with(':'))
            .unwrap_or("none")
    };
    for (at, _) in compose.match_indices("POSTGRES_PASSWORD") {
        let service = service_at(at);
        assert!(
            matches!(
                service,
                "  database:"
                    | "  database-migrate:"
                    | "  database-shard-2:"
                    | "  database-shard-2-migrate:"
            ),
            "{service}"
        );
    }
    // Who moves universes and migrates shards needs the owner, and so does a
    // restore, which asks the migrations' container. Nobody else does.
    for (at, _) in compose.match_indices("SHARD_OWNER_DATABASES") {
        let service = service_at(at);
        assert!(
            matches!(service, "  rust-sharding-worker:" | "  database-migrate:"),
            "{service}"
        );
    }
    let (_, services) = compose.split_once("\nservices:").unwrap();
    for name in ["database-migrate", "database-shard-2-migrate"] {
        assert!(
            service_block(services, name).contains("entrypoint: *migrate-command\n"),
            "{name}"
        );
    }
    let (_, migrate) = compose.split_once("&migrate-command\n").unwrap();
    let (migrate, _) = migrate.split_once("\n\n").unwrap();
    assert!(
        migrate.contains("- -ec\n"),
        "a failed migration must stop it"
    );
    // No dump, no migration; and nobody signs in before all is done.
    assert!(migrate.ends_with(
        "backup/before-migration.sh; ./migrate-db.sh; backup/backup-role.sh; ./service-role.sh"
    ));
    assert!(service_block(services, "database-shard-2").contains("profiles: [second-shard]"));
}

/// Whoever reads the game database must know about all of them.
#[test]
fn every_service_with_the_database_knows_all_shards() {
    let compose = read_repo_file("docker-compose.yml");
    let (_, services) = compose.split_once("\nservices:").unwrap();
    let mut count = 0;
    for name in services.lines().filter_map(|line| {
        line.strip_prefix("  ")
            .filter(|line| !line.starts_with(' '))?
            .strip_suffix(':')
    }) {
        let block = service_block(services, name);
        if block.contains("DATABASE_URL: *service-database-url") {
            count += 1;
            assert!(inherits(&block, "shards-environment"), "{name}");
        }
    }
    assert_eq!(count, 14);
}

#[test]
fn the_admin_site_is_published_for_this_machine_and_its_address_is_no_setting() {
    let compose = read_repo_file("docker-compose.yml");
    let site = service_block(&compose, "rust-admin-web");
    for required in [
        "ADMIN_WEB_BIND:-127.0.0.1}:${ADMIN_WEB_PORT:-4305}:3006",
        "\"http\", \"3006\", \"/ready\"",
        "ADMIN_API_URL: http://rust-admin-api:3001\n",
    ] {
        assert!(site.contains(required), "{required}");
    }
    let api = service_block(&compose, "rust-admin-api");
    assert!(api.contains("\"127.0.0.1:${ADMIN_PORT:-4302}:3001\""));
    assert!(!compose.to_lowercase().contains("slug"));
}

#[test]
fn services_run_without_root_and_without_privileges() {
    let compose = read_repo_file("docker-compose.yml");
    let hardened = compose
        .split("x-hardened-service: &hardened-service\n")
        .nth(1)
        .unwrap()
        .split("\n\n")
        .next()
        .unwrap();
    for required in [
        "read_only: true",
        "cap_drop: [ALL]",
        "security_opt: [\"no-new-privileges:true\"]",
    ] {
        assert!(hardened.contains(required), "{required}");
    }
    let (_, services) = compose.split_once("\nservices:").unwrap();
    let mut count = 0;
    for name in services.lines().filter_map(|line| {
        line.strip_prefix("  ")
            .filter(|line| !line.starts_with(' '))?
            .strip_suffix(':')
    }) {
        let block = service_block(services, name);
        if block.contains("crates/Dockerfile.service") {
            count += 1;
            assert!(block.contains("    <<: *hardened-service\n"), "{name}");
            // It stores dumps among the backups, which belong to this user of the
            // database image. No other service may write there, or change its user.
            let backups = "\n    user: \"70:70\"\n    volumes:\n      - ${BACKUP_LOCATION:-backup_data}:/backup\n";
            let block = if name == "rust-sharding-worker" {
                assert!(block.contains(backups), "{name}");
                block.replace(backups, "\n")
            } else {
                block.to_string()
            };
            assert!(!block.contains(":/backup"), "{name}");
            for undoing in ["user:", "privileged:", "cap_add:"] {
                assert!(!block.contains(&format!("\n    {undoing}")), "{name}");
            }
        }
    }
    assert!(count >= 16, "{count}");
    let image = read_repo_file("crates/Dockerfile.service");
    let runtime = image.split(" AS runtime\n").nth(1).unwrap();
    let user = runtime.find("\nUSER 10001:10001\n").expect("a user");
    assert!(user < runtime.find("\nENTRYPOINT").unwrap());

    // The cache and the message broker are other people's programs, with the same
    // rights, and reachable only from this machine.
    for name in ["cache", "message-broker"] {
        let block = service_block(services, name);
        assert!(block.contains("    <<: *hardened-service\n"), "{name}");
        for undoing in [
            "user:",
            "privileged:",
            "cap_add:",
            "command:",
            "entrypoint:",
        ] {
            assert!(!block.contains(&format!("\n    {undoing}")), "{name}");
        }
        let ports: Vec<_> = block
            .lines()
            .filter_map(|line| line.strip_prefix("      - \""))
            .collect();
        assert!(!ports.is_empty(), "{name}");
        assert!(ports.iter().all(|port| port.starts_with("127.0.0.1:")));
        let image = read_repo_file(&format!("{name}/Dockerfile"));
        let user = image.find("\nUSER 10001:10001\n").expect("a user");
        assert!(user < image.find("\nENTRYPOINT").unwrap(), "{name}");
    }
}

/// The names of before count for one more release (OPS-013), and both containers
/// see old and new, so that they can refuse a contradiction.
#[test]
fn the_cache_and_the_broker_know_the_names_of_before() {
    let compose = read_repo_file("docker-compose.yml");
    let pairs = [
        ("cache", "CACHE", "REDIS", &["PORT"][..]),
        (
            "message-broker",
            "MESSAGE_BROKER",
            "RABBITMQ",
            &["USER", "PASSWORD", "PORT", "MANAGEMENT_PORT"][..],
        ),
    ];
    for (service, new, old, names) in pairs {
        let block = service_block(&compose, service);
        let entrypoint = read_repo_file(&format!("{service}/entrypoint.sh"));
        assert!(entrypoint.contains("both set and differ"), "{service}");
        for name in names {
            for setting in [format!("{new}_{name}"), format!("{old}_{name}")] {
                let line = format!("      {setting}: ${{{setting}:-}}\n");
                assert!(block.contains(&line), "{service}: {setting}");
            }
            assert!(
                compose.contains(&format!("${{{new}_{name}:-${{{old}_{name}:")),
                "{new}_{name} falls back to {old}_{name}"
            );
        }
    }
    let example = read_repo_file(".env.example");
    for line in example.lines() {
        assert!(!line.starts_with("RABBITMQ_") && !line.starts_with("REDIS_"));
    }
}
