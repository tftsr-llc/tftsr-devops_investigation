//! Native support for the Tiiny local AI device.
//!
//! Tiiny is a separate piece of hardware that serves models over plain HTTP.
//! `net` decides which addresses may be contacted, `verify` checks that what
//! answers there is a Tiiny, `client` manages models and `discovery` finds
//! devices.

pub mod client;
pub mod discovery;
pub mod net;
pub mod verify;

#[cfg(test)]
pub(crate) mod testing;
