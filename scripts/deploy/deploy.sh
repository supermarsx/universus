#!/bin/bash
# The earlier name of the command `universus`, for whoever is used to it. The words are
# the same as before, and .deploy.local/deploy.env stays valid:
#
#   bash scripts/deploy/deploy.sh init              asks for the particulars of this server
#   bash scripts/deploy/deploy.sh deploy            installs or updates
#   bash scripts/deploy/deploy.sh deploy --renew-tokens   also replaces the tokens of the
#                                                   workers, which end after 90 days
#   bash scripts/deploy/deploy.sh check             only checks the settings
#   bash scripts/deploy/deploy.sh compose ps        docker compose for this installation
#   bash scripts/deploy/deploy.sh with COMMAND ...  any command that calls docker compose
#
# Everything else, such as `update`, `rollback` and `doctor`: ./universus help
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
usage() { sed -n '2,13p' "$0" | sed 's/^# \{0,1\}//'; }
command=${1:-}
[ $# -eq 0 ] || shift
case "$command" in
    # This script has always been for a proxy in a container.
    init) exec sh "$root/universus" init --site proxy "$@" ;;
    deploy | check | compose | with) exec sh "$root/universus" "$command" "$@" ;;
    -h | --help | help) usage ;;
    *) usage >&2; exit 2 ;;
esac
