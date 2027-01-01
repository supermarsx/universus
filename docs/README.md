# Universus documentation

[**Search the documentation**](https://supermarsx.github.io/universus/) · [**Screenshot gallery**](images/README.md) · [**Player demo**](https://supermarsx.github.io/universus/demo/) · [**Admin demo**](https://supermarsx.github.io/universus/demo/admin/) · [Download binaries](https://github.com/supermarsx/universus/releases) · [Standalone setup](standalone.md) · [Prebuilt Docker images](ghcr.md)

Explore the game as Vela, a top-ranked player in Aurora. Switch between eight planets and two moons, queue upgrades, inspect fleets and try the combat simulator. The staff demo opens the administration dashboard for the same fictional universe. Search for Vela, investigate a report or try a warning and check the audit log.

> **Both demos are interactive samples with limited functionality.** Some actions may fail or show errors. This is expected because the demos use fictional data and simulate only selected features. Orders run on accelerated timers and changes reset on reload. Live multiplayer, payments and identity changes are unavailable.

## Player

[Refunds, withdrawal and privacy requests](server-admin/consumer-support.md)

- [Private servers](private-servers.md) lists player addresses, universes, admin policies and game styles.
- [Player guide](player-guide/README.md): how to play, from the first planet to alliances and battles.
- [AI assistants](assistants.md#for-players): let an assistant read the game for you.

## Moderator and other staff

- [Moderator guide](moderator-guide/README.md): reports, appeals, mutes and bans.
- [Admin guide](admin-guide.md): the admin site, page by page, and how the common tasks are done.
- [AI assistants for staff](assistants.md#for-staff).

## Server admin

- [Guide for server admins](server-admin/README.md): installing, settings, providers, backups, upgrades, keys, and what to do when something is broken.
- [Before launch](before-launch.md): what only the owner can supply or decide before players come.
- [Monitoring](../observability-service/README.md): the pages, figures and alerts.
- [Email and SMS delivery](communications-delivery.md): how messages are sent, repeated and blocked.
- For a look inside: [restore scripts](../scripts/backup/README.md), [database](../database/README.md), [cache](../cache/README.md), [message broker](../message-broker/README.md), [load balancer](../load-balancer-traefik/README.md).

## Developer

- [Development guide](development.md) covers the repository, game rules, languages, migrations and testing.
- [Local multiplayer](local-multiplayer.md) walks through starting and stopping the full game with Docker Compose.
- [Specification](../specification/spec.md): the rules, and [the test of each](../specification/requirement-tests.md).
- [Architecture](architecture.md): programs, data, how they fit together, and rules for changes.
- [Crates](../specification/spec-rust-crate-partition.md) and [routes](../specification/spec-rust-route-ownership.md): which crate does what.
- [Pictures of planets](planet-visual-renderer.md).
- The guides as a site with search, for any web server: `cargo run --locked -p game-guide --example build-guides -- guides` writes it into the new directory `guides`. The player guide is written in `crates/game-guide/text`; `UPDATE_GUIDE=1 cargo test --locked -p app-web-frontend the_repository_has_the_guide` brings [its copy here](player-guide/README.md) up to date.
- [Solo saves and multiplayer storage](json-dev-mode.md) explains when PostgreSQL is required.
- [History](../specification/spec-history.md): the first design and what became of it. Do not follow it.

## Photography

The opening image shows the International Space Station photographed from Crew Dragon Endeavour. Credit [NASA, ISS066-E-080432](https://images-assets.nasa.gov/image/iss066e080432/iss066e080432~orig.jpg). NASA does not endorse this game.

The Moons page uses a cropped photograph taken from the International Space Station on October 18, 2024. Credit [NASA Johnson Space Center, ISS072-E-068280](https://images.nasa.gov/details/iss072e068280).

Support uses generated day and night scenes adapted from NASA’s [Houston flight control room](https://images.nasa.gov/details/jsc2015e076004) and [STS-125 controllers](https://images.nasa.gov/details/jsc2009e121509). Announcements shows the Deep Space Network at [Goldstone](https://images.nasa.gov/details/PIA23214) and [Madrid](https://images.nasa.gov/details/PIA25137). Antenna photography courtesy of NASA/JPL-Caltech.
