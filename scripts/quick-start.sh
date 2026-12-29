#!/bin/sh
# curl -fsSL https://raw.githubusercontent.com/supermarsx/universus/main/scripts/quick-start.sh | sh
# Keep the call to main last so an incomplete pipe cannot start an installation.
set -eu
umask 077
unset CDPATH TAR_OPTIONS UNZIP UNZIPOPT UNIVERSUS_ROOT UNIVERSUS_PROGRAM
repo=supermarsx/universus
say() { printf '%s\n' "$*" >&2; }
die() { say "Universus: $*"; exit 1; }
need() { command -v "$1" >/dev/null 2>&1 || die "Install $1 and try again."; }

help_text() {
    cat <<'HELP'
Universus quick start
  --mode release|preview|source|docker   Choose a stable release, main build,
                                        local Rust build or multiplayer Docker.
  --home PATH --world NAME --port PORT  Defaults to $HOME/Universus, alpha, 8787.
  --tag vX.Y.Z                          Pin a published release or checkout.
  --archive FILE --checksum-file FILE   Install a local tar.gz with trusted sums.
  --download-only                       Install the solo binary without starting.
  --yes                                 Use defaults without interactive prompts.
  --site local|ports|proxy --project NAME --image-source ghcr|build
  --site-url https://... --proxy-network NAME --proxy-container NAME --alias NAME
  --confirm-deploy                      Explicit approval for --yes --mode docker.
Environment variables use UNIVERSUS_ and the uppercase option name with
underscores, e.g. UNIVERSUS_HOME, UNIVERSUS_MODE, UNIVERSUS_IMAGE_SOURCE.
HELP
}

# Never take an answer or credentials from the incoming shell program.
ask() {
    answer=$2
    if [ "$yes" = no ]; then
        printf '%s [%s] ' "$1" "$2" >&2
        IFS= read -r reply <&3 || die 'Cancelled.'
        answer=${reply:-$2}
    fi
}
check_tag() {
    printf '%s\n' "$1" | awk '/^v[0-9]+\.[0-9]+\.[0-9]+$/ {ok=1} END{exit !(NR==1 && ok)}' ||
        die 'Expected a release tag such as v1.2.3.'
}

digest() {
    if command -v sha256sum >/dev/null; then
        result=$(sha256sum < "$1")
    else
        need shasum
        result=$(shasum -a 256 < "$1")
    fi
    printf '%s\n' "${result%% *}"
}
check_file() {
    expected=$(awk -v name="$2" '$2==name && NF==2 {count++; hash=$1}
        END {if (count!=1 || length(hash)!=64 || hash !~ /^[0-9a-f]+$/) exit 1; print hash}' "$1") ||
        die "Missing or ambiguous checksum for $2."
    actual=$(digest "$3")
    [ "$actual" = "$expected" ] || die "SHA-256 mismatch for $2. Nothing installed."
}
fetch() {
    curl -q --proto '=https' --proto-redir '=https' --location --silent --show-error \
        --retry 2 --connect-timeout 15 --output "$2" --write-out '%{http_code}' "$1"
}

preview() {
    need gh
    need unzip
    say 'Using the latest successful Release binaries push on main. GitHub CLI sign-in required.'
    runs="repos/$repo/actions/workflows/release.yml/runs?branch=main&event=push&status=success&per_page=1"
    run=$(gh api --hostname github.com "$runs" --jq '.workflow_runs[0] | select(.head_branch=="main" and .event=="push" and .conclusion=="success") | "\(.id) \(.run_number)"') ||
        die 'Sign in with gh auth login or choose source mode.'
    rid=${run%% *}
    number=${run#* }
    case "$rid:$number" in *[!0-9:]*|:*|*:) die 'No successful main build was found.';; esac
    [ "$run" = "$rid $number" ] || die 'Invalid workflow result.'
    artifact=$(gh api --hostname github.com "repos/$repo/actions/runs/$rid/artifacts" \
        --jq ".artifacts[] | select(.name==\"universus-$target\" and .expired==false) | \"\\(.id) \\(.digest)\"") ||
        die 'Cannot read the preview artifacts.'
    aid=${artifact%% *}
    case "$aid" in ''|*[!0-9]*) die 'No current preview for this system. Choose source mode.';; esac
    expected=${artifact#* sha256:}
    [ "${#expected}" = 64 ] || die 'Artifact SHA-256 digest unavailable.'
    gh api --hostname github.com "repos/$repo/actions/artifacts/$aid/zip" > "$work/preview.zip"
    actual=$(digest "$work/preview.zip")
    [ "$actual" = "$expected" ] || die 'GitHub artifact SHA-256 mismatch.'
    stem=universus-v0.0.0+build.$number-$target
    unzip -p "$work/preview.zip" "$stem.sha256" > "$work/sums"
    unzip -p "$work/preview.zip" "$stem.tar.gz" > "$work/package"
}

release() {
    need curl
    url=https://github.com/$repo/releases
    if [ -n "$tag" ]; then sums_url=$url/download/$tag/SHA256SUMS
    else sums_url=$url/latest/download/SHA256SUMS; fi
    status=$(fetch "$sums_url" "$work/sums")
    if [ "$status" = 404 ] && [ -z "$tag" ]; then
        status=$(fetch "https://api.github.com/repos/$repo/releases/latest" "$work/metadata")
        [ "$status" = 404 ] || die 'Cannot verify the latest release. No fallback on missing checksums.'
        say 'No stable release yet. Choose preview (GitHub CLI) or source (Git and Rust).'
        [ "$yes" = no ] || die 'Rerun with --mode preview or --mode source.'
        ask 'Alternative [preview/source/cancel]' cancel
        case "$answer" in
            preview) preview; return;;
            source) from_source; return;;
            *) die 'Cancelled.';;
        esac
    fi
    [ "$status" = 200 ] || die "Cannot download release checksums (HTTP $status)."
    if [ -z "$tag" ]; then
        tag=$(awk -v platform="$target" '$2 ~ ("^universus-v[0-9]+[.][0-9]+[.][0-9]+-" platform "[.]tar[.]gz$") {
            split($2,parts,"-"); print parts[2] }' "$work/sums")
        check_tag "$tag"
    fi
    stem=universus-$tag-$target
    status=$(fetch "$url/download/$tag/$stem.tar.gz" "$work/package")
    [ "$status" = 200 ] || die "Cannot download $stem (HTTP $status)."
}

