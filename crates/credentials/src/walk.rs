//! One command's walk of the chain, which both command stacks make.
//!
//! A [`Walk`] owns what the walk reads, so it can be made when botocore
//! makes it: the model commands' the first time anything asks for
//! credentials, which may be after the command's borrow of its inputs has
//! ended; the `s3` commands' at once, before their client exists.
use crate::{LoadError, Loaded, Profile, Services, default_resolver};
use ::process::{EnvMap, SnapshotEnv};
use awscli_config::ParsedFiles;

/// botocore's chain for the selected profile, ready to be walked.
#[derive(Debug)]
pub struct Walk {
    env: SnapshotEnv,
    files: ParsedFiles,
    name: String,
    explicit: bool,
    services: Services,
}

impl Walk {
    /// The walk over the credential variables of `env` ([`crate::environment`])
    /// and `files`, for `profile`, with `services`.
    pub fn new(
        env: &impl EnvMap,
        files: &ParsedFiles,
        profile: Profile<'_>,
        services: Services,
    ) -> Self {
        Self {
            env: crate::environment(env),
            files: files.clone(),
            name: profile.name().to_owned(),
            explicit: matches!(profile, Profile::Explicit(_)),
            services,
        }
    }

    /// botocore's `load_credentials` over [`default_resolver`]: `Ok(None)`
    /// for a chain that found nothing. Each call walks the chain again, so
    /// a caller walks once and keeps what it found.
    ///
    /// # Errors
    /// The first provider that fails, or instance metadata settings
    /// botocore refuses as it builds its fetcher.
    pub fn walk(&self) -> Result<Option<Loaded>, LoadError> {
        let profile = Profile::selected(&self.name, self.explicit);
        default_resolver(&self.env, &self.files, profile, &self.services)?.load_credentials()
    }
}
