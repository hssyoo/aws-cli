//! What a client is built from: plain values, with no record of where each
//! came from. The CLI resolves its settings into it
//! (`cli_core::client_config::ClientSettings`).
#[doc(inline)]
pub use botocore_runtime::config::{ChecksumMode, ClientConfig};
