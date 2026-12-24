# Staff

How the first administrator is made is in [Installing](install.md#first-administrator). What staff see and do on the admin site is in the [admin guide](../admin-guide.md). This chapter is what only the person at the server can do.

## Commands

Each begins with `docker compose exec rust-admin-api service staff`:

| Command | What it does |
| --- | --- |
| `list` | Shows all staff and their roles |
| `superadmin <username>` | Makes somebody superadmin, and prints a code to approve the second factor. It finds the account on whichever database it is; if a number belongs to accounts on two, give the name |
| `code <username>` | Prints a new code. It works once, for one hour |
| `reset-second-factor <username>` | For somebody who lost the authenticator |
| `allow-all-addresses` | Undoes a list of allowed networks that locks everyone out |
| `address` | Shows the address of the admin site |
| `rotate-address` | Makes a new one. The old one stops working at once, and all staff are signed out |

## Roles

Ten roles come with the game; [the table](../../specification/spec-accounts-admin.md#3-roles) says what each may do, and [Roles](../admin-guide.md#roles) in the admin guide how to give them. Give the smallest one that is enough.

Have at least **two superadmins**, and two people where the law or money is concerned: appeals, erasures and larger gifts need a second person.

## Where the admin site is

The admin site has a random address, `/<32 characters>`, made at the first start of the admin API. Every other address answers like a page that does not exist. The address is an extra layer. What protects the site are the staff role, the approved second factor, sessions that end after 15 minutes without use, and a new confirmation before dangerous changes.

It runs in two ways, which can be on at the same time:

- **On a port of its own** (`rust-admin-web`, `ADMIN_WEB_PORT`, 4305). Set `ADMIN_SITE_URL` to the https address that your reverse proxy forwards to it.
- **On the port of the player site:** set `ADMIN_SITE_SHARED_PORT=true`. It is then below `PUBLIC_SITE_URL`.

The reverse proxy must keep the `Host` header, and add TLS. A request that names another host gets an unknown page, and `rust-admin-web` says so in its log. A proxy that logs paths also logs the secret address: turn that off for the admin site, and keep those logs private in any case.

If somebody may know the address, replace it, on the page "Security" of the admin site or with `rotate-address`.

### Installed with `deploy.sh`

The admin site has no public address at first. Print the one it has inside the server, which changes with every update:

```bash
docker inspect -f '{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}' $(bash scripts/deploy/deploy.sh compose ps -q rust-admin-web)
```

On your own computer, with that address, and leave it open:

```bash
ssh -L 4305:<address>:3006 root@<server>
```

Open `http://localhost:4305/<secret path>`.

To publish it later: a host name of its own as `ADMIN_SITE_URL` in `.env`, with https; a file `.deploy.local/compose.yml` that puts `rust-admin-web` on the networks `default` and `proxy` with an alias, and empties its `METRICS_PORT`; and an entry in the proxy for port 3006, restricted to the addresses of staff, without an access log.
