# The command `universus`

One command installs the game, updates it, takes it back, and does the daily work. It is the same with Docker, with Podman ([not tested yet](#podman)) and [without containers](#without-containers), on Linux, macOS and Windows.

| Where | How to start it |
| --- | --- |
| Linux, macOS, Git Bash | `./universus help` in the checkout |
| PowerShell | `.\universus.ps1 help` in the checkout |

The first start builds the command from this repository in a small container and keeps it in `.deploy.local/bin`. That takes some minutes and needs the internet. On macOS it needs Rust instead. If you built the program yourself, set `UNIVERSUS_PROGRAM` to it.

## Installing

A trial on your own computer:

```bash
./universus init --site local --project try-it
./universus deploy
./universus staff first NAME
```

On a server, `./universus init` asks for everything. There are three kinds of `--site`:

| Kind | For |
| --- | --- |
| `proxy` | A reverse proxy in a container, next to other apps. The game publishes no port |
| `ports` | A reverse proxy on the machine itself. The game uses ports on 127.0.0.1 only |
| `local` | A trial on your own computer, without TLS |

You need 60 GB of free disk space, and 8 GB of memory are better than 4. `deploy` compiles the game, which takes many minutes the first time, and makes `.env` and `secrets/` with new random values. Afterwards move `secrets/backup-key.txt` to a safe place, with a copy of `.env`: without them nobody can open a backup.

### If the game runs already

You installed it step by step with `docker compose`? Run this in the same directory, with the version that runs, while the game runs:

```bash
./universus init --adopt --dry-run
./universus init --adopt
```

It reads the running containers, `.env` and the Compose files, and shows what it found, the file it would write, and what the next `deploy` changes. After your yes it writes only into `.deploy.local/`. No container, volume or key changes, and `.env` stays as it is.

Ports, addresses, names and networks stay exactly as they are, now and with the next `deploy`, so your proxy needs no change. They are written down as `PORTS` and `FILES` in `.deploy.local/deploy.env`. The next `deploy` starts the containers anew, and refuses while backups are switched off.

It refuses, and says why, if the same data would not be used, if the game would be reachable in another way, if `.env` does not fit the running game, if a profile would be left out, or if a service runs more than once. Then put that in order, or stay with the plain Compose commands.

Plain Compose lets other machines reach some ports that players do not need. `universus doctor` names them. To let only this machine reach them:

```bash
./universus config tighten
./universus deploy
```

The site and the admin site stay as they are. With `--sites-too` they also answer only at 127.0.0.1; do that only if your proxy runs on this machine and not in a container.

## Updating and going back

`universus update` gets the newest version and installs it. `universus update --dry-run` shows the steps first.

1. If you changed files of the checkout, it stops before anything is touched.
2. It builds the new version while the old one runs.
3. The site closes. Players see a page that says that the game comes back.
4. The database is stored and changed.
5. When everything is healthy, the site opens.

`git pull` and then `universus deploy` does the same, without step 1.

If a step fails, both go back by themselves to the version that ran: programs, database and code. The game is open again, the exit code is 8, and the message names the reason. The site was closed all the time, so nothing is lost.

- If you changed files of the folder, or made commits that are nowhere else, the code stays as it is. Only programs and database go back. The command says so before it begins and afterwards.
- If the database went back too, it is kept as the failed version left it. The next update asks you to delete it first: `./universus backup clean`.
- If the version that ran has no `./universus` yet, get the new one again with git, or call the program as the message says.
- If only the player site itself does not start at the very end, nothing goes back by itself, because players may have been in already. The message names the next step.
- The site stays closed only if there is no version before, as with the first installation, or if going back fails too. The message then names the next step.

`deploy` and `update` name every port, and every name on a network of others, that would come or go. They stop before anything is touched until you say yes. `--yes` counts as that yes, so look at `--dry-run` first in a script.

`universus rollback` goes back later. If the update did not change the database, that costs nothing. If it did, the version before cannot work with it, so the command stops and explains. `universus rollback --with-database` then also puts the old database back, and **everything that players did since the update is lost**. Payments, erased accounts and security changes are carried over.

`--version` names another version than the one before the last update. It is refused if that version needs another database; for such an old state, restore a backup.

If a run was interrupted, `universus status` says so. `universus deploy` goes on, `universus rollback` goes back. Two runs at once are refused.

**The one update that replaces Redis and RabbitMQ** differs in two ways:

- The site is closed for about 1.5 minutes with a small database. In the first 25 seconds players see an error of the proxy instead of the page that says that the game comes back.
- The volumes of the old Redis and RabbitMQ stay. After a week `universus doctor` says how big they are and how to delete them. Until then they are the way back.

## All commands

**Install and update**

| Command | What it does | Options |
| --- | --- | --- |
| `init` | Asks for the particulars and writes `.deploy.local/deploy.env` | `--adopt`, `--project`, `--site`, `--site-url`, `--proxy-network`, `--proxy-container`, `--alias`, `--web-port`, [`--image-source`](../ghcr.md), `--build-jobs`, `--programs` |
| `deploy` | Installs, or starts the version that is checked out | `--renew-tokens`; `--leave-queue-behind` only when a message tells you |
| `update` | Gets the new version and installs it | `--to`, `--leave-queue-behind` |
| `rollback` | Goes back to the version before | `--with-database`, `--version`, `--identity` |
| `uninstall` | Deletes the game with all players and backups | `--keep-data`, `--project` |

**Every day**

| Command | What it does | Options |
| --- | --- | --- |
| `status` | Version and state of every service | |
| `logs` | What the services write | `--follow`, `--tail` |
| `start`, `stop`, `restart` | The whole game, or the services you name | |
| `check` | Checks the settings | |
| `doctor` | Finds usual faults and names the cure | |

**Staff and players**

| Command | What it does | Options |
| --- | --- | --- |
| `staff first NAME` | Makes a registered player the first superadmin | `--show-code` |
| `staff open` | Opens the way to the admin site and prints its link | `--port` |
| `staff list` | Who holds which role | `--roles` |
| `staff add NAME ROLE` | Gives a role | `--universe`, `--show-code` |
| `staff role NAME OLD NEW` | Exchanges a role | |
| `staff remove NAME ROLE` | Takes a role away | |
| `staff code NAME` | A new code for the second factor | `--show-code` |
| `staff reset-2fa NAME` | Removes a lost second factor | `--show-code` |
| `staff address` | The secret address of the admin site | |
| `staff rotate-address` | Replaces it and signs all staff out | |
| `staff allow-all-addresses` | Empties a list of networks that locks everybody out | |
| `player show NAME` | One player; this is on record | |
| `player verify-email NAME` | Confirms the address of a player who gets no mail | |
| `player unlock NAME` | Lets a player try to sign in again at once | |
| `universe list` | The universes | |
| `universe create NAME` | A new universe | `--speed`, `--closed`, `--online`, `--server` |

A code works once, for one hour, and is shown once. Whoever has it first can use it, so do not send it by mail. With `--json` you get it only with `--show-code`.

**Backups, keys and settings**

| Command | What it does | Options |
| --- | --- | --- |
| `backup now` | Makes a whole backup | |
| `backup list` | The backups that are there | |
| `backup check` | Are they in order? | |
| `backup restore` | Puts a backup in the place of the database | `--identity`, `--to`, `--only`, `--continue` |
| `backup clean` | Deletes the databases that a restore kept | `--only` |
| `keys renew` | New tokens for the workers, every two months | |
| `config show` | The settings; secrets are never shown | |
| `config set NAME` | Asks for a value and writes it to `.env` | `--from-file` |
| `config tighten` | After `init --adopt`: lets only this machine reach the ports that players do not need | `--sites-too` |
| `config check` | Checks the settings | |

**Other**

| Command | What it does |
| --- | --- |
| `completion bash` | Completion for bash, zsh, fish or powershell |
| `help` | Help; `universus help staff first` for one command |
| `version` | Version of the program |
| `compose ...` | Runs `docker compose` with the settings of this installation |
| `with ...` | Runs any command that calls `docker compose` itself |

**With every command:** `--json` for scripts, `--yes` to ask nothing, `--dry-run` to change nothing, `--engine` to name docker, podman or systemd, `--host` for another machine, `--no-color`, and `--help`.

## A server from your own computer

```bash
./universus --host admin@server:/srv/universus status
./universus --host admin@server:/srv/universus staff open
```

This uses your `ssh` and runs the same command in the checkout on the server. `staff open` makes the tunnel to the admin site and keeps it open until Ctrl+C. To leave the option out, write only `HOST=admin@server:/srv/universus` into `.deploy.local/deploy.env` on your computer.

A Docker context that leads to another machine does not work for installing, because the game mounts files of the checkout.

## In scripts

| Code | Meaning |
| --- | --- |
| 0 | done |
| 1 | failed |
| 2 | wrong use |
| 3 | not confirmed |
| 4 | not set up yet |
| 5 | the engine is missing or does not answer |
| 6 | another run is going on |
| 7 | a check found problems |
| 8 | the update failed, the version before runs again |
| 130 | stopped with Ctrl+C |

With `--json` the answer is one line on the output, and everything else goes to the error output. Secrets are read from the keyboard or from a file, never from an argument, because others on the machine can see arguments.

## Podman

Not tested: the command is written for Podman too, but was never run with it. Try it with a copy first, not with a game that has players.

Podman 4.9 or later, with Docker Compose 2.24.4 or later as its provider: `podman compose version` must name Docker Compose. `podman-compose` does not know everything that the files need, and the command refuses it.

Without root, limits for processors and memory work only if systemd hands these controllers on; `universus doctor` says whether it does. So that the game starts with the machine, run `loginctl enable-linger` once.

## Without containers

For a Linux machine with systemd 247 or later that has PostgreSQL 16, Valkey as the cache and LavinMQ as the message broker of its own. It was tried on Ubuntu 24.04 with Valkey 7.2 and LavinMQ 2.12. The command makes a unit for every service from `docker-compose.yml`, so there is no second list. Every service runs as a user of its own without any rights of root, and reads only its own secrets. Backups, limits of PostgreSQL and updates of those programs are yours.

1. Build: `cargo build --release --locked --workspace --bins`. This also builds the command itself.
2. `sudo ./universus init --engine systemd --project game --programs $PWD/target/release --site-url https://play.example.com`
3. `sudo ./universus deploy` makes `.env` and `secrets/` and stops with code 4.
4. Create the accounts. Their names and passwords are in `.env`, first those of PostgreSQL, then those of the message broker:

   ```bash
   sudo -u postgres createuser --createrole --pwprompt universus_owner
   sudo -u postgres createdb --owner universus_owner universus_rpg
   sudo -u lavinmq lavinmqctl add_user universus PASSWORD
   sudo -u lavinmq lavinmqctl set_permissions -p / universus '.*' '.*' '.*'
   sudo -u lavinmq lavinmqctl delete_user guest
   ```

   All three programs must listen on 127.0.0.1 only. The cache has no password.
5. `sudo ./universus deploy` again. The proxy forwards to port 3005 of 127.0.0.1.

`sudo ./universus doctor` signs in to the database, the cache and the message broker as the services do, and names the one that is missing or refuses. `deploy` asks the same before it stops the game. After a restart of the machine the game starts by itself.

To update, get the new version with git, build it, and run `deploy`. The site is closed for about half a minute with a small database, and players see an error of the proxy meanwhile. If the new version does not start, programs and database go back by themselves to the version that ran, with exit code 8. The code in the folder stays the new one.

Before every deploy `pg_dump` writes the database to `.deploy.local/dumps`. These files are not encrypted and hold the data of all players, so delete old ones.

`rollback` goes back later, but only if the last deploy did not change the database. Otherwise it refuses and names the file with the old database.

The commands for `backup` are for containers; use pgBackRest or a similar tool. A move of a universe between databases that the admin site starts does not work here.

## Kubernetes and Swarm

There are no files for either. Docker Swarm cannot use the Compose files of the game, because it ignores what they say about waiting and rights. For Kubernetes the images work as they are: every service answers `/ready` and `/health` on `METRICS_PORT`, runs as user 10001 and writes no files. Make the objects from the output of `universus compose config`, which holds all secrets, so keep it private.
