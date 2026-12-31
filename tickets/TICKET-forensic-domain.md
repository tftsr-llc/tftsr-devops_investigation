# Ticket Summary: Forensic domain and agent

## Description
First step of native remote forensic collection with Velociraptor. Adds a Forensic triage domain and a matching agent. It does not yet collect anything from remote systems.

## Acceptance Criteria
- "Forensic" can be selected for a new issue and filtered in History.
- Forensic issues use the `forensic-investigator` agent; other issues keep `devops-incident-responder`.
- A Forensic conversation stays Forensic. The domain is entered only by choosing it, never inferred from wording.

## Work Implemented
- `src/lib/domainPrompts.ts`: forensic domain, prompt with an evidence-preservation override, `nextDomain`.
- `src-tauri/src/ai/agents.rs`, `agents/forensic_investigator.md`: agent and `agent_name_for_category`.
- `src-tauri/src/commands/ai.rs`: agent chosen from the issue category.
- New Issue icon, README and wiki updates, unit tests.

Spike results for the later steps (Velociraptor v0.77.6):
- `--output` needs an absolute path.
- Failed collections can exit 0 and leave a ZIP, so results must be verified.
- `Linux.Sysinternals.Autoruns` downloads a package on the target and must be excluded.
- Linux arm64 build needs glibc 2.38; no static arm64 build exists.
- ZIP layout: `results/<Artifact>[%2F<Source>].json` (JSON lines), `log.json`, `collection_context.json`, `uploads/`.
- Decided: memory capture is added as a later step (Windows WinPmem, Linux AVML); Linux arm64 requires glibc 2.38 or newer.
- Windows not tested. macOS binaries are Developer ID signed by Rapid7.

## Testing Needed
- Create a Forensic issue and confirm the agent's behaviour with a real provider.
- Run the CI checks (`rust-test`, `frontend-test`).
