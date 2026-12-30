# TICKET: TRCAA web edition for the Tiiny Agent Store

## Description

Offer TRCAA as an app that runs on the Tiiny. Store apps are containers serving a web
page, so the desktop app needs a web edition, built alongside the local installers
without changing them.

## Acceptance Criteria

- [ ] A linux/arm64 image serves the TRCAA UI and commands to a browser.
- [ ] It uses the device's model gateway and injected API key; the key never reaches the browser.
- [ ] No sign-in by default (trusted local device); `TRCAA_WEB_PASSWORD` turns it on.
- [ ] Other websites cannot drive the app through the browser.
- [ ] Desktop installers build and behave as before.
- [ ] A release pushes the image to Harbor without being able to block the installers.

## Work Implemented

- `web` Cargo feature: commands run on Tauri's headless runtime behind a warp server
  (`src-tauri/src/web/`). See ADR-012.
- Tiiny gateway path in `ai/tiiny.rs`.
- Browser replacements for the Tauri APIs (`src/web/`, `npm run build:web`).
- `docker/tiiny/`, `.dockerignore`, and the `build-tiiny-image` release job.
- Security review findings fixed: bearer token instead of cookie, auth before request
  bodies, per-address lockout, secrets removed from the environment, desktop-only
  commands refused.

## Testing Needed

- [ ] Run the container on a Tiiny. So far the server has run on a Mac against the device.
- [ ] Confirm with Tiiny how the store exposes the port, injects the key, and accepts a repository.
- [ ] Triage with log upload, PII redaction, RCA and document download in the browser.
- [ ] Terminal, kubectl and Proxmox screens in the browser.
- [ ] Run `build-tiiny-image` on the Mac runner (first release after merge).

## Known limits

- No header read timeout or connection cap on the server.
- Integration sign-in by browser window and in-app updates are unavailable.
