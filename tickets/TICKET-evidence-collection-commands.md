# Ticket Summary: Evidence collection commands

## Description
Fourth part of remote evidence collection: the app commands for targets, collecting with approval, and viewing and downloading archives. Screens and AI tools follow.

## Acceptance Criteria
- Changing targets and collecting need the Agentic license; every collection needs approval.
- Listing, viewing and downloading collected evidence need no license.
- A fingerprint is pinned to the host it came from, including a jump host.
- A failed export changes nothing; the web edition keeps no plain copy after a download.

## Work Implemented
- `commands/evidence.rs`; approvals can be answered without the Kubernetes license (denying needs none).

## Testing Needed
- Screens (next part), then a manual run on desktop and web.
- No progress or cancel yet; a collection runs until done or timed out.
- The AI tools part must keep the shell tool out of the evidence folder.
- The approval dialog must keep the line breaks of an evidence request and drop its shell-only notice (screens part).
- Hide "Allow for Session" and "Always allow" without the Kubernetes license; the dialog drops the request when they are refused (screens part).
