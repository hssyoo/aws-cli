use super::*;
use crate::{Profile, Services, default_resolver};
use cli_core::SnapshotEnv;
use cli_core::command::CredentialSource;
use std::collections::{BTreeMap, BTreeSet};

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

/// The ids each provider class of botocore's credentials.py registers by
/// literal (`register_feature_id('…')`), by `METHOD`, as their `m/` codes
/// (useragent.py `_USERAGENT_FEATURE_MAPPINGS`). `None` for a class that
/// registers a computed set (`register_feature_ids`), which no literal
/// parse can check: a native port of one fails until its test is written.
fn botocore_feature_codes() -> std::io::Result<BTreeMap<String, Option<BTreeSet<String>>>> {
    let root =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../aws-cli/awscli/botocore");
    let mapping = std::fs::read_to_string(root.join("useragent.py"))?;
    let code = |name: &str| {
        let key = format!("'{name}': '");
        mapping.lines().find_map(|line| {
            let rest = line.trim().strip_prefix(&key)?;
            Some(rest.split('\'').next()?.to_owned())
        })
    };
    let source = std::fs::read_to_string(root.join("credentials.py"))?;
    let mut found = BTreeMap::new();
    for class in source.split("\nclass ").skip(1) {
        let Some(method) = class.lines().find_map(|line| {
            let rest = line.trim().strip_prefix("METHOD = '")?;
            rest.strip_suffix('\'')
        }) else {
            continue;
        };
        let codes = class
            .split("register_feature_id('")
            .skip(1)
            .filter_map(|rest| code(rest.split('\'').next()?))
            .collect();
        let computed = class.contains("register_feature_ids(");
        found.insert(method.to_owned(), (!computed).then_some(codes));
    }
    Ok(found)
}

/// The table with the provider whose `METHOD` is `method` edited.
fn edited(method: &str, edit: impl Fn(&mut ProviderInfo)) -> Vec<ProviderInfo> {
    let mut table = PROVIDERS.to_vec();
    table
        .iter_mut()
        .filter(|info| info.method == method)
        .for_each(edit);
    table
}

/// The first native provider whose declared ids are not those its
/// botocore class registers.
fn feature_mismatch(
    table: &[ProviderInfo],
    botocore: &BTreeMap<String, Option<BTreeSet<String>>>,
) -> Option<&'static str> {
    table.iter().filter(|info| info.native).find_map(|info| {
        let declared: BTreeSet<_> = info.features.iter().map(|f| f.code().to_owned()).collect();
        (botocore.get(info.method) != Some(&Some(declared))).then_some(info.method)
    })
}

/// Each native provider declares exactly the feature ids its botocore
/// class registers when it answers; a provider ported without them, or
/// with another's, fails here.
#[test]
fn each_native_provider_declares_the_feature_ids_botocore_registers() -> std::io::Result<()> {
    let botocore = botocore_feature_codes()?;
    assert_eq!(
        botocore
            .get("iam-role")
            .cloned()
            .flatten()
            .map(|codes| codes.len()),
        Some(1),
        "the parse finds InstanceMetadataProvider's id"
    );
    assert_eq!(feature_mismatch(PROVIDERS, &botocore), None);
    for (method, features) in [
        ("iam-role", &[][..]),
        ("container-role", &[]),
        ("env", &[Feature::CredentialsImds]),
    ] {
        let ported = edited(method, |info| info.features = features);
        assert_eq!(feature_mismatch(&ported, &botocore), Some(method));
    }
    let ported = edited("boto-config", |info| info.native = true);
    assert_eq!(feature_mismatch(&ported, &botocore), Some("boto-config"));
    // assume-role registers a computed set: no declaration passes for it.
    assert_eq!(botocore.get("assume-role"), Some(&None));
    let ported = edited("assume-role", |info| {
        info.native = true;
        info.features = &[Feature::CredentialsProfile];
    });
    assert_eq!(feature_mismatch(&ported, &botocore), Some("assume-role"));
    // A METHOD botocore lacks has nothing to match.
    let ported = edited("env", |info| info.method = "renamed");
    assert_eq!(feature_mismatch(&ported, &botocore), Some("renamed"));
    Ok(())
}

/// Each provider's ids, one row per provider: a provider this crate lacks
/// declares none.
#[test]
fn each_provider_s_feature_codes() {
    let rows = [
        ("env", &["g"][..]),
        ("assume-role", &[]),
        ("assume-role-with-web-identity", &[]),
        ("sso", &[]),
        ("shared-credentials-file", &["n"]),
        ("login", &[]),
        ("custom-process", &["v", "w"]),
        ("config-file", &["n"]),
        ("ec2-credentials-file", &[]),
        ("boto-config", &[]),
        ("container-role", &["z"]),
        ("iam-role", &["0"]),
    ];
    let listed: Vec<_> = rows.iter().map(|(method, _)| *method).collect();
    let table: Vec<_> = PROVIDERS.iter().map(|info| info.method).collect();
    assert_eq!(listed, table, "a row per provider, in the table's order");
    for (method, codes) in rows {
        let declared: Vec<_> = features(method).iter().map(|f| f.code()).collect();
        assert_eq!(declared, codes, "{method}");
        assert_eq!(
            provider(method).map(|info| info.features),
            Some(features(method))
        );
    }
    assert!(features("nonexistent").is_empty());
}
