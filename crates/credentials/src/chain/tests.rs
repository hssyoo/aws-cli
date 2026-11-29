use super::*;
use crate::{ContainerFetch, Profile, RoleFetcher, default_resolver};
use awscli_config::ParsedFiles;
use cli_core::SnapshotEnv;
use cli_core::command::CredentialSource;
use std::collections::BTreeSet;

fn native_methods() -> Vec<&'static str> {
    PROVIDERS
        .iter()
        .filter(|info| info.native)
        .map(|info| info.method)
        .collect()
}

/// The chain this crate builds is the table's native providers, in the
/// table's order; `--profile` drops the environment's, as botocore does.
#[test]
fn the_default_chain_is_the_tables_native_providers_in_order() {
    let env = SnapshotEnv::default();
    let files = ParsedFiles::default();
    let walked = |profile| {
        default_resolver(
            &env,
            &files,
            profile,
            ContainerFetch::new(|_| Ok(None)),
            RoleFetcher::new(|| Ok(None)),
        )
        .methods()
        .collect::<Vec<_>>()
    };
    assert_eq!(walked(Profile::Ambient("default")), native_methods());
    let mut explicit = native_methods();
    explicit.retain(|method| *method != "env");
    assert_eq!(walked(Profile::Explicit("work")), explicit);
}

/// Every method in the table is botocore's, once.
#[test]
fn each_method_is_listed_once() {
    let methods: BTreeSet<_> = PROVIDERS.iter().map(|info| info.method).collect();
    assert_eq!(methods.len(), PROVIDERS.len());
    assert_eq!(
        provider("iam-role").map(|info| info.remote),
        Some(true),
        "the instance metadata provider asks a service"
    );
    assert_eq!(provider("nonexistent"), None);
}

/// The variables the chain copies for its refreshes are the native
/// providers' own, every one of them.
#[test]
fn the_chains_variables_are_the_native_providers() {
    let table: BTreeSet<_> = PROVIDERS
        .iter()
        .filter(|info| info.native)
        .flat_map(|info| info.variables.iter().copied())
        .collect();
    assert_eq!(crate::variables().collect::<BTreeSet<_>>(), table);
}

/// The provider `cli_core` predicts before the walk is always a native
/// one, and every native provider can be predicted. `config-file` is
/// named by `shared-credentials-file`, whose feature id it registers.
#[test]
fn the_predicted_provider_is_a_native_provider_and_each_is_predicted() {
    let variants = [
        CredentialSource::Environment,
        CredentialSource::SharedProfile,
        CredentialSource::Process,
        CredentialSource::Container,
        CredentialSource::DefaultChain,
    ];
    let predicted: BTreeSet<_> = variants.iter().map(|source| source.method()).collect();
    let native: BTreeSet<_> = native_methods()
        .into_iter()
        .filter(|method| *method != "config-file")
        .collect();
    assert_eq!(predicted, native);
}
