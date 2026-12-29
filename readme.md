# Universus

[![CI](https://img.shields.io/github/actions/workflow/status/supermarsx/universus/ci.yml?branch=main&style=flat-square&label=CI)](https://github.com/supermarsx/universus/actions/workflows/ci.yml) [![Demos](https://img.shields.io/github/actions/workflow/status/supermarsx/universus/pages.yml?branch=main&style=flat-square&label=Demos)](https://github.com/supermarsx/universus/actions/workflows/pages.yml) [![Binaries](https://img.shields.io/github/actions/workflow/status/supermarsx/universus/release.yml?branch=main&style=flat-square&label=Binaries)](https://github.com/supermarsx/universus/actions/workflows/release.yml) [![GHCR](https://img.shields.io/github/actions/workflow/status/supermarsx/universus/ghcr.yml?branch=main&style=flat-square&label=GHCR)](https://github.com/supermarsx/universus/actions/workflows/ghcr.yml) [![MIT license](https://img.shields.io/badge/license-MIT-438074?style=flat-square)](license.md)

**A space strategy game for the browser. You start with one planet, in a universe that goes on while you are away.**

Mine metal, crystal and deuterium. Raise buildings, research technologies, send out fleets. Trade with your neighbours, join them in an alliance, or attack them. Everything takes real time: a fleet that needs three hours arrives in three hours, whether you are watching or not.

You play in a browser and install nothing. Whoever runs the game hosts it on their own server, with Docker Compose.

[Private servers](#private-servers) · [Try it](#try-it-on-your-machine) · [Run it on a server](#run-it-on-a-server) · [How it is built](#how-it-is-built) · [Change it](#change-it) · [All documents](docs/README.md)

[**Player demo**](https://supermarsx.github.io/universus/) · [**Admin demo**](https://supermarsx.github.io/universus/admin/) · [Download binaries](https://github.com/supermarsx/universus/releases) · [Standalone setup](docs/standalone.md) · [Prebuilt Docker images](docs/ghcr.md)

Explore the game as Vela, a top-ranked player in Aurora. Switch between eight planets and two moons, queue upgrades, inspect fleets and try the combat simulator. The staff demo opens the administration dashboard for the same fictional universe. Search for Vela, investigate a report or try a warning and check the audit log.

> **Both demos are interactive samples with limited functionality.** Some actions may fail or show errors. This is expected because the demos use fictional data and simulate only selected features. Orders run on accelerated timers and changes reset on reload. Live multiplayer, payments and identity changes are unavailable.

[![Universus gameplay showing a colony and its resources](docs/images/gameplay.webp)](https://supermarsx.github.io/universus/)

## Private servers

No servers are listed. Operators can request a listing for a server they own.

See the [server directory](docs/private-servers.md) for rule details, verification dates and how to list a server.

## What players do

- **Planets.** Every planet and moon has a picture of its own, drawn by the game from its position, temperature and number. Found colonies, and watch the surface fill as you build.
- **Buildings and research.** Mines, power, factories and laboratories; technologies that open new ships, faster engines and stronger shields.
- **Fleets.** Transport, attack, spy, colonise, collect debris, or set out on an expedition into the unknown. Ships need fuel, holds and time.
- **Battles.** Up to six rounds with a full report for both sides, and a simulator to try a battle first. Allies can attack and defend together.
- **Moons.** Great battles can leave one. Moons watch the fleets of others and move your own through jump gates.
- **Alliances.** Ranks, a shared treasury, pacts and wars.
- **Market.** Offer one resource for another. Goods travel in cargo ships and arrive when the ships do.
- **And around it:** chat and messages, rankings, seasons, achievements with badges, skins and themes.
- **Six languages:** English, German, French, Italian, Spanish and European Portuguese. The pages can be used with the keyboard alone, and on narrow screens.
- **An assistant of your own.** Players can let an AI assistant look at their account, or act in it, through MCP. They decide what it may do.

New and weaker players are protected from strong ones, and holidays can be taken without losing the planet.

## What operators get

- **An admin site** apart from the game, behind a secret address, a second factor and [ten roles](specification/spec-accounts-admin.md#3-roles), from support to superadmin. Every action is recorded.
- **The rules of the game as settings:** speeds, costs and limits, changed while the game runs, with a history and a way back.
- **Moderation:** reports, bans with appeals, and anti-cheat rules that collect evidence and can be put on trial first.
- **Several universes** on one database or on several. A universe can move to another database.
- **Payments** through Stripe, PayPal, Adyen or Mollie, with refunds and a daily comparison. Off until you set them up; so are advertising, SMS and sign-in through other sites.
- **Privacy tools:** export, correction and erasure of an account, legal holds, and deletion of old records.
- **Encrypted backups** that are restored on trial, with recovery to a chosen minute; monitoring with dashboards and alerts.
- **Computer players** to fill a new universe, always marked as such.

## Try it on your machine

For a solo colony saved to JSON, [run universus-local](docs/standalone.md) on Windows, Linux or macOS. The steps below install the multiplayer game.

You need [Docker](https://docs.docker.com/get-started/get-docker/) with Compose 2.24.4 or later, and [Git](https://git-scm.com/downloads). The commands are the same in PowerShell on Windows and in a shell on Linux. The first build compiles everything and takes a while.

1. Get the source:
   ```
   git clone https://github.com/supermarsx/universus.git
   cd universus
   ```
2. Make local passwords and keys. This writes `.env` and `secrets/`, and never overwrites them:
   ```
   docker build -f crates/Dockerfile.service --target local-env -t universus-local-env .
   docker run --rm -v "${PWD}:/out" universus-local-env
   ```
3. Build and start everything:
   ```
   docker compose -f docker-compose.yml -f docker-compose.local.yml up -d --build --wait
   ```
4. Open http://localhost:8080 and create an account. Use `localhost`, not `127.0.0.1`: live updates accept only that address.
5. Open "Buildings" and build a metal mine. It takes about two minutes.

No mail is sent from your machine, so confirm your address by hand. Without it you cannot write messages, and cannot play after seven days:

```
docker compose exec database psql -U postgres universus_rpg -c "UPDATE users SET email_verified = true WHERE username = '<username>'"
```

To see the admin site, follow [First administrator](docs/server-admin/install.md#first-administrator).

To stop, run this. With `-v` at the end it also deletes the database and all accounts in it:

```
docker compose -f docker-compose.yml -f docker-compose.local.yml down
```

`docker-compose.local.yml` allows plain HTTP and is for your own machine only.

<details>
<summary>If something does not work</summary>

- **A port is taken:** change its setting in `.env`, for example `API_PORT`, and start again. The game itself has to stay on 8080, because live updates and links use that address.
- **A service is not healthy:** its log names what is missing, for example `docker compose logs rust-api-gateway`.
- **The password of the database is wrong:** there is a volume `postgres_data` from an earlier `.env`. Put the old `.env` back, or remove the volume if you do not need the data.
- **You have an older installation:** read [Upgrading](docs/server-admin/upgrade.md).

</details>

## Run it on a server

You need Linux, Docker, a domain name and a reverse proxy that adds TLS. Read [Before launch](docs/before-launch.md) first.

**The proxy runs in a container next to other apps,** as Nginx Proxy Manager does: one command installs the game and updates it later. It needs 60 GB of free disk space, asks for the particulars of your server and publishes no port of the machine.

```bash
./universus init --site proxy
./universus deploy
```

The entry in the proxy is in [Behind a reverse proxy](deploy/behind-proxy/README.md). [The command `universus`](docs/server-admin/command.md) also updates, goes back, restores backups and looks after staff, with Docker, Podman or without containers.

**Any other server:** follow [Installing](docs/server-admin/install.md).

The [guide for server admins](docs/server-admin/README.md) has the rest: settings, providers, backups and restoring, upgrades, several databases, and what to do when something is broken.

## How it is built

The server is written in Rust, one program for each service. PostgreSQL holds everything that matters; the cache and the message broker can fail without any loss to the game. The server decides every cost, time and result, and the browser only asks.

```mermaid
flowchart LR
    player([Player]) --> site[Player site]
    helper([AI assistant]) --> mcp[MCP gateway]
    staff([Staff]) --> admin[Admin site]

    site --> api[API gateway]
    site --> live[Realtime gateway]
    admin --> adminapi[Admin API]

    api --> db[(PostgreSQL<br/>one or several)]
    live --> db
    mcp --> db
    adminapi --> db
    workers[Workers<br/>fleets and queues, mail, pictures,<br/>privacy, bots, moves] --> db
```

| Folder | What is in it |
| --- | --- |
| `crates/` | All programs and rules. `app-*` are the services, `game-*` the rules of the game, `platform-*` shared parts, `adapter-*` the connections to outside providers |
| `database/` | The schema in numbered steps, the program that applies them, and the backups |
| `specification/` | What the game must do, and the test of each rule |
| `docs/` | Guides for operators, staff and developers |
| `scripts/` | Deployment, restoring, the database for tests, checks |
| `tests/` | Tests that need several programs or a browser |
| `observability-service/` | Dashboards and alerts |

More in [Architecture](docs/architecture.md) and [Crates](specification/spec-rust-crate-partition.md).

## Change it

See the [contribution guide](contributing.md), [code of conduct](code_of_conduct.md) and [support options](support.md). Use the [issue forms](https://github.com/supermarsx/universus/issues/new/choose) for public bugs and suggestions.

You need Rust through [rustup](https://rustup.rs/), which installs the version that `rust-toolchain.toml` names, Node 24 for the scripts of the pages, and Docker for tests with a database.

Before a push, run what CI runs first:

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
scripts/test/pg-harness.sh cargo test --workspace --locked
node scripts/check-documents.mjs
```

`pg-harness.sh` starts a PostgreSQL of its own for the tests and throws it away afterwards; it never touches yours. In PowerShell use `scripts/test/pg-harness.ps1`. For one crate, put `-p platform-db`, for example, in place of `--workspace`. After a change of the database also run `database/scripts/test-migrations.sh`; its first lines say what it needs.

**Rules come first.** Each rule of the game has a number in the [specification](specification/spec.md), such as `FLT-004`, and a line in [requirement-tests.md](specification/requirement-tests.md) that names its test. To change how the game behaves, change the rule, the program and the test together. `check-documents.mjs` fails if a rule has no line there, or if a document names something that does not exist.

**Database.** A change is a new numbered file in `database/sql/steps`. Released steps are never edited.

**A new language.** Copy the folder `en-US` in the `locales` of `crates/app-web-frontend` and `crates/app-admin-web` and translate the texts by the [glossary](crates/app-web-frontend/locales/GLOSSARY.md). Then add the language to the list of each program that has texts: start with `crates/app-web-frontend/src/i18n.rs`, `crates/app-admin-web/src/locale.rs`, `crates/platform-messages/src/catalogue.rs` and `crates/game-universe/src/lib.rs`, and search for `it-IT` to find the others.

**A new ship or defence.** Its costs, strength and requirements go into the table in `crates/game-economy/src/units.rs`, the only place for them; engines are in `crates/game-fleet`. It also needs columns in a new database step, its name in every language, and an icon. Searching for `light_fighter` shows every place.

## Security

Read the [security policy](security.md) for reporting instructions and supported versions.

**Found a weakness?** Please do not open a public issue. [Report it privately on GitHub](https://github.com/supermarsx/universus/security/advisories/new), or use "Report a vulnerability" on the Security tab of the repository.

**What never goes into this repository:** passwords, keys, `.env`, `secrets/`, backups, data of players, and names or addresses of servers. It is public, and what was public once stays so. `bash scripts/deploy/check-public.sh --install-hook` has git check that before every push; it needs a [list of your own private words](deploy/behind-proxy/README.md#before-you-upload-changes).

## Licence

[MIT](license.md).
