// Copyright (c) 2025 Shaun Arman
// MIT License - see LICENSE file for details

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    #[cfg(not(feature = "web"))]
    trcaa_lib::run();

    // The web edition, for the Tiiny container.
    #[cfg(feature = "web")]
    if let Err(message) = trcaa_lib::web::run::run() {
        eprintln!("trcaa-web: {message}");
        std::process::exit(1);
    }
}
