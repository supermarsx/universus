#!/bin/bash
# Installs the game on a server behind a reverse proxy that runs in a container, or
# updates it to the version that is checked out. Run it as root on the server:
#
#   bash scripts/deploy/deploy.sh init              asks for the particulars of this server
#   bash scripts/deploy/deploy.sh deploy            installs or updates
#   bash scripts/deploy/deploy.sh deploy --renew-tokens   also replaces the tokens of the
#                                                   workers, which end after 90 days
#   bash scripts/deploy/deploy.sh deploy --leave-queue-behind   the first update without
#                                                   RabbitMQ, although events wait in it
#   bash scripts/deploy/deploy.sh check             only checks the settings
#   bash scripts/deploy/deploy.sh compose ps        docker compose for this installation
#   bash scripts/deploy/deploy.sh with COMMAND ...  any command that calls docker compose
#
# "init" takes answers as options too: --project, --site-url, --proxy-network,
# --proxy-container, --alias, --build-jobs. It writes .deploy.local/deploy.env, which
# git ignores, and which is the only place for names and addresses of a server.
#
# The first "deploy" makes .env and secrets/ with new random values; later ones leave .env
# alone, except for the tokens with --renew-tokens. The new version is built while the old
# one runs; then the game stops, the database is backed up and migrated, and the game
# starts. Nothing outside of this Compose project is changed, and nothing is pruned.
# deploy/behind-proxy/README.md tells the rest.
set -euo pipefail

# Settings of the shell would win over those in the files.
if [ "${DEPLOY_CLEAN:-}" != yes ]; then
    exec env -i PATH="$PATH" HOME="${HOME:-/root}" TERM="${TERM:-dumb}" DEPLOY_CLEAN=yes bash "$0" "$@"
fi

say() { echo "== $(date -u +%H:%M:%S) $*"; }
fail() { echo "ERROR: $*" >&2; exit 1; }
usage() { sed -n '2,24p' "$0" | sed 's/^# \{0,1\}//'; }

