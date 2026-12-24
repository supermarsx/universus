# Reverse proxy

The game does not add TLS itself. A reverse proxy in front of it does, with your certificate. One entry is enough: pages, API, live updates and pictures all go through the player site.

Whatever proxy you use, it must

- pass on the `Host` header,
- append the address of the browser to `X-Forwarded-For`,
- set `X-Forwarded-Proto` to `https`,
- allow websockets, and keep a quiet one open for at least 90 seconds,
- not cache, except what the site marks as cacheable.

## Nginx Proxy Manager

If the manager runs in a container on the same server, install with [scripts/deploy/deploy.sh](../../deploy/behind-proxy/README.md). The game then publishes no port of the machine, and only its site joins the network of the proxy. Add a proxy host:

| Field | Value |
| --- | --- |
| Domain Names | your domain, for example `play.example.com` |
| Scheme | `http` |
| Forward Hostname, Forward Port | the value of `SITE_ALIAS` in `.deploy.local/deploy.env`, and `3005`. If you installed step by step: an address of the machine that the manager can reach, and `8080` (`WEB_PORT`) |
| Websockets Support | on |
| Cache Assets | off: it could store what belongs to one player |
| Block Common Exploits | off: it may refuse valid links |
| SSL | your certificate, Force SSL on. HSTS off, because the site sends it itself |
| Custom Locations, Advanced | empty. One `proxy_set_header` there can switch off the headers that the manager sends by itself |

## nginx

```nginx
map $http_upgrade $connection_upgrade { default upgrade; '' close; }
server {
    listen 443 ssl;
    server_name play.example.com;
    # ssl_certificate and ssl_certificate_key, for example from certbot
    location / {
        proxy_pass http://127.0.0.1:8080;
        proxy_http_version 1.1;
        proxy_set_header Host $host;
        proxy_set_header Upgrade $http_upgrade;
        proxy_set_header Connection $connection_upgrade;
        proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto https;
        proxy_read_timeout 120s;
    }
}
```

## Without a proxy of your own

`docker-compose.scale.yml` brings one that gets its certificate from Let's Encrypt; see [Two of every service](../../load-balancer-traefik/README.md#a-domain-of-its-own-with-https).

## Ports

Players need only the site (8080, `WEB_PORT`). Compose publishes it and the ports of the gateways (3300, 4301, 4303, 4304) on every address of the machine, and Docker goes around the usual firewall tools. Close them in the firewall in front of the machine. With `deploy.sh` no port is published at all.

## Addresses of players

The game limits sign-ins, registrations and requests for each address. It believes `X-Forwarded-For` only from the proxies you name, so nobody can forge an address.

- **Installed step by step:** name the address the proxy comes from in `TRUSTED_PROXIES`. For a proxy on this machine that is the gateway of the Compose network: `docker network inspect <project>_default`.
- **With `deploy.sh`:** the container `PROXY_CONTAINER` is named for you.

Then look at the access log of the proxy once: it must show your own public address. If it shows one from inside the network, something else stands in front, and all players share one limit. Add the address of that to `TRUSTED_PROXIES`, or with `deploy.sh` to `EXTRA_TRUSTED_PROXIES`, and deploy again.

## Who may come in

Registration is open to everybody as soon as the entry exists, for at most 5 accounts an hour from each address. To keep strangers out, restrict the entry in the proxy to the addresses of your testers. To stop new accounts only, close registration of every universe on the page "Universes" of the admin site.

## The admin site

It needs an entry of its own, or `ADMIN_SITE_SHARED_PORT=true`; see [Where the admin site is](staff.md#where-the-admin-site-is).

## Check

| Look | Expected |
| --- | --- |
| `https://play.example.com` | The first page of the game, with your certificate |
| `https://play.example.com/ready` | A line with `"status":"ok"` |
| Order a building in one window, with a second one open | The second one changes by itself. If not, websockets do not get through |
