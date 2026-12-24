# Two of every service, behind a load balancer

`docker-compose.scale.yml` starts a second container of every service and Traefik in
front of them:

```sh
docker compose -f docker-compose.yml -f docker-compose.scale.yml up -d --build
```

The ports are the same as without it (site on `WEB_PORT`, and so on). Add
`--profile monitoring` for the pages in `observability-service/README.md`.

What it does:

- A container gets requests while its `/health` answers.
- A container that is told to stop first answers 503 at `/health`, works on for five
  seconds, then finishes what it has begun.
- If a container disappears, the next attempt goes to the other one. Requests that it
  had begun and not answered fail; the browser shows that and the player tries again.
- A browser stays with one container of the site by a cookie, because that container
  renews its session.

PostgreSQL, the cache and the message broker stay single: this is about the services,
not about the loss of the machine. For that see [Backups](../docs/server-admin/backups.md).

## A domain of its own, with HTTPS

If players reach the machine directly, set in `.env`:

- `SITE_HOST=play.example.com`, `ACME_EMAIL=you@example.com`
- `PUBLIC_SITE_URL=https://play.example.com`

Ports 80 and 443 must be open. Traefik gets the certificate from Let's Encrypt and
keeps it in the volume `load_balancer_certificates`. Without `SITE_HOST` both ports
answer 404.

Behind another proxy leave `SITE_HOST` empty and let that proxy send to `WEB_PORT`.
Traefik takes the address of a player from the connection and not from a header, so
name the proxy in `traefik.yml` under `entryPoints.web.forwardedHeaders.trustedIPs`
and in `TRUSTED_PROXIES`.

## A new version without a pause

```sh
pwsh scripts/deploy/staging.ps1
```

It builds the images, runs the database steps and replaces one container after the
other. If a new one does not become ready it stops, and the old ones go on.

Old and new run side by side for a moment, so use it only for a version whose database
steps suit the old one too: they only add something. Otherwise
[upgrade with a pause](../docs/server-admin/upgrade.md).

## Files

- `traefik.yml`: ports, logs, certificates.
- `dynamic.yml`: which container answers what. A third container is one more line under
  `servers` and one more service in `docker-compose.scale.yml`.