root=$(cd "$(dirname "$0")/../.." && pwd)
command=${1:-}
[ $# -eq 0 ] || shift
if [ "$command" != with ]; then umask 077; fi
cd "$root"
[ -f docker-compose.yml ] && [ -f crates/Dockerfile.service ] || fail "$root is not a checkout of the game"

# ── Particulars of this server ───────────────────────────────────
local_dir=$root/.deploy.local
local_file=$local_dir/deploy.env
names="PROJECT SITE_URL PROXY_NETWORK PROXY_CONTAINER SITE_ALIAS EXTRA_TRUSTED_PROXIES BUILD_JOBS SERVICE_CPUS DATABASE_CPUS DATABASE_MEMORY MIN_FREE_GB"
PROJECT= SITE_URL= PROXY_NETWORK= PROXY_CONTAINER= SITE_ALIAS= EXTRA_TRUSTED_PROXIES=
BUILD_JOBS= SERVICE_CPUS= DATABASE_CPUS= DATABASE_MEMORY= MIN_FREE_GB=

whole_number() { [[ $1 =~ ^[1-9][0-9]{0,5}$ ]]; }
# Docker refuses a container that may use more processors than there are.
processors_fit() { [[ $1 =~ ^[0-9]{1,4}(\.[0-9]{1,2})?$ ]] && awk -v n="$1" -v all="$(nproc)" 'BEGIN { exit !(n > 0 && n <= all) }'; }

# Says what is wrong with a value, or nothing.
wrong_with() {
    local value=$2 entry
    if [ -z "$value" ]; then
        [ "$1" = EXTRA_TRUSTED_PROXIES ] || echo "is missing"
        return 0
    fi
    case "$1" in
        PROJECT) [[ $value =~ ^[a-z0-9][a-z0-9_-]{1,40}$ ]] || echo "must be small letters, digits, - and _, such as game-test" ;;
        SITE_URL) [[ $value =~ ^https://[a-z0-9]([a-z0-9.-]*[a-z0-9])?(:[1-9][0-9]{0,4})?$ ]] \
            || echo "must be https and a name in small letters without a path, such as https://play.example.com" ;;
        PROXY_NETWORK)
            [[ $value =~ ^[A-Za-z0-9][A-Za-z0-9_.-]*$ ]] || echo "must be the name of a Docker network, such as proxy"
            case "$value" in bridge | host | none | "${PROJECT}_default") echo "must be the network that the proxy shares with its apps" ;; esac ;;
        PROXY_CONTAINER) [[ $value =~ ^[A-Za-z0-9][A-Za-z0-9_.-]*[A-Za-z][A-Za-z0-9_.-]*$|^[A-Za-z][A-Za-z0-9_.-]*$ ]] \
            || echo "must be the name of the container of the proxy, such as proxy-1" ;;
        SITE_ALIAS) [[ $value =~ ^[a-z][a-z0-9-]{0,61}[a-z0-9]$ ]] || echo "must be small letters, digits and -, such as game-web" ;;
        EXTRA_TRUSTED_PROXIES)
            [[ $value != *, ]] || echo "must not end with a comma"
            for entry in ${value//,/ }; do
                [[ $entry =~ ^[A-Za-z0-9:._-]+(/[1-9][0-9]{0,2})?$ ]] || echo "must be addresses, networks or names with commas between them"
            done
            [[ $value != *" "* ]] || echo "must not contain spaces" ;;
        BUILD_JOBS) whole_number "$value" && [ "$value" -le "$(nproc)" ] || echo "must be a number from 1 to $(nproc)" ;;
        SERVICE_CPUS | DATABASE_CPUS) processors_fit "$value" || echo "must be a number of processors up to $(nproc)" ;;
        DATABASE_MEMORY) [[ $value =~ ^[1-9][0-9]{0,6}[mg]$ ]] || echo "must be an amount such as 4g or 512m" ;;
        MIN_FREE_GB) whole_number "$value" || echo "must be a whole number" ;;
    esac
}

