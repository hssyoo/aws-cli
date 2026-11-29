//! The CRT's transport (`crt::transport`), which the model client sends
//! through, and what building one takes, named here so a caller of the
//! client needs no `crt` dependency.
pub use ::crt::debug::Logger;
pub use ::crt::runtime::Trust;
pub use ::crt::transport::{CrtTransport, MAX_POOL_CONNECTIONS};

#[cfg(test)]
mod tests;
