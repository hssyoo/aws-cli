//! What a request is signed as, resolved by the auth scheme that signs it
//! ([`crate::auth::AuthScheme::identity_resolver`]) from the resolver the
//! client holds for that scheme ([`IdentityResolvers`]): credentials for
//! SigV4, the anonymous identity for `smithy.api#noAuth`, and a token for a
//! bearer scheme, which no client registers yet.
//!
//! Every [`CredentialSource`] resolves an identity, so the CLI's chain
//! fills the client's identity slot as it is. The orchestrator asks on
//! every attempt and for the deferred account id, and caches nothing: the
//! source refreshes what is due (botocore's `get_frozen_credentials`).
use crate::auth::AuthSchemeId;
use crate::credentials::{CredentialSource, SigningCredentials};
use crate::error::CallError;
use std::sync::Arc;
use std::time::SystemTime;

/// An identity a request is signed as. Its `Debug` names no secret, as
/// [`SigningCredentials`]'s names the key only.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Identity {
    /// SigV4 credentials.
    Credentials(SigningCredentials),
    /// No identity: the request goes unsigned.
    Anonymous,
    /// A bearer token (`smithy.api#httpBearerAuth`), botocore's
    /// `FrozenAuthToken`: SSO's and SSO-OIDC's.
    Token(Token),
}

/// A bearer token and when it stops being valid. Its `Debug` names no
/// token.
#[derive(Clone, PartialEq, Eq)]
pub struct Token {
    pub token: String,
    pub expiry: Option<SystemTime>,
}

impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Token")
            .field("expiry", &self.expiry)
            .finish_non_exhaustive()
    }
}

/// A client's identity resolvers, each the one its auth scheme asks, as
/// the Smithy reference architecture keys them, so a scheme with an
/// identity of another kind adds a resolver and not a field.
#[derive(Clone, Debug, Default)]
pub struct IdentityResolvers(Vec<(AuthSchemeId, Arc<dyn ResolveIdentity>)>);

impl IdentityResolvers {
    /// `resolver` for `scheme`, in place of any it had.
    #[must_use]
    pub fn with(mut self, scheme: AuthSchemeId, resolver: Arc<dyn ResolveIdentity>) -> Self {
        self.0.retain(|(id, _)| *id != scheme);
        self.0.push((scheme, resolver));
        self
    }
    /// The resolver for `scheme`; one that finds no identity
    /// (`NoCredentialsError`) when the client has none for it.
    pub fn get(&self, scheme: AuthSchemeId) -> &dyn ResolveIdentity {
        self.0
            .iter()
            .find(|(id, _)| *id == scheme)
            .map_or(&NO_IDENTITY, |(_, resolver)| resolver.as_ref())
    }
}

/// The resolver of a scheme a client holds none for.
#[derive(Debug)]
struct NoIdentity;

static NO_IDENTITY: NoIdentity = NoIdentity;

impl ResolveIdentity for NoIdentity {
    fn resolve_identity(&self) -> Result<Option<Identity>, CallError> {
        Ok(None)
    }
    fn method(&self) -> Option<&'static str> {
        None
    }
}

/// Where an auth scheme's identity comes from.
pub trait ResolveIdentity: Send + Sync + std::fmt::Debug {
    /// The identity to sign one request as, refreshed first if it is due;
    /// `None` when there is none (`NoCredentialsError`).
    ///
    /// # Errors
    /// [`CallError::Credentials`] for a refresh that failed.
    fn resolve_identity(&self) -> Result<Option<Identity>, CallError>;
    /// botocore's `method` of the provider that answered, for the
    /// `User-Agent`'s credential feature ids; `None` before an identity is
    /// found or for a resolver that cannot say.
    fn method(&self) -> Option<&'static str>;
}

impl<T: CredentialSource> ResolveIdentity for T {
    fn resolve_identity(&self) -> Result<Option<Identity>, CallError> {
        let credentials = self
            .credentials()
            .map_err(|error| CallError::Credentials(error.0))?;
        Ok(credentials.map(Identity::Credentials))
    }
    fn method(&self) -> Option<&'static str> {
        CredentialSource::method(self)
    }
}

/// The `smithy.api#noAuth` scheme's resolver: always the anonymous
/// identity, reading no credentials.
#[derive(Debug)]
pub struct AnonymousIdentityResolver;

impl ResolveIdentity for AnonymousIdentityResolver {
    fn resolve_identity(&self) -> Result<Option<Identity>, CallError> {
        Ok(Some(Identity::Anonymous))
    }
    fn method(&self) -> Option<&'static str> {
        None
    }
}

#[cfg(test)]
mod tests;
