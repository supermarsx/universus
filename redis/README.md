# Redis

The image of the Compose service `redis`: the official one with `redis.conf`.

Redis holds live events on their way to browsers and the counts of the request
limits. Nothing in it is needed after a restart, and the game goes on without it:
pages then learn of changes when they ask again, and every service counts requests
for itself.

- It has no password. It is reachable only inside the network of Compose and on
  `127.0.0.1` of the machine (`REDIS_PORT`). Do not publish it. If it has to run on
  another machine, see "TLS inside the installation" in
  [docs/DEPLOYMENT.md](../docs/DEPLOYMENT.md#tls-inside-the-installation).
- After a change of `redis.conf`: `docker compose up -d --build redis`.
- To look inside: `docker compose exec redis redis-cli`.
