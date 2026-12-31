#!/bin/sh
# One-way sync from Gitea to GitHub.
#
# Code: beta, master and the release tags (v*) on them. Never forces. If GitHub holds
# commits Gitea does not, the push is rejected and nothing is updated
# (--atomic).
#
# EXCLUDE_PATHS (space separated) is removed from every commit before the push,
# so those files never reach GitHub. Commits made before a path first existed
# keep their hashes; later ones differ from Gitea's. Changing the list after a
# sync rewrites published history, so the next push is rejected.
#
# Wiki: GitHub's wiki is a pure mirror and is overwritten. Its source of truth
# is docs/wiki/, and the placeholder page needed to create a GitHub wiki shares
# no history with Gitea's.
#
# Required env: SOURCE_URL, TARGET_URL, TARGET_TOKEN,
#               EXCLUDE_PATHS (set it to "" to exclude nothing)
# Optional env: SOURCE_TOKEN, SOURCE_WIKI_URL with TARGET_WIKI_URL and
#               WIKI_EXCLUDE_PATHS (pages kept out of the wiki, "" for none)
# Excluding paths needs git-filter-repo.
set -eu

: "${SOURCE_URL:?SOURCE_URL is required}"
: "${TARGET_URL:?TARGET_URL is required}"
: "${TARGET_TOKEN:?TARGET_TOKEN is required}"
: "${EXCLUDE_PATHS?EXCLUDE_PATHS must be set, even if empty}"

export GIT_TERMINAL_PROMPT=0
export GIT_CONFIG_COUNT=0

# Credentials go in through the environment, scoped to their own URL, so they
# never appear in argv, remote URLs or config files on disk.
add_auth() {
    [ -n "$2" ] || return 0
    export "GIT_CONFIG_KEY_${GIT_CONFIG_COUNT}=http.$1.extraheader"
    export "GIT_CONFIG_VALUE_${GIT_CONFIG_COUNT}=Authorization: Basic $(
        printf 'x-access-token:%s' "$2" | base64 | tr -d '\n'
    )"
    GIT_CONFIG_COUNT=$((GIT_CONFIG_COUNT + 1))
}

add_auth "$SOURCE_URL" "${SOURCE_TOKEN:-}"
add_auth "$TARGET_URL" "$TARGET_TOKEN"
if [ -n "${SOURCE_WIKI_URL:-}" ]; then
    : "${TARGET_WIKI_URL:?TARGET_WIKI_URL is required with SOURCE_WIKI_URL}"
    : "${WIKI_EXCLUDE_PATHS?WIKI_EXCLUDE_PATHS must be set, even if empty}"
    add_auth "$SOURCE_WIKI_URL" "${SOURCE_TOKEN:-}"
    add_auth "$TARGET_WIKI_URL" "$TARGET_TOKEN"
fi

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT

git clone -q --bare "$SOURCE_URL" "$WORK/repo.git"
# strip_paths REPO "PATHS" REF...: remove PATHS from all of REPO's history.
# Each path must exist on every REF.
strip_paths() {
    repo=$1
    paths=$2
    shift 2
    [ -n "$paths" ] || return 0
    set -f
    args=
    for path in $paths; do
        # A typo or a moved file would otherwise publish it unfiltered.
        for ref in "$@"; do
            if ! git -C "$repo" cat-file -e "$ref:${path%/}" 2>/dev/null; then
                echo "error: excluded path $path is not on $ref" >&2
                exit 1
            fi
        done
        args="$args --path $path"
    done
    # Commit messages are left alone so the rewrite depends only on history.
    # shellcheck disable=SC2086
    git -C "$repo" filter-repo --quiet --force \
        --preserve-commit-hashes --invert-paths $args
    # Refuse to publish if anything survived.
    # shellcheck disable=SC2086
    left=$(git -C "$repo" log --all --full-history --format=%H -- $paths)
    if [ -n "$left" ]; then
        echo "error: excluded paths are still in history" >&2
        exit 1
    fi
    set +f
}

strip_paths "$WORK/repo.git" "$EXCLUDE_PATHS" refs/heads/beta refs/heads/master

# Only tags on beta or master: a tag must not publish an unmerged commit.
TAGS=$(git -C "$WORK/repo.git" for-each-ref --format='%(refname):%(refname)' \
    --merged=refs/heads/beta --merged=refs/heads/master 'refs/tags/v[0-9]*')

# Tag refnames cannot contain spaces or globs, so splitting TAGS is safe.
# shellcheck disable=SC2086
git -C "$WORK/repo.git" push --atomic "$TARGET_URL" \
    refs/heads/beta:refs/heads/beta \
    refs/heads/master:refs/heads/master \
    $TAGS

# After the code, so a wiki problem never holds back a code sync.
if [ -n "${SOURCE_WIKI_URL:-}" ]; then
    git clone -q --bare "$SOURCE_WIKI_URL" "$WORK/wiki.git"
    strip_paths "$WORK/wiki.git" "$WIKI_EXCLUDE_PATHS" HEAD
    git -C "$WORK/wiki.git" push "$TARGET_WIKI_URL" +HEAD:refs/heads/master
fi
