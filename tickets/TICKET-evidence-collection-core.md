# Ticket Summary: Evidence collection, core pieces

## Description
First part of the collection backend for remote forensic collection with Velociraptor. No user-visible change yet.

## Acceptance Criteria
- Only curated, read-only collections can be requested.
- Bundled collectors are unpacked with a hash to verify the uploaded copy.
- An archive is judged per artifact, never by exit code, and nothing is extracted to disk.

## Work Implemented
- `src-tauri/src/collect/`: collections per system, bundled binaries, archive checking and reading with size caps.
- Migration 057: `evidence_targets`, `evidence_collections`.
- Artifact names checked against v0.77.6; archive checking checked against a real local collection.

## Testing Needed
- SSH transport and collection runs (next part).
- Windows and Linux artifact output on real targets.

## Required of the next part
- Start the collector with a fixed system `PATH`; pass only `artifacts::parameters`, per artifact (use the `collect()` query, not `--args`).
- Cap the archive size at download.
- Delete an issue's archives from disk when the issue is deleted.
- Sudo means passwordless sudo: a target stores one secret.

## Limits
- A compromised target can forge its results and log. "Not partial" is not proof that a system is clean.
