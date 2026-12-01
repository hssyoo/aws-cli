//! The only door to the network: the transport the client's caller gives
//! it (the binary builds the CRT's), and in tests
//! [`crate::testing::InMemoryTransport`].
pub use http_wire::{BodySink, Stopped, Timeouts, Transport, TransportError, Trust};

#[cfg(test)]
pub mod crt;

#[cfg(test)]
mod tests;
