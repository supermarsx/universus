//! `init --adopt` with a real engine: a game that was started with plain Compose is
//! reachable in the same way before the takeover, after it, and after the next deploy.
//!
//! The game here is a small stand-in with the names of the real services. Needs Docker:
//!
//!   cargo test -p universus-cli --test takeover -- --ignored

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const PROJECT: &str = "universus-cli1-takeover";
const NETWORK: &str = "universus-cli1-takeover-proxy";
/// Not the name that Compose would give: a proxy may forward to it.
const DOOR: &str = "universus-cli1-takeover-door";
/// Stands on the network as the proxy does, and stays: starting containers is slow.
const PROBE: &str = "universus-cli1-takeover-probe";
const WEB: &str = "18473";
const API: &str = "18474";

const SERVER: &str = r#"FROM postgres:16-alpine@sha256:e7642ac3e515e24afb33f63eb6a21f3326e4c0ae6110129f5ef206ee48502c93
RUN printf '#!/bin/sh\nprintf "HTTP/1.1 200 OK\\r\\nContent-Length: 2\\r\\nConnection: close\\r\\n\\r\\nok"\n' > /answer && chmod 755 /answer
ENTRYPOINT []
CMD ["sleep", "infinity"]
"#;

fn compose_file() -> String {
    let serve = |port: u16| format!("[\"nc\", \"-lk\", \"-p\", \"{port}\", \"-e\", \"/answer\"]");
    format!(
        r#"services:
  database:
    image: universus-cli1-takeover-database:local
    build: {{context: ./database}}
    environment: {{POSTGRES_PASSWORD: "${{POSTGRES_PASSWORD}}"}}
    volumes: ["postgres_data:/data"]
    init: true
  database-migrate:
    image: universus-cli1-takeover-database:local
    command: ["true"]
  rust-api-gateway:
    image: universus-cli1-takeover-gateway:local
    build: {{context: ./database}}
    command: {}
    init: true
    ports: ["{API}:3000"]
    depends_on:
      database-migrate: {{condition: service_completed_successfully}}
  rust-web-frontend:
    image: universus-cli1-takeover-site:local
    build: {{context: ./database}}
    container_name: {DOOR}
    command: {}
    init: true
    environment:
      PUBLIC_SITE_URL: "${{PUBLIC_SITE_URL}}"
      TRUSTED_PROXIES: "${{TRUSTED_PROXIES:-}}"
      UNIVERSUS_ALLOW_INSECURE_LOCAL_HTTP_COOKIE: "false"
    ports: ["{WEB}:3005"]
volumes:
  postgres_data:
"#,
        serve(3000),
        serve(3005)
    )
}

/// How the site joined the network of the proxy: with a file of the person's own.
fn override_file() -> String {
    format!(
        "services:\n  rust-web-frontend:\n    networks: [default, front]\nnetworks:\n  front:\n    name: {NETWORK}\n    external: true\n"
    )
}

struct Game(PathBuf);

impl Game {
    fn run(&self, program: &str, arguments: &[&str]) -> Output {
        Command::new(program)
            .args(arguments)
            .current_dir(&self.0)
            .env("UNIVERSUS_ROOT", &self.0)
            .env("MSYS_NO_PATHCONV", "1")
            .env_remove("COMPOSE_FILE")
            .output()
            .unwrap()
    }

