# Upgrade notes

For an installation from before December 2026. Practise on a copy of the database first. The commands are in [Upgrading](DEPLOYMENT.md#upgrading); this page says what is new and what the owner has to do.

## Before

1. **Make a backup by hand**, and keep the old `.env`:
   `docker compose exec database pg_dump -Fc -U postgres universus_rpg > before.dump`
   In PowerShell older than 7.4 the `>` damages the file. Run it from another shell there.
2. **Compare `.env` with `.env.example`.** Compose stops and names a required setting that is missing. New ones:

   | Setting | How to make it |
   | --- | --- |
   | `DATABASE_SERVICE_PASSWORD` | `openssl rand -hex 24`. Services no longer sign in as the owner of the tables; see [Database roles](DEPLOYMENT.md#database-roles) |
   | `AUTH_ACTION_TOKEN_KEY`, `AUTH_SECOND_FACTOR_KEYS` | see [Account security keys](DEPLOYMENT.md#account-security-keys). Never lose the second one |
   | The tokens of the workers, such as `SCHEDULER_WORKER_REALTIME_PUBLISH_TOKEN` | see [Signing keys](DEPLOYMENT.md#signing-keys-audiences-and-service-identities) |
   | `BACKUP_ENCRYPTION_RECIPIENT` and the other `BACKUP_` settings | see [Installing](DEPLOYMENT.md#installing), step 4. Without them set `MIGRATE_WITHOUT_BACKUP=yes` for this one time |
   | `TERMS_VERSION`, `MINIMUM_AGE`, `TERMS_URL`, `PRIVACY_POLICY_URL` | your decision, with legal advice |
   | `ADMIN_SITE_URL` | the admin site has an address of its own now |

   The old name for the internal database address is read by nothing any more; remove it.
3. **Services without containers.** A service that runs outside a container is now reached from its own machine only. If a proxy, Prometheus or anybody else on another machine reaches it, set `LISTEN_ADDRESS`; see [Services without containers](DEPLOYMENT.md#services-without-containers). With Docker Compose there is nothing to do.
4. **Tell the players** about the points under "Players" below.

## The upgrade

Stop the old services before the new ones start; the two must never run side by side. `database-migrate` applies all new steps, on a large database this can take minutes. If a step fails, see [Going back](DEPLOYMENT.md#going-back-after-a-failed-upgrade).

## After

1. **Administrators.** The old mark for administrators opens nothing any more. Those who had it hold a role now, but each needs a second factor and a code that approves it:
   `docker compose exec rust-admin-api service staff code <username>`.
   Without any, make the [first administrator](DEPLOYMENT.md#first-administrator). `docker compose exec rust-admin-api service staff list` shows who has what.
2. **The admin site moved** to a secret address: `docker compose exec rust-admin-api service staff address`. The old pages below the player site are gone.
3. **Mail and SMS.** Passwords of providers that were stored in the database were erased. Put them into `.env`, and change them at the provider, because the history of the settings held them too.
4. **Payments.** The test provider is gone. Configure one as in [before-launch.md](before-launch.md#payments-optional), or nothing is for sale.
5. **Sign-in providers** are settings now; the return address is `<PUBLIC_SITE_URL>/oauth/callback/<provider>`.
6. **Deleting old records** waits until staff approve it on the page "Retention". Read the counts there first. Records older than six months go with the next run.
7. **Secret files** that only one user can read: run `sh scripts/deploy/protect-secrets.sh secrets/*.jwt` once on Linux.
8. **Look** at `docker compose ps`, at the dashboard of the admin site, and at one of your own planets.

## Players

- Everybody accepts the terms and the minimum age once more at the next visit.
- An account without a verified email address can play for 7 more days. Mail must work by then.
- Orders under way are carried over.
- Production, costs, flight times and battles follow the [specification](../specification/spec-game-rules.md). Settings that staff changed before stay, unless they were impossible; those were put back and recorded.
- Bots are marked, are not ranked, and lost what they had earned in achievements.

## RabbitMQ

This version still uses 3.13, which gets no more updates. Going to 4.2 cannot be undone, so it is not done for you; see [before-launch.md](before-launch.md#decisions).
