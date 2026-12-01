//! What the chain's providers may use beyond the environment and the
//! shared files, injected from above as one bundle ([`Services`]), so a
//! provider that needs a new capability adds a slot here and not a
//! parameter to [`crate::default_resolver`] and its callers.
//!
//! The crate stays free of the network and the CRT: each slot is a trait
//! the caller implements, over `crt` (the metadata services) or, for the
//! slots no provider fills yet, over the model client. The binary builds
//! the bundle, through one [`Factory`] it hands both command stacks, so
//! the `s3` commands' walk has every slot the model commands' walk has.
use crate::{Clock, Credentials, LoadError, Runner};
use http_wire::{Connector, HttpRequest, HttpResponse, Timeouts, Transport, TransportError, Trust};
use serde_json::Value;
use std::fmt;
use std::rc::Rc;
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

/// The clients of one AWS API, by region: botocore's `client_creator`,
/// which the providers call with the API's name and a config. The
/// assume-role and web identity providers pass no region and get the
/// session's (`None`); the SSO provider passes the profile's `sso_region`.
pub trait RegionalClients: Send + Sync + fmt::Debug {
    /// # Errors
    /// The client could not be created, with the error botocore raises
    /// from `create_client`.
    fn client(&self, region: Option<&str>) -> Result<Arc<dyn ServiceCall>, LoadError>;
}

/// Asks the user for a value, botocore's `getpass.getpass` prompter (an
/// MFA token code).
pub trait Prompter: Send + Sync + fmt::Debug {
    /// # Errors
    /// No value could be read.
    fn prompt(&self, text: &str) -> Result<String, LoadError>;
}

/// botocore's `JSONFileCache`, a directory of JSON documents by key: the
/// credential cache under `~/.aws/cli/cache` or the token cache under
/// `~/.aws/sso/cache`.
pub trait CredentialCache: Send + Sync + fmt::Debug {
    fn get(&self, key: &str) -> Option<Value>;
    fn put(&self, key: &str, value: &Value);
}

/// What a command knows once its settings are resolved, which its
/// [`Services`] are built from: the trust its client has, its environment
/// `E` (the metadata sessions' proxies), `--debug`, and its client's
/// settings `C`, which a client of STS, SSO or SSO-OIDC inherits as
/// botocore's `client_creator` clients inherit the session's.
#[derive(Debug)]
pub struct CommandInputs<'a, E, C> {
    pub trust: Trust,
    pub env: &'a E,
    pub debug: bool,
    pub settings: &'a C,
}

/// What builds a command's [`Services`] from its [`CommandInputs`].
///
/// It is a builder, not a finished bundle, because the inputs are the
/// command's: each stack calls the one the binary injects when its walk
/// starts. It is a closure so the binary can build it over what a
/// service client needs (the model source, the transport factory), and
/// fill the STS, SSO and SSO-OIDC slots with clients of them, without a
/// change to this type or its callers.
pub struct Factory<E, C>(Rc<Build<E, C>>);

/// The closure a [`Factory`] holds.
type Build<E, C> = dyn Fn(&CommandInputs<'_, E, C>) -> Services;

impl<E, C> Factory<E, C> {
    pub fn new(build: impl Fn(&CommandInputs<'_, E, C>) -> Services + 'static) -> Self {
        Self(Rc::new(build))
    }
    /// A factory whose services reach no metadata service
    /// ([`Services::offline`]).
    pub fn offline() -> Self {
        Self::new(|_| Services::offline())
    }
    /// The services of the command whose inputs are `inputs`.
    pub fn services(&self, inputs: &CommandInputs<'_, E, C>) -> Services {
        (self.0)(inputs)
    }
}

impl<E, C> Clone for Factory<E, C> {
    fn clone(&self) -> Self {
        Self(Rc::clone(&self.0))
    }
}

impl<E, C> fmt::Debug for Factory<E, C> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Factory").finish_non_exhaustive()
    }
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
    /// STS, for the assume-role and web identity providers.
    pub sts: Option<Arc<dyn RegionalClients>>,
    /// The SSO portal, for the SSO provider's role credentials.
    pub sso: Option<Arc<dyn RegionalClients>>,
    /// SSO-OIDC, which refreshes the SSO provider's token.
    pub oidc: Option<Arc<dyn RegionalClients>>,
    pub prompter: Option<Arc<dyn Prompter>>,
    /// The credential cache (`~/.aws/cli/cache`) the assume-role, web
    /// identity and SSO providers keep their credentials in: botocore's
    /// `cache`.
    pub credential_cache: Option<Arc<dyn CredentialCache>>,
    /// The token cache (`~/.aws/sso/cache`) the SSO provider reads its
    /// token from: botocore's `sso_token_cache`.
    pub token_cache: Option<Arc<dyn CredentialCache>>,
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
            credential_cache: None,
            token_cache: None,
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
