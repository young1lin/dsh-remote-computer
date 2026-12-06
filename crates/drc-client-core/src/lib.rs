//! The client core of a tunnel gate (docs/designs/gateway-final-2026-12-03.md): the device
//! identity store (`identity.json`), the hello credential a gate signs under its device key,
//! and the hello frame it sends. Everything here speaks the frames of `drc-protocol`.

pub mod client;
pub mod error;
pub mod hello_auth;
pub mod identity;

pub use error::{ClientError, Result};
