# Ticket Summary: Evidence collection screens

## Description
Fifth part of remote evidence collection: target settings, and collecting, viewing and downloading on an issue.

## Acceptance Criteria
- Targets can be added, tested and their host key confirmed.
- An issue offers collection with the Agentic license; stored evidence can be viewed and downloaded without it.
- The approval dialog shows the request line by line, without shell-only claims.

## Work Implemented
- `EvidenceTargets.tsx`, `EvidencePanel.tsx`, approval dialog fixes, `docs/wiki/Evidence-Collection.md`.

## Testing Needed
- Done: unit tests; the web edition's commands, approval and download against an Ubuntu SSH container.
- Not done: clicking through the screens in a browser or the desktop app.
