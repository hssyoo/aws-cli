//! botocore's credential chain as data: every provider in its order, what
//! each reads, and whether this crate has it.
//!
//! [`PROVIDERS`] is what the rest of the CLI asks about the chain instead
//! of restating it. [`crate::default_resolver`] builds the native
//! providers in this order, the router's credential rows are those of the
//! keys each provider reads (Honored for a native provider, a Python
//! refusal for one this crate lacks), and the predicted provider
//! (`cli_core::command::CredentialSource`) names native providers only.
//! Tests hold each of those to this table, so porting a provider starts
//! by setting its `native` here.

/// One provider of botocore's chain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProviderInfo {
    /// botocore's `METHOD`.
    pub method: &'static str,
    /// The keys of the selected profile it reads.
    pub profile_keys: &'static [&'static str],
    /// The environment variables it reads.
    pub variables: &'static [&'static str],
    /// Whether this crate has the provider, complete. The CLI hands an
    /// invocation that sets any of a provider's keys or variables to
    /// Python unless it is.
    pub native: bool,
    /// Whether finding credentials can mean asking a service over the
    /// network: a metadata service, or an AWS API.
    pub remote: bool,
}

/// The keys botocore's assume-role provider reads (`AssumeRoleProvider`).
const ASSUME_ROLE_KEYS: &[&str] = &[
    "role_arn",
    "source_profile",
    "credential_source",
    "mfa_serial",
    "external_id",
    "role_session_name",
    "duration_seconds",
];
/// `AssumeRoleWithWebIdentityProvider`'s keys, two of them assume-role's
/// too, and its variables.
const WEB_IDENTITY_KEYS: &[&str] = &["web_identity_token_file", "role_arn", "role_session_name"];
const WEB_IDENTITY_VARIABLES: &[&str] = &[
    "AWS_ROLE_ARN",
    "AWS_WEB_IDENTITY_TOKEN_FILE",
    "AWS_ROLE_SESSION_NAME",
];
/// `SSOProvider`'s keys, a session's among them.
const SSO_KEYS: &[&str] = &[
    "sso_start_url",
    "sso_region",
    "sso_account_id",
    "sso_role_name",
    "sso_session",
];

/// botocore's chain in its order (`create_credential_resolver`,
/// `ProfileProviderBuilder.providers`).
///
/// The boto config provider reads `BOTO_CONFIG`, else `/etc/boto.cfg` and
/// `~/.boto`; the router asks `cli_core::shared_config` whether such a file
/// supplies credentials rather than reading the variable alone.
pub const PROVIDERS: &[ProviderInfo] = &[
    native("env", &[], &crate::env::VARIABLES, false),
    python("assume-role", ASSUME_ROLE_KEYS, &[], true),
    python(
        "assume-role-with-web-identity",
        WEB_IDENTITY_KEYS,
        WEB_IDENTITY_VARIABLES,
        true,
    ),
    python("sso", SSO_KEYS, &[], true),
    native("shared-credentials-file", &crate::profile::KEYS, &[], false),
    python("login", &["login_session"], &[], true),
    native("custom-process", &crate::process::KEYS, &[], false),
    native("config-file", &crate::profile::KEYS, &[], false),
    python("ec2-credentials-file", &[], &["AWS_CREDENTIAL_FILE"], false),
    python("boto-config", &[], &["BOTO_CONFIG"], false),
    native("container-role", &[], &crate::container::VARIABLES, true),
    native(
        "iam-role",
        &crate::imds::PROFILE_KEYS,
        &crate::imds::VARIABLES,
        true,
    ),
];

const fn native(
    method: &'static str,
    profile_keys: &'static [&'static str],
    variables: &'static [&'static str],
    remote: bool,
) -> ProviderInfo {
    ProviderInfo {
        method,
        profile_keys,
        variables,
        native: true,
        remote,
    }
}

/// A provider this crate lacks.
const fn python(
    method: &'static str,
    profile_keys: &'static [&'static str],
    variables: &'static [&'static str],
    remote: bool,
) -> ProviderInfo {
    ProviderInfo {
        method,
        profile_keys,
        variables,
        native: false,
        remote,
    }
}

/// The provider whose `METHOD` is `method`.
pub fn provider(method: &str) -> Option<&'static ProviderInfo> {
    PROVIDERS.iter().find(|info| info.method == method)
}

#[cfg(test)]
mod tests;
