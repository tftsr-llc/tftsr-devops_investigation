# Terminal input troubleshooting (beta.28+)

## What to read off the screen

The Terminal page (**Tools > Terminal**) and the bottom-dock terminal tab both
carry a collapsible **Terminal diagnostics** strip below the terminal. It exists
because the packaged app previously reported nothing about itself, so a
user-reported "I can't type" had to be diagnosed by guesswork — twice,
unsuccessfully.

The strip always shows **keys received: N** without being expanded. Click it to
see the rest.

### The one number that matters

Put the cursor in the terminal, type a few characters, and watch **Keys
received**:

| What you see | What it means | Where the bug is |
|---|---|---|
| Counter **rises**, but nothing appears in the terminal | The app IS receiving your keystrokes | Downstream: `send_pty_stdin` / IPC / the shell process. Check **Last send error** and **Keys sent to shell**. |
| Counter **stays at 0** | xterm never received a key event at all | Upstream: the WebView is not routing keys into xterm's hidden input. Check **Keyboard focus**. |

### Reading the other fields

- **PTY session** — `started (id 0193f2a1…)` is healthy. `FAILED — <message>`
  means the shell never spawned; the message is the useful part to report.
  The id is deliberately truncated (see "Why the id is cut off" below).
- **xterm created** / **open() ran** — both `yes` in a healthy terminal.
- **Container** / **xterm screen** — pixel sizes. Either showing
  `0×0 — NOT RENDERING` means the terminal has no box to draw in, which looks
  identical to a dead terminal.
- **Helper textarea** — `present` is healthy. xterm reads every keystroke
  through this hidden `<textarea>`; `MISSING` means there is nothing to type
  into.
- **PTY listeners** — `3 / 3` is healthy. Anything less means output/close/error
  events are not all wired.
- **Keyboard focus** — the element currently holding keyboard focus.
  `TEXTAREA.xterm-helper-textarea` is healthy. **`BODY` is the classic deaf
  terminal**: focus is on the page, not the terminal, so keys go nowhere. Click
  inside the terminal and watch this value change.
- **Keys sent to shell** — keystrokes the backend accepted. If this lags **Keys
  received**, the IPC call is failing; **Last send error** will say why.

### What to send in a bug report

Expand the panel, type a few keys, and screenshot it. Every value shown is safe
to share (see below).

## Why the session id is cut off

A PTY session id is a **capability**: `send_pty_stdin`, `resize_pty_session` and
`terminate_pty_session` authorise on that id alone. A full id in a screenshot
would be a writable handle to your own shell. Only an 8-character prefix is
shown — enough to match against backend logs, useless as a handle. For the same
reason the focus readout prints an element's tag and CSS classes only, never its
contents or attributes: the focused element might be a password field.

## Developer notes

### Devtools in release builds

`src-tauri/Cargo.toml` enables `tauri = { features = ["devtools"] }`, so
**packaged beta builds include the WebView inspector** (right-click > Inspect
Element, or Cmd+Option+I on macOS). This was added because the absence of an
inspector was the single thing blocking diagnosis of the terminal input bug.

It is a deliberate, temporary, revertible decision for the beta debugging cycle
— it ships an inspector to end users. It grants no capability the app's own UI
does not already give that same user: every IPC command is re-authorised in Rust,
entitlement checks are backend-side, and the SQLCipher/credential keys never
leave the Rust process. To revert, drop the `features` list and delete the
`devtools_feature_tests` module in `src-tauri/src/lib.rs` in the same commit.

### What the automated tests can and cannot catch

`vitest` mocks `@xterm/xterm` wholesale and jsdom has no layout engine, so no
unit test can prove a glyph was painted, that the container had non-zero height
at `open()` time, or that a real keystroke reaches the helper textarea. What is
guarded offline:

- `tests/unit/distXtermCss.test.ts` — xterm's CSS rules survive into the emitted
  bundle, including the off-screen (not `display:none`) helper textarea.
- `tests/unit/terminalPageHeightChain.test.tsx` — the `h-full`/`min-h-0`/`flex-1`
  class chain a full-height terminal depends on.
- `tests/unit/terminalContainerResize.test.tsx` — a ResizeObserver re-fits on
  container-only resizes (delivery unverifiable in headless Chromium, which
  reports `visibilityState: hidden` and never fires the callback).
- `tests/unit/terminalDiagnosticsPanel.test.tsx` — the diagnostics above are
  reported, and the panel never leaks a full session id or renders backend text
  as markup.

Real rendering and real key delivery on macOS WKWebView are covered only by the
on-screen diagnostics reporting from the user's machine.
