//! The CRT's transport (`crt::transport`), which the model client sends
//! through, the metadata services' connector its credential chain asks
//! through, and what building either takes, named here so a caller of the
//! client needs no `crt` dependency.
pub use ::crt::debug::Logger;
pub use ::crt::runtime::Trust;
pub use ::crt::transport::metadata::MetadataConnector;
pub use ::crt::transport::{CrtTransport, MAX_POOL_CONNECTIONS, Proxies};

#[cfg(test)]
mod tests;