clone_repo() {
    need git
    say "Checking out ${tag:-main} in $1"
    git clone --depth 1 --single-branch --branch "${tag:-main}" "https://github.com/$repo.git" "$1"
}

from_source() {
    need cargo
    mkdir -p "$base/source"
    checkout=$(mktemp -d "$base/source/checkout.XXXXXXXX")
    clone_repo "$checkout"
    (cd "$checkout" && UNIVERSUS_EMBED_DEMO=0 CARGO_TARGET_DIR="$checkout/target" \
        cargo build --locked --release -p universus-local)
    cp "$checkout/target/release/universus-local" "$work/program"
}

multiplayer() {
    [ "$download_only" = no ] || die '--download-only is for solo installations.'
    if [ -z "$site" ]; then
        ask 'Deployment type (local trial / ports for a host proxy / proxy for a Docker proxy)' local
        site=$answer
    fi
    case "$site" in
        local) say 'Local multiplayer trial on loopback. Keep the ports private.';;
        ports|proxy)
            [ "$system" = linux ] || die 'Public deployments require Linux.'
            say 'Public server. Configure TLS at your reverse proxy, mail and backups before inviting players.'
            if [ -z "$site_url" ]; then ask 'Public HTTPS address' ''; site_url=$answer; fi
            case "$site_url" in https://?*) ;; *) die 'Specify --site-url https://your-domain.';; esac;;
        *) die 'Choose local, ports or proxy.';;
    esac
    if [ -z "$project" ]; then ask 'New Compose project name' "universus-$world"; project=$answer; fi
    case "$project" in ''|[!a-z0-9]*|*[!a-z0-9_-]*) die 'Use a lowercase project name with letters, digits, - or _.';; esac
    if [ -z "$images" ]; then ask 'Image source (ghcr for prebuilt images / build locally)' ghcr; images=$answer; fi
    case "$images" in ghcr|build) ;; *) die 'Choose ghcr or build.';; esac
    checkout=$base/docker/$project
    [ ! -e "$checkout" ] && [ ! -L "$checkout" ] || die "Already exists: $checkout. Manage it there with ./universus or choose a new project."
    set -- init --yes --engine docker --site "$site" --project "$project" --image-source "$images"
    if [ "$site" != local ]; then set -- "$@" --site-url "$site_url"; fi
    if [ "$site" = proxy ]; then
        if [ -z "$network" ]; then ask 'Docker proxy network' ''; network=$answer; fi
        if [ -z "$proxy" ]; then ask 'Proxy container name' ''; proxy=$answer; fi
        [ -n "$network" ] && [ -n "$proxy" ] || die 'Proxy requires --proxy-network and --proxy-container.'
        set -- "$@" --proxy-network "$network" --proxy-container "$proxy"
        if [ -n "$alias_name" ]; then set -- "$@" --alias "$alias_name"; fi
    else
        set -- "$@" --web-port "$port"
    fi
    say "New Docker installation in $checkout"
    say "./universus $*"
    say 'Deployment creates containers, networks, volumes and credentials. Allow 30 GB free locally, 60 GB for a public installation.'
    if [ "$approved" != yes ]; then
        [ "$yes" = no ] || die 'Docker requires separate --confirm-deploy approval.'
        ask 'Type DEPLOY to proceed' cancel
        [ "$answer" = DEPLOY ] || die 'Cancelled.'
    fi
    need docker
    need git
    endpoint=${DOCKER_HOST:-}
    if [ -z "$endpoint" ] || [ -n "${DOCKER_CONTEXT:-}" ]; then
        endpoint=$(docker context inspect --format '{{.Endpoints.docker.Host}}')
    fi
    case "$endpoint" in unix://*) ;; *) die 'Select a local Docker socket on the target machine.';; esac
    docker compose version
    filter="label=com.docker.compose.project=$project"
    containers=$(docker ps -aq --filter "$filter")
    volumes=$(docker volume ls -q --filter "$filter")
    networks=$(docker network ls -q --filter "$filter")
    [ -z "$containers$volumes$networks" ] || die 'This Docker project already exists. Choose a new project.'
    mkdir -p "$base/docker"
    mkdir "$checkout"
    clone_repo "$checkout"
    cd "$checkout"
    ./universus "$@" <&3
    ./universus deploy --yes <&3
    ./universus status <&3
    say "To manage your installation, run ./universus from $checkout"
}

