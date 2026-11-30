use super::*;
use crate::{Profile, Services, default_resolver};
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
    let files = crate::tests::files("", "");
    let services = Services::offline();
    let walked = |profile| {
        default_resolver(&env, &files, profile, &services)
            .map(|resolver| resolver.methods().collect::<Vec<_>>())
            .map_err(|error| error.to_string())
    };
    assert_eq!(walked(Profile::Ambient("default")), Ok(native_methods()));
    let mut explicit = native_methods();
    explicit.retain(|method| *method != "env");
    assert_eq!(walked(Profile::Explicit("work")), Ok(explicit));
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

/// Each native provider names the feature ids botocore's registers, and
/// only the instance metadata provider, whose `CREDENTIALS_IMDS` native
/// leaves out, names none; a provider native lacks names none.
#[test]
fn each_native_provider_states_its_feature_ids() {
    for info in PROVIDERS {
        let none = !info.native || info.method == "iam-role";
        assert_eq!(info.features.is_empty(), none, "{}", info.method);
        assert_eq!(credential_features(info.method), info.features);
    }
    assert_eq!(
        credential_features("custom-process"),
        [
            Feature::CredentialsProfileProcess,
            Feature::CredentialsProcess
        ]
    );
    assert_eq!(
        credential_features("config-file"),
        [Feature::CredentialsProfile]
    );
    assert!(credential_features("nonexistent").is_empty());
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
    // A variant added to the prediction fails to compile here until it is
    // listed above.
    let listed = |source: CredentialSource| match source {
        CredentialSource::Environment
        | CredentialSource::SharedProfile
        | CredentialSource::Process
        | CredentialSource::Container
        | CredentialSource::DefaultChain => (),
    };
    variants.into_iter().for_each(listed);
    let predicted: Vec<_> = variants.iter().map(|source| source.method()).collect();
    assert_eq!(prediction_mismatch(&predicted, PROVIDERS), None);
}

/// Why the predicted providers' methods are not the native providers'
/// (`config-file` named by `shared-credentials-file`), if they are not.
fn prediction_mismatch(predicted: &[&str], providers: &[ProviderInfo]) -> Option<String> {
    let predicted: BTreeSet<_> = predicted.iter().copied().collect();
    let native: BTreeSet<_> = providers
        .iter()
        .filter(|info| info.native && info.method != "config-file")
        .map(|info| info.method)
        .collect();
    (predicted != native).then(|| format!("predicted {predicted:?}, native {native:?}"))
}

/// The prediction check attacked: a predicted provider the chain lacks, a
/// native provider never predicted, and a provider ported in the table but
/// not in the prediction are each caught.
#[test]
fn a_prediction_out_of_step_with_the_table_is_caught() {
    let predicted = [
        "env",
        "shared-credentials-file",
        "custom-process",
        "container-role",
        "iam-role",
    ];
    assert_eq!(prediction_mismatch(&predicted, PROVIDERS), None);
    let missing = [
        "assume-role",
        "env",
        "shared-credentials-file",
        "custom-process",
        "container-role",
        "iam-role",
    ];
    assert!(prediction_mismatch(&missing, PROVIDERS).is_some());
    assert!(prediction_mismatch(&predicted[1..], PROVIDERS).is_some());
    let mut ported = PROVIDERS.to_vec();
    for info in &mut ported {
        if info.method == "login" {
            info.native = true;
        }
    }
    assert!(prediction_mismatch(&predicted, &ported).is_some());
}
