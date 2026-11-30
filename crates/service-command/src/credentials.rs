//! A model client's credentials: botocore's chain for the selected
//! profile, walked the first time anything asks for credentials: the
//! client before it sends a call, signed or not, or the run before it
//! reports a failure the preflight settled. Every refusal that can hand the
//! invocation to Python comes before that (`Client::prepare` asks for none),
//! so a provider with side effects, a `credential_process` above all, runs
//! once, as on the Python route.
//!
//! The walk is the `credentials` crate's, the one the s3 commands make: the
//! container's endpoint and the instance metadata service are asked
//! through the sessions [`::credentials::Services::metadata`] opens, on the
//! CRT (`crt::transport::metadata`), which exist before the walk.
use awscli_config::ParsedFiles;
use cli_core::SnapshotEnv;
use client::credentials::{
    ChainCredentials, CredentialError, CredentialSource, SigningCredentials,
};
use credentials::{Profile, Services};
use std::sync::OnceLock;

/// The selected profile's name, and whether `--profile` selected it
/// ([`cli_core::aws_profile::is_explicit`]), which skips the environment's
/// keys; a profile `AWS_PROFILE` names does not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selected {
    pub name: String,
    pub explicit: bool,
}

impl Selected {
    fn profile(&self) -> Profile<'_> {
        if self.explicit {
            Profile::Explicit(&self.name)
        } else {
            Profile::Ambient(&self.name)
        }
    }
}

/// botocore's chain, walked on the first request for credentials.
#[derive(Debug)]
pub struct LazyChain {
    env: SnapshotEnv,
    files: ParsedFiles,
    profile: Selected,
    services: Services,
    walked: OnceLock<Result<ChainCredentials, CredentialError>>,
}

impl LazyChain {
    /// The chain over `env` (the credential variables the router saw) and
    /// `files`, for `profile`, with `services`.
    pub fn new(
        env: &SnapshotEnv,
        files: &ParsedFiles,
        profile: Selected,
        services: Services,
    ) -> Self {
        Self {
            env: ::credentials::environment(env),
            files: files.clone(),
            profile,
            services,
            walked: OnceLock::new(),
        }
    }

    fn walked(&self) -> &Result<ChainCredentials, CredentialError> {
        self.walked.get_or_init(|| {
            ::credentials::default_resolver(
                &self.env,
                &self.files,
                self.profile.profile(),
                &self.services,
            )
            .and_then(|resolver| resolver.load_credentials())
            .map(ChainCredentials::new)
            .map_err(|error| CredentialError(error.to_string()))
        })
    }
}

impl CredentialSource for LazyChain {
    fn credentials(&self) -> Result<Option<SigningCredentials>, CredentialError> {
        self.walked().as_ref().map_err(Clone::clone)?.credentials()
    }
    fn load(&self) -> Result<(), CredentialError> {
        self.walked().as_ref().map(|_| ()).map_err(Clone::clone)
    }
    /// The provider the walk found, once it has run.
    fn method(&self) -> Option<&'static str> {
        self.walked.get()?.as_ref().ok()?.method()
    }
}

#[cfg(test)]
mod tests;
