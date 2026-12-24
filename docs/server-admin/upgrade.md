# Upgrading

The game is away for some minutes. Old and new versions must never run side by side.

## With the command

1. Get the notes of the new version without installing it, and read [what is new](#what-is-new) there. `.env.example` of the new version explains new settings:

   ```bash
   git fetch
   git show "@{upstream}:docs/server-admin/upgrade.md"
   ```

2. Look at what would happen, then do it:

   ```bash
   ./universus update --dry-run
   ./universus update
   ```

   It builds the new version while the old one runs. Then the site closes, and players see a page that says that the game comes back. The database is stored and changed, and the site opens when everything is healthy. `--to VERSION` names a tag or commit instead of the newest.

3. Look at `./universus status`, at the overview of the admin site, and at one of your own planets.

If you changed files of the checkout, it stops before anything is touched. If the new version does not start, code, images and database go back by themselves, and the exit code is 8; the site was closed all the time, so nothing is lost. If a run was interrupted, `./universus status` says so: `./universus deploy` goes on, `./universus rollback` goes back.

`./universus deploy` installs the version that is checked out, if you get it with git yourself.

### How long it takes

One update of a small test installation with 8 processors, from a version that still had Redis and RabbitMQ:

| | In all | Site closed |
| --- | --- | --- |
| Update, with `./universus deploy` | 20 min 44 s, about 19 minutes of it building | 83 s |
| Way back with the database, with `./universus rollback` | 3 min 27 s, nothing is built | 185 s |

An update that fails after a change of the database goes back by itself; in the tests the site was closed for 3 to 5 minutes then.

A large database takes longer. In the first 25 of the 83 seconds players got an error of the proxy instead of the page; that happens only in the one update that replaces these two.

Seven usage events that still waited in RabbitMQ were all stored once. A fleet and a building that came due while the site was closed were booked once, before it opened again.

With [TLS inside the installation](keys.md#tls-inside-the-installation) this one update wants certificates with new names. `deploy` stops at the beginning and names the missing files. Put `ca.key` back, and make them with the same authority while the game runs:

```bash
sh scripts/deploy/internal-tls.sh secrets/internal-tls
```

Then run `./universus deploy` again. In the test this worked too: the site was closed for 55 seconds, and afterwards everything spoke TLS.

## Step by step

1. Read [what is new](#what-is-new), and compare your `.env` with the new `.env.example`. Compose names a required setting that is missing, and does not start.
2. Remember the version you have, with `git rev-parse HEAD`, and get the new one.
3. Build while the game still runs:

   ```bash
   docker compose build
   ```

4. Stop the services, then start the new ones:

   ```bash
   docker compose down
   docker compose up -d --wait
   ```

`database-migrate` first stores an encrypted dump of the database, and only then applies the new steps, each one completely or not at all. On a large database this can take minutes. If the dump fails, nothing is changed. If a step fails, the services do not start, and `docker compose logs database-migrate` says why.

5. Look at `docker compose ps`, at the overview of the admin site, and at one of your own planets.

With two containers of every service, a version whose database steps only add something can be put in place without a pause; see [A new version without a pause](../../load-balancer-traefik/README.md#a-new-version-without-a-pause).

## Going back

With the command, look first and then go back:

```bash
./universus rollback --dry-run
./universus rollback
```

If the update did not change the database, nothing is lost. If it did, the version before cannot work with it, so the command stops with exit code 3 and says so. This also puts the database from before the update back:

```bash
./universus rollback --with-database
```

**What players did since the update is lost then, and who signed up since has to sign up again.** The report names them under `todo`. Payments, erased accounts and changes of security are carried over.

- The version before must be known. If it was installed without this command, `deploy` finds it out from the time when the game was started and from the notes of git on this machine, and says it as `Runs now`. If it cannot, `rollback` stops and names the one that was probably there. Confirm it with `./universus rollback --with-database --version COMMIT`.
- The dump is opened with the check key that lies on the server. Without one, bring your private key and add `--identity backup-key.txt`.
- For an older state, [restore a backup](backups.md#restoring).
- The database as the update left it is kept. Delete it with `./universus backup clean` when you are sure, and within 30 days, because erased people may be in it. Until then `deploy` refuses another version, and `rollback` does not put a database back again: there is room for one kept database only.
- The database goes back only within two days after the update.

### Going back step by step

If a step fails, the steps before it stay. The earlier version may not work with them, so the dump from before the upgrade goes back in place:

1. Get the earlier version again: `git checkout <version>` and `docker compose build`.
2. Put the dump in place, and open the game:

   ```bash
   sh scripts/backup/recover.sh rollback --identity backup-key.txt
   sh scripts/backup/recover.sh settle
   sh scripts/backup/recover.sh release
   docker compose up -d --wait
   ```

   In PowerShell: `./scripts/backup/recover.ps1 rollback -Identity backup-key.txt`, and then the same words.

This uses the dump from before the first try, even if you tried the upgrade more than once. The database as the upgrade left it stays as `universus_rpg_before_rollback`. Delete it with `recover.sh clean`.

If people played on the new version already, what they did there is lost, and who signed up there has to sign up again. Payments, messages, erasures and changes of security are not: `settle` reads them from that database, as it does after a [restore](backups.md#restoring), and its report names who is affected.

**Browsers of players.** They keep a worker of the site ([`SERVICE_WORKER`](settings.md)) and may have a page open. After going back:

- Pages come from the server, so the earlier version shows at once. A version that does not know the worker leaves it in the browsers. There it only shows "You are offline" while the server cannot be reached.
- A page that was open goes on with the scripts of the later version until the player opens another page or loads it again. If a page of the game shows an error, one reload repairs it.
- With a password in front of the whole site, take the worker out first, if the earlier version does not know it: set `SERVICE_WORKER=off`, run `docker compose up -d rust-web-frontend`, and wait a day, because each browser drops it when it opens the next page. Without that, the first page after the password may be "There is nothing here"; the next one is right.

If the rollback itself fails, nothing was changed. [Restore](backups.md#restoring) to a moment just before the upgrade instead.

Never start an older version on a database that a newer one has changed, without this. For example, step 117 replaces a rule that older programs name when they record a decision on a privacy request, so they fail on every one of them.

## What is new

### Another cache and message broker

Valkey takes the place of Redis (service `cache`), and LavinMQ the place of RabbitMQ (service `message-broker`). Both are free software. This applies to every installation that has a service `redis` or `rabbitmq`.

`scripts/deploy/deploy.sh deploy` does what is needed. Without it, there are two more commands, one before and one after the build, both **while the old version still runs**. The first gives the old images a second name for the way back; after the build it would be too late, because Docker may delete them at once:

```bash
bash scripts/deploy/replace-services.sh --keep-images
docker compose build
bash scripts/deploy/replace-services.sh
docker compose up -d --wait
```

The script stops the services, waits until the usage events in RabbitMQ are stored, copies the counts of the request limits, and removes the two old containers. If something is in the way, it starts the old version again and says what it was. It needs `bash`; on Windows that of Git.

1. **Events that do not get stored.** After five minutes the script gives up, and the log of `rust-analytics-worker` says why they wait. To go on without them: `replace-services.sh --leave-queue-behind`, or `deploy.sh deploy --leave-queue-behind`. The script then says how to read them later.
2. **Names in `.env`.** `RABBITMQ_USER`, `RABBITMQ_PASSWORD`, `RABBITMQ_PORT` and `RABBITMQ_MANAGEMENT_PORT` now begin with `MESSAGE_BROKER_`, and `REDIS_PORT` is `CACHE_PORT`. The old names work for one more release, with a warning in the log. Rename them, and never keep both: if they differ, nothing starts.
3. **A Compose file of your own** needs the new names of the services too, and those of `REDIS_URL`, `RABBITMQ_URL` and the two `_CA_FILE` settings; see [Settings](settings.md#not-passed-on-by-compose).
4. **With TLS inside the installation**, first run `sh scripts/deploy/internal-tls.sh secrets/internal-tls` with `ca.key` in place. It makes `cache` and `message-broker` files. The old ones named `redis` and `rabbitmq` can go afterwards.
5. **Checks of your own** that read `/ready` of the realtime gateway find `cache_connected` and `cache_configured` instead of `redis_connected` and `redis_configured`. In the metrics, the dependency `redis` is called `cache`.

What was in the cache and is not copied: the order of the rankings, which is made again from the database. Sessions, bans and blocks were never in there.

The volumes `redis_data` and `rabbitmq_data` stay, and nothing uses them. Delete them yourself when the new version has run well for a while: `docker volume rm <project>_redis_data <project>_rabbitmq_data`.

**Going back.** This is for going back to the version you had just before, as long as the database has not changed in between. If it has, follow [Going back](#going-back) above.

1. Take no more events, and let the worker store those that wait. Go on when the second command shows 0 messages:

   ```bash
   docker compose stop rust-api-gateway
   docker compose exec message-broker lavinmqctl list_queues
   ```

2. Get the earlier version with `git checkout <version>`. If you renamed the settings in `.env`, give them their old names again.
3. Give the images of before their names back. The update kept them, with `-before-valkey` at the end of their tags, and nothing removes them but you:

   ```bash
   docker images --format '{{.Repository}}:{{.Tag}}' | grep -- '-before-valkey$' |
       while read -r name; do docker tag "$name" "${name%-before-valkey}"; done
   ```

4. Start it. This removes the two new containers, and their volumes stay:

   ```bash
   docker compose up -d --no-build --wait --remove-orphans
   ```

Redis and RabbitMQ go on with their old volumes. The counts of the request limits are those from before the update; calls made since then do not count any more. Events that you left behind with `--leave-queue-behind` are stored now.

When you no longer need the old images, remove each with `docker image rm`.

### From a version before December 2026

Practise on a copy of the database first.

**Before**

1. **Make a backup by hand**, and keep the old `.env`. If you installed with `deploy.sh`, begin the line with `bash scripts/deploy/deploy.sh compose` instead of `docker compose`, because the old version does not have `./universus`:

   ```bash
   docker compose exec database pg_dump -Fc -U postgres universus_rpg > before.dump
   ```

   In PowerShell older than 7.4 the `>` damages the file. Run it from another shell there.
2. **Add the new settings:**

   | Setting | How to make it |
   | --- | --- |
   | `DATABASE_SERVICE_PASSWORD` | `openssl rand -hex 24`. Services no longer sign in as the owner of the tables; see [Database roles](install.md#database-roles) |
   | `AUTH_ACTION_TOKEN_KEY`, `AUTH_SECOND_FACTOR_KEYS` | see [Settings](settings.md#keys-of-accounts-and-sessions). Never lose the second one |
   | The tokens of the workers, such as `SCHEDULER_WORKER_REALTIME_PUBLISH_TOKEN` | see [Keys](keys.md#how-the-tokens-work) |
   | `BACKUP_ENCRYPTION_RECIPIENT` and the other `BACKUP_` settings | see [Installing](install.md#step-by-step), step 4. Without them an upgrade that changes the database is refused. If this very upgrade brings the backups, set `MIGRATE_WITHOUT_BACKUP=yes` for this one time |
   | `TERMS_VERSION`, `MINIMUM_AGE`, `TERMS_URL`, `PRIVACY_POLICY_URL` | your decision, with legal advice |
   | `ADMIN_SITE_URL` | the admin site has an address of its own now |

   The old name for the internal database address is read by nothing any more; remove it.
3. **Services without containers** are now reached from their own machine only; see [Services without containers](install.md#services-without-containers). With Docker Compose there is nothing to do.
4. **Tell the players** the points under "Players" below.

**After**

1. **Administrators.** The old mark for administrators opens nothing any more. Those who had it hold a role now, but each needs a second factor and a code that approves it: `./universus staff code NAME`, or `docker compose exec rust-admin-api service staff code <username>`. Without any, make the [first administrator](install.md#first-administrator).
2. **The admin site moved** to a secret address; see [Staff](staff.md#where-the-admin-site-is). The old pages below the player site are gone.
3. **Mail and SMS.** Passwords of providers that were stored in the database were erased. Put them into `.env`, and change them at the provider, because the history of the settings held them too.
4. **Payments.** The test provider is gone. Configure [another](providers.md#payments), or nothing is for sale.
5. **Sign-in providers** are settings now; see [Providers](providers.md#sign-in-through-other-sites).
6. **Deleting old records** waits until staff approve it on the page "Retention". Read the counts there first. Records older than six months go with the next run.
7. **Secret files** belong to one user now. On Linux, run `sh scripts/deploy/protect-secrets.sh secrets/*.jwt` once; see [Secret files](keys.md#secret-files).

**Players**

- Everybody accepts the terms and the minimum age once more at the next visit.
- An account without a verified email address can play for 7 more days. Mail must work by then.
- Orders under way are carried over.
- Production, costs, flight times and battles follow the [specification](../../specification/spec-game-rules.md). Settings that staff changed before stay, unless they were impossible; those were put back and recorded.
- Bots are marked, are not ranked, and lost what they had earned in achievements.
