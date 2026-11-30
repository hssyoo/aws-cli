//! The provider of the chain predicted to answer before the chain is
//! walked, which the CLI's settings record.
use crate::Profile;
use ::process::EnvMap;
use awscli_config::ParsedFiles;

/// The provider of the CLI's credential chain that answers for the selected
/// inputs, with credentials or with an error that stops the chain. The
/// chain is botocore's (`create_credential_resolver`) without the providers
/// admission sends to Python, so on the native path botocore's chain
/// answers from the same one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CredentialSource {
    /// A nonempty `AWS_ACCESS_KEY_ID`, which the chain reads first unless
    /// `--profile` names a profile.
    Environment,
    /// The selected profile's `aws_access_key_id`, in the shared
    /// credentials file's section or, after `credential_process`, the config
    /// file's.
    SharedProfile,
    /// The selected profile's `credential_process`.
    Process,
    /// Either container endpoint variable, even empty, with none of the
    /// above: the container provider, which answers or fails.
    Container,
    /// None of the above: the chain's last provider, instance metadata.
    #[default]
    DefaultChain,
}
impl CredentialSource {
    /// The `METHOD` of botocore's provider that answers. A profile's keys
    /// are `shared-credentials-file`'s or `config-file`'s, which register the
    /// same feature id, so the shared file's stands for both.
    pub const fn method(self) -> &'static str {
        match self {
            Self::Environment => "env",
            Self::SharedProfile => "shared-credentials-file",
            Self::Process => "custom-process",
            Self::Container => "container-role",
            Self::DefaultChain => "iam-role",
        }
    }
    /// The source for `env`, the shared files and the selected `profile`,
    /// `None` when the environment selects a name that is not Unicode. An
    /// access key selects its provider whatever its value, and whatever
    /// the provider then finds missing, unless `--profile` named the
    /// profile.
    pub fn select<E: EnvMap>(env: &E, files: &ParsedFiles, profile: Option<Profile<'_>>) -> Self {
        let nonempty = |name| env.var_os(name).is_some_and(|s| !s.is_empty());
        if !matches!(profile, Some(Profile::Explicit(_))) && nonempty("AWS_ACCESS_KEY_ID") {
            return Self::Environment;
        }
        // The shared files are UTF-8, so another name has no section.
        let Some(Profile::Explicit(profile) | Profile::Ambient(profile)) = profile else {
            return Self::DefaultChain;
        };
        let has = |sections: &awscli_config::Sections, key| {
            sections
                .get(profile)
                .is_some_and(|entries| entries.contains_key(key))
        };
        if has(&files.credentials.sections, "aws_access_key_id") {
            return Self::SharedProfile;
        }
        if files
            .profiles
            .as_ref()
            .is_some_and(|merged| has(merged, "credential_process"))
        {
            return Self::Process;
        }
        if has(&files.organized.profiles, "aws_access_key_id") {
            return Self::SharedProfile;
        }
        let container = [
            "AWS_CONTAINER_CREDENTIALS_RELATIVE_URI",
            "AWS_CONTAINER_CREDENTIALS_FULL_URI",
        ];
        if container.into_iter().any(|name| env.var_os(name).is_some()) {
            return Self::Container;
        }
        Self::DefaultChain
    }
    /// The name `--debug` reports for the source.
    pub fn describe(self) -> &'static str {
        match self {
            Self::Environment => "environment",
            Self::SharedProfile => "shared profile",
            Self::Process => "credential_process",
            Self::Container => "container provider",
            Self::DefaultChain => "default provider chain",
        }
    }
}
