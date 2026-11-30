//! The credential chain's services, built here, above both command stacks,
//! and injected into each: the `s3` commands' walk and the model commands'
//! walk have the same slots, filled the same way.
use cli_core::EnvMap;
use s3::credentials::Services;
use std::sync::Arc;

/// A command's services: sessions to the metadata services that verify
/// TLS with `trust`, the trust the command's client has, take their
/// proxies from `env`, and record under `--debug` (`debug`).
pub fn services<E: EnvMap>(trust: crt::runtime::Trust, env: &E, debug: bool) -> Services {
    let connector = crt::transport::metadata::MetadataConnector::new(trust, env, debug);
    Services::new(Arc::new(connector))
}
