//! The model client's transport, built here over the CRT and injected
//! into the model commands: the client knows no CRT.
use crt::transport::{CrtTransport, Proxies};
use http_wire::{Transport, TransportError, Trust};
use std::sync::Arc;

/// The CRT's transport: TLS verified with `trust`, connections kept alive
/// under `keep_alive`, each URL's proxy read from `env` as botocore reads
/// it, and recorded under `--debug` (`debug`).
pub fn transport(
    trust: Trust,
    keep_alive: bool,
    env: cli_core::SnapshotEnv,
    debug: bool,
) -> Result<Arc<dyn Transport>, TransportError> {
    let proxies =
        Proxies::new(move |url| cli_core::proxy::Environment::from_map(&env).forward(url));
    let transport = CrtTransport::new(trust, keep_alive, proxies, crt::debug::Logger::new(debug))?;
    Ok(Arc::new(transport))
}
