# Staff

How the first administrator is made is in [Installing](install.md#first-administrator). What staff see and do on the admin site is in the [admin guide](../admin-guide.md). This chapter is what only the person at the server can do.

## Commands

| Command | What it does |
| --- | --- |
| `./universus staff list` | Shows all staff and their roles; with `--roles`, the roles themselves |
| `./universus staff first NAME` | Makes a player superadmin, and prints a code to approve the second factor. Also for the second superadmin |
| `./universus staff add NAME ROLE` | Gives a role and prints a code. With `--universe ID` only in that universe |
| `./universus staff role NAME OLD NEW` | Exchanges a role for another |
| `./universus staff remove NAME ROLE` | Takes a role away. The last superadmin cannot be removed |
| `./universus staff code NAME` | Prints a new code. It works once, for one hour |
| `./universus staff reset-2fa NAME` | For somebody who lost the authenticator. Ends all sessions of that person and prints a code for the next one |
| `./universus staff allow-all-addresses` | Undoes a list of allowed networks that locks everyone out |
| `./universus staff address` | Shows the address of the admin site |
| `./universus staff rotate-address` | Makes a new one. The old one stops working at once, and all staff are signed out |
| `./universus staff open` | Shows [the way to the admin site](#from-your-own-computer) |

The player has to be registered first. Whoever has a code first can use it, so do not send it by mail.

For a player there are `./universus player show NAME`, which is on record, `./universus player verify-email NAME` if no mail arrives, and `./universus player unlock NAME` after too many wrong passwords.

**Installed step by step**, begin with `docker compose exec rust-admin-api service staff`, and then `list`, `superadmin <username>`, `code <username>`, `reset-second-factor <username>`, `allow-all-addresses`, `address` or `rotate-address`. Other roles are given on the admin site. If accounts on two databases have the same name, give the number of one as `id:<number>`.

## Roles

Ten roles come with the game; [the table](../../specification/spec-accounts-admin.md#3-roles) says what each may do, and [Roles](../admin-guide.md#roles) in the admin guide how to give them. Give the smallest one that is enough.

Have at least **two superadmins**, and two people where the law or money is concerned: appeals, erasures and larger gifts need a second person.

## Where the admin site is

The admin site has a random address, `/<32 characters>`, made at the first start of the admin API. Every other address answers like a page that does not exist. The address is an extra layer. What protects the site are the staff role, the approved second factor, sessions that end after 15 minutes without use, and a new confirmation before dangerous changes.

It runs in two ways, which can be on at the same time:

- **On a port of its own** (`rust-admin-web`, `ADMIN_WEB_PORT`, 4305). Set `ADMIN_SITE_URL` to the https address that your reverse proxy forwards to it.
- **On the port of the player site:** set `ADMIN_SITE_SHARED_PORT=true`. It is then below `PUBLIC_SITE_URL`.

The reverse proxy must keep the `Host` header, and add TLS. A request that names another host gets an unknown page, and `rust-admin-web` says so in its log. A proxy that logs paths also logs the secret address: turn that off for the admin site, and keep those logs private in any case.

If somebody may know the address, replace it, on the page "Security" of the admin site or with `./universus staff rotate-address`.

### From your own computer

Installed with the command, the admin site has no public address at first. With a checkout on your own computer, this makes a tunnel through `ssh`, prints the link and keeps the way open until Ctrl+C:

```bash
./universus staff open --host admin@server:/srv/universus
```

The part behind the colon is the directory of the game on the server. Without a checkout there, run `./universus staff open` on the server: it prints the `ssh` line for your computer and the link. Behind a proxy in a container that line changes with every update, so ask for it again.

To publish the site later when the proxy runs in a container: a host name of its own as `ADMIN_SITE_URL` in `.env`, with https; a file `.deploy.local/compose.yml` that puts `rust-admin-web` on the networks `default` and `proxy` with an alias, and empties its `METRICS_PORT`; and an entry in the proxy for port 3006, restricted to the addresses of staff, without an access log.
