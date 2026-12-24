# Behind a reverse proxy, next to other apps

For a server where a reverse proxy runs in a container and adds TLS, such as Nginx Proxy Manager, and where other apps must not notice the game. The command [`universus`](../../docs/server-admin/command.md) does the work. The game publishes no port of the machine, has limits for processors and memory, and only its site joins the network of the proxy. Everything that is the same for every installation is in the [guide for server admins](../../docs/server-admin/README.md), and [before-launch.md](../../docs/before-launch.md) says what real players need.

Names and addresses of a server never go into git. They are in the folder `.deploy.local`, which git and Docker ignore.

## Installing

You need Linux, an account that may use Docker, Docker with Compose 2.24.4 or later, and 60 GB of free disk space. In the checkout:

```bash
./universus init --site proxy
./universus deploy
```

`init` asks for the particulars and writes them to `.deploy.local/deploy.env`; `./universus help init` shows the options that answer instead. `deploy` compiles for many minutes, with half of the processors unless you say otherwise, makes `.env` and `secrets/` with new random values, and waits until the game is healthy.

Then:

1. Move `secrets/backup-key.txt` away from the server, together with copies of `.env` and `.deploy.local/deploy.env`. Without that key no backup can be opened.
2. Make [the entry in the proxy](../../docs/server-admin/reverse-proxy.md#nginx-proxy-manager), and look once whether the game sees [the addresses of players](../../docs/server-admin/reverse-proxy.md#addresses-of-players). Registration is open to everybody from then on; [how to change that](../../docs/server-admin/reverse-proxy.md#who-may-come-in).
3. Register on the site, and make yourself the first administrator with `./universus staff first NAME`. The admin site has no public address; `./universus staff open` shows the way there.
4. Switch on [mail](../../docs/server-admin/providers.md#mail) and what else you want, and run `./universus deploy` again. For a trial [without mail](../../docs/server-admin/install.md#without-a-mail-server), confirm the addresses with `./universus player verify-email NAME`.

## Every day

| Task | Command |
| --- | --- |
| State | `./universus status` |
| Find a fault | `./universus doctor` |
| Log | `./universus logs rust-api-gateway` |
| Backups in order? | `./universus backup check` |
| Stop, start | `./universus stop`, `./universus start` |
| Update | `./universus update`, after a look at [what is new](../../docs/server-admin/upgrade.md#what-is-new) |
| Every two months | `./universus keys renew` |

Plain `docker compose` does not know the settings and refuses. Use `./universus compose ps` instead. For scripts that call it, put `with` in front, for example `./universus with sh scripts/backup/recover.sh settle`.

`bash scripts/deploy/deploy.sh` with `init`, `deploy`, `check`, `compose` and `with` still works and calls the same command.

### Going back

An update closes the site for some minutes. If it changes the database, an encrypted dump is stored first, and without one nothing is changed. If the new version does not become healthy, the command goes back by itself, and nothing is lost.

To go back later: `./universus rollback`. It says first what would be lost. [Updating and going back](../../docs/server-admin/command.md#updating-and-going-back) explains it. The backups are in a volume on the same disk; copy them elsewhere if the game matters to you.

## Removing

This deletes the game, all players and all backups, and nothing of other apps. Take the entry out of the proxy first.

```bash
./universus uninstall --dry-run
./universus uninstall
```

The first line only shows what would go. Then delete the checkout. The build cache of Docker stays, because it is shared with the other apps. Never use `docker system prune` on such a server.

## Before you upload changes

This repository is public. `scripts/deploy/check-public.sh` looks for keys, tokens, private addresses and your own words in everything that an upload would add. Your words are the lines of `.deploy.local/private-words.txt`, for example the domain and the name of the server; without that list it refuses.

```bash
bash scripts/deploy/check-public.sh
bash scripts/deploy/check-public.sh --install-hook
```

The second line makes git do it before every push.
