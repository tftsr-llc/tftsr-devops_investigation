# Ticket Summary: Evidence collection over SSH

## Description
Second part of the collection backend: connect to a Linux or macOS target and run one collection. No user-visible change yet.

## Acceptance Criteria
- No credential is sent before the host key is accepted; unknown hosts need confirmation, changed keys are refused, for the jump host too.
- The uploaded collector is verified before it runs; the temporary directory is removed after success and failure, and a failed removal is reported.
- Sudo is never interactive.

## Work Implemented
- `collect/runner.rs`: the steps of a collection, with everything the target says checked.
- `collect/ssh.rs`: host keys (confirmed fingerprint or `known_hosts`, any key type), key/agent/password sign-in, jump host, upload, run, download with a size cap.

## Testing Needed
- Done: Ubuntu 24.04 arm64 and x86_64 containers, sudo, password-protected sudo refused, jump host, `known_hosts` cases, agent sign-in, a target that never stops talking.
- macOS target (Remote Login), Windows (not implemented yet), an older glibc host on arm64 (no preflight yet).
- Cancel and progress are not implemented yet.

Live test: `cargo test collect::ssh::tests::live -- --ignored` with `TRCAA_SSH_TEST_HOST`, `_PORT`, `_USER`, `_KEY`, `_HOST_KEY` or `_KNOWN_HOSTS`, optional `TRCAA_SSH_JUMP_*`, and `TRCAA_VELOCIRAPTOR_DIR`.