main() {
    mode=${UNIVERSUS_MODE:-}
    base=${UNIVERSUS_HOME:-$HOME/Universus}
    port=${UNIVERSUS_PORT:-}
    world=${UNIVERSUS_WORLD:-}
    tag=${UNIVERSUS_TAG:-}
    site=${UNIVERSUS_SITE:-}
    images=${UNIVERSUS_IMAGE_SOURCE:-}
    project=${UNIVERSUS_PROJECT:-}
    site_url=${UNIVERSUS_SITE_URL:-}
    network=${UNIVERSUS_PROXY_NETWORK:-}
    proxy=${UNIVERSUS_PROXY_CONTAINER:-}
    alias_name=${UNIVERSUS_ALIAS:-}
    archive='' checksum='' data='' yes=no approved=no download_only=no
    while [ "$#" -gt 0 ]; do
        case "$1" in
            -h|--help) help_text; exit 0;;
            --yes) yes=yes;;
            --download-only) download_only=yes;;
            --confirm-deploy) approved=yes;;
            --preview) mode=preview;;
            *)
                [ "$#" -gt 1 ] && [ -n "$2" ] || die "Expected a value for $1."
                case "$1" in
                    --mode) mode=$2;; --home) base=$2;; --world) world=$2;;
                    --port) port=$2;; --data) data=$2;; --tag) tag=$2;;
                    --archive) archive=$2;; --checksum-file) checksum=$2;;
                    --site) site=$2;; --project) project=$2;; --image-source) images=$2;;
                    --site-url) site_url=$2;; --proxy-network) network=$2;;
                    --proxy-container) proxy=$2;; --alias) alias_name=$2;;
                    *) die "Unknown option $1.";;
                esac
                shift;;
        esac
        shift
    done
    case "$base" in /*) ;; *) die 'Use an absolute path for --home.';; esac
    case "$(uname -s)" in Linux) system=linux;; Darwin) system=macos;; *) die 'Use Linux or macOS. On Windows use the PowerShell launcher.';; esac
    case "$(uname -m)" in x86_64|amd64) arch=x64;; arm64|aarch64) arch=arm64;; *) die 'This processor needs an x64 or arm64 build.';; esac
    target=$system-$arch
    if [ "$yes" = no ]; then
        ( : </dev/tty ) 2>/dev/null || die 'Run in a terminal or pass --yes.'
        exec 3</dev/tty
    else
        exec 3</dev/null
    fi
    say "Universus for $target"
    if [ -n "$archive$checksum" ]; then
        [ -f "$archive" ] && [ -f "$checksum" ] || die 'Specify both --archive and --checksum-file.'
        [ -z "$tag" ] && [ "${mode:-release}" = release ] || die 'Offline archives cannot be combined with a tag or other modes.'
        mode=offline
    elif [ -z "$mode" ] && [ "$yes" = yes ]; then
        mode=release
    elif [ -z "$mode" ]; then
        say '1  Release · stable solo server'
        say '2  Preview · newest successful main build via GitHub CLI'
        say '3  Source  · build solo with Git and Rust'
        say '4  Docker  · full multiplayer installation'
        ask 'Choose 1–4 or enter a mode name' release
        case "$answer" in 1) mode=release;; 2) mode=preview;; 3) mode=source;; 4) mode=docker;; *) mode=$answer;; esac
    fi
    case "$mode" in release|preview|source|docker|offline) ;; *) die 'Unknown installation mode.';; esac
    if [ -n "$tag" ]; then
        check_tag "$tag"
        [ "$mode" != preview ] || die 'Preview uses main. Remove --tag.'
    fi
    if [ -z "$world" ]; then
        if [ "$mode" = docker ] || [ "$download_only" = yes ] || [ -n "$data" ]; then world=alpha
        else ask 'Solo world name (use the same name to resume)' alpha; world=$answer; fi
    fi
    case "$world" in ''|[!a-zA-Z0-9]*|*[!a-zA-Z0-9_-]*|bin|docker|source) die 'Use a simple world name such as alpha.';; esac
    if [ -z "$port" ]; then
        port=8787
        if [ "$download_only" = no ] && [ "$mode" != docker ]; then ask 'Loopback port' "$port"; port=$answer; fi
    fi
    case "$port" in ''|0*|*[!0-9]*|??????*) die 'Use a port from 1 to 65535.';; esac
    [ "$port" -le 65535 ] || die 'Use a port from 1 to 65535.'
    if [ "$mode" = docker ]; then multiplayer; return; fi

    data=${data:-$base/$world}
    case "$data" in /*) ;; *) die 'Use an absolute path for --data.';; esac
    program=$base/bin/universus-local
    [ ! -L "$base/bin" ] && [ ! -L "$program" ] && [ ! -d "$program" ] || die 'Unsafe binary destination.'
    if [ "$download_only" = no ]; then say "Solo save: $data/colony.json"; fi
    ask "Install $program and continue? (yes/no)" yes
    case "$answer" in yes|y|Y) ;; *) die 'Cancelled.';; esac
    mkdir -p "$base/bin"
    work=$(mktemp -d "$base/bin/.install.XXXXXXXX")
    trap 'rm -rf "$work"' EXIT
    trap 'exit 1' HUP INT TERM
    case "$mode" in
        offline)
            file=${archive##*/}
            printf '%s\n' "$file" | awk -v target="$target" '$0 ~ ("^universus-v[0-9]+[.][0-9]+[.][0-9]+([+]build[.][0-9]+)?-" target "[.]tar[.]gz$") {ok=1} END{exit !(NR==1 && ok)}' ||
                die "Expected an official $target archive filename."
            stem=${file%.tar.gz}
            cp -- "$archive" "$work/package"
            cp -- "$checksum" "$work/sums";;
        release) release;;
        preview) preview;;
        source) from_source;;
    esac
    if [ ! -f "$work/program" ]; then
        need tar
        check_file "$work/sums" "$stem.tar.gz" "$work/package"
        # Stream just one known member, never unpack paths from the archive.
        tar -xOzf "$work/package" "$stem/universus-local" > "$work/program"
    fi
    [ -s "$work/program" ] || die 'The archive has no solo program.'
    chmod 700 "$work/program"
    mv -f "$work/program" "$program"
    rm -rf "$work"
    trap - EXIT HUP INT TERM
    printf 'Installed %s\n' "$program"
    [ "$download_only" = no ] || return 0
    say "Open http://127.0.0.1:$port/ on this computer when ready. Never forward the port."
    say 'Press Ctrl+C to stop. Use the same save directory to resume.'
    exec "$program" serve --data "$data" --port "$port" <&3
}

main "$@"
