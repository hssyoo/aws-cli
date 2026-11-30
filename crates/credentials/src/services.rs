//! What the chain's providers may use beyond the environment and the
//! shared files, injected from above as one bundle ([`Services`]), so a
//! provider that needs a new capability adds a slot here and not a
//! parameter to [`crate::default_resolver`] and its callers.
//!
//! The crate stays free of the network and the CRT: each slot is a trait
//! the caller implements, over `crt` (the metadata services) or, for the
//! slots no provider fills yet, over the model client.
use crate::{Clock, Credentials, LoadError, Runner};
use http_wire::{Connector, HttpRequest, HttpResponse, Timeouts, Transport, TransportError};
use serde_json::Value;
use std::fmt;
use std::sync::Arc;

/// One AWS API a provider calls: STS for assume-role and web identity, the
/// SSO portal, SSO-OIDC. `input` and the result are the operation's
/// members as botocore's parsed dictionaries hold them; `credentials`
/// signs the call, and `None` sends it unsigned.
pub trait ServiceCall: Send + Sync + fmt::Debug {
    /// # Errors
    /// The call failed, with the error botocore raises to the provider.
    fn call(
        &self,
        operation: &str,
        input: &Value,
        credentials: Option<&Credentials>,
    ) -> Result<Value, LoadError>;
}

/// Asks the user for a value, botocore's `getpass.getpass` prompter (an
/// MFA token code).
pub trait Prompter: Send + Sync + fmt::Debug {
    /// # Errors
    /// No value could be read.
    fn prompt(&self, text: &str) -> Result<String, LoadError>;
}

/// botocore's `JSONFileCache`: the assume-role and SSO caches under
/// `~/.aws/cli/cache` and `~/.aws/sso/cache`.
pub trait CredentialCache: Send + Sync + fmt::Debug {
    fn get(&self, key: &str) -> Option<Value>;
    fn put(&self, key: &str, value: &Value);
}

/// The capabilities a walk of the chain has.
///
/// The STS, SSO, SSO-OIDC, prompter and cache slots stay empty until the
/// providers that need them are ported; the router hands those providers'
/// keys to Python ([`crate::chain::PROVIDERS`]).
#[derive(Clone, Debug)]
pub struct Services {
    /// Opens the container's and the instance metadata service's sessions.
    pub metadata: Arc<dyn Connector>,
    /// Runs a profile's `credential_process`.
    pub runner: Runner,
    /// What expiries are compared with.
    pub clock: Clock,
    pub sts: Option<Arc<dyn ServiceCall>>,
    pub sso: Option<Arc<dyn ServiceCall>>,
    pub oidc: Option<Arc<dyn ServiceCall>>,
    pub prompter: Option<Arc<dyn Prompter>>,
    pub cache: Option<Arc<dyn CredentialCache>>,
}

impl Services {
    /// The services a command's walk has: `metadata` for the metadata
    /// services, the system's process runner and clock, and nothing else.
    pub fn new(metadata: Arc<dyn Connector>) -> Self {
        Self {
            metadata,
            runner: Runner::system(),
            clock: Clock::system(),
            sts: None,
            sso: None,
            oidc: None,
            prompter: None,
            cache: None,
        }
    }
    /// The services of a walk that reaches no metadata service: each
    /// request to one gets no response ([`TransportError::NoRoute`]).
    pub fn offline() -> Self {
        Self::new(Arc::new(Offline))
    }
}

/// A connector with no way to any service.
#[derive(Debug)]
struct Offline;

impl Connector for Offline {
    fn session(&self, _base_url: &str, _proxies: bool) -> Arc<dyn Transport> {
        Arc::new(Self)
    }
}

impl Transport for Offline {
    fn send(&self, _: &HttpRequest, _: Timeouts) -> Result<HttpResponse, TransportError> {
        Err(TransportError::NoRoute)
    }
}