read_particulars() {
    [ -f "$local_file" ] || fail "there is no .deploy.local/deploy.env. Make it with: bash scripts/deploy/deploy.sh init"
    [ ! -L "$local_dir" ] && [ ! -L "$local_file" ] || fail ".deploy.local and deploy.env must not be links"
    # Read, never run.
    local line name number=0 bad= seen=" " what
    while IFS= read -r line || [ -n "$line" ]; do
        number=$((number + 1))
        line=${line%$'\r'}
        [[ ! $line =~ ^[[:space:]]*(#|$) ]] || continue
        name=${line%%=*}
        if [[ $line != *=* ]] || [[ " $names " != *" $name "* ]]; then
            fail ".deploy.local/deploy.env, line $number: not one of $names"
        fi
        [[ $seen != *" $name "* ]] || fail ".deploy.local/deploy.env, line $number: $name is there twice"
        seen="$seen$name "
        printf -v "$name" '%s' "${line#*=}"
    done <"$local_file"
    for name in $names; do
        while IFS= read -r what; do
            [ -z "$what" ] || { echo "  $name $what" >&2; bad=1; }
        done <<<"$(wrong_with "$name" "${!name}")"
    done
    [ -z "$bad" ] || fail ".deploy.local/deploy.env has to be corrected, see above"
    chmod 700 "$local_dir"
    chmod 600 "$local_file"

    # These win over .env. compose.yml and docker-compose.yml read them.
    export COMPOSE_PROJECT_NAME=$PROJECT
    export COMPOSE_FILE=$root/docker-compose.yml:$root/deploy/behind-proxy/compose.yml
    # More of the same kind that only this server needs.
    [ ! -f "$local_dir/compose.yml" ] || COMPOSE_FILE=$COMPOSE_FILE:$local_dir/compose.yml
    export PUBLIC_SITE_URL=$SITE_URL REALTIME_ALLOWED_ORIGINS=$SITE_URL
    # Only what these write into X-Forwarded-For is believed.
    export TRUSTED_PROXIES=$PROXY_CONTAINER${EXTRA_TRUSTED_PROXIES:+,$EXTRA_TRUSTED_PROXIES}
    export COOKIE_SECURE=true UNIVERSUS_ALLOW_INSECURE_LOCAL_HTTP_COOKIE=false
    export DEPLOY_PROXY_NETWORK=$PROXY_NETWORK DEPLOY_SITE_ALIAS=$SITE_ALIAS DEPLOY_BUILD_JOBS=$BUILD_JOBS
    export DEPLOY_SERVICE_CPUS=$SERVICE_CPUS DEPLOY_DATABASE_CPUS=$DATABASE_CPUS DEPLOY_DATABASE_MEMORY=$DATABASE_MEMORY
    # For scripts/deploy/protect-secrets.sh.
    export PROTECT_IMAGE=$PROJECT-database:local
}

init() {
    local name value answer what cpus
    [ ! -e "$local_file" ] || fail ".deploy.local/deploy.env is there already. Change it with an editor"
    [ ! -L "$local_dir" ] || fail ".deploy.local must not be a link"
    while [ $# -gt 0 ]; do
        [ $# -ge 2 ] || fail "$1 needs a value"
        case "$1" in
            --project) PROJECT=$2 ;;
            --site-url) SITE_URL=$2 ;;
            --proxy-network) PROXY_NETWORK=$2 ;;
            --proxy-container) PROXY_CONTAINER=$2 ;;
            --alias) SITE_ALIAS=$2 ;;
            --build-jobs) BUILD_JOBS=$2 ;;
            *) fail "unknown option $1" ;;
        esac
        shift 2
    done
    ask() {
        name=$1
        value=${!name:-$3}
        if [ -z "${!name}" ] && [ -t 0 ]; then
            read -r -p "$2${value:+ [$value]}: " answer
            value=${answer:-$value}
        fi
        what=$(wrong_with "$name" "$value" | head -n 1)
        [ -z "$what" ] || fail "$name $what. Give it as an option; see deploy.sh --help"
        printf -v "$name" '%s' "$value"
    }
    ask PROJECT "Name of this installation" ""
    ask SITE_URL "Public address, for example https://play.example.com" ""
    ask PROXY_NETWORK "Docker network that the proxy shares with its apps" ""
    ask PROXY_CONTAINER "Name of the container of the proxy" "$(found_proxy)"
    ask SITE_ALIAS "Name of the site on that network" "${PROJECT//_/-}-web"
    cpus=$(nproc)
    ask BUILD_JOBS "Processors for the compiler, of $cpus" "$(((cpus + 1) / 2))"
    mkdir -p "$local_dir"
    chmod 700 "$local_dir"
    set -o noclobber
    {
        echo "# Particulars of this server, for scripts/deploy/deploy.sh. Git ignores this file."
        echo "# Passwords do not belong here; they are in .env, which deploy.sh makes."
        echo
        echo "# Name of the Compose project. Never change it after the first deploy."
        echo "PROJECT=$PROJECT"
        echo "# Where players open the site."
        echo "SITE_URL=$SITE_URL"
        echo "# The proxy: the network it shares with its apps, and the name of its container."
        echo "PROXY_NETWORK=$PROXY_NETWORK"
        echo "PROXY_CONTAINER=$PROXY_CONTAINER"
        echo "# Name of the site on that network. The proxy forwards to it, port 3005."
        echo "SITE_ALIAS=$SITE_ALIAS"
        echo "# Further proxies in front of that one, with commas between them. May stay empty."
        echo "EXTRA_TRUSTED_PROXIES="
        echo "# Processors for the compiler. Another number compiles everything again."
        echo "BUILD_JOBS=$BUILD_JOBS"
        echo "# Most processors for each service and for the database, and its memory."
        echo "SERVICE_CPUS=$((cpus < 2 ? cpus : 2))"
        echo "DATABASE_CPUS=$((cpus < 4 ? cpus : 4))"
        echo "DATABASE_MEMORY=4g"
        echo "# A deploy does not begin with less free disk space than this."
        echo "MIN_FREE_GB=60"
    } >"$local_file"
    set +o noclobber
    echo "Wrote .deploy.local/deploy.env. Look at it, then: bash scripts/deploy/deploy.sh deploy"
}

