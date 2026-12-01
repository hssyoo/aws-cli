//! The command roots, assembled once per invocation: the only place that
//! lists them.
use awscli_argparse::unpack;
use cli_core::{EnvMap, SnapshotEnv};
use command::models::ModelSource;
use command::{Entry, Registry};
use s3::entry::{Host, S3Commands};
use service_command::{ServiceSource, WaitCommands};
use std::collections::HashMap;
use std::ffi::OsString;
use std::rc::Rc;

/// What builds the credential services of both command stacks.
type Factory = s3::credentials::Factory<SnapshotEnv>;

/// The model source over the embedded payload and the search path the
/// process's `AWS_DATA_PATH` and home name, its credential chains walking
/// with the services `services` builds. A payload without the
/// customization patterns (a system build's), or a search path native
/// cannot expand as Python does, gives none: every model command is then
/// Python's.
pub fn source(env: &SnapshotEnv, services: Factory) -> Option<ServiceSource<'static>> {
    let payload = pyload::embedded();
    let view = pyload::View::new(payload).ok()?;
    let edits = service_command::coverage::table_edits();
    let models =
        ModelSource::from_payload(view, env.var_os("AWS_DATA_PATH"), &expander(env), &edits)
            .ok()?;
    Some(
        ServiceSource::new(
            models,
            &customizations::TABLE,
            cli_core::client_config::embedded_ca_bundle(payload),
            cli_core::client_config::user_agent::NATIVE_VERSIONS,
        )
        .with_services(services)
        .with_transport(crate::transport::transport),
    )
}

/// `os.path.expanduser(os.path.expandvars(path))` over the process's
/// environment, which the CLI's model search path expands
/// (`SearchSource::for_cli`); `None` where native cannot match Python.
fn expander(env: &SnapshotEnv) -> impl Fn(&[u8]) -> Option<Vec<u8>> + use<> {
    let mut variables: HashMap<String, OsString> = env
        .names()
        .into_iter()
        .filter_map(|name| Some((name.to_owned(), env.var_os(name)?.to_owned())))
        .collect();
    // posixpath.expanduser reads the password database when HOME is unset;
    // ntpath's reads USERPROFILE and never HOME.
    if cfg!(unix)
        && !variables.contains_key("HOME")
        && let Some(home) = cli_core::shared_config::home_directory(env)
    {
        variables.insert("HOME".to_owned(), home.into_os_string());
    }
    move |path: &[u8]| unpack::expand_user(&unpack::expand_vars(path, &variables)?, &variables)
}

/// The `s3` commands, over the process: the payload, the model search
/// path the process's `AWS_DATA_PATH` and home name, the credential
/// services `services` builds for both command stacks, the CRT's platform probe and its
/// process lock.
pub fn s3_commands(payload: &'static [u8], env: &SnapshotEnv, services: Factory) -> S3Commands {
    S3Commands::new(Host {
        payload,
        models: s3::entry::search_path(payload, env.var_os("AWS_DATA_PATH"), &expander(env)),
        services,
        probe: Rc::new(crt::runtime::platform),
        acquire_process_lock: Rc::new(crt::process_lock::acquire),
    })
}

/// The hand-written commands overlaid on the roots: the `s3` commands,
/// and each service's `wait`, when there is a model source.
pub fn entries<'s>(
    s3: &'s S3Commands,
    wait: Option<&'s WaitCommands<'s, 'static>>,
) -> Vec<&'s dyn Entry> {
    let wait = wait.map(|wait| wait as &dyn Entry);
    std::iter::once(s3 as &dyn Entry).chain(wait).collect()
}

/// The model source's tables and binder, when there is one, and the
/// `entries` over them.
pub fn registry<'s>(
    source: Option<&'s ServiceSource<'static>>,
    entries: &'s [&'s dyn Entry],
) -> Registry<'s> {
    match source {
        Some(source) => Registry::new(Some(source.models()))
            .with_binder(source)
            .with_entries(entries),
        None => Registry::new(None).without_models().with_entries(entries),
    }
}
