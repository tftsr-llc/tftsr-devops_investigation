#!/bin/sh
# Tests scripts/sync-github.sh against local bare repositories. No network.
set -eu

SCRIPT="$(cd "$(dirname "$0")" && pwd)/sync-github.sh"
TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
FAILED=0

export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@example.invalid
export GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@example.invalid
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
# Most cases publish everything; the exclusion cases below set their own list.
export EXCLUDE_PATHS='' WIKI_EXCLUDE_PATHS=''

check() {
    if [ "$2" = "$3" ]; then
        echo "ok   - $1"
    else
        echo "FAIL - $1 (expected '$2', got '$3')"
        FAILED=1
    fi
}

ref() { git -C "$1" rev-parse --verify -q "$2" || echo missing; }
commit() { git -C "$TMP/work" commit -q --allow-empty -m "$1"; }
publish() { git -C "$TMP/work" push -q -f "$TMP/source.git" "$@"; }

run_sync() {
    SOURCE_URL="$TMP/source.git" TARGET_URL="$TMP/target.git" \
        SOURCE_TOKEN=src-secret TARGET_TOKEN="${1-dst-secret}" \
        sh "$SCRIPT" >"$TMP/out" 2>&1 && echo 0 || echo 1
}

git init -q --bare "$TMP/source.git"
git init -q --bare "$TMP/target.git"
git init -q "$TMP/work"
git -C "$TMP/work" checkout -q -b master
commit one
git -C "$TMP/work" tag -a v1.0.0 -m v1.0.0
git -C "$TMP/work" tag scratch
git -C "$TMP/work" branch beta
git -C "$TMP/work" branch renovate/x
git -C "$TMP/work" checkout -q -b unreviewed
commit unmerged
git -C "$TMP/work" tag v9.9.9
git -C "$TMP/work" checkout -q master
publish master beta renovate/x v1.0.0 scratch v9.9.9

check "first sync succeeds" 0 "$(run_sync)"
check "master copied" "$(ref "$TMP/source.git" refs/heads/master)" "$(ref "$TMP/target.git" refs/heads/master)"
check "beta copied" "$(ref "$TMP/source.git" refs/heads/beta)" "$(ref "$TMP/target.git" refs/heads/beta)"
check "release tag copied" "$(ref "$TMP/source.git" refs/tags/v1.0.0)" "$(ref "$TMP/target.git" refs/tags/v1.0.0)"
check "other branches stay private" missing "$(ref "$TMP/target.git" refs/heads/renovate/x)"
check "non-release tags stay private" missing "$(ref "$TMP/target.git" refs/tags/scratch)"
check "tags on unmerged commits stay private" missing "$(ref "$TMP/target.git" refs/tags/v9.9.9)"
check "second sync is a no-op" 0 "$(run_sync)"

# Neither the raw token nor its Basic-auth form may reach the output.
leaks() {
    grep -c -e src-secret -e dst-secret \
        -e "$(printf 'x-access-token:src-secret' | base64)" \
        -e "$(printf 'x-access-token:dst-secret' | base64)" "$TMP/out" || true
}
check "successful run prints no token" 0 "$(leaks)"

check "empty token is rejected" 1 "$(run_sync "")"

# A target that has moved on must never be overwritten, and nothing may be
# half-published.
git clone -q "$TMP/target.git" "$TMP/other"
git -C "$TMP/other" checkout -q master
git -C "$TMP/other" commit -q --allow-empty -m "github only"
git -C "$TMP/other" push -q origin master
BEFORE_MASTER=$(ref "$TMP/target.git" refs/heads/master)
BEFORE_BETA=$(ref "$TMP/target.git" refs/heads/beta)
git -C "$TMP/work" checkout -q beta
commit two
publish beta
git -C "$TMP/work" checkout -q master
commit three
publish master

check "diverged target fails" 1 "$(run_sync)"
check "failed run prints no token" 0 "$(leaks)"
check "diverged master untouched" "$BEFORE_MASTER" "$(ref "$TMP/target.git" refs/heads/master)"
check "beta not half-published" "$BEFORE_BETA" "$(ref "$TMP/target.git" refs/heads/beta)"

# Wiki: a separate repository that mirrors Gitea, including over the unrelated
# placeholder page GitHub needs before its wiki repository exists.
git init -q --bare "$TMP/source.wiki.git"
git init -q --bare "$TMP/target.wiki.git"
git init -q --bare "$TMP/clean.git"
for side in source target; do
    git init -q "$TMP/$side-pages"
    git -C "$TMP/$side-pages" checkout -q -b master
    git -C "$TMP/$side-pages" commit -q --allow-empty -m "$side page"
    git -C "$TMP/$side-pages" push -q "$TMP/$side.wiki.git" master
done

run_wiki_from() {
    SOURCE_URL="$TMP/source.git" TARGET_URL="$TMP/clean.git" \
        SOURCE_WIKI_URL="$1" TARGET_WIKI_URL="$2" \
        SOURCE_TOKEN=src-secret TARGET_TOKEN=dst-secret \
        sh "$SCRIPT" >"$TMP/out" 2>&1 && echo 0 || echo 1
}
run_wiki() { run_wiki_from "$TMP/source.wiki.git" "$1"; }

