use std::net::SocketAddr;

use anyhow::{bail, Context, Result};
use app_admin_api::{build_router, state::AppState, SERVICE_NAME};
use platform_db::Database;

const DEFAULT_PORT: u16 = 3001;

const STAFF_USAGE: &str = "\
usage: app-admin-api staff <command>

  superadmin <username>            make an existing account superadmin and print
                                   the code that approves its second factor
  code <username>                  print a new code for a staff account
  reset-second-factor <username>   remove a lost second factor and print a code
                                   for the next one
  allow-all-addresses              empty the list of allowed addresses
  list                             show who holds which role

Needs DATABASE_URL. Every command is written to the audit log.";

fn listen_port(default_port: u16) -> u16 {
    std::env::var("PORT")
        .ok()
        .and_then(|value| value.parse::<u16>().ok())
        .unwrap_or(default_port)
}

#[tokio::main]
async fn main() -> Result<()> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    match arguments.as_slice() {
        [] => serve().await,
        ["staff", command @ ..] => staff(command).await,
        _ => bail!("{STAFF_USAGE}"),
    }
}

async fn database() -> Result<Database> {
    let database = Database::try_from_env()
        .map_err(anyhow::Error::msg)?
        .context("DATABASE_URL is required")?;
    database
        .staff_repository_ready()
        .await
        .context("validating the staff schema")?;
    Ok(database)
}

/// Local commands for whoever has a shell on the server.
async fn staff(command: &[&str]) -> Result<()> {
    match command {
        ["superadmin", username] => {
            print_code(database().await?.host_make_superadmin(username).await?)
        }
        ["code", username] => print_code(
            database()
                .await?
                .host_issue_activation_code(username)
                .await?,
        ),
        ["reset-second-factor", username] => {
            print_code(database().await?.host_reset_second_factor(username).await?)
        }
        ["allow-all-addresses"] => {
            database().await?.host_clear_allowed_networks().await?;
            println!("Every address can reach the admin site again.");
        }
        ["list"] => {
            for grant in database().await?.list_staff_grants().await? {
                println!(
                    "{} (account {}): {}{}{}{}",
                    grant.username,
                    grant.user_id,
                    grant.role,
                    grant
                        .universe_id
                        .map(|id| format!(", universe {id} only"))
                        .unwrap_or_default(),
                    if grant.expired { ", expired" } else { "" },
                    if grant.factor_approved {
                        ""
                    } else {
                        ", no approved second factor"
                    },
                );
            }
        }
        _ => bail!("{STAFF_USAGE}"),
    }
    Ok(())
}

fn print_code(code: String) {
    println!("Activation code, valid for one hour and usable once:\n\n  {code}\n");
    println!("Sign in, turn on a second factor, then enter this code on the admin site.");
}

async fn serve() -> Result<()> {
    tracing_subscriber::fmt::init();

    platform_auth::AuthConfig::from_env()
        .validate_runtime()
        .context("validating authentication configuration")?;
    let proxies = platform_auth::TrustedProxies::from_env().map_err(anyhow::Error::msg)?;

    let database = database().await?;
    database
        .privacy_repository_ready()
        .await
        .context("validating GDPR administration schema")?;
    let limiter = platform_policy::RateLimiter::from_env().map_err(anyhow::Error::msg)?;
    let evidence_key = match std::env::var("COMMUNICATION_EVIDENCE_HMAC_KEY_BASE64") {
        Ok(key) if !key.trim().is_empty() => Some(
            platform_db::CommunicationEvidenceKey::from_base64(&key)
                .map_err(|error| anyhow::anyhow!("{error}"))?,
        ),
        _ => {
            tracing::warn!("without COMMUNICATION_EVIDENCE_HMAC_KEY_BASE64 no failed message can be queued again");
            None
        }
    };
    let app = build_router(
        AppState::new(database)
            .with_proxies(proxies)
            .with_limiter(limiter)
            .with_evidence_key(evidence_key),
    );

    let addr = SocketAddr::from(([0, 0, 0, 0], listen_port(DEFAULT_PORT)));
    tracing::info!(service = SERVICE_NAME, %addr, "startup");

    axum::Server::bind(&addr)
        .serve(app.into_make_service_with_connect_info::<SocketAddr>())
        .await
        .context("server failed")?;

    Ok(())
}
