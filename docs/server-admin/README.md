# Guide for server admins

For the person who runs Universus on a server for real players. To try the game on your own machine, start a [solo colony](../standalone.md) or [local multiplayer game](../local-multiplayer.md).

Read the first five in this order. The others are for the day you need them.

**Setting up**

1. [Installing](install.md): what you need, the installation, the first administrator, the first universe.
2. [Reverse proxy](reverse-proxy.md): TLS in front of the game, with Nginx Proxy Manager or nginx.
3. [Settings](settings.md): every setting, its default and what it does.
4. [Providers](providers.md): mail, SMS, payments, sign-in through other sites and the rest.
5. [Backups](backups.md): making them, copying them elsewhere, and restoring.

Then go through the [going-live list](../before-launch.md) before you let players in.

**Running it**

- [The command `universus`](command.md): one command for installing, updating, going back and the daily work, with Docker, Podman or without containers.
- [Staff](staff.md): the admin site, its address, roles, and staff who are locked out.
- [Universes and databases](universes.md): new universes, several database servers, moving a universe.
- [Watching](monitoring.md): what to look at, alerts, logs.
- [Upgrading](upgrade.md): a new version, and the way back.
- [Capacity](capacity.md): what to change when it gets slow.
- [Keys](keys.md): replacing passwords, keys and tokens; secret files; TLS inside the installation.
- [Privacy](privacy.md): what the law asks of you and what the game does for it.
- [When something is broken](troubleshooting.md): symptom, check, cure.

## How to read the commands

All commands run in the directory with `docker-compose.yml`. Two ways to install, two kinds of commands:

| You installed with | You use |
| --- | --- |
| [`./universus`](command.md), or `scripts/deploy/deploy.sh`, its earlier name | The lines with `./universus`; in PowerShell `.\universus.ps1` |
| `docker compose`, step by step | The lines with `docker compose`. To use the command from now on, let it [take the game over](command.md#if-the-game-runs-already) |

With the command, plain `docker compose` does not know the settings of the installation. Where a chapter has only a line for Compose or a script,

- instead of `docker compose ps` write `./universus compose ps`,
- in front of a script write `./universus with ...`, for example `./universus with sh scripts/backup/recover.sh settle`.

`./universus help` lists every command, and `--dry-run` shows what one would do and changes nothing. In the examples `NAME` is the name of a player.

Scripts for `sh` have a PowerShell twin where one is named. Where a command contains `$PWD`, Git Bash on Windows needs `MSYS_NO_PATHCONV=1` in front.

## What comes back regularly

| When | What |
| --- | --- |
| Every day, unless alerts reach you | `./universus status` or `docker compose ps`, and the [check of the backups](backups.md#is-all-well) |
| Every week | Updates of the operating system and of Docker |
| Every two months | [New tokens for the workers](keys.md#every-two-months). They end after 90 days |
| Every few months | [Practise a restore](backups.md#practising) |
| After every change of `.env` | Put a copy of it where the private backup key is |
