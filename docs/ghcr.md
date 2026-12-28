# Use prebuilt Docker images

Universus builds locally by default. To skip the server builds, use the images for your exact checkout from GitHub Container Registry (GHCR). Docker selects Linux AMD64 or ARM64 automatically. Wait for **Publish Docker images** to finish for your commit before deploying.

## Managed installation

Run these commands from a clean Git checkout for a new local trial.

```sh
./universus init --site local --project try-it --engine docker --image-source ghcr
./universus deploy
```

For an existing Docker installation, set `IMAGE_SOURCE=ghcr` in `.deploy.local/deploy.env` and run `./universus deploy`. Keep your existing project name. To resume local builds, set `IMAGE_SOURCE=build` or remove the setting. Podman and systemd keep their usual installation paths.

The launcher may still compile the small management command on its first run. To skip that build too, set `UNIVERSUS_PROGRAM` to the absolute path of the matching released CLI binary before invoking the launcher.

The CLI pulls the tag `sha-<full Git commit>` and checks each image's revision label. It uses prebuilt tools for secret creation and token renewal. It keeps the project's local image names so existing backup, migration and rollback commands still work. Leave the Compose overlay below out of the managed installation. Custom builds require local build mode.

A missing or mismatched package stops deployment. Check the workflow run, the current commit and your package access. For private packages use `docker login ghcr.io` with an account that can read them. Keep registry credentials out of both application configuration files.

## Direct Compose trial

Use this alternative for a **new local trial** without the management command. It requires Python 3, Git, Docker Compose and Buildx. Run from the repository root. The helper resolves the current Git commit to immutable image digests before writing `.deploy.local/docker-compose.ghcr.yml`. It reads registry manifests without starting any containers. If a package is unavailable, the helper exits with an error and leaves any previous file in place. Stop and resolve the error before continuing.

In a POSIX shell run the following. On Windows PowerShell replace `python3` with `py -3` and use `$tag = "sha-$(git rev-parse HEAD)"` instead of the second line. On an existing installation keep your original `.env` and `secrets/` and skip the credential generator.

```sh
python3 scripts/deploy/ghcr.py --resolve
tag="sha-$(git rev-parse HEAD)"
docker run --rm -v "${PWD}:/out" "ghcr.io/supermarsx/universus/local-env:$tag"
docker compose -f docker-compose.yml -f docker-compose.local.yml -f .deploy.local/docker-compose.ghcr.yml pull
docker compose -f docker-compose.yml -f docker-compose.local.yml -f .deploy.local/docker-compose.ghcr.yml up -d --no-build --wait
```

Open http://localhost:8080. Use the same three files for subsequent commands. Regenerate the overlay after changing revisions. The overlay removes all builds from the base services. Use the CLI for scaled replicas. Local trial credentials disable migration backups. See the [server installation guide](server-admin/install.md) for a public installation.

## Publishing

[Publish Docker images](../.github/workflows/ghcr.yml) runs on main pushes, manual runs on main and new stable version tags pointing into main. Native runners build the services, database, cache, message broker and credential tools. The final job combines their digests into multi-platform indexes and verifies both platforms. Stable releases get a version tag alongside the commit tag. There is no floating latest tag.

The workflow needs package write permission. Set package visibility to public if installations should be able to pull anonymously. Forks publish under their own lower-case repository path. The CLI and overlay use the upstream packages.

To inspect the build plan without publishing, run the following in a POSIX shell.

```sh
python3 scripts/deploy/ghcr.py > /tmp/universus-bake.json
docker buildx bake -f /tmp/universus-bake.json --print
```
