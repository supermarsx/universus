#!/bin/sh
# On Linux, gives secret files to the one user in the containers who needs them and
# to nobody else (mode 0400). Compose mounts such a file with its owner and mode as
# they are; "mode:" and "uid:" in docker-compose.yml do nothing for files. Works for
# whoever may use Docker, without sudo, and can be repeated after every rotation.
#
#   scripts/deploy/protect-secrets.sh secrets/*.jwt         for the services
#   scripts/deploy/protect-secrets.sh --backup backup-check-key.txt
#                                                           for the backup service
set -eu
user=10001
if [ "${1:-}" = "--backup" ]; then
    # "postgres" in the database image.
    user=70
    shift
fi
[ $# -gt 0 ] || { sed -n '2,10p' "$0" | sed 's/^# \{0,1\}//' >&2; exit 2; }
for file in "$@"; do
    if [ -L "$file" ] || [ ! -f "$file" ] || [ ! -s "$file" ]; then
        echo "$file is not a file with content" >&2
        exit 1
    fi
    directory=$(cd "$(dirname "$file")" && pwd)
    # No network, and only the rights to change owner and mode and to enter a
    # directory that is closed to others.
    docker run --rm --network none --cap-drop ALL --cap-add CHOWN --cap-add FOWNER --cap-add DAC_READ_SEARCH \
        -v "$directory:/secrets" --entrypoint sh "${PROTECT_IMAGE:-universus-database:local}" \
        -ec 'chmod 0400 "/secrets/$1"; chown "$2:$2" "/secrets/$1"' protect "$(basename "$file")" "$user"
    docker run --rm --network none --cap-drop ALL --user "$user" -v "$directory/$(basename "$file"):/secret:ro" \
        --entrypoint sh "${PROTECT_IMAGE:-universus-database:local}" -ec 'test -r /secret' \
        || { echo "user $user still cannot read $file" >&2; exit 1; }
    echo "$file: only user $user can read it"
done
