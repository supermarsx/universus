# When something is broken

Begin with these. They change nothing:

```bash
./universus status
./universus doctor
```

`status` shows every service, and whether an update was interrupted. `doctor` looks at the engine, disk, memory, clock, ports, DNS, proxy, site, files, services and backups, and names a cure for each fault. The log of the service that is not healthy usually names the reason: `./universus logs SERVICE`, with `--follow` to go on watching or `--tail 500` for more lines.

Installed step by step: `docker compose ps` and `docker compose logs --tail 100 <service>`. In the tables below, `docker compose ...` is `./universus compose ...` if you installed with the command.

## The command stops

It says why, and in the next line what to do. In scripts, [the exit code](command.md#in-scripts) tells the same.

| Symptom | Cure |
| --- | --- |
| "not confirmed", code 3 | Read what it would do, and say yes. After an update that changed the database, `rollback` needs `--with-database`; see [Going back](upgrade.md#going-back) |
| It is not set up, code 4 | Run `./universus init` first, or put the `.env` that belongs to this installation back |
| Docker is missing or does not answer, code 5 | Start it, and see with `docker info` that you may use it |
| Another run is going on, code 6 | Wait for it. If one was interrupted, `./universus status` says how to go on |
| The update failed and the version before runs again, code 8 | Nothing is lost. The messages above say why; `./universus doctor` may know more |
| Files of the checkout were changed | Put them back with git. Your settings belong into `.env` and `.deploy.local/` |
| Going back: it does not know which version ran before | Name it, as [Going back](upgrade.md#going-back) says |

## It does not start

| Symptom | Check | Cure |
| --- | --- | --- |
| Compose stops with the name of a setting | Is the line in `.env`? | Add it; [Settings](settings.md) says how to make the value |
| `docker compose` complains about `DEPLOY_` settings | Did you install with `./universus` or `deploy.sh`? | Use `./universus compose ...` instead |
| A port is already in use | Who uses it: `ss -ltnp` | [Another port](settings.md#ports-of-the-machine) |
| `database-migrate` ended with an error | `docker compose logs database-migrate` | No backup possible: [switch backups on](backups.md). A step failed: [go back](upgrade.md#going-back) |
| "This database was restored and is not settled yet" | A restore was begun | Go on with `settle` and `release`; see [Restoring](backups.md#restoring) |
| A worker cannot read its token file | Owner and mode of `secrets/*.jwt` | `sh scripts/deploy/protect-secrets.sh secrets/*.jwt` |
| A service says the password of the database is wrong | Did `POSTGRES_PASSWORD` or `DATABASE_SERVICE_PASSWORD` change? | [Keys](keys.md#replacing). `docker compose up database-migrate` sets the password of the services again |
| After switching TLS on, a service names a certificate | Does the address in the setting match the name in the certificate? | [TLS](keys.md#tls-inside-the-installation) |

## Players cannot come in

| Symptom | Check | Cure |
| --- | --- | --- |
| Registration or sign-in is refused at once | Is the page open over https? Does the proxy send `X-Forwarded-Proto: https`? | [Reverse proxy](reverse-proxy.md) |
| "Too many tries" for people who did nothing | Does the log of the proxy show their real addresses? | `TRUSTED_PROXIES`; see [Addresses of players](reverse-proxy.md#addresses-of-players) |
| No mail arrives | "Email and SMS" on the admin site: `off` or `failing`, with the reason | [Mail](providers.md#mail). Then send again on the page "Undelivered messages" |
| An account is locked after 7 days | The address was never confirmed: `./universus player show NAME` | Make mail work, or [confirm it by hand](install.md#without-a-mail-server) |
| One player is told to wait after wrong passwords | | It ends by itself. At once: `./universus player unlock NAME` |
| A second factor is refused for everybody | Did `AUTH_SECOND_FACTOR_KEYS` change? | Put the old key back behind the new one; see [Keys](keys.md#replacing) |
| The button of a sign-in provider is missing | Log of `rust-api-gateway` at the start | It needs client id and secret; see [Sign-in](providers.md#sign-in-through-other-sites) |

## The game behaves oddly

| Symptom | Check | Cure |
| --- | --- | --- |
| Fleets hang, nothing gets finished | `rust-scheduler-worker` | `./universus restart rust-scheduler-worker`, or the same with `docker compose`. It catches up, with the right times. What is still stuck: "Repairs" on the admin site |
| Pages do not change by themselves | Does the proxy allow websockets? Is `REALTIME_ALLOWED_ORIGINS` the address of the site? | [Reverse proxy](reverse-proxy.md) |
| The same, and it worked for months | Log of the workers: is a token refused? | They end after 90 days: `./universus keys renew`, or [step by step](keys.md#every-two-months) |
| New planets keep a stand-in picture | `rust-planet-worker` | Its log; is the disk full? |
| Bought, but no Dark Matter | "Payments" on the admin site: was the notice refused? | [Payments](providers.md#payments). Never credit by hand before you know why |
| All answers are slow | [Capacity](capacity.md) | The table there |
| Players see a broken or old site, and reloading does not help | Does a private window show it right? | `SERVICE_WORKER=off` in `.env`, then `docker compose up -d rust-web-frontend`. Each browser drops the worker and every file it kept when it opens the next page. Only the page for the time without a connection and the kept help pages are missing then. Set it to `on` again after the repair, but wait a day, so that players who come seldom get it too |

## The admin site

| Symptom | Check | Cure |
| --- | --- | --- |
| Every address says "page not found" | Does `./universus staff address` show another one? Does the log of `rust-admin-web` complain about the host? | Use that address. `ADMIN_SITE_URL` must be the name in the browser |
| Your code is refused | Codes work once, for one hour | `./universus staff code NAME` |
| The authenticator is lost | | `./universus staff reset-2fa NAME` |
| Everybody is locked out after a change of the allowed networks | | `./universus staff allow-all-addresses` |

[Staff](staff.md#commands) has all of these commands, also for an installation made step by step.

## The machine

| Symptom | Check | Cure |
| --- | --- | --- |
| The disk fills up | `docker system df`, and the folder of the backups | If the archive of the database is behind, repair the backups first: PostgreSQL keeps its log until then. See [Backups](backups.md#is-all-well). Never use `docker system prune` where stopped containers or volumes matter |
| `backup` is unhealthy | The check in [Backups](backups.md#is-all-well) | The table there |
| Somebody may have read `.env` | | Stop the game and [replace everything](keys.md#replacing) |

## Asking for help

Open an issue on GitHub with the version (`git rev-parse HEAD`), what you did, and the lines of the log. Never post `.env`, the address of your admin site or data of players. Report vulnerabilities privately using the [security policy](../../security.md).
