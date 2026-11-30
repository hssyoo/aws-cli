//! The built payload's models, with the repository's fake models on
//! `AWS_DATA_PATH`, and parses over a registry that holds them.
#![expect(
    clippy::panic,
    reason = "a test without its payload or fixtures must fail"
)]
use awscli_argparse::{Options, ParseResult, unpack};
use client::runtime_plugin::Customization;
use command::Registry;
use command::models::ModelSource;
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::PathBuf;

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// The fallback payload the product embeds, as `cargo xtask` provides it.
pub fn payload() -> Result<Vec<u8>> {
    let prefix = std::env::var_os("AWS_NATIVE_FALLBACK_PREFIX")
        .ok_or("AWS_NATIVE_FALLBACK_PREFIX must name the fallback payload prefix")?;
    Ok(std::fs::read(PathBuf::from(prefix).join("awscli-v2.blob"))?)
}

fn fake_models() -> OsString {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/models")
        .into_os_string()
}

fn expand(path: &[u8]) -> Option<Vec<u8>> {
    let env = HashMap::from([("HOME".to_owned(), OsString::from("/nonexistent"))]);
    let vars = unpack::expand_vars(path, &env)?;
    unpack::expand_user(&vars, &env)
}

/// `check` of the model source over the payload and the fake models.
pub fn with_models<T>(check: impl FnOnce(ModelSource<'_>) -> T) -> Result<T> {
    let bytes = payload()?;
    let view = pyload::View::new(&bytes)?;
    let data_path = fake_models();
    let edits = crate::coverage::table_edits();
    let source = ModelSource::from_payload(view, Some(&data_path), &expand, &edits)?;
    Ok(check(source))
}

/// `argv` parsed and unpacked over a registry holding `models`, as the
/// router completes a model operation's parse.
pub fn parsed<'s>(source: &'s crate::ServiceSource<'s>, argv: &[&str]) -> ParseResult<'s> {
    let registry: &'s Registry<'s> = Box::leak(Box::new(
        Registry::new(&[], Some(source.models())).with_binder(source),
    ));
    let argv: Vec<String> = argv.iter().map(|arg| (*arg).to_owned()).collect();
    let mut result = awscli_argparse::parse(&argv, &Options::default(), &registry.tables());
    let variables = HashMap::new();
    let completed = awscli_argparse::complete(
        &mut result,
        &unpack::Environment {
            directory: std::path::Path::new(env!("CARGO_MANIFEST_DIR")),
            variables: &variables,
            files: &unpack::FsParamfiles,
            preferred_encoding: unpack::PreferredEncoding::Locale,
        },
    );
    if completed || result.outcome != awscli_argparse::chain::Outcome::Parsed {
        panic!("{argv:?} did not complete: {:?}", result.outcome);
    }
    result
}

/// A customization in every scope that replaces every botocore handler
/// the matcher finds for `[command, operation]`: the client's side of
/// coverage, settled, so a test sees only the CLI's.
pub fn replacing_all(
    models: &ModelSource<'_>,
    command: &str,
    operation: &str,
) -> &'static [&'static Customization] {
    let names: Vec<(&'static str, client::hooks::Basis)> = models
        .matches(command, operation)
        .unwrap_or_else(|| panic!("{command} {operation}"))
        .into_iter()
        .filter(|found| found.kind != command::patterns::MatchKind::Registry)
        .map(|found| {
            let name: &'static str = Box::leak(found.name.into_boxed_str());
            let basis = client::hooks::Basis::Implemented {
                at: "service_command::testing::replacing_all",
            };
            (name, basis)
        })
        .collect();
    let customization = Box::leak(Box::new(Customization {
        id: "test",
        scope: client::hooks::Scope::ALL,
        setting_defaults: &[],
        builtins: &[],
        interceptors: &[],
        retry_classifiers: &[],
        long_polling: false,
        replaces: Box::leak(names.into_boxed_slice()),
    }));
    Box::leak(Box::new([&*customization]))
}

/// The registry's source over `models`, trusting the platform's roots.
pub fn source<'a>(
    models: ModelSource<'a>,
    customizations: &'static [&'static Customization],
) -> crate::ServiceSource<'a> {
    let versions = botocore_runtime::user_agent::Versions {
        cli: "2.0.0",
        crt: "0.0.0",
        rust: "1.96.0",
    };
    crate::ServiceSource::new(models, customizations, None, versions)
}

/// The shared files of `config` and `alias` text; an empty text is no file.
pub fn files(config: &str, alias: &str) -> awscli_config::ParsedFiles {
    fn contents<'a>(source: &'a str, text: &'a str) -> Option<awscli_config::Contents<'a>> {
        (!text.is_empty()).then_some(awscli_config::Contents {
            source,
            bytes: text.as_bytes(),
        })
    }
    awscli_config::ParsedFiles::parse(awscli_config::Inputs {
        config: contents("config", config),
        aliases: contents("alias", alias),
        credentials: None,
    })
}

/// `env` with a region and a refused loopback endpoint, as [`route`]
/// routes with it, so nothing built from it can reach a real endpoint.
pub fn environment(env: &[(&str, &str)]) -> cli_core::SnapshotEnv {
    cli_core::SnapshotEnv::from_pairs(env.iter().copied().chain([
        ("AWS_DEFAULT_REGION", "us-east-1"),
        ("AWS_ENDPOINT_URL", "http://127.0.0.1:9"),
    ]))
}

/// The router's verdict for `argv` over the fake models, their `wait`
/// commands and the client's real customizations, with `env` (and a region, and a refused loopback
/// endpoint) and `files`. Nothing is sent.
pub fn route(
    argv: &[&str],
    env: &[(&str, &str)],
    files: &awscli_config::ParsedFiles,
) -> Result<cli_router::Verdict> {
    with_models(|models| {
        let service = source(models, &customizations::TABLE);
        let wait = crate::WaitCommands::new(&service);
        let entries: [&dyn command::Entry; 1] = [&wait];
        let registry = Registry::new(&[], Some(service.models()))
            .with_binder(&service)
            .with_entries(&entries);
        let argv: Vec<String> = argv.iter().map(|arg| (*arg).to_owned()).collect();
        let mut parsed = awscli_argparse::parse(&argv, &Options::default(), &registry.tables());
        let env = environment(env);
        let variables = HashMap::new();
        let unpack = unpack::Environment {
            directory: std::path::Path::new(env!("CARGO_MANIFEST_DIR")),
            variables: &variables,
            files: &unpack::FsParamfiles,
            preferred_encoding: unpack::PreferredEncoding::Locale,
        };
        let configuration = cli_router::Configuration {
            env: &env,
            shared_files: files,
            boto_config_credentials: false,
            embedded_trust: true,
            registry: &registry,
        };
        cli_router::route(&mut parsed, &unpack, &configuration)
    })
}
