//! The web edition: the desktop UI and commands served over HTTP.

pub mod auth;
pub mod files;
pub mod run;
pub mod server;

#[cfg(test)]
mod tests;