check "wiki sync succeeds" 0 "$(run_wiki "$TMP/target.wiki.git")"
check "wiki mirrors gitea" "$(ref "$TMP/source.wiki.git" refs/heads/master)" "$(ref "$TMP/target.wiki.git" refs/heads/master)"
check "missing wiki fails the run" 1 "$(run_wiki "$TMP/absent.wiki.git")"
check "code still synced when wiki fails" "$(ref "$TMP/source.git" refs/heads/beta)" "$(ref "$TMP/clean.git" refs/heads/beta)"

# Excluded paths never reach the target, in any commit, and the rewritten
# history stays stable so later runs still fast-forward.
git init -q --bare "$TMP/private.git"
git init -q --bare "$TMP/public.git"
git init -q "$TMP/x"
git -C "$TMP/x" checkout -q -b master
add() {
    mkdir -p "$TMP/x/$(dirname "$1")"
    echo "$2" >"$TMP/x/$1"
    git -C "$TMP/x" add "$1"
    git -C "$TMP/x" commit -q -m "$2"
}
push_private() {
    git -C "$TMP/x" push -q "$TMP/private.git" master master:beta --tags
}
run_exclude() {
    SOURCE_URL="$TMP/private.git" TARGET_URL="$TMP/public.git" \
        TARGET_TOKEN=dst-secret EXCLUDE_PATHS=src/private/ \
        sh "$SCRIPT" >"$TMP/out" 2>&1 && echo 0 || echo 1
}
count() { git -C "$TMP/public.git" log --all --oneline -- "$@" | wc -l | tr -d ' '; }

add src/open.txt before
BASE=$(git -C "$TMP/x" rev-parse HEAD)
add src/private/key.txt hidden
add src/open.txt after
git -C "$TMP/x" tag v2.0.0
push_private

check "filtered sync succeeds" 0 "$(run_exclude)"
check "excluded path absent from history" 0 "$(count src/private)"
check "other files kept" after "$(git -C "$TMP/public.git" show master:src/open.txt)"
check "older commits keep their hashes" 0 \
    "$(git -C "$TMP/public.git" merge-base --is-ancestor "$BASE" master && echo 0 || echo 1)"
check "tag follows the filtered history" \
    "$(ref "$TMP/public.git" refs/heads/master)" "$(ref "$TMP/public.git" refs/tags/v2.0.0)"

add src/private/key.txt "hidden again"
add src/open.txt later
push_private
check "later filtered sync fast-forwards" 0 "$(run_exclude)"
check "excluded path still absent" 0 "$(count src/private)"

# A list that is missing or matches nothing must stop the sync, not publish.
git init -q --bare "$TMP/guard.git"
guard() {
    SOURCE_URL="$TMP/private.git" TARGET_URL="$TMP/guard.git" \
        TARGET_TOKEN=dst-secret sh "$SCRIPT" >"$TMP/out" 2>&1 && echo 0 || echo 1
}
check "unset exclude list fails" 1 "$(unset EXCLUDE_PATHS; guard)"
check "misspelled or moved path fails" 1 "$(export EXCLUDE_PATHS=src/privat/; guard)"
check "nothing published by either" missing "$(ref "$TMP/guard.git" refs/heads/master)"

# Each case sets the list inside its own subshell on purpose.
# shellcheck disable=SC2030,SC2031
{
# Excluded wiki pages never reach the target wiki, in any commit.
git init -q --bare "$TMP/pw.wiki.git"
git init -q --bare "$TMP/pub.wiki.git"
git init -q "$TMP/pw"
git -C "$TMP/pw" checkout -q -b master
for page in Home Secret; do
    echo "$page" >"$TMP/pw/$page.md"
    git -C "$TMP/pw" add "$page.md"
    git -C "$TMP/pw" commit -q -m "$page"
done
git -C "$TMP/pw" push -q "$TMP/pw.wiki.git" master

check "filtered wiki sync succeeds" 0 \
    "$(export WIKI_EXCLUDE_PATHS=Secret.md; run_wiki_from "$TMP/pw.wiki.git" "$TMP/pub.wiki.git")"
check "excluded page absent from wiki history" 0 \
    "$(git -C "$TMP/pub.wiki.git" log --all --full-history --oneline -- Secret.md | wc -l | tr -d ' ')"
check "other wiki pages kept" Home "$(git -C "$TMP/pub.wiki.git" show master:Home.md)"
check "misspelled wiki page fails" 1 \
    "$(export WIKI_EXCLUDE_PATHS=Secrt.md; run_wiki_from "$TMP/pw.wiki.git" "$TMP/pub.wiki.git")"
check "unset wiki exclude list fails" 1 \
    "$(unset WIKI_EXCLUDE_PATHS; run_wiki_from "$TMP/pw.wiki.git" "$TMP/pub.wiki.git")"
}

exit "$FAILED"
