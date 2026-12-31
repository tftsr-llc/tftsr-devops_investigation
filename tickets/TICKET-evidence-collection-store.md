# Ticket Summary: Evidence collection storage and records

## Description
Third part of the collection backend: saved targets, running and recording a collection, and the stored archive. No user-visible change yet.

## Acceptance Criteria
- Target secrets are encrypted and never returned.
- Archives are encrypted at rest and checked against their hash before use.
- The AI cannot read an archive before the user has downloaded a copy.
- Every attempt is recorded and audited; deleting an issue removes its archives.

## Work Implemented
- `collect/store.rs`, `collect/seal.rs`, `collect/service.rs`; `delete_issue` removes archives.

## Testing Needed
- Done: end to end against an Ubuntu container.
- Commands, approval, AI tools and screens (next part).
- Plain temporary copies and unfinished records left by a crash are cleared at start-up.
- The AI's shell tool must refuse commands naming the evidence folder: a plain archive exists there while a collection, download or AI read is in progress (AI tools part).
- Commands must refuse to collect if the evidence folder lock is not held (commands part).
