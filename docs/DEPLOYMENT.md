# Running Universus

For trying the game on your own machine, follow [readme.md](../readme.md). This
guide is for a server with real players. First read [what you must
supply](before-launch.md); daily work is in [operations.md](operations.md). All commands run in the directory with
`docker-compose.yml`. Those for `sh` have a PowerShell twin where one is named.

- [Installing](#installing)
- [First administrator](#first-administrator)
- [Upgrading](#upgrading) and [going back](#going-back-after-a-failed-upgrade)
- [Backups](#backups)
- [Restoring](#restoring)
- [Replacing passwords, keys and tokens](#replacing-passwords-keys-and-tokens)
- [Secret files](#secret-files)
- [TLS inside the installation](#tls-inside-the-installation)
- [Reference](#reference): database roles, signing keys, admin site, privacy worker,
  several databases
- [Looking after it](#looking-after-it)

## Installing

You need Linux with Docker Engine and Docker Compose 2.24.4 or later, a domain
name, and a reverse proxy that adds TLS. If that proxy runs in a container, next to
other apps, one script does all of the following: see
[Behind a reverse proxy](../deploy/behind-proxy/README.md).

1. **Get the source**, and enter its directory.

2. **Make the settings.** This writes `.env` and `secrets/` with new random
   passwords, keys and worker tokens, and refuses to overwrite either. The first run
   compiles everything, which takes several minutes.

   ```bash
   docker build -f crates/Dockerfile.service --target local-env -t universus-local-env .
   docker run --rm -v "$PWD:/out" universus-local-env
   ```

3. **Change these lines of `.env`.** Everything else in it can stay; `.env.example`
   explains every setting.

   | Setting | Value |
   | --- | --- |
   | `MIGRATE_WITHOUT_BACKUP` | remove the line |
   | `PUBLIC_SITE_URL` | `https://` and your domain, without a path |
   | `REALTIME_ALLOWED_ORIGINS` | the same |
   | `ADMIN_SITE_URL` | the https address of the admin site, see [below](#the-admin-site) |
   | `TRUSTED_PROXIES` | the address the reverse proxy comes from. For a proxy on this machine that is the gateway of the Compose network: `docker network inspect <project>_default` |
   | `EMAIL_PROVIDER_URL`, `EMAIL_FROM` ... | your mail server; without it nobody can reset a password |
   | `TERMS_VERSION`, `MINIMUM_AGE`, `TERMS_URL`, `PRIVACY_POLICY_URL` | decide these with legal advice first |

4. **Make the keys of the backups.** Do this on another machine if you can. Whoever
   has a private key can read every backup, and without one no backup can be opened.

   ```bash
   docker compose build database
   umask 077
   docker run --rm --entrypoint /opt/universus/database/scripts/backup/keys.sh universus-database:local > backup-key.txt
   docker run --rm --entrypoint /opt/universus/database/scripts/backup/keys.sh universus-database:local > backup-check-key.txt
   ```

   Keep `backup-key.txt` in two safe places away from this server, and delete it
   here. The check key stays: with it the server restores every new backup on trial.
   It can read the backups too, so without it a thief of the server has only the
   database, and with it also the last 30 days. If you do not want that, leave it out
   and try a restore by hand every month.

   Add to `.env`, with both public keys, which are in the files:

   ```env
   BACKUP_ENCRYPTION_RECIPIENT=age1...,age1...
   BACKUP_DATABASE_PASSWORD=<openssl rand -hex 24>
   BACKUP_VERIFY_IDENTITY_FILE=./backup-check-key.txt
   BACKUP_LOCATION=/srv/universus-backups
   ```

   `BACKUP_LOCATION` should be another disk than the one of the database. Create it
   for the user of the database, and protect the check key:

   ```bash
   sudo install -d -o 70 -g 70 -m 700 /srv/universus-backups
   sh scripts/deploy/protect-secrets.sh --backup backup-check-key.txt
   ```

   Without `BACKUP_LOCATION` the backups go to the volume `backup_data`.

5. **Start.** The databases are created, and then every service.

   ```bash
   docker compose up -d --build --wait
   ```

6. **Reverse proxy.** Only port 8080 (`WEB_PORT`) needs to be reachable for players;
   pages, API and live updates all go through it. For nginx:

   ```nginx
   map $http_upgrade $connection_upgrade { default upgrade; '' close; }
   server {
       listen 443 ssl;
       server_name play.example.com;
       # ssl_certificate and ssl_certificate_key, for example from certbot
       location / {
           proxy_pass http://127.0.0.1:8080;
           proxy_http_version 1.1;
           proxy_set_header Host $host;
           proxy_set_header Upgrade $http_upgrade;
           proxy_set_header Connection $connection_upgrade;
           proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
           proxy_set_header X-Forwarded-Proto https;
           proxy_read_timeout 120s;
       }
   }
   ```

   Compose publishes 8080 and the ports of the gateways (3300, 4301, 4303, 4304) on
   every address of the machine, and Docker goes around the usual firewall tools.
   Close them in the firewall in front of the machine.

7. **Check.** Both must say that all is well:

   ```bash
   docker compose ps
   docker compose exec backup /opt/universus/database/scripts/backup/check.sh
   ```

Then keep a copy of `.env` in the same safe place as `backup-key.txt`, now and after
every change. A backup does not contain it. Without its keys players with a second
factor cannot sign in, and stored privacy exports cannot be read.

## First administrator

Register as a player first. Staff rights come from roles; create the first superadmin
on the server:

```bash
docker compose exec rust-admin-api service staff superadmin <username>
```

It prints a code that works once, for one hour. Then show the address of the
admin site, which is secret and appears nowhere else:

```bash
docker compose exec rust-admin-api service staff address
```

Open it and sign in with the email and password of that player. The site asks
for the rest in turn: it turns on two-step sign-in with your authenticator app,
shows recovery codes to keep, and asks for the code from the first command. An
account without a password, made through Google or another provider, needs one
first: use "Forgot password" in the game.

Later, `service staff list` shows all staff,
`service staff code <username>` prints a new code,
`service staff reset-second-factor <username>` helps somebody who lost the
authenticator, and `service staff allow-all-addresses` undoes an address list
that locks everyone out.

## Upgrading

1. Read the [upgrade notes](upgrade-notes.md), and compare your `.env` with the new
   `.env.example`. Two settings that older installations lack:
   - `DATABASE_SERVICE_PASSWORD` (`openssl rand -hex 24`). Compose does not start
     without it.
   - The `BACKUP_` settings [above](#installing). Without them an upgrade that changes
     the database is refused. If this very upgrade brings the backups, make one by
     hand first: `docker compose exec database pg_dump -Fc -U postgres universus_rpg > before.dump`,
     and set `MIGRATE_WITHOUT_BACKUP=yes` for this one time.
2. Remember the version you have, with `git rev-parse HEAD`, and get the new one.
3. Build while the game still runs:

   ```bash
   docker compose build
   ```

4. Stop the services, then start the new ones. Old and new versions must never run
   side by side.

   ```bash
   docker compose down
   docker compose up -d --wait
   ```

`database-migrate` first stores an encrypted dump of the database, and only then
applies the new steps, each one completely or not at all. If the dump fails, nothing
is changed. If a step fails, the services do not start, and
`docker compose logs database-migrate` says why.

Since a version with secret files for one user only, run
`sh scripts/deploy/protect-secrets.sh secrets/*.jwt` once; see [Secret files](#secret-files).

### Going back after a failed upgrade

If a step fails, the steps before it stay. The earlier version may not work with them,
so the dump from before the upgrade goes back in place:

1. Get the earlier version again: `git checkout <version>` and `docker compose build`.
2. Put the dump in place, and open the game:

   ```bash
   sh scripts/backup/recover.sh rollback --identity backup-key.txt
   sh scripts/backup/recover.sh settle
   sh scripts/backup/recover.sh release
   docker compose up -d --wait
   ```

   In PowerShell: `./scripts/backup/recover.ps1 rollback -Identity backup-key.txt`, and
   then the same words.

This uses the dump from before the first try, even if you tried the upgrade more than
once. The database as the upgrade left it stays as `universus_rpg_before_rollback`. If
people played on the new version already, `settle` reads from it what happened
since, as it does after a [restore](#restoring). Delete it with `recover.sh clean`.

If the rollback itself fails, nothing was changed. Restore to a moment just before the
upgrade instead.

## Backups

The service `backup` and the databases themselves do this once
`BACKUP_ENCRYPTION_RECIPIENT` is set:

| What | When | Where below `BACKUP_LOCATION` |
| --- | --- | --- |
| Every change (the log of PostgreSQL) | after a minute at the latest | `<server>/<id>/wal` |
| A whole copy of each server, with a dump per database | every 24 hours, and after a restore | `<server>/<id>/base` |
| The list of erased accounts | within a minute of an erasure | `<server>/<id>/erasures` |
| A dump | before each upgrade that changes the database | `<server>/<id>/before-migration` |

With the check key, each new copy is restored on trial, every table is read, and the
dump is loaded into an empty database.

Everything is encrypted before it is written. After `BACKUP_KEEP_DAYS` days (30) it is
deleted; the newest copy stays in any case. Erased people are in the backups for that
long, so the privacy page of a player names the number, and more than 180 is refused.

**Keep a copy somewhere else.** A backup on the machine it protects does not survive a
fire or a thief. Nothing here sends anything anywhere: copy the directory with a tool of
your choice, for example `rsync -a --delete` started from the other machine every few
minutes. The files are encrypted, and a file without `.partial` in its name is complete.

Settings: `BACKUP_ARCHIVE_SECONDS` (60) is the most that a loss of the whole machine
costs, `BACKUP_INTERVAL_HOURS` (24), `BACKUP_KEEP_DAYS` (30). `BACKUP_SERVERS` names every
server, `main=database` if empty. With a second shard:
`main=database,shard-2=database-shard-2`. Never rename one.

**Is all well?** This says so, or what is wrong, and ends with 1 then:

```bash
docker compose exec backup /opt/universus/database/scripts/backup/check.sh
```

The container is `unhealthy` in the same cases. With `--profile monitoring`, Prometheus
collects the same as metrics, and `observability-service/backup-alerts.yml` has the
alerts:

| Alert | What to do |
| --- | --- |
| `BackupsAreOff` | set `BACKUP_ENCRYPTION_RECIPIENT` |
| `BackupServiceDown` | `docker compose up -d backup`, then its log |
| `BackupMissingOrOld`, `BackupFailed` | the log of `backup`; usually the disk is full. It tries again every ten minutes |
| `BackupDoesNotRestore`, `BackupNotTried` | the newest backup is not to be relied on. See `/backup/status/<server>.verify.log`; a new copy: `docker compose exec backup sh -c 'echo 0 > /backup/status/main.success'` |
| `ArchiveBehind` | the log of the database names the reason. PostgreSQL keeps the changes until they can be stored, so its disk fills up |
| `BackupCannotReachDatabase` | the database is down, or `docker compose up database-migrate` has to set the password again |
| `ErasureListNotStored` | the log of `backup`. Do not restore before it is in order |

## Restoring

For a lost machine, a broken database, or a mistake that has to be undone. You need
`.env`, the directory with the backups, and `backup-key.txt`. On a new machine, first do
steps 1 and 2 of [Installing](#installing) with your old `.env` and `secrets/`
instead of new ones, put the backups at `BACKUP_LOCATION`, and run
`docker compose build`.

```bash
sh scripts/backup/recover.sh restore --to newest --identity backup-key.txt
sh scripts/backup/recover.sh settle
sh scripts/backup/recover.sh release
docker compose up -d --wait
```

In PowerShell: `./scripts/backup/recover.ps1 restore -To newest -Identity backup-key.txt`,
then the same words.

- **`restore`** stops everything and restores the directory and all shards to one and the
  same moment. That is the newest one that all of them have, or yours:
  `--to 2026-12-22T18:30:00Z`, always in UTC. A moment that one of them does not reach any
  more is refused before a database is changed, with the newest possible one. What was there before is kept in the volume
  `<project>_recovery_scratch`, which needs room for all databases twice.
- **`settle`** takes care of what happened after that moment, see below. It can be
  repeated.
- **`release`** compares the directory with the shards, repairs what differs, and lets the
  services in. Until then the databases refuse them, so an early `docker compose up` does no
  harm.
- **`recover.sh clean`** deletes the old databases. Do it when you are sure that you do not
  need to go back further, and within 30 days: erased people may be in them.

**Only one server is lost.** `--only shard-2` leaves the other servers of `BACKUP_SERVERS`
as they are; give it to `settle`, `release` and `clean` as well. Restore to `newest`, so
that the parts fit together, and do not start the services before `release`: the databases
that were not lost would let them in. If the directory has a database of its own, name it in
`BACKUP_SERVERS` and `DIRECTORY_OWNER_DATABASE_URL`.

**The services stopped long before you restore.** Add `--lost-until 2026-12-22T18:30:00Z`,
the time when they stopped. What was used between the last archived change and that time is
not known, so `settle` skips 20,000 numbers for each second of it. There are about 210
blocks of ten million numbers for accounts, planets and so on. `settle` shows how many are
left (`blocksLeft`), and refuses to use the last 50.

In a drill with two shards and 40 players on one machine, `restore` took 38 seconds,
`settle` 17, `release` 21, and the start 43. A large database takes longer, mostly for
copying it. The loss was the last 11 to 31 seconds of play, with the whole machine gone.
Right after the start many people sign in at once; some read "busy" and get in at the next
try.

### What happened after the chosen moment

Nobody gets the number of an account, message or order from the lost time, because old
links and payment gateways may still name it. Every restored shard goes on with new blocks
of numbers.

Everybody signs in again, players and staff, also on shards that were not restored. Links
in mails, codes, tokens for assistants and downloads from before are refused. Two kinds of
links go on working, for the person they were sent to: "undo the change of my address",
which is the way back from a stolen account, and the link that ends a kind of mail.

A second copy of the databases is restored up to the last change and only read. From it
and from the payment gateways, `settle` makes sure that nothing happens twice:

| | |
| --- | --- |
| Payments | Orders, refunds and notices since then come back as they were. What was paid and not credited is credited once. A refund that may be on its way is looked up at the gateway before it is asked for. Then all payments are compared with the gateways |
| Mail and SMS | What was sent stays sent. What was due and may have been sent is not sent (`restore_unclear`). What is due later goes out |
| Sign-ins | Everybody signs in again. Links from mails, codes and tokens for assistants stop working |
| Security | New passwords, second factors, blocked addresses, legal holds, withdrawn consents and withdrawn privacy requests stay. Staff rights that were taken away stay away; new ones are not given |
| Erased accounts | Erased again, also from the list kept with the backups |
| Numbers | Ids of orders, accounts and so on continue above the last one used |

The game itself is as it was at the chosen moment.

### What is left for you

`settle` prints a report. Its list `todo` names what only a person can do. An entry with
`"blocks": true` must be solved before `release`; then repeat `settle`.

| `what` | What to do |
| --- | --- |
| `accounts_lost` | They signed up too late to be in the backup. Announce that they have to sign up again |
| `payments_without_account` | Their orders. Refund what was paid on the pages of the gateway |
| `order_not_settled` (blocks) | The text says why; usually a gateway does not answer |
| `payments_not_compared` | Make no refunds until the page Payments of the admin site shows today's comparison as finished |
| `bans_to_repeat` | Ban them again on the admin site |
| `addresses_changed` | Their old mail address is back. Correct it if it is no longer theirs |
| `privacy_requests_lost` | Do what they asked, or have them ask again. The legal deadline runs from the first time |
| `erasures_to_confirm` | These players may have withdrawn their request to be erased. Ask them, and approve nothing before. Without a second copy an erasure that staff had approved is carried out only after 7 days; until then the player can withdraw it. The legal deadline runs from the first request |
| `staff_rights` (blocks) | Name a superadmin as the text says |
| `erasure_failed` (blocks) | The text says why |
| `erasure_unclear` | The list of erasures names the number of an account that is younger than the erasure. Usually that is somebody else. If it is the same person, for example because a clock was wrong, erase the account on the admin site |
| `universe_not_here_yet` | A universe was moved to this shard after the chosen moment. Choose a moment after the move, or compare by hand |
| `no_lost_database` | There was no second copy (`--without-lost`). Compare payments, refunds, bans and staff rights since then by hand |

Then tell the players which time was lost.

### Practising

Try this every few months, on another machine, with a copy of the backups and `.env`. Leave
the mail, SMS and payment settings empty there, so that it cannot reach anybody.

## Replacing passwords, keys and tokens

Change the setting in `.env`, then do what is in the table. `up` means
`docker compose up -d --wait`; the game is away for about a minute. If it names a service as
unhealthy that only waited for another one, repeat it once. Keep the copy of `.env` up to date.

| Setting | How, and what it does |
| --- | --- |
| `DATABASE_SERVICE_PASSWORD` | `up`. The services are down for a moment. Also change it in `SHARD_DATABASES` and `DIRECTORY_DATABASE_URL` |
| `BACKUP_DATABASE_PASSWORD` | `up` |
| `POSTGRES_PASSWORD` | See [below](#password-of-the-database-owner) |
| `RABBITMQ_PASSWORD` | First `docker compose exec rabbitmq rabbitmqctl change_password universus <new>`, then `.env` and `up` |
| `GRAFANA_ADMIN_PASSWORD` | `docker compose exec grafana grafana cli admin reset-admin-password <new>`; the setting counts only at the first start |
| Worker tokens (`..._TOKEN`, `secrets/*.jwt`) | They end after 90 days, so do this **every two months**: `docker run --rm -v "$PWD:/out" universus-local-env renew`, then `docker compose up -d --force-recreate --wait` |
| `AUTH_JWT_...` (signing key) | See [below](#signing-key) |
| `AUTH_ACTION_TOKEN_KEY` | `up`. Links in mails that are on their way stop working |
| `AUTH_SECOND_FACTOR_KEYS` | Put the new key first and keep the old one: `new:<key>,old:<key>`, then `up`. An old key can go when nobody uses it any more |
| `AUTH_SESSION_DIGEST_KEY` | Only if it is known to somebody. `up`. All recovery codes of second factors stop working, and the counts of failed sign-ins start again |
| `COMMUNICATION_EVIDENCE_HMAC_KEY_BASE64` | Only if it is known to somebody. `up`. Addresses that must not get mail any more are recognised by it, so they are forgotten |
| `COMMUNICATION_PHONE_CODE_KEY` | `up`. Codes that are on their way stop working |
| `PRIVACY_EXPORT_KEYRING_JSON` | Add the new key, `up`, then change `PRIVACY_EXPORT_ACTIVE_KEY_ID`, `up`. Remove the old key when all exports made with it have expired (7 days) |
| `PRIVACY_REQUEST_IP_PEPPER` | `up`. Older requests can no longer be compared by address |
| Keys of payment gateways, mail, SMS, sign-in providers | Make the new one there, change `.env`, `up`, then delete the old one there. `STRIPE_WEBHOOK_SECRETS`, `PAYPAL_WEBHOOK_IDS` and `ADYEN_HMAC_KEYS` take several values, so the old and the new one can both count for a while |
| `BACKUP_ENCRYPTION_RECIPIENT` | Make new keys as in [Installing](#installing), change `.env`, `up`. Keep the old private key as long as backups made with it exist (30 days). If the old key is known to somebody, delete the old backups once a new one is made |
| Certificates inside the installation | See [TLS](#tls-inside-the-installation) |
| Address of the admin site | `docker compose exec rust-admin-api service staff rotate-address` |

If somebody may have read the whole `.env`, stop the game, replace all of them, and then the
password of the database owner.

### Password of the database owner

PostgreSQL reads `POSTGRES_PASSWORD` only when a database is created. Change it in `.env`,
in `DATABASE_URL` and in `SHARD_OWNER_DATABASES`, then:

```bash
docker compose up -d --no-deps --wait database
docker compose exec database sh -c 'echo "ALTER ROLE CURRENT_USER PASSWORD :'"'p'"'" | psql -U "$POSTGRES_USER" -d postgres -v p="$POSTGRES_PASSWORD"'
docker compose up -d --wait
```

Do the first two for `database-shard-2` as well, if you have one.

### Signing key

1. `docker run --rm --entrypoint auth-keygen universus-local-env 2027-01` prints a new pair,
   named after the month.
2. In `.env`, put the new public key behind the old one:
   `AUTH_JWT_VERIFICATION_KEYS=<old entry>,2027-01:<public key>`, and `up`.
3. Set `AUTH_JWT_SIGNING_KEY_ID` and `AUTH_JWT_PRIVATE_KEY_BASE64` to the new values, and
   renew the worker tokens as in the table.
4. After 30 days, when no token of the old key is left, remove its entry, and `up`. If the old
   key is known to somebody, do this at once; everybody has to sign in again.

## Secret files

The services run as user 10001 without any privileges, on a read-only file
system. Compose mounts a secret file with the owner and mode it has on the host; the entries
`mode:` and `uid:` in `docker-compose.yml` count only in Swarm. So on Linux a secret file
belongs to the user who reads it, and nobody else can read it:

| File | Owner | Mode |
| --- | --- | --- |
| `secrets/*.jwt`, and files named by a setting that ends with `_FILE` | 10001 | 0400 |
| `backup-check-key.txt` | 70 | 0400 |
| `.env`, `secrets/internal-tls/*.key` | you | 0600 |

`local-env` sets that. After you wrote a file yourself, and once after an upgrade from a
version that had them at 0444:

```bash
sh scripts/deploy/protect-secrets.sh secrets/*.jwt
sh scripts/deploy/protect-secrets.sh --backup backup-check-key.txt
```

It needs no `sudo`, only the right to use Docker, and it tries whether the service can read the
file. You cannot read the files yourself any more. To change one, delete it and write a new one.
Docker Desktop on Windows and macOS shows every file to every container; there is nothing
to do.

## TLS inside the installation

PostgreSQL, Redis and RabbitMQ talk to the services without encryption, inside the network of
Compose, which nobody else is on. If they run on other machines, or you want it anyway:

```bash
sh scripts/deploy/internal-tls.sh secrets/internal-tls
```

makes an authority of your own and a certificate for each. Move `ca.key` to a safe place.
Then in `.env`:

```env
COMPOSE_FILE=docker-compose.yml:docker-compose.tls.yml
INTERNAL_TLS_DIR=./secrets/internal-tls
DATABASE_URL_OPTIONS=?sslmode=verify-full
```

(on Windows with `;` between the files), and add `?sslmode=verify-full` to every address in
`SHARD_DATABASES`, `DIRECTORY_DATABASE_URL` and `SHARD_OWNER_DATABASES`. After
`docker compose up -d --force-recreate --wait` the three refuse connections without TLS, and every service checks
certificate and name. With a wrong one it does not start, and says so. The certificates last two
years; run the script again before that, with `ca.key` in place, and then
`docker compose up -d --force-recreate --wait`.

For servers elsewhere, use their addresses (`postgres://...?sslmode=verify-full`, `rediss://`,
`amqps://`) and set `DATABASE_CA_FILE`, `REDIS_CA_FILE` and `RABBITMQ_CA_FILE` to their authority,
or leave these empty if a public one signed the certificates.

`sh scripts/test/tls-stack.sh` checks all of this on servers of its own.

## Reference

### Database roles

`POSTGRES_USER` owns the tables. Only `database-migrate`, the sharding worker and your own tools
use it. The services sign in as `universus_service`, a member of `universus_app`:
they can read and write rows, but cannot change tables, migration records or
existing entries of the staff audit log. `universus_backup` can read everything and change
nothing. `database-migrate` creates both roles after the migrations, and sets their
passwords at every start.

If your database is not the one from the Compose file, run
`database/scripts/migrate-db.sh` and then `database/scripts/service-role.sh` as
the owner, and give the services a `DATABASE_URL` with `universus_service`. Do not apply SQL
files one by one: the runner keeps their order, checksums and history.

The backups and `recover.sh` need the PostgreSQL image of this repository. With a managed
database, use the backups of its provider. Restoring one of those has not been tried with this
game: before the services start again, the steps `settle`, `check` and `release` of
`app-admin-api recovery` are still needed, and before them
`database/scripts/backup/mark-restored.sql` on every database.

### Signing keys, audiences, and service identities

Production and staging use Ed25519 (`alg=EdDSA`) JWTs. The API gateway is the
only online issuer and the only container that receives the private seed.
Frontend, admin, bot, realtime, privacy-worker delivery, and gateway request
validators receive only the public verification-key map and their own
`AUTH_EXPECTED_AUDIENCE`.
`JWT_SECRET`/HS256 is rejected in production-like environments.

The gateway issues two kinds of access tokens. Those of players carry
`AUTH_TOKEN_AUDIENCES`: `app-api-gateway`, `app-web-frontend`, `app-bot-api`,
`app-realtime-gateway` and `app-privacy-worker` (for the gateway-forwarded export
delivery flow). Those of the admin site carry `AUTH_STAFF_TOKEN_AUDIENCES`:
`app-api-gateway`, `app-admin-api`, `app-admin-web` and `app-bot-api`. A player's
token therefore opens nothing at the admin API, and the gateway refuses a token
of the admin site on the routes of the game. Every verifier still requires its
own audience.
Refresh tokens have `purpose=refresh` and are accepted only by the refresh
flow; API, admin, bot, and realtime authorization reject them.

Workers do not mint tokens. Each has its own `role=service`, `purpose=service`
credential with one target audience and the minimum scope; `local-env` makes all
of them. A realtime publisher cannot call realtime moderation or
read recent events; the bot worker's `bot.process` credential cannot manage
bot accounts. For one more, for example for a caller of the SMS API:

```bash
docker run --rm --env-file .env -e AUTH_TOKEN_ISSUER=true -e AUTH_EXPECTED_AUDIENCE=app-api-gateway \
    -e UNIVERSUS_ENV=production --entrypoint issue-service-token universus-local-env \
    my-caller app-sms-api communications.enqueue 7776000
```

For direct local `cargo` development only, explicit HS256 compatibility remains
available with `UNIVERSUS_ENV=development`, `AUTH_ALLOW_LEGACY_HS256=true`, and
a local-only `JWT_SECRET`. Never reuse that secret or mode in staging or
production.

The frontend rejects `COOKIE_SECURE=false` in production or staging unless
`UNIVERSUS_ALLOW_INSECURE_LOCAL_HTTP_COOKIE=true` is also set. That override is
only for an isolated loopback HTTP test of the production-mode Compose stack;
never use it on a shared network or deployment.

### Account security keys

The API gateway does not start in production or staging without these, and
Compose refuses to start when one is missing:

| Variable | Value | Goes to |
| --- | --- | --- |
| `AUTH_ACTION_TOKEN_KEY` | `openssl rand -base64 48`; signs the links in password reset and address messages | API gateway and email worker, with the same value |
| `AUTH_SECOND_FACTOR_KEYS` | `id:<key>` with a key from `openssl rand -base64 32`; encrypts stored second factor secrets | API gateway |
| `COMMUNICATION_EVIDENCE_HMAC_KEY_BASE64` | `openssl rand -base64 32`; recognises addresses without storing them | API gateway, admin API, email, SMS and privacy workers, with the same value |

`TRUSTED_PROXIES` is the address, network or host name of
the reverse proxy in front of the web frontend, which must append the browser's
address to `X-Forwarded-For`. If it stays empty behind a proxy, all players share
one login limit. `ADMIN_TRUSTED_PROXIES` is the same for a proxy in front of the
admin API.

### Services without containers

A service listens on 127.0.0.1, so only its own machine reaches it. The images set
`LISTEN_ADDRESS=0.0.0.0`, because a container is reached from outside of itself;
which ports leave the machine is decided by `docker-compose.yml`.

Somebody who runs the services directly and reaches them from another machine, such as a
reverse proxy, Prometheus or services elsewhere, must set `LISTEN_ADDRESS` to the
address of the machine in that private network, or to `0.0.0.0` for all of them. It
counts for every port of the service, the one of `METRICS_PORT` too, which must never
be reachable for the public: keep these ports closed in the firewall except for who
needs them. A value that is no IP address stops the start.
`PRIVACY_WORKER_HEALTH_ADDR` names address and port of the privacy worker, and comes
before `LISTEN_ADDRESS`.

### The admin site

The admin site has a random address, `/<32 characters>`, made at the first start
of the admin API. Every other address answers like a page that does not exist.
The address is an extra layer. What protects the site are the staff role, the
approved second factor, sessions that end after 15 minutes without use, and a new
confirmation before dangerous changes.

It runs in two ways, which can be on at the same time:

- **On a port of its own** (`rust-admin-web`, `ADMIN_WEB_PORT`, 4305). Set
  `ADMIN_SITE_URL` to the https address that your reverse proxy forwards to it.
- **On the port of the player site**: set `ADMIN_SITE_SHARED_PORT=true`. It is
  then below `PUBLIC_SITE_URL`.

The reverse proxy must keep the `Host` header, and add TLS. A request that names
another host gets an unknown page, and `rust-admin-web` says so in its log. A
proxy that logs paths also logs the secret address: turn that off for the admin
site, and keep those logs private in any case.

If somebody may know the address, replace it, on the security page of the admin
site or on the server:

```bash
docker compose exec rust-admin-api service staff rotate-address
```

The old address stops working at once, and all staff are signed out.

### Several databases

Universes can be spread over several PostgreSQL servers (shards). The variables are under "Several databases" in `.env.example`; `docker compose --profile second-shard up` starts a second one on the same machine for trying it out.

1. Create the database, and run `database/scripts/migrate-db.sh` and `database/scripts/service-role.sh` on it.
2. Set `SHARD_DATABASES`, `DIRECTORY_DATABASE_URL` and `SHARD_OWNER_DATABASES`, and restart the services. All of them read the same variables.
3. The new shard appears at the admin site. New universes can be created there, and existing ones moved.

A move copies the universe while people play. Then the universe is in maintenance while the last changes follow and row counts and checksums of every table are compared; only then does the directory point to the new shard. In two test runs, 10,000 players (128,005 rows) took 33 and 62 seconds, 16 and 25 of them in maintenance; players of other universes waited 0.2 seconds at most. A process that stops goes on where it was. Staff can cancel until the universe is being handed over; later they are told that it is too late. The plan compares every unique number and name, every rule and every reference of the rows with the target before anybody is locked out. What it finds is named at the admin site, and the move does not start.

`service staff superadmin` finds the account on whichever shard it is. If a number belongs to accounts on two shards, give the name instead.

To empty a shard, set it to draining at the admin site, move its universes away, and then take it out of the variables. The first shard holds the settings that the others copy and cannot be removed.

Migrations of a shard run at the start of Compose, or when staff ask for them at the admin site. Then too a dump is stored first, and without one nothing is changed; `MIGRATE_WITHOUT_BACKUP=yes` leaves it out. A failed one is shown there and changes nothing on the other shards.

For backups and restores, name every
server in `BACKUP_SERVERS`, and every database with its owner in `SHARD_OWNER_DATABASES`, the
first one too.

### Privacy export encryption and worker health

`rust-privacy-worker` claims the durable `privacy_outbox` with expiring PostgreSQL leases, so
another uniquely named replica can recover jobs after a crash. Set a distinct `PRIVACY_WORKER_ID`
for every replica; reusing an ID weakens stale-owner protection.

Subject-access JSON is never stored as plaintext. The worker encrypts it with
AES-256-GCM, a random 96-bit nonce and the authenticated envelope version
`v1`. `PRIVACY_EXPORT_KEYRING_JSON` holds the keys, for example
`{"v1:2026-06":"<old-key>","v1:2026-07":"<active-key>"}`, each from
`openssl rand -base64 32`, and `PRIVACY_EXPORT_ACTIVE_KEY_ID` names the one in use. Missing or
malformed values fail closed. The gateway needs the identical values for encrypted correction
requests.

`AUTH_SESSION_DIGEST_KEY` and `PRIVACY_REQUEST_IP_PEPPER` contain at
least 32 random bytes each. Never reuse either value as an export or communications
key. The worker validates forwarded
access tokens with `AUTH_EXPECTED_AUDIENCE=app-privacy-worker` and checks the
live PostgreSQL session before issuing or consuming one-time delivery grants.

Keep both `PRIVACY_WORKER_CLAIM_TIMEOUT_SECS` and `PRIVACY_WORKER_JOB_TIMEOUT_SECS`
below `PRIVACY_WORKER_LEASE_SECS`; Compose uses 5, 55, and 60 seconds so a
stalled claim is bounded and a timed-out handler can record its retry before
the lease expires. `PRIVACY_WORKER_RUN_ONCE=true` claims one
bounded batch, waits for those handlers, then exits.

Port 3010 serves, inside the network only, `/health` (the process runs) and `/ready` (the schema is
right and the database answers).

### Migration 117

It replaces the unique constraint that older binaries name when they record an administrator's
decision on a privacy request, so they fail on every approval, rejection and legal hold
once it has run. Upgrade as [above](#upgrading), and do not go back to an
older binary without the rollback.

## Looking after it

```bash
docker compose ps                        # all "healthy"
docker compose logs -f rust-api-gateway  # one service; without a name, all
docker compose exec backup /opt/universus/database/scripts/backup/check.sh
```

- **A service does not start:** its log names the setting that is missing or wrong.
- **`database-migrate` failed:** see [Going back](#going-back-after-a-failed-upgrade).
- **"This database was restored and is not settled yet":** go on with
  [Restoring](#restoring).
- **Every two months:** renew the worker tokens. **Every few months:** practise a restore.
- **Every week:** updates of the operating system and of Docker.
