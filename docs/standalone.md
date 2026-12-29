# Run Universus from a binary

Choose **universus-local** for a solo colony or **universus** to operate the multiplayer game. The two programs ship together. Solo saves stay on your machine and cannot be imported into a competitive universe.

## Guided quick start

Choose a terminal below. The command downloads and runs a script from the main branch. Review the [PowerShell script](https://github.com/supermarsx/universus/blob/main/scripts/quick-start.ps1) or [shell script](https://github.com/supermarsx/universus/blob/main/scripts/quick-start.sh) first. Use an ordinary account. Docker access gives the installer control of your Docker host.

Windows PowerShell

```powershell
irm https://raw.githubusercontent.com/supermarsx/universus/main/scripts/quick-start.ps1 | iex
```

Linux and macOS

```sh
curl -fsSL https://raw.githubusercontent.com/supermarsx/universus/main/scripts/quick-start.sh | sh
```

| Choose | What you need | What starts |
| --- | --- | --- |
| Release | A published release for your platform | A solo world using the verified binary |
| Preview | GitHub CLI signed in with `gh auth login` | A solo world from a successful main build |
| Source | Git, Rust with Cargo and a native linker | A solo world compiled on your machine |
| Docker | Git, Docker with Compose and a running daemon | The multiplayer services with PostgreSQL |

Before the first release, choose Preview or Source for a solo world. Preview and Release compare the archive against the published SHA-256 checksum. A checksum detects damaged files but cannot establish who published them.

Solo defaults to the world `alpha` under `Universus` in your home folder. Open http://127.0.0.1:8787/ after startup. Save the printed restart command. Stop with Ctrl+C and use the same save directory to resume. Back up `colony.json` while the server is stopped. A source build runs the solo game without the bundled demo tours.

For Docker, pick a fresh project name and choose prebuilt GHCR images or a local image build. Allow 60 GB of disk space. Confirm the deployment plan before containers start. Choose local for a private trial. On Linux, ports serves a reverse proxy on the host and proxy uses a Docker network shared with a reverse proxy. Configure HTTPS and review the [installation guide](server-admin/install.md) before opening registration. Manage an existing deployment from its checkout instead of starting another project.

## Download and verify

1. Open [Releases](https://github.com/supermarsx/universus/releases). For a main-branch preview, sign in to GitHub and open a successful [Release binaries run](https://github.com/supermarsx/universus/actions/workflows/release.yml). Download the artifact for your system and unpack the outer artifact ZIP first. Preview artifacts expire after 14 days.
2. Choose `x64` for Intel or AMD and `arm64` for Apple silicon or ARM64 Windows or Linux. Windows uses a ZIP, macOS and Linux use a tar.gz archive. Linux also offers DEB (amd64 or arm64) and RPM (x86_64 or aarch64).
3. Compare the entire SHA-256 digest with `SHA256SUMS` from the release or the preview's `.sha256` file. In the examples replace FILE with the actual archive or package name. Stop on any mismatch.

| Platform | Check | Extract or install |
| --- | --- | --- |
| Windows PowerShell | `Get-FileHash .\FILE -Algorithm SHA256` | `Expand-Archive .\FILE .\game` |
| macOS | `shasum -a 256 FILE` | `tar -xzf FILE` |
| Linux | `sha256sum FILE` | `tar -xzf FILE`, `sudo apt install ./FILE` or `sudo dnf install ./FILE` |

Open a terminal in the extracted directory containing both programs. With a Linux system package omit `./` and run from your home directory. Use an ordinary user account. Keep saves outside the installation folder.

## Start a JSON world

On macOS or Linux run

```sh
./universus-local init --data "$HOME/Universus/alpha"
./universus-local serve --data "$HOME/Universus/alpha" --port 8787
```

On Windows run

```powershell
.\universus-local.exe init --data "$HOME\Universus\alpha"
.\universus-local.exe serve --data "$HOME\Universus\alpha" --port 8787
```

Open http://127.0.0.1:8787/ on this computer. Use that exact host. Build a solar plant and a mine. Watch the queue finish and check that resource production changes. Choose **Cancel and refund** while a task is running to recover its resources. Research, ships and defenses share the same timed queue. Closing the browser leaves the process running. Press Ctrl+C in the terminal to stop it. Run the same `serve` command to resume. Elapsed production and the pending order are applied on return.

- `serve` creates a missing save. Without arguments the folder is `universus-data` under the current directory. Use a separate directory and port for each world. Only one process can open each save.
- Stop the server and copy `colony.json` somewhere safe before editing. Set `"name": "Arcturus"` and `"speed": 100` in the existing object. Choose a speed from 1 to 10000. `stock` holds metal, crystal and deuterium in that order. Leave levels, timestamps, revision and pending orders intact. Start again to validate the file.
- To restore, stop the program, preserve the current file, copy the backup into the same folder as `colony.json` and restart. If a port is busy, choose another with `--port`. For an update, verify the new program and point it at the same backed-up folder.
- This edition binds to IPv4 loopback and has no authentication. Never publish or forward its port. The bundled player and admin tours use sample data. Accounts, staff tools, fleet missions, battles and purchases require the multiplayer server.

## Operate a multiplayer server

Install Git and Docker with Compose 2.24.4 or newer. Allow 60 GB of disk and preferably 8 GB of memory. Match the Git tag or full commit to your downloaded programs and the successful Docker image build. Substitute the release tag for VERSION.

```sh
git clone https://github.com/supermarsx/universus.git
cd universus
git checkout VERSION
export UNIVERSUS_PROGRAM="/absolute/path/to/universus"
./universus init --site local --project try-it --engine docker --image-source ghcr
./universus deploy
./universus status
./universus doctor
```

In PowerShell use `$env:UNIVERSUS_PROGRAM = 'C:\game\universus.exe'` and `.\universus.ps1` for the launcher. Keep the binary outside the checkout. If GHCR access is unavailable use `--image-source build` during setup. [Registry configuration](https://github.com/supermarsx/universus/blob/main/docs/ghcr.md) explains switching modes later.

1. For a public installation choose `--site ports` for a host proxy or `--site proxy` for a container proxy instead of local. Supply your HTTPS address at the prompt. Configure DNS, TLS and WebSocket forwarding to the endpoint printed during deployment. Keep databases, broker and admin access private.
2. Review `.deploy.local/deploy.env` and run deploy. Store a protected copy of `.env` and the backup key from `secrets/backup-key.txt` off the machine. Keep secrets out of Git and logs.
3. Open the player URL printed by deploy and register your account. Run `./universus staff first NAME` with that username, then `./universus staff open`. Follow the private link and complete second-factor setup.
4. Configure the universe, registration policy, mail, operator details, privacy and refund contacts before inviting players. Test mail delivery and a fresh player session. Leave paid sales disabled until provider and consumer obligations have been reviewed.
5. Run `./universus backup now` and `./universus backup check`. Before upgrading, verify backups, retrieve the matching checkout and binary, run `./universus deploy` and check `status` and `doctor` again. Use `./universus rollback` if deployment fails. See the [operator manual](https://github.com/supermarsx/universus/blob/main/docs/server-admin/command.md) for recovery, proxy settings and staff access.
