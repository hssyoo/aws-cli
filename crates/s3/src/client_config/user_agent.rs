//! The header of the `s3` commands' record. The header itself, its feature
//! ids and the host facts are botocore's (`botocore_runtime::user_agent`).
use super::ClientConfig;
use botocore_runtime::user_agent::{Distribution, Host, Versions, render};

/// The header every request of `config`'s command sends ahead of the CRT's
/// own suffix: [`render`] of [`ClientConfig::user_agent_inputs`]. The caller
/// reads the host facts once, with `host` and `distribution`.
pub fn assemble(
    config: &ClientConfig,
    host: &Host,
    distribution: Option<&Distribution>,
    versions: Versions<'_>,
    uploads: bool,
    credentials: Option<&str>,
) -> String {
    render(
        &config.user_agent_inputs(uploads, credentials),
        host,
        distribution,
        versions,
    )
}
