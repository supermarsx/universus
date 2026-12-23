#!/bin/bash
# Is there anything in what you are about to upload that must not become public? Run it
# before every upload, because what was public once stays so:
#
#   bash scripts/deploy/check-public.sh               the checkout, against what "origin" has
#   bash scripts/deploy/check-public.sh BRANCH        that branch or commit only
#   bash scripts/deploy/check-public.sh --install-hook   run it before every "git push"
#
# --remote NAME: another target than origin. --words FILE: another list of private words.
#
# It reads every file, and every commit the target does not have yet: added lines (also
# those taken away again later), messages, author addresses and names of files. It looks for
# keys, tokens, passwords, files such as .env, private IP addresses, paths of a computer,
# and for your own words: .deploy.local/private-words.txt, one pattern a line, for example
# the domain and the name of your server. That list is never uploaded, and without it the
# check refuses. It says where something is and which rule it breaks, but not what it is.
# check-public.allow lists the exceptions, each with a reason.
#
# Ends with 0 if there is nothing, 1 with findings, 2 if it could not check.
set -uo pipefail
fail() { echo "ERROR: $*" >&2; exit 2; }

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd) || exit 2
root=$(git -C "$here" rev-parse --show-toplevel 2>/dev/null) || fail "this is not a checkout"
cd "$root" || exit 2

remote=origin
words=
commit=
hook=
while [ $# -gt 0 ]; do
    case "$1" in
        --remote | --words)
            [ $# -ge 2 ] || fail "$1 needs a value"
            if [ "$1" = --remote ]; then remote=$2; else words=$2; fi
            shift 2 ;;
        --hook) hook=1; remote=${2:-}; break ;;
        --install-hook)
            file=$(git rev-parse --git-path hooks/pre-push)
            [ ! -e "$file" ] || fail "there is a pre-push hook already: $file"
            mkdir -p "$(dirname "$file")"
            {
                echo '#!/bin/sh'
                echo '# Made by scripts/deploy/check-public.sh --install-hook. Delete this file to end it.'
                echo 'exec bash "$(git rev-parse --show-toplevel)/scripts/deploy/check-public.sh" --hook "$@"'
            } >"$file" && chmod +x "$file" || fail "the hook could not be written"
            echo "Every git push from this repository is checked first now, by $file"
            exit 0 ;;
        -h | --help) sed -n '2,20p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//'; exit 0 ;;
        -*) fail "unknown option $1" ;;
        *) [ -z "$commit" ] || fail "one branch or commit at a time"; commit=$1; shift ;;
    esac
done
command -v perl >/dev/null || fail "perl is missing"
[ "$(git rev-parse --is-shallow-repository)" = false ] || fail "this checkout lacks older commits: git fetch --unshallow"

# A second worktree uses the list of the main one.
if [ -z "$words" ]; then
    words=.deploy.local/private-words.txt
    [ -e "$words" ] || words=$(cd "$(git rev-parse --git-common-dir)/.." && pwd)/.deploy.local/private-words.txt
    [ -s "$words" ] || fail "there is no list of private words. Write .deploy.local/private-words.txt, one pattern a
line: the domain, address and name of your server, your folders, your private mail address"
fi
[ -s "$words" ] || fail "the list of private words is missing or empty"
if git ls-files --error-unmatch -- "$words" >/dev/null 2>&1; then
    fail "the list of private words is in git, so it would be uploaded itself"
fi

# What the target has, as far as this checkout knows. Of an unknown one: nothing.
have=()
[ -z "$remote" ] || ! git remote | grep -xF -- "$remote" >/dev/null || have=("--remotes=$remote")
check() { perl "$here/check-public.pl" "$words" "$here/check-public.allow" "$@"; }

if [ -n "$hook" ]; then
    # Lines of git: local name, local commit, remote name, remote commit.
    arguments=()
    revisions=()
    while read -r local_ref local_id remote_ref _; do
        # Only zeros: something is deleted there.
        [ -n "${local_id//0/}" ] || continue
        arguments+=(--name "$remote_ref")
        [ "$local_ref" = "(delete)" ] || arguments+=(--name "$local_ref")
        if [ "$(git cat-file -t "$local_id")" = tag ]; then
            arguments+=(--name "$(git cat-file tag "$local_id")")
        fi
        id=$(git rev-parse --verify --quiet "$local_id^{commit}") || fail "only commits can be checked"
        arguments+=(--files "$id")
        revisions+=("$id")
    done
    [ ${#revisions[@]} -gt 0 ] || exit 0
    check "${arguments[@]}" -- "${revisions[@]}" --not ${have[@]+"${have[@]}"}
else
    arguments=()
    if [ -z "$commit" ]; then
        commit=HEAD
        arguments=(--checkout)
    fi
    id=$(git rev-parse --verify --quiet "$commit^{commit}") || fail "there is no commit $commit"
    check --name "$(git rev-parse --abbrev-ref "$commit" 2>/dev/null)" --files "$id" ${arguments[@]+"${arguments[@]}"} \
        -- "$id" --not ${have[@]+"${have[@]}"}
fi
result=$?
case $result in
    0) echo "Nothing private was found" ;;
    1) echo "DO NOT UPLOAD. What is in a commit stays there even if a later one takes it away: change that commit" >&2 ;;
    *) echo "ERROR: the check did not finish" >&2; result=2 ;;
esac
exit $result
