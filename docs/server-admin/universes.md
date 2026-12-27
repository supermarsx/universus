# Universes and databases

A universe is a world of its own, with its own players, speeds and rankings. An account belongs to one universe. All universes can be in one database; a large installation can spread them over several database servers, called shards.

## Universes

New ones are made, opened, closed and merged on the page "Universes" of the admin site; [the admin guide](../admin-guide.md#how-to) has the steps. Nothing has to be changed on the server.

- **Maintenance** closes one universe while the others go on. Players read the notice, fleets wait, and what became due follows afterwards.
- **Closing registration** lets nobody new in; those who are there play on.

### Timed player events

Open a universe in Admin and choose **Manage events**, or open **Seasons → Player events**. You need both `game:events` and `admin:manage` for the chosen universe.

1. Choose **New event** and write a title and announcement. Everyone in the audience sees the same text, so keep private details out of it.
2. Start now or choose a UTC time up to 365 days ahead. Select a duration or enter 1 to 43,200 minutes. Approval time counts against the scheduled window.
3. Choose everyone in this universe or enter up to 100 distinct player IDs from it. Create a separate event for each universe.
4. Leave Dark Matter at zero for an announcement. A reward of 1 to 1,000 Dark Matter is available once per eligible player. Universe-wide rewards go through grant approval. The requester, approver and their households cannot collect the reward.
5. Check the audience and dates before confirming. The list shows the status and claim count. Cancel to stop new claims immediately. Previously credited rewards stay in the ledger.

Players see upcoming and active events on Overview. A visible Overview checks for changes every 45 seconds. The server verifies the time and audience again on every claim. Event claims are independent of daily check-ins.

## Several databases

Do this when one database server is not enough; see [Capacity](capacity.md). To try it on one machine, `docker compose --profile second-shard up` starts a second server.

1. Create the database, and run `database/scripts/migrate-db.sh` and `database/scripts/service-role.sh` on it.
2. Set `SHARD_DATABASES`, `DIRECTORY_DATABASE_URL` and `SHARD_OWNER_DATABASES` as described in [Settings](settings.md#several-databases), and restart the services. All of them read the same settings.
3. Name every server in `BACKUP_SERVERS`, or it has no backups, for example `main=database,shard-2=database-shard-2`.
4. The new shard appears on the page "Servers" of the admin site. New universes can be created there, and existing ones moved.

Every service serves all shards. One that does not answer holds up its own universes only.

### Moving a universe

Staff order it on the page "Servers". The copy is made while people play. Then the universe is in maintenance while the last changes follow and row counts and checksums of every table are compared; only then does the directory point to the new shard. A process that stops goes on where it was. Staff can cancel until the universe is being handed over.

The plan first compares every unique number and name, every rule and every reference of the rows with the target, before anybody is locked out. What it finds is named, and the move does not start.

In two test runs, 10,000 players (128,005 rows) took 33 and 62 seconds, 16 and 25 of them in maintenance; players of other universes waited 0.2 seconds at most.

### Removing a shard

Set it to draining on the page "Servers", move its universes away, and then take it out of the settings. The first shard holds the settings that the others copy and cannot be removed.

### Upgrades

Migrations of a shard run at the start of Compose, or when staff ask for them on the page "Servers". Then too a dump is stored first, and without one nothing is changed. A failed one is shown there and changes nothing on the other shards.
