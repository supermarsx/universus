# Universus

[![CI](https://img.shields.io/github/actions/workflow/status/supermarsx/universus/ci.yml?branch=main&style=flat-square&label=CI)](https://github.com/supermarsx/universus/actions/workflows/ci.yml) [![Demos](https://img.shields.io/github/actions/workflow/status/supermarsx/universus/pages.yml?branch=main&style=flat-square&label=Docs)](https://github.com/supermarsx/universus/actions/workflows/pages.yml) [![Binaries](https://img.shields.io/github/actions/workflow/status/supermarsx/universus/release.yml?branch=main&style=flat-square&label=Binaries)](https://github.com/supermarsx/universus/actions/workflows/release.yml) [![GHCR](https://img.shields.io/github/actions/workflow/status/supermarsx/universus/ghcr.yml?branch=main&style=flat-square&label=GHCR)](https://github.com/supermarsx/universus/actions/workflows/ghcr.yml) [![MIT license](https://img.shields.io/badge/license-MIT-438074?style=flat-square)](license.md)

**Build a space empire in your browser.** Start with one planet, power your first mine and send a scout to meet your neighbours. Your colony keeps producing resources and your fleets keep flying while you’re away.

[**Documentation**](https://supermarsx.github.io/universus/) · [**Player demo**](https://supermarsx.github.io/universus/demo/) · [**Explore the admin demo**](https://supermarsx.github.io/universus/demo/admin/) · [Player guide](docs/player-guide/README.md) · [Host a universe](docs/server-admin/README.md)

[![Universus gameplay showing a colony and its resources](docs/images/gameplay.webp)](https://supermarsx.github.io/universus/demo/)

Take command of Vela’s eight planets and two moons. Try a battle in the simulator, then switch to the admin demo to see how staff handle reports in the same universe.

> Both demos use fictional data. Some actions are simulated or unavailable and may show errors. Reloading resets your changes.

## Objectives

Keep the lights on. Start with a solar plant and a metal mine, then check whether your next upgrade will leave enough power for crystal production. Before you leave, queue a longer project and make sure your storage can hold the night’s output.

Once you can launch a colony ship, choose what to build towards. Found a network of productive worlds, become the ally who can move a fleet across the galaxy at short notice, or hunt for profitable targets. Track your position against everyone in your universe. For a season, check the scoring rules and deadline before deciding where to invest.

## Quick start

**Windows PowerShell**

```powershell
irm https://raw.githubusercontent.com/supermarsx/universus/main/scripts/quick-start.ps1 | iex
```

**Linux and macOS**

```sh
curl -fsSL https://raw.githubusercontent.com/supermarsx/universus/main/scripts/quick-start.sh | sh
```

These commands run the current installer from this repository. Review the [PowerShell](scripts/quick-start.ps1) or [shell](scripts/quick-start.sh) script first.

- **Solo** saves one colony to JSON. Choose a published release, a CI preview with a signed-in GitHub CLI, or a local Rust build. Before the first release, choose Preview or Source. Open [your colony](http://127.0.0.1:8787/) after startup. Press Ctrl+C to stop.
- **Multiplayer** runs the full game with Docker. Choose prebuilt GHCR images or build locally. Start with a local trial and follow the address printed by the installer.

[Manual installation](docs/standalone.md) · [Local multiplayer](docs/local-multiplayer.md) · [Server setup](docs/server-admin/install.md)

## Features

The following features describe the multiplayer game. Server settings and universe rules determine what is available.

### Colonies and research

- Mine metal and crystal, extract deuterium and balance production against the energy supply.
- Adjust output by building and compare production rates before committing to a change.
- Plan construction around available fields, storage limits and the resources expected when each queued order starts.
- Compare technology levels, inspect prerequisites and follow the research tree to the units you want.
- Manage planets and moons from one list, with neighbours, coordinates and queue progress.

### Fleets and combat

- Build ships and planetary defenses individually or assemble a bulk order.
- Scout a target, import the espionage report into the simulator and compare strategies with your own fleets.
- Inspect rapid fire, attack, shields, hull integrity, cargo, fuel costs and flight times.
- Coordinate joint attacks and defensive reinforcements with allies. Time a recall or send recyclers after the battle.
- Dispatch expeditions, launch missiles and use lunar sensor phalanxes and jump gates.

### Community and progression

- Join an alliance, organise its treasury and negotiate with other alliances.
- Trade resources, share coordinates, reply privately and mention players in chat.
- Track achievements, claim daily rewards and customise your profile with badges, avatars and ASCII art.
- Unlock Matrix cosmetics, preview themes and choose how the interface follows planetary daylight.
- Follow announcements and configure alerts by topic and delivery channel. Schedule vacation time before a break.

### Hosting and moderation

- Run multiple universes with inherited defaults, different speeds, opening hours, invitation rules and seasonal events.
- Configure computer players, activity schedules, spending limits and permitted strategies.
- Manage staff permissions, review reports and investigate player issues with an audit trail.
- Configure registration, authentication, payment options, shop limits and support policies.
- Monitor service health, back up player data and rehearse recovery before opening a server.

## Private servers

Browse the [server directory](docs/private-servers.md) for community universes, their rules and how to list your own.

[Documentation](docs/README.md) · [Support](support.md) · [Report a security issue privately](security.md)

## License

Universus is available under the [MIT License](license.md). Copyright © 2025 supermarsx.
