//! The only door to the network: the CRT adapter sends through
//! `crt::http`, and tests use [`crate::testing::InMemoryTransport`].
pub use http_wire::{Timeouts, Transport, TransportError};

pub mod crt;

#[cfg(test)]
mod tests;
