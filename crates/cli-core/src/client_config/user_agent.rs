//! The User-Agent inputs the CLI resolves from its settings. The header
//! itself, its feature ids and the host facts are botocore's
//! (`botocore_runtime::user_agent`).
use super::*;
#[doc(no_inline)]
pub use botocore_runtime::user_agent::{Distribution, Feature, Host, Versions};
use botocore_runtime::user_agent::{SUPPLIED_BYTES_MAX, agentic_caller_features};

/// The versions every native client's User-Agent names: this CLI's, the
/// CRT's it was built with, and the compiler's.
pub const NATIVE_VERSIONS: Versions<'static> = Versions {
    cli: crate::AWS_CLI_VERSION,
    crt: process::AWSCRT_VERSION,
    rust: process::RUST_VERSION,
};

/// The User-Agent's inputs a client of `inputs.service` reads: the app id
/// and the execution environment, which together must fit the native
/// header, whether an endpoint is configured for the service, and the
/// agentic callers.
pub fn resolve<E: EnvMap>(
    inputs: &super::SettingsInputs<'_, E>,
    config: &mut super::ClientSettings,
) -> Result<(), PythonReason> {
    let bytes = |v: Resolved<&OsStr>| Resolved::new(v.value.as_encoded_bytes().to_vec(), v.source);
    config.app_id = inputs.first_os(Field::AppId)?.map(bytes);
    config.execution_env = inputs.first_os(Field::ExecutionEnv)?.map(bytes);
    let supplied = config.app_id.as_ref().map_or(0, |v| v.value.len())
        + config.execution_env.as_ref().map_or(0, |v| v.value.len());
    if supplied > SUPPLIED_BYTES_MAX {
        return Err(PythonReason::UserAgentSetting);
    }
    config.endpoint_override = crate::endpoint_config::endpoint_configured(
        inputs.env,
        inputs.files,
        inputs.service,
        inputs.globals.endpoint_url.as_deref(),
        inputs.globals.profile.as_deref(),
    );
    config.agentic_callers = agentic_caller_features(|name| inputs.env.var_os(name));
    Ok(())
}
