# Backups

With `./universus deploy` backups are on from the start, and their keys are made. Step by step, that is step 4 of [Installing](install.md#step-by-step). The settings are in [Settings](settings.md#backups).

## What is stored

The service `backup` and the databases themselves do this once `BACKUP_ENCRYPTION_RECIPIENT` is set:

| What | When | Where below `BACKUP_LOCATION` |
| --- | --- | --- |
| Every change (the log of PostgreSQL) | after a minute at the latest | `<server>/<id>/wal` |
| A whole copy of each server, with a dump per database | every 24 hours, and after a restore | `<server>/<id>/base` |
| The list of erased accounts | within a minute of an erasure | `<server>/<id>/erasures` |
| A dump | before each upgrade that changes the database | `<server>/<id>/before-migration` |

With the check key, each new copy is restored on trial, every table is read, and the dump is loaded into an empty database.

Everything is encrypted before it is written. After `BACKUP_KEEP_DAYS` days (30) it is deleted; the newest copy stays in any case.

**Not in a backup:** `.env` and `secrets/`. Keep a copy of `.env` with the private key.

**Keep a copy somewhere else.** A backup on the machine it protects does not survive a fire or a thief. Nothing here sends anything anywhere: copy the directory with a tool of your choice, for example `rsync -a --delete` started from the other machine every few minutes. The files are encrypted, and a file without `.partial` in its name is complete.

## Is all well?

This says so, or what is wrong, and ends with 7 then:

```bash
./universus backup check
```

Installed step by step, this does the same and ends with 1:

```bash
docker compose exec backup /opt/universus/database/scripts/backup/check.sh
```

`./universus backup list` shows the backups with their time and size, and `./universus backup now` makes a whole one at once, for example before a risky change.

The container is `unhealthy` in the same cases. With `--profile monitoring`, Prometheus collects the same as metrics, and `observability-service/backup-alerts.yml` has the alerts:

| Alert | What to do |
| --- | --- |
| `BackupsAreOff` | set `BACKUP_ENCRYPTION_RECIPIENT` |
| `BackupServiceDown` | `./universus start backup` or `docker compose up -d backup`, then its log |
| `BackupMissingOrOld`, `BackupFailed` | the log of `backup`; usually the disk is full. It tries again every ten minutes |
| `BackupDoesNotRestore`, `BackupNotTried` | the newest backup is not to be relied on. See `/backup/status/<server>.verify.log`; a new copy: `./universus backup now`, or `docker compose exec backup sh -c 'echo 0 > /backup/status/main.success'` |
| `ArchiveBehind` | the log of the database names the reason. PostgreSQL keeps the changes until they can be stored, so its disk fills up |
| `BackupCannotReachDatabase` | the database is down, or `docker compose up database-migrate` has to set the password again |
| `ErasureListNotStored` | the log of `backup`. Do not restore before it is in order |

## Restoring

For a lost machine, a broken database, or a mistake that has to be undone. You need `.env`, the directory with the backups, and `backup-key.txt`.

On a new machine, first get the source and put your old `.env` and `secrets/` there instead of making new ones, and `.deploy.local/deploy.env` if you installed with the command. Put the backups at `BACKUP_LOCATION`, and run `./universus compose build` or `docker compose build`.

### With the command

```bash
./universus backup restore --identity backup-key.txt
```

This says what will be lost and asks before it begins. Then it stops the game, does the three steps below, and starts the game again. `--to 2026-12-22T18:30:00Z` names a moment, always in UTC; without it the newest one counts. If something has to be solved by you first, it says what, and the game stays closed. Solve it and go on:

```bash
./universus backup restore --continue
```

Then read [what is left for you](#what-is-left-for-you), and take the private key off the machine again. `./universus backup clean` deletes the databases from before the restore. Do it when you are sure, and within 30 days: erased people may be in them.

`--only shard-2` is the same as below. `--lost-until` and `--without-lost` are options of the script only; use the steps below for them, with `./universus with ...` in front.

In the test with one small database this took 2 minutes and 11 seconds, to a chosen moment and to the newest one, and players saw that the game comes back. Restoring on a new machine was not tried with the command, only with the script below, so practise it before you need it.

### Step by step

```bash
sh scripts/backup/recover.sh restore --to newest --identity backup-key.txt
sh scripts/backup/recover.sh settle
sh scripts/backup/recover.sh release
docker compose up -d --wait
```

In PowerShell: `./scripts/backup/recover.ps1 restore -To newest -Identity backup-key.txt`, then the same words.

- **`restore`** stops everything and restores the directory and all shards to one and the same moment. That is the newest one that all of them have, or yours: `--to 2026-12-22T18:30:00Z`, always in UTC. A moment that one of them does not reach any more is refused before a database is changed, with the newest possible one. What was there before is kept in the volume `<project>_recovery_scratch`, which needs room for all databases twice.
- **`settle`** takes care of what happened after that moment, see below. It can be repeated.
- **`release`** compares the directory with the shards, repairs what differs, and lets the services in. Until then the databases refuse them, so an early `docker compose up` does no harm.
- **`recover.sh clean`** deletes the old databases. Do it when you are sure that you do not need to go back further, and within 30 days: erased people may be in them.

In a drill with two shards and 40 players on one machine, `restore` took 38 seconds, `settle` 17, `release` 21, and the start 43. A large database takes longer, mostly for copying it. The loss was the last 11 to 31 seconds of play, with the whole machine gone. Right after the start many people sign in at once; some read "busy" and get in at the next try.

**Only one server is lost.** `--only shard-2` leaves the other servers of `BACKUP_SERVERS` as they are; give it to `settle`, `release` and `clean` as well. Restore to `newest`, so that the parts fit together, and do not start the services before `release`: the databases that were not lost would let them in. If the directory has a database of its own, name it in `BACKUP_SERVERS` and `DIRECTORY_OWNER_DATABASE_URL`.

**The services stopped long before you restore.** Add `--lost-until 2026-12-22T18:30:00Z`, the time when they stopped. What was used between the last archived change and that time is not known, so `settle` skips 20,000 numbers for each second of it. There are about 210 blocks of ten million numbers for accounts, planets and so on. `settle` shows how many are left (`blocksLeft`), and refuses to use the last 50.

**A managed database.** The backups and `recover.sh` need the PostgreSQL image of this repository. Elsewhere, use the backups of the provider. Restoring one of those has not been tried with this game: before the services start again, the steps `settle`, `check` and `release` of `app-admin-api recovery` are still needed, and before them `database/scripts/backup/mark-restored.sql` on every database.

### What happened after the chosen moment

The game itself is as it was at that moment. A second copy of the databases is restored up to the last change and only read. From it and from the payment gateways, `settle` makes sure that nothing happens twice:

| What | What happens |
| --- | --- |
| Payments | Orders, refunds and notices since then come back as they were. What was paid and not credited is credited once. A refund that may be on its way is looked up at the gateway before it is asked for. Then all payments are compared with the gateways |
| Paid gifts | The second copy supplies the recipient and claim time. A conflicting delivery stops recovery. Old gift codes are invalidated on restored shards even without a second copy. The buyer can generate a fresh code for a fully paid, unclaimed pack |
| Mail and SMS | What was sent stays sent. What was due and may have been sent is not sent (`restore_unclear`); the alert WorkGivenUp is on for an hour because of it. What is due later goes out |
| Sign-ins | Everybody signs in again, players and staff, also on shards that were not restored. Links in mails, codes, tokens for assistants and downloads from before are refused. Two kinds of links go on working, for the person they were sent to: "undo the change of my address", which is the way back from a stolen account, and the link that ends a kind of mail |
| Security | New passwords, second factors, blocked addresses, legal holds, withdrawn consents and withdrawn privacy requests stay. Staff rights that were taken away stay away; new ones are not given |
| Erased accounts | Erased again, also from the list kept with the backups |
| Passkeys | Recovery cancels pending passkey checks everywhere. On restored shards it also removes passkeys because the backup may contain a revoked key or an older signature counter. Players can use their authenticator app or an unused recovery code and register their passkeys again. Other shards keep their passkeys. Routine restarts do not remove them. |
| Numbers | Nobody gets the number of an account, message or order from the lost time, because old links and payment gateways may still name it. Every restored shard goes on with new blocks of numbers |

### What is left for you

`settle` prints a report. Its list `todo` names what only a person can do. An entry with `"blocks": true` must be solved before `release`; then repeat `settle`.

| `what` | What to do |
| --- | --- |
| `accounts_lost` | They signed up too late to be in the backup. Announce that they have to sign up again |
| `payments_without_account` | The buyer or gift recipient was absent at the restore point. Refund the listed orders through the gateway |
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
| `no_lost_database` | There was no second copy (`--without-lost`). Compare payments, refunds, gift claims, bans and staff rights since then by hand. Payment providers cannot confirm in-game gift claims |

Then tell the players which time was lost.

## Practising

Try a restore every few months, on another machine, with a copy of the backups and `.env`. Leave the mail, SMS and payment settings empty there, so that it cannot reach anybody.
