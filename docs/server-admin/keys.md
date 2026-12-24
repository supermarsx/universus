# Keys

Passwords, keys and tokens are in `.env` and `secrets/`. Keep the copy of `.env` that lies with your private backup key up to date.

## Every two months

The tokens of the workers end after 90 days.

```bash
./universus keys renew
```

It makes new ones and starts the services that use them anew. After 60 days, `./universus deploy` reminds you. Installed step by step:

```bash
docker run --rm -v "$PWD:/out" universus-local-env renew
docker compose up -d --force-recreate --wait
```

## Replacing

Change the setting in `.env`, then do what is in the table. `./universus config set NAME` does the first: here `NAME` is the setting, and it asks for the value without showing it, or reads it with `--from-file FILE`. `./universus config show` lists the settings, and no secret.

`up` means `./universus start` or `docker compose up -d --wait`; the game is away for about a minute. If it names a service as unhealthy that only waited for another one, repeat it once.

| Setting | How, and what it does |
| --- | --- |
| `DATABASE_SERVICE_PASSWORD` | `up`. The services are down for a moment. Also change it in `SHARD_DATABASES` and `DIRECTORY_DATABASE_URL` |
| `BACKUP_DATABASE_PASSWORD` | `up` |
| `POSTGRES_PASSWORD` | See [below](#password-of-the-database-owner) |
| `MESSAGE_BROKER_PASSWORD` | `up`. Events that wait stay |
| `GRAFANA_ADMIN_PASSWORD` | `docker compose exec grafana grafana cli admin reset-admin-password <new>`; the setting counts only at the first start |
| Worker tokens (`..._TOKEN`, `secrets/*.jwt`) | See [above](#every-two-months) |
| `AUTH_JWT_...` (signing key) | See [below](#signing-key) |
| `AUTH_ACTION_TOKEN_KEY` | `up`. Links in mails that are on their way stop working |
| `AUTH_SECOND_FACTOR_KEYS` | Put the new key first and keep the old one: `new:<key>,old:<key>`, then `up`. An old key can go when nobody uses it any more |
| `AUTH_SESSION_DIGEST_KEY` | Only if it is known to somebody. `up`. All recovery codes of second factors stop working, and the counts of failed sign-ins start again |
| `COMMUNICATION_EVIDENCE_HMAC_KEY_BASE64` | Only if it is known to somebody. `up`. Addresses that must not get mail any more are recognised by it, so they are forgotten |
| `COMMUNICATION_PHONE_CODE_KEY` | `up`. Codes that are on their way stop working |
| `PRIVACY_EXPORT_KEYRING_JSON` | Add the new key, `up`, then change `PRIVACY_EXPORT_ACTIVE_KEY_ID`, `up`. Remove the old key when all exports made with it have expired (7 days) |
| `PRIVACY_REQUEST_IP_PEPPER` | `up`. Older requests can no longer be compared by address |
| Keys of payment gateways, mail, SMS, sign-in providers | Make the new one there, change `.env`, `up`, then delete the old one there. `STRIPE_WEBHOOK_SECRETS`, `PAYPAL_WEBHOOK_IDS` and `ADYEN_HMAC_KEYS` take several values, so the old and the new one can both count for a while |
| `BACKUP_ENCRYPTION_RECIPIENT` | Make new keys as in [Installing](install.md#step-by-step), change `.env`, `up`. Keep the old private key as long as backups made with it exist (30 days). If the old key is known to somebody, delete the old backups once a new one is made |
| Certificates inside the installation | See [TLS](#tls-inside-the-installation) |
| Address of the admin site | `./universus staff rotate-address`, or `docker compose exec rust-admin-api service staff rotate-address` |

If somebody may have read the whole `.env`, stop the game, replace all of them, and then the password of the database owner.

### Password of the database owner

PostgreSQL reads `POSTGRES_PASSWORD` only when a database is created, so `config set` refuses this one. Change it in `.env` with an editor, and in `SHARD_OWNER_DATABASES` if you use that, then:

```bash
docker compose up -d --no-deps --wait database
docker compose exec database sh -c 'echo "ALTER ROLE CURRENT_USER PASSWORD :'"'p'"'" | psql -U "$POSTGRES_USER" -d postgres -v p="$POSTGRES_PASSWORD"'
docker compose up -d --wait
```

Do the first two for `database-shard-2` as well, if you have one. If you installed with the command, write `./universus compose ...` instead of `docker compose ...` in each line.

### Signing key

1. `docker run --rm --entrypoint auth-keygen universus-local-env 2027-01` prints a new pair, named after the month. If you installed with the command, the image is `<PROJECT>-local-env`, with `PROJECT` from `.deploy.local/deploy.env`.
2. In `.env`, put the new public key behind the old one: `AUTH_JWT_VERIFICATION_KEYS=<old entry>,2027-01:<public key>`, and `up`.
3. Set `AUTH_JWT_SIGNING_KEY_ID` and `AUTH_JWT_PRIVATE_KEY_BASE64` to the new values, and [renew the worker tokens](#every-two-months).
4. After 30 days, when no token of the old key is left, remove its entry, and `up`. If the old key is known to somebody, do this at once; everybody has to sign in again.

## Secret files

The services run as user 10001 without any privileges, on a read-only file system. Compose mounts a secret file with the owner and mode it has on the host; the entries `mode:` and `uid:` in `docker-compose.yml` count only in Swarm. So on Linux a secret file belongs to the user who reads it, and nobody else can read it:

| File | Owner | Mode |
| --- | --- | --- |
| `secrets/*.jwt`, and files named by a setting that ends with `_FILE` | 10001 | 0400 |
| `backup-check-key.txt` | 70 | 0400 |
| `.env`, `secrets/internal-tls/*.key` | you | 0600 |

`local-env` sets that. After you wrote a file yourself:

```bash
sh scripts/deploy/protect-secrets.sh secrets/*.jwt
sh scripts/deploy/protect-secrets.sh --backup backup-check-key.txt
```

It needs no `sudo`, only the right to use Docker, and it tries whether the service can read the file. You cannot read the files yourself any more. To change one, delete it and write a new one. Docker Desktop on Windows and macOS shows every file to every container; there is nothing to do.

## TLS inside the installation

The database, the cache and the message broker talk to the services without encryption, inside the network of Compose, which nobody else is on. If you want it anyway:

```bash
sh scripts/deploy/internal-tls.sh secrets/internal-tls
```

makes an authority of your own and a certificate for each. `cache.key` and `message-broker.key` belong to the user of those containers, and you cannot read them yourself. Move `ca.key` to a safe place. Then in `.env`:

```env
COMPOSE_FILE=docker-compose.yml:docker-compose.tls.yml
INTERNAL_TLS_DIR=./secrets/internal-tls
DATABASE_URL_OPTIONS=?sslmode=verify-full
```

(on Windows with `;` between the files), and add `?sslmode=verify-full` to every address in `SHARD_DATABASES`, `DIRECTORY_DATABASE_URL` and `SHARD_OWNER_DATABASES`. After `docker compose up -d --force-recreate --wait` the three refuse connections without TLS, and every service checks certificate and name. With a wrong one it does not start, and says so.

The certificates last two years; run the script again before that, with `ca.key` in place, and then `docker compose up -d --force-recreate --wait`. `sh scripts/test/tls-stack.sh` checks all of this on servers of its own.

**Servers elsewhere.** The Compose file fixes the addresses of cache and message broker, so a [Compose file of your own](settings.md#not-passed-on-by-compose) has to set the addresses for every service that has them: `postgres://...?sslmode=verify-full`, `rediss://`, `amqps://`. Set `DATABASE_CA_FILE`, `CACHE_CA_FILE` and `MESSAGE_BROKER_CA_FILE` there to their authority, or leave these out if a public one signed the certificates.

## How the tokens work

For people who connect something of their own. Tokens are signed with Ed25519 (`alg=EdDSA`). The API gateway is the only service that makes them for people, and the only container that gets the private key. The others get the public keys and their own `AUTH_EXPECTED_AUDIENCE`. `JWT_SECRET` (HS256) is refused in production.

| Token | Audiences | Good for |
| --- | --- | --- |
| Player | `AUTH_TOKEN_AUDIENCES`: `app-api-gateway`, `app-web-frontend`, `app-bot-api`, `app-realtime-gateway`, `app-privacy-worker` | The game. It opens nothing at the admin API |
| Staff | `AUTH_STAFF_TOKEN_AUDIENCES`: `app-api-gateway`, `app-admin-api`, `app-admin-web`, `app-bot-api` | The admin site. The gateway refuses it on the routes of the game |
| Refresh | `purpose=refresh` | Renewing a session, nothing else |
| Worker | `role=service`, `purpose=service`, one audience, the smallest scope | One task. The token that publishes events cannot read them, and the one with `bot.process` cannot manage bots |

`local-env` makes the tokens of the workers. For one more, for example for a caller of the SMS API:

```bash
docker run --rm --env-file .env -e AUTH_TOKEN_ISSUER=true -e AUTH_EXPECTED_AUDIENCE=app-api-gateway \
    -e UNIVERSUS_ENV=production --entrypoint issue-service-token universus-local-env \
    my-caller app-sms-api communications.enqueue 7776000
```

For development with `cargo` only, `UNIVERSUS_ENV=development`, `AUTH_ALLOW_LEGACY_HS256=true` and a `JWT_SECRET` of your own allow simple tokens. Never use them on a server. In the same way `COOKIE_SECURE=false` is refused in production unless `UNIVERSUS_ALLOW_INSECURE_LOCAL_HTTP_COOKIE=true` is set too, which `docker-compose.local.yml` does for your own machine.
