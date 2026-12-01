//! The credential chain's services, built here, above both command stacks,
//! and injected into each: the `s3` commands' walk and the model commands'
//! walk have the same slots, filled the same way.
use cli_core::EnvMap;
use s3::credentials::{CommandInputs, Factory, Services};
use std::sync::Arc;

/// What builds a command's services: sessions to the metadata services
/// that verify TLS with the trust the command's client has, take their
/// proxies from its environment, and record under `--debug`.
pub fn factory<E: EnvMap + 'static>() -> Factory<E> {
    Factory::new(services)
}

fn services<E: EnvMap>(
    inputs: &CommandInputs<'_, E, cli_core::client_config::ClientSettings>,
) -> Services {
    let connector = crt::transport::metadata::MetadataConnector::new(
        inputs.trust.clone(),
        inputs.env,
        inputs.debug,
    );
    Services::new(Arc::new(connector))
}
