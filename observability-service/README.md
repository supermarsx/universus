# Monitoring

Prometheus, Alertmanager, Grafana and the node exporter, as an optional profile:

```sh
docker compose --profile monitoring up -d
```

| Page | Address | Sign-in |
| --- | --- | --- |
| Grafana, three dashboards | http://localhost:3000 | `admin`, `GRAFANA_ADMIN_PASSWORD` |
| Prometheus, figures and rules | http://localhost:9090 | none |
| Alertmanager, open alerts | http://localhost:9093 | none |

All three are bound to 127.0.0.1. Do not publish them; from another machine use
`ssh -L 3000:localhost:3000 server`.

## Being told about alerts

Without a destination alerts are shown only at the pages above. Set one or both in
`.env`, then `docker compose --profile monitoring up -d alertmanager`:

- `ALERT_WEBHOOK_URL`: receives the
  [JSON of Alertmanager](https://prometheus.io/docs/alerting/latest/configuration/#webhook_config).
- `ALERT_EMAIL_TO`, `ALERT_EMAIL_FROM`, `ALERT_SMTP_HOST` (`host:port`) and, if the
  server wants a sign-in, `ALERT_SMTP_USERNAME` and `ALERT_SMTP_PASSWORD`.

Nobody is told if the whole machine stops. Let something outside of it ask for the
site's `/ready`.

## Files

- `prometheus.yml`: whom to ask.
- `alerts.yml`: the rules. Each says what it means and what to do. `backup-alerts.yml`
  has those about backups.
- `site-metrics.yml`, `site-alerts.yml`: the same for the player site. Behind a proxy in
  a container its figures are switched off, and an empty file takes the place of both.
- `alertmanager.sh`: turns the settings into the configuration of Alertmanager.
- `grafana-provisioning/`: the data source and the dashboards.
- `tests/`: when the rules fire and when not. To run them:

```sh
docker run --rm -v "$PWD/observability-service:/w:ro" --entrypoint promtool \
  prom/prometheus:v3.17.0 test rules /w/tests/alerts.test.yml /w/tests/behind-proxy.test.yml
```

After a change of `prometheus.yml` or a file with rules, restart Prometheus. `up -d`
does not notice that they changed:

```sh
docker compose --profile monitoring restart prometheus
```

## Where the figures come from

Every service answers `/health`, `/ready` and `/metrics` on `METRICS_PORT` (9464 in
Compose). That port is not published, and the public ports have no `/metrics`.
Without the setting a service opens no such port.

- `/health`: the process runs, was ready once and was not told to stop. The load
  balancer asks this at the public port.
- `/ready`: it can do its work. It names what is missing: the database, a database
  step, another service, or a loop that hangs. `degraded` means that it works
  without something, for example the cache.
- `/metrics`: figures named `universus_*`. The code is in
  `crates/platform-observability`.

Figures about waiting work, payments, the anti-cheat scan and deleted data are counted
in the database by `rust-admin-api` whenever Prometheus asks, not by the workers, so
they are right when a worker has stopped. `GET /api/admin/monitoring` gives the admin
site the same ones.

Labels never hold names, addresses, tokens or paths: `route` is the pattern of the
route, and every path without a route is `unmatched`. One figure has at most 2000
combinations of labels; further ones are dropped and counted in
`universus_metric_series_refused_total`.

## Logs

Each service writes one JSON object per line. `request_id` is the same in every
service that took part in a request, and the answer has it as `X-Request-Id`:

```sh
docker compose logs --no-log-prefix | grep '"request_id":"<id>"'
```

Passwords and keys from the settings, tokens, e-mail addresses, phone numbers and the
address of the admin site are replaced before a line is written.