# The one container on the network that looks like Nginx Proxy Manager, or nothing.
found_proxy() {
    local found
    found=$(docker ps --filter "network=$PROXY_NETWORK" --format '{{.Names}} {{.Image}}' 2>/dev/null \
        | awk '$2 ~ /nginx-proxy-manager/ { print $1 }') || true
    [ "$(wc -w <<<"$found")" != 1 ] || echo "$found"
}
# Whether a container of this name runs on the network of the proxy.
is_on_proxy_network() {
    [ "$(docker ps --filter "network=$PROXY_NETWORK" --format '{{.Names}}' | grep -cxF -- "$1")" = 1 ]
}
setting() { sed -n "s/^$1=//p" .env | tail -n 1; }

# ── What is needed ───────────────────────────────────────────────
check_server() {
    say "Checking the server"
    [ "$(id -u)" = 0 ] || fail "run this as root"
    docker info >/dev/null 2>&1 || fail "Docker does not answer"
    docker buildx version >/dev/null 2>&1 || fail "docker buildx is missing"
    local version others taken docker_root free
    version=$(docker compose version --short 2>/dev/null) || fail "docker compose is missing"
    version=${version#v}
    [ "$(printf '%s\n' 2.24.4 "$version" | sort -V | head -n 1)" = 2.24.4 ] \
        || fail "Docker Compose $version is too old, 2.24.4 is needed"
    # Without these the limits in compose.yml protect nobody.
    [ "$(docker info --format '{{.MemoryLimit}} {{.CPUCfsQuota}} {{.PidsLimit}}')" = "true true true" ] \
        || fail "Docker cannot limit memory, processors or processes on this machine"
    docker network inspect "$PROXY_NETWORK" >/dev/null 2>&1 || fail "there is no Docker network $PROXY_NETWORK"
    is_on_proxy_network "$PROXY_CONTAINER" \
        || fail "no container $PROXY_CONTAINER runs on $PROXY_NETWORK. With a wrong name all players would share one limit for sign-ins"

    # A project of the same name from another directory is somebody else's.
    others=$(docker ps -a --filter "label=com.docker.compose.project=$PROJECT" \
        --format '{{.Label "com.docker.compose.project.working_dir"}}' | sort -u | grep -vxF -- "$root" || true)
    [ -z "$others" ] || fail "a project $PROJECT already runs from $others"
    # Two containers with one name on that network would get each other's visitors.
    taken=$(docker ps -q --filter "network=$PROXY_NETWORK" | xargs -r docker inspect --format \
        '{{index .Config.Labels "com.docker.compose.project"}} {{.Name}}{{range .NetworkSettings.Networks}}{{range .Aliases}} {{.}}{{end}}{{end}}' \
        | awk -v own="$PROJECT" -v alias="$SITE_ALIAS" \
            '$1 != own { for (i = 1; i <= NF; i++) if ($i == alias || $i == "/" alias) { print alias; exit } }')
    [ -z "$taken" ] || fail "the name $SITE_ALIAS is taken on $PROXY_NETWORK. Choose another SITE_ALIAS"

    docker_root=$(docker info --format '{{.DockerRootDir}}')
    if [ -d "$docker_root" ]; then
        free=$(df -Pk "$docker_root" | awk 'NR == 2 { print int($4 / 1048576) }')
        [ "$free" -ge "$MIN_FREE_GB" ] || fail "only $free GB are free for Docker, less than MIN_FREE_GB"
    fi
}

# Nothing that could touch the other apps. Counted, not shown: the whole configuration
# holds the secrets.
check_config() {
    docker compose --profile '*' config --quiet || fail "Compose does not accept the settings"
    [ "$(docker compose --profile '*' config | grep -cE '^ +(-  *)?(published|container_name|network_mode|privileged):')" = 0 ] \
        || fail "a service publishes a port or has a fixed name; add it to deploy/behind-proxy/compose.yml"
    [ "$(docker compose --profile '*' config | grep -cE '^ +external: true')" = 1 ] \
        || fail "there must be one outside network, the one of the proxy"
}

check_env() {
    [ "$(setting DEPLOY_PROJECT)" = "$PROJECT" ] \
        || fail "this .env was not made by deploy.sh for the project $PROJECT; it was not changed"
    [ -n "$(setting BACKUP_ENCRYPTION_RECIPIENT)" ] && [ "$(setting MIGRATE_WITHOUT_BACKUP)" != yes ] \
        || fail "backups are switched off in .env, so the database would be changed without one"
}

# ── Secrets ──────────────────────────────────────────────────────
stage=
trap '[ -z "$stage" ] || rm -rf "$stage"' EXIT

build_tools() {
    say "Building the tools. The first time this compiles the game, which takes many minutes"
    docker build -f crates/Dockerfile.service --target local-env --build-arg "CARGO_BUILD_JOBS=$BUILD_JOBS" \
        -t "$PROJECT-local-env" .
}

make_secrets() {
    [ ! -e secrets ] || fail "there is secrets/ but no .env. Put the .env that belongs to it back"
    ! docker volume inspect "${PROJECT}_postgres_data" >/dev/null 2>&1 \
        || fail "there is a database (volume ${PROJECT}_postgres_data) but no .env. Put its .env and secrets/ back"
    build_tools
    docker build -t "$PROJECT-database:local" database

    say "Making .env and secrets/"
    stage=$(mktemp -d "$local_dir/new.XXXXXX")
    docker run --rm --network none -v "$stage:/out" "$PROJECT-local-env" >/dev/null
    local key recipients
    for key in backup-key backup-check-key; do
        docker run --rm --network none --entrypoint /opt/universus/database/scripts/backup/keys.sh \
            "$PROJECT-database:local" >"$stage/secrets/$key.txt"
    done
    recipients=$(sed -n 's/^# BACKUP_ENCRYPTION_RECIPIENT=//p' \
        "$stage/secrets/backup-key.txt" "$stage/secrets/backup-check-key.txt" | paste -sd, -)
    [[ $recipients =~ ^age1[0-9a-z]+,age1[0-9a-z]+$ ]] || fail "the keys of the backups could not be made"
    {
        echo "# Made by scripts/deploy/deploy.sh. .env.example explains every setting. Names and"
        echo "# addresses come from .deploy.local/deploy.env, which wins over this file."
        echo "DEPLOY_PROJECT=$PROJECT"
        echo "BACKUP_ENCRYPTION_RECIPIENT=$recipients"
        echo "BACKUP_DATABASE_PASSWORD=$(od -An -tx1 -N24 /dev/urandom | tr -d ' \n')"
        echo "BACKUP_VERIFY_IDENTITY_FILE=./secrets/backup-check-key.txt"
        echo "PAYMENTS_LIVE_ENABLED=false"
        echo "# Through an SSH tunnel only; see deploy/behind-proxy/README.md."
        echo "ADMIN_SITE_URL=http://localhost:4305"
        echo "ADMIN_SITE_SHARED_PORT=false"
        # What local-env writes for a stack on one's own machine.
        grep -vE '^(#|(MIGRATE_WITHOUT_BACKUP|DATABASE_URL|PUBLIC_SITE_URL|REALTIME_ALLOWED_ORIGINS)=)' "$stage/.env"
    } >"$stage/new.env"
    chmod 600 "$stage/new.env"
    sh scripts/deploy/protect-secrets.sh --backup "$stage/secrets/backup-check-key.txt" >/dev/null

    mv "$stage/secrets" secrets
    mv -n "$stage/new.env" .env
    [ ! -e "$stage/new.env" ] || fail ".env appeared meanwhile and was not overwritten"
    rm -rf "$stage"
    stage=
    say "Made .env and secrets/. Both are private, and git ignores them"
}

# ── Build, back up, migrate, start ───────────────────────────────
deploy() {
    local renew= leave= old_images image option
    for option in "$@"; do
        case "$option" in
            --renew-tokens) renew=1 ;;
            --leave-queue-behind) leave=$option ;;
            *) fail "unknown option $option" ;;
        esac
    done
    [ ! -L .env ] && [ ! -L secrets ] || fail ".env and secrets must not be links"
    exec 9<deploy/behind-proxy/compose.yml
    flock -n 9 || fail "deploy.sh is running already"
    check_server
    if [ -e .env ]; then
        check_env
        chmod 600 .env
        say "Using the .env that is there"
        if [ -n "$renew" ]; then
            build_tools
            docker run --rm --network none -v "$root:/out" "$PROJECT-local-env" renew >/dev/null
            say "The workers have new tokens"
        fi
    else
        make_secrets
        check_env
    fi
    check_config

    old_images=$(docker compose images -q | sort -u)
    say "Building with $BUILD_JOBS processors"
    docker compose build
    # Only the first time after Redis and RabbitMQ were in use; see the script.
    bash scripts/deploy/replace-services.sh $leave || fail "Redis and RabbitMQ were not replaced, see above. The old version goes on"
    if [ -n "$(docker compose ps -aq)" ]; then
        say "Stopping the old version. Its data stays"
        docker compose down
    fi
    say "Starting. A database with data is backed up before it is migrated"
    if ! docker compose up -d --wait --wait-timeout 1200; then
        docker compose ps -a || true
        docker compose logs --no-log-prefix --tail 40 database-migrate || true
        fail "the game did not start. 'bash scripts/deploy/deploy.sh compose logs <service>' says why. If a
