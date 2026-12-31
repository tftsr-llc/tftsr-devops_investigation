//! Forensic evidence collection from remote systems with Velociraptor.
//! The collector is uploaded over SSH, run once, and removed again.

pub mod artifacts;
pub mod binaries;
pub mod results;
pub mod runner;
pub mod seal;
pub mod service;
pub mod ssh;
pub mod store;
