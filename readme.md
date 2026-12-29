# Universus

[![CI](https://img.shields.io/github/actions/workflow/status/supermarsx/universus/ci.yml?branch=main&style=flat-square&label=CI)](https://github.com/supermarsx/universus/actions/workflows/ci.yml) [![Demos](https://img.shields.io/github/actions/workflow/status/supermarsx/universus/pages.yml?branch=main&style=flat-square&label=Demos)](https://github.com/supermarsx/universus/actions/workflows/pages.yml) [![Binaries](https://img.shields.io/github/actions/workflow/status/supermarsx/universus/release.yml?branch=main&style=flat-square&label=Binaries)](https://github.com/supermarsx/universus/actions/workflows/release.yml) [![GHCR](https://img.shields.io/github/actions/workflow/status/supermarsx/universus/ghcr.yml?branch=main&style=flat-square&label=GHCR)](https://github.com/supermarsx/universus/actions/workflows/ghcr.yml) [![MIT license](https://img.shields.io/badge/license-MIT-438074?style=flat-square)](license.md)

**Build a space empire in your browser.** Start with one planet, power your first mine and send a scout to meet your neighbours. Your colony keeps producing resources and your fleets keep flying while you’re away.

[**Play the demo**](https://supermarsx.github.io/universus/) · [**Explore the admin demo**](https://supermarsx.github.io/universus/admin/) · [Player guide](docs/player-guide/README.md) · [Host a universe](docs/server-admin/README.md)

[![Universus gameplay showing a colony and its resources](docs/images/gameplay.webp)](https://supermarsx.github.io/universus/)

Take command of Vela’s eight planets and two moons. Try a battle in the simulator, then switch to the admin demo to see how staff handle reports in the same universe.

> Both demos use fictional data. Some actions are simulated or unavailable and may show errors. Reloading resets your changes.

## Features

- **Build colonies.** Balance metal, crystal, deuterium and energy. Queue upgrades and research new ships, engines and shields.
- **Explore the galaxy.** Found colonies, send expeditions, spy on rivals and recycle debris. Build jump gates to move fleets between moons.
- **Plan battles.** Simulate a fight before committing your fleet, coordinate attacks and defences with allies, then review the combat report.
- **Find your people.** Trade resources, chat with neighbours, join an alliance, negotiate pacts and manage a shared treasury.
- **Make it yours.** Earn achievements, collect avatars, customise your theme and choose which events deserve a browser alert.
- **Play on your schedule.** Set vacation dates or join a universe with limited play hours. Choose from six languages.
- **Run your own universe.** Choose the pace, invite players, schedule bonus weekends and organise seasons with prizes. Staff can review reports and appeals from a separate admin dashboard.

## Quick start

For a solo colony on Windows, macOS or Linux, sign in to GitHub and open a successful [Release binaries build](https://github.com/supermarsx/universus/actions/workflows/release.yml). Download the artifact for your system, [verify and extract it](docs/standalone.md#download-and-verify), then open a terminal in the folder containing the programs.

| System | Start your colony |
| --- | --- |
| Windows PowerShell | `.\universus-local.exe serve --data "$HOME\Universus\alpha"` |
| macOS or Linux | `./universus-local serve --data "$HOME/Universus/alpha"` |

Open [your colony](http://127.0.0.1:8787/) and build a solar plant and a metal mine. Press **Ctrl+C** to stop. Run the same command to resume your saved game.

For multiplayer, [try the full game locally](docs/local-multiplayer.md) or [set up a server](docs/server-admin/install.md).

## Private servers

Browse the [server directory](docs/private-servers.md) for community universes, their rules and how to list your own.

[Documentation](docs/README.md) · [Support](support.md) · [Report a security issue privately](security.md) · [MIT licence](license.md)
