# Installing

## What you need

- Linux with Docker Engine and Docker Compose 2.24.4 or later, and 60 GB of free disk space for building.
- A domain name, and a reverse proxy that adds TLS. Registration over plain HTTP is refused.
- A mail server that sends for you. Without one nobody can confirm an address or reset a password.
- A second disk or another machine for the backups, and two safe places for the key that opens them.

The steps below build images from source. To skip the build, follow the [prebuilt Docker image guide](../ghcr.md).

## Two ways

| Way | For whom |
| --- | --- |
| [With the command `universus`](#with-the-command) | Nearly everybody. It makes the keys, builds, starts and checks, and later it updates and goes back |
| [Step by step](#step-by-step) with `docker compose` | If you want to do each step yourself, or have Compose files of your own |

## With the command

1. **Get the source**, and enter its directory.

2. **Answer the questions**, and look at what the command wrote to `.deploy.local/deploy.env`:

   ```bash
   ./universus init
   ```

   It first asks for a name of the installation, and then where players come in:

   | Answer | For |
   | --- | --- |
   | `proxy` | A reverse proxy in a container, perhaps next to other apps; see also [Behind a reverse proxy](../../deploy/behind-proxy/README.md) |
   | `ports` | A reverse proxy on the machine itself |
   | `local` | A trial on your own computer, without TLS |

3. **Install:**

   ```bash
   ./universus deploy
   ```

   This makes `.env` and `secrets/`, with the keys of the backups, and compiles for many minutes. It ends when every service is healthy, and says where your proxy has to forward to.

4. **Move `secrets/backup-key.txt` to two safe places** away from this server, each with a copy of `.env` and of `.deploy.local/deploy.env`. Without the key no backup can be opened. `secrets/backup-check-key.txt` stays; step 4 [below](#step-by-step) says what it is for.

5. **Set up the [reverse proxy](reverse-proxy.md).**

6. **Set the rest**: mail, the terms, the place of the backups, and the address of the admin site if it gets a public one. The table in step 3 [below](#step-by-step) names these settings. The first four lines of it are done already. `config set` asks for the value and writes it to `.env`; `start` starts anew what the setting changes:

   ```bash
   ./universus config set EMAIL_PROVIDER_URL
   ./universus config check
   ./universus start
   ```

   The address of the site is not in `.env` but in `.deploy.local/deploy.env`, as `SITE_URL`; after a change there, run `./universus deploy`. Without `BACKUP_LOCATION` the backups are on the same disk as the game. The directory it names must belong to the user of the database; the line for that is in step 4 [below](#step-by-step).

7. **Check:**

   ```bash
   ./universus doctor
   ./universus backup check
   ```

   `doctor` looks at the machine, the network, the site and the services, and names a cure for each fault.

Then go on with the [first administrator](#first-administrator).

## Step by step

1. **Get the source**, and enter its directory.

2. **Make the settings.** This writes `.env` and `secrets/` with new random passwords, keys and worker tokens, and refuses to overwrite either.

   ```bash
   docker build -f crates/Dockerfile.service --target local-env -t universus-local-env .
   docker run --rm -v "$PWD:/out" universus-local-env
   ```

3. **Change these lines of `.env`.** Everything else can stay; [Settings](settings.md) explains each line.

   | Setting | Value |
   | --- | --- |
   | `MIGRATE_WITHOUT_BACKUP` | remove the line |
   | `PUBLIC_SITE_URL` | `https://` and your domain, without a path |
   | `REALTIME_ALLOWED_ORIGINS` | the same |
   | `ADMIN_SITE_URL` | the https address of the admin site; see [Staff](staff.md#where-the-admin-site-is) |
   | `TRUSTED_PROXIES` | the address the reverse proxy comes from; see [Reverse proxy](reverse-proxy.md#addresses-of-players) |
   | `EMAIL_PROVIDER_URL`, `EMAIL_FROM` and the others for mail | your mail server; see [Mail](providers.md#mail) |
   | `TERMS_VERSION`, `MINIMUM_AGE`, `TERMS_URL`, `PRIVACY_POLICY_URL` | decide these with legal advice first |

4. **Make the keys of the backups.** Do this on another machine if you can. Whoever has a private key can read every backup, and without one no backup can be opened.

   ```bash
   docker compose build database
   umask 077
   docker run --rm --entrypoint /opt/universus/database/scripts/backup/keys.sh universus-database:local > backup-key.txt
   docker run --rm --entrypoint /opt/universus/database/scripts/backup/keys.sh universus-database:local > backup-check-key.txt
   ```

   Keep `backup-key.txt` in two safe places away from this server, and delete it here. The check key stays: with it the server restores every new backup on trial. It can read the backups too, so without it a thief of the server has only the database, and with it also the last 30 days. If you do not want that, leave it out and try a restore by hand every month.

   Add to `.env`, with both public keys, which are in the files:

   ```env
   BACKUP_ENCRYPTION_RECIPIENT=age1...,age1...
   BACKUP_DATABASE_PASSWORD=<openssl rand -hex 24>
   BACKUP_VERIFY_IDENTITY_FILE=./backup-check-key.txt
   BACKUP_LOCATION=/srv/universus-backups
   ```

   `BACKUP_LOCATION` should be another disk than the one of the database. Create it for the user of the database, and protect the check key:

   ```bash
   sudo install -d -o 70 -g 70 -m 700 /srv/universus-backups
   sh scripts/deploy/protect-secrets.sh --backup backup-check-key.txt
   ```

   Without `BACKUP_LOCATION` the backups go to the volume `backup_data`.

5. **Start.** The database is created, and then every service.

   ```bash
   docker compose up -d --build --wait
   ```

6. **Set up the [reverse proxy](reverse-proxy.md)**, and close the other ports in the firewall in front of the machine.

7. **Check.** Both must say that all is well:

   ```bash
   docker compose ps
   docker compose exec backup /opt/universus/database/scripts/backup/check.sh
   ```

Then keep a copy of `.env` in the same safe places as `backup-key.txt`, now and after every change. A backup does not contain it. Without its keys players with a second factor cannot sign in, and stored privacy exports cannot be read.

## First administrator

1. Register on the site as a player.
2. Create the first superadmin on the server. This prints a code that works once, for one hour:

   ```bash
   ./universus staff first NAME
   ```

3. Show the way to the admin site. Its address is secret and appears nowhere else:

   ```bash
   ./universus staff open
   ```

   If the site has no public address, this names the tunnel to make on your own computer; see [Staff](staff.md#from-your-own-computer).

4. Open the link, and sign in with the email and password of that player. The site asks for the rest in turn: it turns on two-step sign-in with your authenticator app, shows recovery codes to keep, and asks for the code from step 2.

Installed step by step? Then the commands for 2 and 3 are:

```bash
docker compose exec rust-admin-api service staff superadmin <username>
docker compose exec rust-admin-api service staff address
```

An account without a password, made through Google or another provider, needs one first: use "Forgot password" in the game.

Do the same for a second person. Some decisions need two; see [Staff](staff.md).

## First universe

A new database already has one, "Universus Prime", open for registration. Rename it or make others on the page "Universes" of the admin site; see [Universes and databases](universes.md).

## Without a mail server

For a trial only. A new player can play, but not trade, buy, write messages, chat or join attacks, and is locked out after 7 days. Confirm the address of a tester by hand:

```bash
./universus player verify-email NAME
```

Installed step by step:

```bash
docker compose exec rust-admin-api service player verify-email <username> --json
```

## Services without containers

The programs also run without Docker. You then need PostgreSQL and the settings under [Not passed on by Compose](settings.md#not-passed-on-by-compose).

A service listens on 127.0.0.1, so only its own machine reaches it. If a reverse proxy, Prometheus or another service on a different machine has to reach it, set `LISTEN_ADDRESS` to the address of the machine in that private network, or to `0.0.0.0` for all of them. A value that is no IP address stops the start.

It counts for every port of the service, the one of `METRICS_PORT` too, which must never be reachable for the public: keep these ports closed in the firewall except for who needs them. `PRIVACY_WORKER_HEALTH_ADDR` names address and port of the privacy worker, and comes before `LISTEN_ADDRESS`.

If your database is not the one from the Compose file, run `database/scripts/migrate-db.sh` and then `database/scripts/service-role.sh` as the owner, and give the services a `DATABASE_URL` with `universus_service`. Do not apply SQL files one by one: the runner keeps their order, checksums and history.

## Database roles

| Role | Who uses it | What it may do |
| --- | --- | --- |
| `POSTGRES_USER` | `database-migrate`, the sharding worker and your own tools | Owns the tables |
| `universus_service`, a member of `universus_app` | The services | Reads and writes rows. It cannot change tables, migration records or existing entries of the staff audit log |
| `universus_backup` | The backups | Reads everything, changes nothing |

`database-migrate` creates the last two after the migrations, and sets their passwords at every start.
