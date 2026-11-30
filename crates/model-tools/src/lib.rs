//! Tooling over the model-derived command tables: the tables as JSON for
//! `check-argparse --derived` ([`dump`]), and the eligibility census
//! ([`eligibility`]). Never part of the product.
#![forbid(unsafe_code)]
use awscli_argparse::unpack::{expand_user, expand_vars};
use command::models::ModelSource;
use service_command::ServiceSource;
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::PathBuf;

pub mod dump;
pub mod eligibility;
pub mod verdicts;

pub type Error = Box<dyn std::error::Error>;

/// Runs `visit` over the model source the CLI builds: the payload under
/// `AWS_NATIVE_FALLBACK_PREFIX`, the search path of `data_path` (the
/// caller's `AWS_DATA_PATH`, or none) and the home directory `home`, with
/// the CLI's table edits.
pub fn with_source<T>(
    home: OsString,
    data_path: Option<OsString>,
    visit: impl FnOnce(&ModelSource<'_>) -> T,
) -> Result<T, Error> {
    with_service_source(home, data_path, |source| visit(source.models()))
}

/// [`with_source`], as the service source the CLI's registry holds over it,
/// with the client's customizations, so a registry built here has the
/// CLI's `wait` entries.
pub fn with_service_source<T>(
    home: OsString,
    data_path: Option<OsString>,
    visit: impl FnOnce(&ServiceSource<'_>) -> T,
) -> Result<T, Error> {
    let prefix = std::env::var_os("AWS_NATIVE_FALLBACK_PREFIX")
        .ok_or("AWS_NATIVE_FALLBACK_PREFIX must name the fallback payload prefix")?;
    let bytes = std::fs::read(PathBuf::from(prefix).join("awscli-v2.blob"))?;
    let view = pyload::View::new(&bytes)?;
    let mut env: HashMap<String, OsString> = std::env::vars_os()
        .filter_map(|(name, value)| Some((name.into_string().ok()?, value)))
        .collect();
    env.insert("HOME".to_owned(), home);
    let expand = |path: &[u8]| expand_user(&expand_vars(path, &env)?, &env);
    let edits = service_command::coverage::table_edits();
    let models = ModelSource::from_payload(view, data_path.as_deref(), &expand, &edits)?;
    let source = ServiceSource::new(
        models,
        &customizations::TABLE,
        None,
        cli_core::client_config::user_agent::NATIVE_VERSIONS,
    );
    Ok(visit(&source))
}