migration of an update failed, see \"Going back\" in deploy/behind-proxy/README.md"
    fi
    docker compose logs --no-log-prefix database-migrate | grep -E 'Stored|No step is pending|new database' || true

    say "Asking the site from the network of the proxy"
    docker run --rm --network "$PROXY_NETWORK" --entrypoint wget "$PROJECT-database:local" \
        -q -T 10 -O /dev/null "http://$SITE_ALIAS:3005/ready" || fail "$SITE_ALIAS:3005 does not answer on $PROXY_NETWORK"

    # Images of the version before, which have no name any more. Only those that our own
    # containers used; Docker refuses if anybody else uses one.
    for image in $old_images; do
        if [ "$(docker image inspect --format '{{len .RepoTags}} {{len .RepoDigests}}' "$image" 2>/dev/null)" = "0 0" ]; then
            docker image rm "$image" >/dev/null 2>&1 || true
        fi
    done
    [ -z "$(find secrets -name '*.jwt' -mtime +60)" ] \
        || echo "NOTE: the tokens of the workers are more than 60 days old and end after 90. Run deploy --renew-tokens."
    ! grep -qE '^(RABBITMQ|REDIS)_' .env \
        || echo "NOTE: in .env, rename RABBITMQ_... to MESSAGE_BROKER_... and REDIS_... to CACHE_.... The old names stop working in the next release."
    [ ! -e secrets/backup-key.txt ] \
        || echo "NOTE: move secrets/backup-key.txt to a safe place away from this server, with a copy of .env."
    say "The game runs. The proxy must forward $SITE_URL to http://$SITE_ALIAS:3005, with websockets"
}

case "$command" in
    init) init "$@" ;;
    deploy) read_particulars; deploy "$@" ;;
    check)
        read_particulars
        check_server
        [ ! -e .env ] || { check_env; check_config; }
        say "The settings are in order"
        ;;
    compose) read_particulars; docker compose "$@" ;;
    with) read_particulars; [ $# -gt 0 ] || fail "with needs a command"; "$@" ;;
    -h | --help | help) usage ;;
    *) usage >&2; exit 2 ;;
esac
