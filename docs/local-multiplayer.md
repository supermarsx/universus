# Run multiplayer on your computer

For a solo colony saved to JSON, [run universus-local](standalone.md) on Windows, Linux or macOS. The steps below install the multiplayer game.

You need [Docker](https://docs.docker.com/get-started/get-docker/) with Compose 2.24.4 or later, and [Git](https://git-scm.com/downloads). The commands are the same in PowerShell on Windows and in a shell on Linux. The first build compiles everything and takes a while.

1. Get the source.
   ```
   git clone https://github.com/supermarsx/universus.git
   cd universus
   ```
2. Generate local passwords and keys. Existing `.env` and `secrets/` files are preserved.
   ```
   docker build -f crates/Dockerfile.service --target local-env -t universus-local-env .
   docker run --rm -v "${PWD}:/out" universus-local-env
   ```
3. Build and start everything.
   ```
   docker compose -f docker-compose.yml -f docker-compose.local.yml up -d --build --wait
   ```
4. Open http://localhost:8080 and create an account. Live updates require the `localhost` hostname.
5. Open "Buildings" and build a metal mine. It takes about two minutes.

No mail is sent from your machine, so confirm your address by hand. Without it you cannot write messages, and cannot play after seven days. Replace `<username>` with your local account name.

```
docker compose exec database psql -U postgres universus_rpg -c "UPDATE users SET email_verified = true WHERE username = '<username>'"
```

To see the admin site, follow [First administrator](server-admin/install.md#first-administrator).

Stop the game with the following command. Leave out `-v` to keep your database and player accounts.

```
docker compose -f docker-compose.yml -f docker-compose.local.yml down
```

`docker-compose.local.yml` allows plain HTTP and is for your own machine only.

<details>
<summary>If something does not work</summary>

- **A port is taken.** Change its setting in `.env`, for example `API_PORT`, and start again. The game itself has to stay on 8080, because live updates and links use that address.
- **A service is not healthy.** Its log names what is missing, for example `docker compose logs rust-api-gateway`.
- **The password of the database is wrong.** There is a volume `postgres_data` from an earlier `.env`. Put the old `.env` back, or remove the volume if you do not need the data.
- **You have an older installation.** Read [Upgrading](server-admin/upgrade.md).

</details>

## Run it on a server

You need Linux, Docker, a domain name and a reverse proxy that adds TLS. Read [Before launch](before-launch.md) first.

If your reverse proxy runs in a container alongside other apps, use the proxy setup below. It requires 60 GB of free disk space and keeps the game off public host ports.

```bash
./universus init --site proxy
./universus deploy
```

The entry in the proxy is in [Behind a reverse proxy](../deploy/behind-proxy/README.md). [The command `universus`](server-admin/command.md) also updates, goes back, restores backups and looks after staff, with Docker, Podman or without containers.

**Any other server.** Follow [Installing](server-admin/install.md).

The [guide for server admins](server-admin/README.md) covers settings, providers, backups and restoring, upgrades, several databases, and what to do when something is broken.
