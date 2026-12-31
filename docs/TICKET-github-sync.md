# Sync Gitea to GitHub on merge

## Description

Mirror `sarman/tftsr-devops_investigation` and its wiki from Gitea to
`github.com/tftsr-llc/tftsr-devops_investigation` whenever a pull request is
merged into `beta` or `master`. One-way, Gitea to GitHub.

## Acceptance Criteria

- A merge to `beta` or `master` updates the same branch on GitHub.
- Release tags (`v*`) on those branches and the wiki are synced.
- Diverged GitHub branches are never overwritten.
- `src-tauri/src/licensing/` and `docs/wiki/Licensing.md` never appear in any
  commit on GitHub, and `Licensing.md` never appears in the GitHub wiki.
- No credentials appear in logs, remote URLs or command arguments.

## Work Implemented

- `.gitea/workflows/sync-github.yml`: runs on push to `beta`/`master`, hourly,
  and on manual dispatch.
- `scripts/sync-github.sh`: atomic, non-forced push of branches and tags, then
  a forced mirror of the wiki.
- `EXCLUDE_PATHS` and `WIKI_EXCLUDE_PATHS` remove those files from history
  with `git filter-repo` before pushing. A missing path stops the sync.
- `scripts/test-sync-github.sh`: tests against local bare repositories.
- `docs/wiki/CICD-Pipeline.md`: GitHub Sync section.

## Testing Needed

Local tests, shellcheck and actionlint are run before commit. Nothing has been
run against Gitea Actions or GitHub yet.

Before merging:

- Confirm that publishing the rest of `beta`, `master` and the wiki is
  intended. References to licensing outside the excluded files, such as the
  license screens and other wiki pages, are still published.
- Confirm `GH_SYNC_TOKEN` has Contents read/write on the GitHub repository.
- Allow that token's identity to bypass the GitHub rulesets on `beta` and
  `master`.
- Create the first wiki page in the GitHub UI.

After merging:

- The workflow run succeeds, and branch heads, tags and wiki match Gitea.
