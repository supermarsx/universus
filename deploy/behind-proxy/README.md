# Behind a reverse proxy, next to other apps

For a server where a reverse proxy runs in a container and adds TLS, such as Nginx Proxy Manager, and where other apps must not notice the game. `scripts/deploy/deploy.sh` does the work. The game publishes no port of the machine, has limits for processors and memory, and only its site joins the network of the proxy. The general guide is [docs/DEPLOYMENT.md](../../docs/DEPLOYMENT.md), and [before-launch.md](../../docs/before-launch.md) says what real players need.

Names and addresses of a server never go into git. They are in the folder `.deploy.local`, which git and Docker ignore.

## Installing

You need Linux, root, Docker with Compose 2.24.4 or later, and 60 GB of free disk space. In the checkout:

```bash
bash scripts/deploy/deploy.sh init
bash scripts/deploy/deploy.sh deploy
```

`init` asks for the particulars and writes them to `.deploy.local/deploy.env`; `--help` shows the options that answer instead. `deploy` compiles for many minutes, with half of the processors unless you say otherwise, makes `.env` and `secrets/` with new random values, and waits until the game is healthy.

Then move `secrets/backup-key.txt` away from the server, together with copies of `.env` and `.deploy.local/deploy.env`. Without that key no backup can be opened.

## The entry in the proxy

One entry is enough. Pages, API, live updates and pictures all go through the site. In Nginx Proxy Manager:

| Field | Value |
| --- | --- |
| Domain Names | the name in `SITE_URL` |
| Scheme, Forward Hostname, Forward Port | `http`, the value of `SITE_ALIAS`, `3005` |
| Websockets Support | on |
| Cache Assets, Block Common Exploits | off: the first could store what belongs to one player, the second may refuse valid links |
| SSL | your certificate, Force SSL on. HSTS off, because the site sends it itself |
| Custom Locations, Advanced | empty. One `proxy_set_header` there can switch off the headers that the manager sends by itself |

Another proxy must pass on `Host`, append the address of the browser to `X-Forwarded-For`, set `X-Forwarded-Proto` to https, and allow websockets.

**Addresses of players.** The game believes `X-Forwarded-For` only from the container `PROXY_CONTAINER`, so nobody can forge an address, and each address has limits of its own. Look at the access log of the proxy once: it must show your own public address. If it shows one from inside the network, something else stands in front, and all players share one limit. Then add the address of that to `EXTRA_TRUSTED_PROXIES`, and deploy again.

**Who may come in.** Registration is open to everybody as soon as the entry exists, 5 accounts an hour for each address. No setting closes it. To keep strangers out, restrict the entry in the proxy to the addresses of your testers. To stop new accounts only, close registration of every universe, on the page "Universes" of the admin site or with:

```bash
bash scripts/deploy/deploy.sh compose exec database psql -U postgres universus_rpg -c "UPDATE universes SET registration_open = false"
```

## Without a mail server

Nobody can confirm an address or reset a password then. A new player can play, but not trade, buy, write messages, chat or join attacks, and is locked out after 7 days. Confirm the addresses of your testers by hand:

```bash
bash scripts/deploy/deploy.sh compose exec database psql -U postgres universus_rpg -c "UPDATE users SET email_verified = true WHERE username = '<username>'"
```

Mail, payments and the rest are switched on in `.env`; see `.env.example`.

## First staff account and first universe

1. Register on the site like a player, and confirm the address as above.
2. Make this account superadmin, which prints a code for one hour. The second command prints the secret path of the admin site:

   ```bash
   bash scripts/deploy/deploy.sh compose exec rust-admin-api service staff superadmin <username>
   bash scripts/deploy/deploy.sh compose exec rust-admin-api service staff address
   ```

3. The admin site has no public address. Print the one it has inside the server, which changes with every update:

   ```bash
   docker inspect -f '{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}' $(bash scripts/deploy/deploy.sh compose ps -q rust-admin-web)
   ```

   On your own computer, with that address, and leave it open:

   ```bash
   ssh -L 4305:<address>:3006 root@<server>
   ```

   Open `http://localhost:4305/<secret path>`, sign in, set up the second factor, and enter the code.
4. A new database already has a universe, "Universus Prime". More are made on the page "Universes".

**Publishing the admin site later.** It always demands the secret path and a second factor. In addition: a host name of its own as `ADMIN_SITE_URL` in `.env`, with https; a file `.deploy.local/compose.yml` that puts `rust-admin-web` on the networks `default` and `proxy` with an alias, and empties its `METRICS_PORT`; and an entry in the proxy for port 3006, restricted to the addresses of staff, without an access log, which would hold the secret path.

## Every day

| Task | Command, after `bash scripts/deploy/deploy.sh` |
| --- | --- |
| State | `compose ps` |
| Log | `compose logs --tail 100 rust-api-gateway` |
| Backups in order? | `compose exec backup /opt/universus/database/scripts/backup/check.sh` |
| Stop, start | `compose stop`, `compose up -d --wait` |
| Update | `deploy`, after `git pull --ff-only` |
| Every two months | `deploy --renew-tokens` |

Plain `docker compose` does not know the settings and refuses. For scripts that call it, put `with` in front, for example `bash scripts/deploy/deploy.sh with sh scripts/backup/recover.sh settle`.

### Going back

An update stops the game for some minutes. If it changes the database, an encrypted dump is stored first, and without one nothing is changed. If a step fails, get the earlier version with `git checkout`, and then:

```bash
bash scripts/deploy/deploy.sh compose build
bash scripts/deploy/deploy.sh with sh scripts/backup/recover.sh rollback --identity backup-key.txt
bash scripts/deploy/deploy.sh with sh scripts/backup/recover.sh settle
bash scripts/deploy/deploy.sh with sh scripts/backup/recover.sh release
bash scripts/deploy/deploy.sh compose up -d --wait
```

[Going back after a failed upgrade](../../docs/DEPLOYMENT.md#going-back-after-a-failed-upgrade) explains the steps. The backups are in a volume on the same disk; copy them elsewhere if the game matters to you.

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
