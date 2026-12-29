#!/bin/sh
# Offline launcher tests. Real tar, ZIP and SHA-256, stubbed GitHub and Docker.
set -eu
cd "$(dirname "$0")/.."
launcher=$PWD/quick-start.sh
sandbox=$(mktemp -d)
trap 'rm -rf "$sandbox"' EXIT
cd "$sandbox"
mkdir mock
export sandbox PATH="$sandbox/mock:$PATH" UNIVERSUS_HOME="$sandbox/home with spaces"
export UNIVERSUS_ROOT=untrusted UNIVERSUS_PROGRAM=untrusted
unset OS CPU MISSING UNIVERSUS_TAG UNIVERSUS_MODE UNIVERSUS_PORT UNIVERSUS_WORLD UNIVERSUS_SITE \
    UNIVERSUS_SITE_URL UNIVERSUS_PROJECT UNIVERSUS_IMAGE_SOURCE DOCKER_CONTEXT DOCKER_HOST
hash_file() {
    if command -v sha256sum >/dev/null; then sha256sum < "$1" | awk '{print $1}'
    else shasum -a 256 < "$1" | awk '{print $1}'; fi
}
must_fail() {
    if "$@" > test.log 2>&1; then echo "Unexpected success: $*" >&2; exit 1; fi
}
cat > mock/uname <<'END'
#!/bin/sh
case "$1" in -m) echo "${CPU:-x86_64}";; -s) echo "${OS:-Linux}";; *) exit 2;; esac
END
cat > solo <<'END'
#!/bin/sh
printf '%s\n' "$@" > "$sandbox/args"
END
cat > mock/curl <<'END'
#!/bin/sh
set -eu
while [ "$#" -gt 1 ]; do
    if [ "$1" = --output ]; then out=$2; shift; fi
    shift
done
case "$1" in
    https://github.com/supermarsx/universus/releases/*/SHA256SUMS)
        if [ "${MISSING:-}" = yes ]; then echo 404; exit; fi
        cp "$sandbox/$stem.sha256" "$out";;
    https://github.com/supermarsx/universus/releases/download/v1.2.3/"$stem".tar.gz)
        cp "$sandbox/$stem.tar.gz" "$out";;
    https://api.github.com/repos/supermarsx/universus/releases/latest) echo 404; exit;;
    *) exit 2;;
esac
echo 200
END
cat > mock/gh <<'END'
#!/bin/sh
case "$*" in
    *'/workflows/release.yml/runs?branch=main&event=push&status=success&per_page=1'*) echo '41 7';;
    *'/runs/41/artifacts'*universus-linux-x64*) echo "22 sha256:$digest";;
    *'/artifacts/22/zip') cat "$sandbox/artifact.zip";;
    *) exit 2;;
esac
END
cat > mock/docker <<'END'
#!/bin/sh
case "$1" in
    context) echo unix:///var/run/docker.sock;;
    ps|network|volume|compose) exit 0;;
    *) exit 1;;
