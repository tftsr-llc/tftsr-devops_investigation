# Ticket Summary: Ship the Velociraptor collectors

## Description
Step 2 of remote forensic collection: package the Velociraptor binaries with the installers and the web image. Nothing runs them yet.

## Acceptance Criteria
- Every installer and the web image carry the five pinned binaries with Velociraptor's license and source link.
- A download that does not match its SHA-256 fails the build.
- Local development and CI tests build without downloading the binaries.

## Work Implemented
- `scripts/download-velociraptor.sh` (v0.77.6, pinned hashes).
- `src-tauri/resources/velociraptor/` license and notice; `tauri.conf.json` bundle resources.
- Download step in `auto-tag.yml` and `release-beta.yml`; stage in `docker/tiiny/Dockerfile`; `.dockerignore`, `.gitignore`.
- `tests/unit/velociraptorPackaging.test.ts`, CI/CD wiki page.
- `test.yml`: the frontend test image now installs `bash` and `curl`.

## Testing Needed
- First beta release: all four installers build, are about 140 MB larger, and publish.
- macOS app opens after install.
- Full web image build.
