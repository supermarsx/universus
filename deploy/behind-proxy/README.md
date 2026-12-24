# Behind a reverse proxy, next to other apps

For a server where a reverse proxy runs in a container and adds TLS, such as Nginx Proxy Manager, and where other apps must not notice the game. `scripts/deploy/deploy.sh` does the work. The game publishes no port of the machine, has limits for processors and memory, and only its site joins the network of the proxy. Everything that is the same for every installation is in the [guide for server admins](../../docs/server-admin/README.md), and [before-launch.md](../../docs/before-launch.md) says what real players need.

Names and addresses of a server never go into git. They are in the folder `.deploy.local`, which git and Docker ignore.

## Installing

You need Linux, root, Docker with Compose 2.24.4 or later, and 60 GB of free disk space. In the checkout:

```bash
bash scripts/deploy/deploy.sh init
bash scripts/deploy/deploy.sh deploy
```

`init` asks for the particulars and writes them to `.deploy.local/deploy.env`; `--help` shows the options that answer instead. `deploy` compiles for many minutes, with half of the processors unless you say otherwise, makes `.env` and `secrets/` with new random values, and waits until the game is healthy.

Then:

1. Move `secrets/backup-key.txt` away from the server, together with copies of `.env` and `.deploy.local/deploy.env`. Without that key no backup can be opened.
2. Make [the entry in the proxy](../../docs/server-admin/reverse-proxy.md#nginx-proxy-manager), and look once whether the game sees [the addresses of players](../../docs/server-admin/reverse-proxy.md#addresses-of-players). Registration is open to everybody from then on; [how to change that](../../docs/server-admin/reverse-proxy.md#who-may-come-in).
3. Make [the first administrator](../../docs/server-admin/install.md#first-administrator). The admin site has no public address at first; [how to reach it](../../docs/server-admin/staff.md#installed-with-deploysh).
4. Switch on [mail](../../docs/server-admin/providers.md#mail) and what else you want in `.env`, and run `deploy` again. For a trial [without mail](../../docs/server-admin/install.md#without-a-mail-server), confirm the addresses by hand.

## Every day

| Task | Command, after `bash scripts/deploy/deploy.sh` |
| --- | --- |
| State | `compose ps` |
| Log | `compose logs --tail 100 rust-api-gateway` |
| Backups in order? | `compose exec backup /opt/universus/database/scripts/backup/check.sh` |
| Stop, start | `compose stop`, `compose up -d --wait` |
| Update | `deploy`, after `git pull --ff-only` and a look at [what is new](../../docs/server-admin/upgrade.md#what-is-new) |
| Every two months | `deploy --renew-tokens` |

Plain `docker compose` does not know the settings and refuses. For scripts that call it, put `with` in front, for example `bash scripts/deploy/deploy.sh with sh scripts/backup/recover.sh settle`.

### Going back

An update stops the game for some minutes. If it changes the database, an encrypted dump is stored first, and without one nothing is changed. If a step fails, get the earlier version with `git checkout`, bring `backup-key.txt` back for this, and then:

```bash
bash scripts/deploy/deploy.sh compose build
bash scripts/deploy/deploy.sh with sh scripts/backup/recover.sh rollback --identity backup-key.txt
bash scripts/deploy/deploy.sh with sh scripts/backup/recover.sh settle
bash scripts/deploy/deploy.sh with sh scripts/backup/recover.sh release
bash scripts/deploy/deploy.sh compose up -d --wait
```

[Going back](../../docs/server-admin/upgrade.md#going-back) explains the steps. The backups are in a volume on the same disk; copy them elsewhere if the game matters to you.

## Removing

This deletes the game, all players and all backups, and nothing of other apps. Take the entry out of the proxy first. `<project>` is the value of `PROJECT`.

```bash
bash scripts/deploy/deploy.sh compose down --volumes --rmi local
docker image rm <project>-database:local <project>-local-env
```

Then delete the checkout. The build cache of Docker stays, because it is shared with the other apps. Never use `docker system prune` on such a server.

## Before you upload changes

This repository is public. `scripts/deploy/check-public.sh` looks for keys, tokens, private addresses and your own words in everything that an upload would add. Your words are the lines of `.deploy.local/private-words.txt`, for example the domain and the name of the server; without that list it refuses.

```bash
bash scripts/deploy/check-public.sh
bash scripts/deploy/check-public.sh --install-hook
```

The second line makes git do it before every push.