    fn must(&self, program: &str, arguments: &[&str]) -> String {
        let output = self.run(program, arguments);
        assert!(
            output.status.success(),
            "{program} {arguments:?}\n{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    fn universus(&self, arguments: &[&str]) -> Output {
        self.run(env!("CARGO_BIN_EXE_universus"), arguments)
    }

    /// Bindings as the engine has them, and that every way in really answers.
    fn ways_in(&self) -> String {
        for (container, port) in [
            // Another machine or container that uses an address of this one.
            ("host.docker.internal", WEB),
            ("host.docker.internal", API),
            // A proxy on the network, by the name of the container and of the service.
            (DOOR, "3005"),
            ("rust-web-frontend", "3005"),
        ] {
            let url = format!("http://{container}:{port}/");
            let answer = self.must(
                "docker",
                &["exec", PROBE, "wget", "-q", "-T", "10", "-O", "-", &url],
            );
            assert_eq!(answer.trim(), "ok", "{url}");
        }
        let label = format!("label=com.docker.compose.project={PROJECT}");
        let ids = self.must("docker", &["ps", "--quiet", "--filter", &label]);
        let mut arguments = vec![
            "inspect", "--format",
            "{{index .Config.Labels \"com.docker.compose.service\"}} {{.Name}} {{json .HostConfig.PortBindings}}{{range $name, $_ := .NetworkSettings.Networks}} {{$name}}{{end}}",
        ];
        arguments.extend(ids.split_whitespace());
        let text = self.must("docker", &arguments);
        let mut lines: Vec<&str> = text.lines().collect();
        lines.sort_unstable();
        lines.join("\n")
    }
}

impl Drop for Game {
    /// Only what this test made, by name.
    fn drop(&mut self) {
        let closed = format!("{PROJECT}-closed");
        let _ = self.run("docker", &["rm", "--force", PROBE, &closed]);
        let _ = self.run(
            "docker",
            &[
                "compose",
                "-p",
                PROJECT,
                "down",
                "--volumes",
                "--remove-orphans",
            ],
        );
        for name in ["database", "gateway", "site"] {
            for tag in ["local", "before-update"] {
                let image = format!("{PROJECT}-{name}:{tag}");
                let _ = self.run("docker", &["image", "rm", &image]);
            }
        }
        let _ = self.run("docker", &["network", "rm", NETWORK]);
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn write(root: &Path, name: &str, text: &str) {
    let path = root.join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

#[test]
#[ignore = "needs Docker"]
fn a_takeover_and_the_next_deploy_change_no_way_in() {
    let root = std::env::temp_dir().join(format!("{PROJECT}-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let game = Game(root.clone());
    write(&root, "docker-compose.yml", &compose_file());
    write(&root, "docker-compose.override.yml", &override_file());
    write(&root, "crates/Dockerfile.service", "FROM scratch\n");
    write(&root, "database/Dockerfile", SERVER);
    let env = "POSTGRES_PASSWORD=only-for-this-test\nPUBLIC_SITE_URL=https://play.example.com\n\
        TRUSTED_PROXIES=192.0.2.7\nBACKUP_ENCRYPTION_RECIPIENT=age1test\n";
    write(&root, ".env", env);
    game.must("docker", &["network", "create", NETWORK]);
    game.must(
        "docker",
        &["compose", "-p", PROJECT, "up", "-d", "--build", "--wait"],
    );
    game.must(
        "docker",
        &[
            "run",
            "--detach",
            "--init",
            "--name",
            PROBE,
            "--network",
            NETWORK,
            "--add-host",
            "host.docker.internal:host-gateway",
            "universus-cli1-takeover-database:local",
        ],
    );
    // Compose wrote its labels into the image, so this container of somebody else looks
    // like a second database.
    let label = format!("label=com.docker.compose.project={PROJECT}");
    let service = "label=com.docker.compose.service=database";
    let looks_like_ours = [
        "ps",
        "--filter",
        &label,
        "--filter",
        service,
        "--format",
        "{{.Names}}",
    ];
    let databases = game.must("docker", &looks_like_ours);
    assert_eq!(databases.lines().count(), 2, "{databases}");
    assert!(databases.lines().any(|name| name == PROBE), "{databases}");
    let before = game.ways_in();
    assert!(before.contains(WEB) && before.contains(API), "{before}");

    // Without a yes nothing is written.
    assert!(!game.universus(&["init", "--adopt"]).status.success());
    assert!(!root.join(".deploy.local").exists());

    game.must(
        env!("CARGO_BIN_EXE_universus"),
        &["init", "--adopt", "--yes"],
    );
    assert_eq!(game.ways_in(), before, "after the takeover");
    assert_eq!(std::fs::read_to_string(root.join(".env")).unwrap(), env);

    // This machine may have less room than a real build needs.
    let path = root.join(".deploy.local/deploy.env");
    let particulars = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        &path,
        particulars.replace("MIN_FREE_GB=60", "MIN_FREE_GB=1"),
    )
    .unwrap();
    // No --yes: a change of what can be reached would stop here, because nobody can answer.
    game.must(env!("CARGO_BIN_EXE_universus"), &["deploy"]);
    assert_eq!(game.ways_in(), before, "after the next deploy");

    // And a change does stop, before anything is touched.
    game.must(
        env!("CARGO_BIN_EXE_universus"),
        &["config", "tighten", "--yes"],
    );
    let refused = game.universus(&["deploy"]);
    assert_eq!(refused.status.code(), Some(3), "not confirmed");
    let said = String::from_utf8_lossy(&refused.stdout);
    assert!(said.contains("NO LONGER") && said.contains(API), "{said}");
    assert_eq!(game.ways_in(), before, "after a deploy without a yes");

    // Neither stopping nor deleting touches what somebody else started.
    game.must(env!("CARGO_BIN_EXE_universus"), &["stop", "--yes"]);
    let running = game.must(
        "docker",
        &["ps", "--filter", &label, "--format", "{{.Names}}"],
    );
    assert_eq!(running.trim(), PROBE, "after stopping");
    // It says that an image stays, because that container uses it.
    let deleted = game.universus(&["uninstall", "--yes", "--project", PROJECT]);
    let left = game.must(
        "docker",
        &[
            "ps",
            "--all",
            "--filter",
            &label,
            "--format",
            "{{.Names}} {{.State}}",
        ],
    );
    assert_eq!(
        left.trim(),
        format!("{PROBE} running"),
        "{}",
        String::from_utf8_lossy(&deleted.stdout)
    );
}