esac
END
cat > mock/git <<'END'
#!/bin/sh
set -eu
[ "$1" = clone ]
for last do :; done
cp "$sandbox/manager" "$last/universus"
END
cat > manager <<'END'
#!/bin/sh
[ -z "${UNIVERSUS_ROOT:-}${UNIVERSUS_PROGRAM:-}" ] || exit 1
if [ "${EXPECT_TTY:-}" = yes ]; then [ -t 0 ] || exit 1; fi
echo "$*" >> "$sandbox/commands"
END
cat > mock/cargo <<'END'
#!/bin/sh
set -eu
[ "$*" = "build --locked --release -p universus-local" ]
mkdir -p "$CARGO_TARGET_DIR/release"
cp "$sandbox/solo" "$CARGO_TARGET_DIR/release/universus-local"
END
chmod +x mock/* manager solo
package() {
    stem=universus-v$1-$2
    export stem
    mkdir "$stem"
    cp solo "$stem/universus-local"
    tar -czf "$stem.tar.gz" "$stem"
    printf '%s  %s.tar.gz\n' "$(hash_file "$stem.tar.gz")" "$stem" > "$stem.sha256"
}
package 1.2.3 linux-x64
bin=$UNIVERSUS_HOME/bin/universus-local
# Pipe delivery, quoted paths, automatic checksum discovery and loopback defaults.
cat "$launcher" | sh -s -- --yes
printf '%s\n' serve --data "$UNIVERSUS_HOME/alpha" --port 8787 > expected
cmp expected args
rm args
mkdir -p "$UNIVERSUS_HOME/alpha"
echo preserved > "$UNIVERSUS_HOME/alpha/colony.json"
UNIVERSUS_TAG=v1.2.3 sh "$launcher" --yes --download-only
test ! -e args
test "$(cat "$UNIVERSUS_HOME/alpha/colony.json")" = preserved
MISSING=yes must_fail sh "$launcher" --yes
grep -q 'No stable release' test.log
must_fail sh "$launcher" --yes --tag '../unsafe'
must_fail sh "$launcher" --yes --world ../world
must_fail sh "$launcher" --yes --port 65536
CPU=i386 must_fail sh "$launcher" --yes
cat "$stem.sha256" "$stem.sha256" > ambiguous
must_fail sh "$launcher" --yes --archive "$stem.tar.gz" --checksum-file ambiguous
echo damaged >> "$stem.tar.gz"
must_fail sh "$launcher" --yes
grep -q mismatch test.log
cmp solo "$bin"
test ! -e args

package 0.0.0+build.7 linux-x64
if command -v zip >/dev/null; then
    zip -q artifact.zip "$stem.tar.gz" "$stem.sha256"
else
    python3 -m zipfile -c artifact.zip "$stem.tar.gz" "$stem.sha256"
fi
digest=$(hash_file artifact.zip)
export digest
UNIVERSUS_MODE=preview sh "$launcher" --yes --download-only
if command -v script >/dev/null && script --version 2>/dev/null | grep -q util-linux; then
    export launcher
    printf '1\nyes\npreview\n' | MISSING=yes script -qec 'cat "$launcher" | sh -s -- --download-only' /dev/null > interactive.log
    grep -q 'No stable release' interactive.log
    grep -q 'Using the latest successful' interactive.log
fi
echo damaged >> artifact.zip
must_fail sh "$launcher" --yes --mode preview
grep -q 'artifact SHA-256 mismatch' test.log
package 1.2.3 macos-arm64
must_fail sh "$launcher" --yes --archive "$stem.tar.gz" --checksum-file "$stem.sha256"
OS=Darwin CPU=arm64 sh "$launcher" --yes --archive "$stem.tar.gz" --checksum-file "$stem.sha256" --download-only
test ! -e args
UNIVERSUS_WORLD=beta UNIVERSUS_PORT=8790 sh "$launcher" --mode source --yes
printf '%s\n' serve --data "$UNIVERSUS_HOME/beta" --port 8790 > expected
cmp expected args

must_fail sh "$launcher" --yes --mode docker
test ! -e commands
must_fail sh "$launcher" --yes --mode docker --confirm-deploy --site ports
DOCKER_HOST=tcp://example.invalid must_fail sh "$launcher" --yes --mode docker --confirm-deploy
test ! -e commands
for site in local ports proxy; do
    UNIVERSUS_SITE=$site sh "$launcher" --mode docker --yes --confirm-deploy --project "trial-$site" \
        --image-source build --site-url https://play.example.org --proxy-network shared --proxy-container caddy
done
grep -q 'init --yes --engine docker --site local --project trial-local --image-source build --web-port 8787' commands
grep -q 'ports .*--site-url https://play.example.org --web-port 8787' commands
grep -q 'proxy .*--site-url https://play.example.org --proxy-network shared --proxy-container caddy' commands
test "$(grep -c '^deploy --yes$' commands)" = 3
test "$(grep -c '^status$' commands)" = 3
must_fail sh "$launcher" --yes --mode docker --confirm-deploy --project trial-local
if command -v script >/dev/null && script --version 2>/dev/null | grep -q util-linux; then
    printf '4\nlocal\ntrial-guided\nghcr\nDEPLOY\n' | EXPECT_TTY=yes script -qec 'cat "$launcher" | sh' /dev/null > interactive.log
    grep -q 'trial-guided --image-source ghcr' commands
fi
echo 'Quick start tests passed.'
