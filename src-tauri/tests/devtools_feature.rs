// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

//! Guard: the packaged app must ship the WebView inspector.
//!
//! ## Why this test exists
//!
//! A user on macOS reported the local terminal accepting no keyboard input in
//! `v4.0.0-beta.28`. Every diagnosis attempt hit the same wall: the release
//! build has no devtools, so neither the user nor a maintainer could inspect
//! `document.activeElement`, whether `term.onData` fired, or whether an
//! `invoke()` rejected. Two fix rounds were therefore guesses.
//!
//! Tauri v2 only compiles the inspector into a **release** build when the
//! `tauri` crate is built with its `devtools` feature (debug builds get it for
//! free). That feature is off by default, and dropping it is a one-character
//! edit to `Cargo.toml` that no compiler error would ever catch — hence a test
//! that reads the real manifest.
//!
//! This is a deliberate, revertible beta-debugging decision, not a permanent
//! posture: see the `devtools` note in `Cargo.toml`. When the input bug is
//! closed and the feature is removed, delete this test in the same commit so
//! the guard never becomes a lie.

use std::fs;
use std::path::PathBuf;

fn manifest_text() -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()))
}

/// The `tauri` dependency must request the `devtools` feature.
///
/// Asserted against the manifest text rather than `cfg!(feature = ...)`: the
/// `devtools` feature belongs to the *`tauri` crate*, not to this crate, so no
/// `cfg` in our own code can observe it. Reading the manifest is the only way
/// to pin it.
#[test]
fn tauri_dependency_enables_devtools_so_release_builds_are_inspectable() {
    let manifest = manifest_text();

    let tauri_line = manifest
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with("tauri = "))
        .expect("src-tauri/Cargo.toml must declare a `tauri = ...` dependency");

    assert!(
        tauri_line.contains("\"devtools\""),
        "the `tauri` dependency must enable the `devtools` feature so the packaged \
         (release) app exposes a WebView inspector — without it a user-reported \
         runtime bug cannot be diagnosed at all. Found: {tauri_line}"
    );
}

/// The tradeoff must stay documented next to the switch.
///
/// Enabling devtools ships an inspector to end users. That is an accepted,
/// temporary cost for a beta debugging cycle, but an undocumented `features =
/// ["devtools"]` reads as an accident and would be silently carried into a
/// stable release. Pin the rationale to the manifest so the next reader knows
/// it was a decision.
#[test]
fn the_devtools_tradeoff_is_documented_in_the_manifest() {
    let manifest = manifest_text();
    let idx = manifest
        .find("tauri = ")
        .expect("src-tauri/Cargo.toml must declare a `tauri = ...` dependency");

    // Comment block immediately preceding the dependency line.
    let preamble = &manifest[..idx];
    let comment_block: String = preamble
        .lines()
        .rev()
        .take_while(|line| line.trim_start().starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n")
        .to_lowercase();

    assert!(
        comment_block.contains("devtools"),
        "the comment block above the `tauri` dependency must explain why \
         `devtools` is enabled and that it exposes an inspector to end users"
    );
}
