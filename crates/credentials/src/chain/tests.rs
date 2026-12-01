use super::*;
use crate::{Profile, Services, default_resolver};
use ::process::SnapshotEnv;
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

/// Why a provider's refused names are out of step with it, if they are: a
/// refused name must be one of the provider's own keys or variables, and
/// only a native provider lists any, a missing one refusing them all.
fn refused_mismatch(providers: &[ProviderInfo]) -> Option<String> {
    providers.iter().find_map(|info| {
        let stray = info
            .refused
            .iter()
            .find(|name| !info.profile_keys.contains(name) && !info.variables.contains(name));
        if let Some(name) = stray {
            return Some(format!(
                "{} refuses {name}, which it does not read",
                info.method
            ));
        }
        (!info.native && !info.refused.is_empty())
            .then(|| format!("{} is missing and lists refused names", info.method))
    })
}

/// A native provider reads natively every name it does not refuse; a
/// missing one reads none.
#[test]
fn each_provider_s_refused_names_are_its_own() {
    assert_eq!(refused_mismatch(PROVIDERS), None);
    let partial = edited("assume-role", |info| {
        info.native = true;
        info.refused = &["mfa_serial"];
    });
    assert_eq!(refused_mismatch(&partial), None);
    let assume_role = partial.iter().find(|info| info.method == "assume-role");
    assert_eq!(
        assume_role.map(|info| info.reads_natively("role_arn")),
        Some(true)
    );
    assert_eq!(
        assume_role.map(|info| info.reads_natively("mfa_serial")),
        Some(false)
    );
    let reads = |method, name| provider(method).map(|info| info.reads_natively(name));
    assert_eq!(reads("sso", "sso_region"), Some(false));
    assert_eq!(reads("env", "AWS_ACCESS_KEY_ID"), Some(true));
    for (name, table) in [
        ("stray", edited("env", |info| info.refused = &["role_arn"])),
        (
            "missing",
            edited("sso", |info| info.refused = &["sso_region"]),
        ),
    ] {
        assert!(refused_mismatch(&table).is_some(), "{name} was not caught");
    }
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
