# Cache

The image of the Compose service `cache`: the official one of [Valkey](https://valkey.io) with `valkey.conf`, as a user without rights.

What is in it, and what its loss means:

| Keys | What | Without it |
| --- | --- | --- |
| `universus:limit:*` | Counts of the request limits, each until its time is over | Every service counts for itself, and a new count begins. The limits on sign-in, registration and espionage are in the database either way |
| `ranking:v1:*` | Order of the rankings, for five minutes | It is made again from the database, which is slower |
| Channel `universus.realtime.events.v1` | Reports of workers on their way to browsers. Not stored | Pages learn of these when they ask again |

Sessions, bans and blocks are not in it, so losing it opens none of them.

- It has no password. It is reachable only inside the network of Compose and on `127.0.0.1` of the machine (`CACHE_PORT`). Do not publish it. If it has to run on another machine, see [TLS inside the installation](../docs/server-admin/keys.md#tls-inside-the-installation).
- When it is full it refuses new entries instead of forgetting old ones, because a forgotten count would lift a limit. The services then count new calls themselves, and say in their log that the cache is full.
- After a change of `valkey.conf`: `docker compose up -d --build cache`.
- To look inside: `docker compose exec cache valkey-cli`.
