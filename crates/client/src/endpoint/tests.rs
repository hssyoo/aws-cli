use super::*;
use crate::error::CallError;
use model::shapes::Model;
use model::source::DirSource;
use model::value::{Map, Value};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

/// A FIPS pseudo-region (`botocore_runtime::region::normalize_fips_region`)
/// turns FIPS on.
#[test]
fn fips_pseudo_regions_turn_fips_on() {
    let config = EndpointConfig::new(&EndpointInputs {
        region: Some("fips-us-east-1"),
        use_fips: Some(false),
        ..EndpointInputs::default()
    });
    assert_eq!(config.region(), Some("us-east-1"));
    assert!(config.use_fips());
}

/// `compute_endpoint_resolver_builtin_defaults`: FIPS and dual-stack are
/// off with a configured endpoint, which is `SDK::Endpoint`; account ids
/// route as `preferred` unless the client does not sign.
#[test]
fn builtins_follow_botocore_s_defaults() {
    let config = EndpointConfig::new(&EndpointInputs {
        region: Some("us-west-2"),
        use_fips: Some(true),
        use_dual_stack: Some(true),
        endpoint_url: Some("http://localhost:4566"),
        signing: true,
    });
    assert!(!config.use_fips() && !config.use_dual_stack());
    assert_eq!(config.endpoint_url(), Some("http://localhost:4566"));
    assert_eq!(config.account_id_endpoint_mode(), "preferred");
    let unsigned = EndpointConfig::new(&EndpointInputs {
        region: Some("us-west-2"),
        signing: false,
        ..EndpointInputs::default()
    });
    assert_eq!(unsigned.account_id_endpoint_mode(), "disabled");
}

/// A rule set whose parameters come from each of the sources botocore
/// reads, in its order: static context, an input member's context
/// parameter, then built-ins; an unset one is left out.
const RULES: &str = r#"{
    "version": "1.0",
    "parameters": {
        "Region": {"type": "String", "builtIn": "AWS::Region", "required": false},
        "UseFIPS": {"type": "Boolean", "builtIn": "AWS::UseFIPS", "required": true,
            "default": false},
        "Endpoint": {"type": "String", "builtIn": "SDK::Endpoint", "required": false},
        "Static": {"type": "Boolean", "required": false},
        "TableName": {"type": "String", "required": false},
        "Other": {"type": "String", "builtIn": "AWS::Other::Thing", "required": false},
        "AccountId": {"type": "String", "builtIn": "AWS::Auth::AccountId", "required": false},
        "AccountIdEndpointMode": {"type": "String",
            "builtIn": "AWS::Auth::AccountIdEndpointMode", "required": false}
    },
    "rules": [{"conditions": [], "endpoint": {"url": "https://example.com"}, "type": "endpoint"}]
}"#;

const SERVICE: &str = r#"{
    "metadata": {"protocol": "json", "endpointPrefix": "zjson"},
    "operations": {
        "Get": {"name": "Get", "http": {"method": "POST", "requestUri": "/"},
            "input": {"shape": "GetInput"},
            "staticContextParams": {"Static": {"value": true}}},
        "Find": {"name": "Find", "http": {"method": "POST", "requestUri": "/"},
            "operationContextParams": {"Names": {"path": "Items[*].Name"}}}
    },
    "shapes": {
        "GetInput": {"type": "structure", "members": {
            "Table": {"shape": "S", "contextParam": {"name": "TableName"}}}},
        "S": {"type": "string"}
    }
}"#;

fn fixture() -> TestResult<(Model, EndpointData)> {
    let model = Model::from_json(SERVICE.as_bytes())?;
    let data = EndpointData::from_documents(RULES.as_bytes().to_vec(), b"{}".to_vec(), None)?;
    Ok((model, data))
}

#[test]
fn parameters_come_from_each_source_in_rule_set_order() -> TestResult {
    let (model, data) = fixture()?;
    let operation = model.schema().service().operation("Get").ok_or("Get")?;
    let mut input = Map::new();
    input.insert("Table".into(), Value::String("orders".into()));
    let config = EndpointConfig::new(&EndpointInputs {
        region: Some("eu-west-1"),
        signing: true,
        ..EndpointInputs::default()
    });
    let builtins = config.builtins(&data)?;
    let params = provider_params(
        &data,
        operation,
        &Value::Map(input),
        &builtins,
        Some("123456789012"),
    );
    let named: Vec<(&str, &ParamValue)> = params.iter().collect();
    let string = |text: &str| ParamValue::String(text.into());
    assert_eq!(
        named,
        [
            ("Region", &string("eu-west-1")),
            ("UseFIPS", &ParamValue::Boolean(false)),
            ("Static", &ParamValue::Boolean(true)),
            ("TableName", &string("orders")),
            ("AccountId", &string("123456789012")),
            ("AccountIdEndpointMode", &string("preferred")),
        ]
    );
    Ok(())
}

/// A built-in the rule set requires without a default, which core does not
/// supply, is missing unless a customization in scope for the service names
/// it among those it sets.
#[test]
fn a_required_built_in_needs_core_or_a_customization() -> TestResult {
    let (_, data) = fixture()?;
    assert_eq!(missing_builtin(&data, "zjson", &[]), None);
    let required = RULES.replace(
        r#""Other": {"type": "String", "builtIn": "AWS::Other::Thing", "required": false}"#,
        r#""Other": {"type": "String", "builtIn": "AWS::Other::Thing", "required": true}"#,
    );
    let data = EndpointData::from_documents(required.into_bytes(), b"{}".to_vec(), None)?;
    assert_eq!(
        missing_builtin(&data, "zjson", &[]),
        Some("AWS::Other::Thing".to_owned())
    );
    static SUPPLIER: crate::runtime_plugin::Customization = crate::runtime_plugin::Customization {
        id: "supplier",
        scope: crate::hooks::Scope::service("zjson"),
        setting_defaults: &[],
        builtins: &["AWS::Other::Thing"],
        interceptors: &[],
        retry_classifiers: &[],
        long_polling: false,
        replaces: &[],
    };
    assert_eq!(missing_builtin(&data, "zjson", &[&SUPPLIER]), None);
    assert_eq!(
        missing_builtin(&data, "zquery", &[&SUPPLIER]),
        Some("AWS::Other::Thing".to_owned())
    );
    Ok(())
}

/// Core supplies the constants botocore gives every client
/// (`compute_endpoint_resolver_builtin_defaults`), the STS and S3 global
/// endpoint switches off among them.
#[test]
fn core_supplies_botocore_s_constant_built_ins() -> TestResult {
    let (_, data) = fixture()?;
    let config = EndpointConfig::new(&EndpointInputs {
        region: Some("us-east-1"),
        signing: true,
        ..EndpointInputs::default()
    });
    let builtins = config.builtins(&data)?;
    for name in ["AWS::STS::UseGlobalEndpoint", "AWS::S3::UseGlobalEndpoint"] {
        assert_eq!(
            builtins.get(name),
            Some(&ParamValue::Boolean(false)),
            "{name}"
        );
    }
    assert_eq!(builtins.get("AWS::Auth::AccountId"), None);
    Ok(())
}

/// With no region, botocore's legacy resolver raises `NoRegionError` unless
/// the service has a partition endpoint, which is then the client's region,
/// unless an endpoint is given.
#[test]
fn no_region_needs_a_partition_endpoint() -> TestResult {
    let endpoints = |service: &str| {
        format!(
            r#"{{"partitions": [{{"partition": "aws", "services": {{
                "{service}": {{"partitionEndpoint": "aws-global", "endpoints": {{}}}}}}}}]}}"#
        )
    };
    let config = EndpointConfig::new(&EndpointInputs::default());
    let global = EndpointData::from_documents(
        RULES.as_bytes().to_vec(),
        b"{}".to_vec(),
        Some((endpoints("zjson").as_bytes(), "zjson")),
    )?;
    assert_eq!(
        config.builtins(&global)?.get("AWS::Region"),
        Some(&ParamValue::String("aws-global".into()))
    );
    let with_endpoint = EndpointConfig::new(&EndpointInputs {
        endpoint_url: Some("http://localhost:4566"),
        ..EndpointInputs::default()
    });
    assert_eq!(with_endpoint.builtins(&global)?.get("AWS::Region"), None);
    let regional = EndpointData::from_documents(
        RULES.as_bytes().to_vec(),
        b"{}".to_vec(),
        Some((endpoints("other").as_bytes(), "zjson")),
    )?;
    assert!(matches!(
        config.builtins(&regional),
        Err(CallError::NoRegion)
    ));
    Ok(())
}

/// One case of the parity table: an operation of a service, resolved with
/// these settings.
fn case(
    service: &str,
    operation: &str,
    region: Option<&str>,
    fips: Option<bool>,
    dualstack: Option<bool>,
    endpoint_url: Option<&str>,
) -> Value {
    let mut map = Map::new();
    let text = |value: Option<&str>| value.map_or(Value::Null, |v| Value::String(v.into()));
    let flag = |value: Option<bool>| value.map_or(Value::Null, Value::Bool);
    map.insert("service".into(), Value::String(service.into()));
    map.insert("operation".into(), Value::String(operation.into()));
    map.insert("region".into(), text(region));
    map.insert("fips".into(), flag(fips));
    map.insert("dualstack".into(), flag(dualstack));
    map.insert("endpoint_url".into(), text(endpoint_url));
    Value::Map(map)
}

fn cases() -> Vec<Value> {
    let sts = |region, fips, dualstack, url| {
        case("sts", "GetCallerIdentity", region, fips, dualstack, url)
    };
    let ddb = |region, fips, url| case("dynamodb", "ListTables", region, fips, None, url);
    let iam = |region, fips| case("iam", "ListUsers", region, fips, None, None);
    let mut cases = Vec::new();
    for region in [
        "us-east-1",
        "us-west-2",
        "eu-west-1",
        "cn-north-1",
        "us-gov-west-1",
        "aws-global",
        "fips-us-east-1",
        "us-east-1-fips",
        "us-east-9",
        "mars-1",
        "us-iso-east-1",
        "eu-isoe-west-1",
    ] {
        cases.push(sts(Some(region), None, None, None));
    }
    cases.extend([
        sts(None, None, None, None),
        sts(Some("us-west-2"), Some(true), None, None),
        sts(Some("us-west-2"), None, Some(true), None),
        sts(Some("us-west-2"), Some(true), Some(true), None),
        sts(Some("cn-north-1"), None, Some(true), None),
        sts(
            Some("us-west-2"),
            None,
            None,
            Some("https://sts.example.com/base"),
        ),
        sts(
            Some("us-west-2"),
            Some(true),
            None,
            Some("http://localhost:4566"),
        ),
        sts(None, None, None, Some("http://localhost:4566")),
        ddb(Some("us-east-1"), None, None),
        ddb(None, None, None),
        ddb(None, None, Some("http://localhost:8000")),
        ddb(Some("cn-north-1"), None, None),
        ddb(Some("us-gov-west-1"), Some(true), None),
        ddb(Some("fips-us-west-2"), None, None),
        iam(Some("us-west-2"), None),
        iam(None, None),
        iam(Some("aws-global"), None),
        iam(Some("cn-north-1"), None),
        iam(Some("us-gov-west-1"), None),
        iam(Some("us-east-1"), Some(true)),
    ]);
    cases.extend(variant_cases());
    cases.extend(signer_cases());
    cases
}

/// Where the client's signer, not the endpoint, gives the signing region
/// or name (`ClientEndpointBridge.resolve`): a service that is not
/// regionalized (its partition endpoint's `credentialScope`, or its name
/// where it has none), with FIPS, dual-stack and an endpoint URL; a
/// variant's own `credentialScope`; a pseudo-region `endpoints.json`
/// lists; a `credentialScope` that names the service; and regional
/// services, which sign for their region.
fn signer_cases() -> Vec<Value> {
    // A region of "" is none; the flags are FIPS, dual-stack and an endpoint URL.
    let rows = [
        ("health", "DescribeEvents", "us-west-2", ""),
        ("health", "DescribeEvents", "cn-northwest-1", ""),
        ("health", "DescribeEvents", "us-gov-west-1", ""),
        ("health", "DescribeEvents", "us-west-2", "f"),
        ("health", "DescribeEvents", "us-west-2", "u"),
        ("health", "DescribeEvents", "", ""),
        ("health", "DescribeEvents", "us-iso-east-1", ""),
        ("codecatalyst", "ListSpaces", "eu-west-1", ""),
        ("savingsplans", "DescribeSavingsPlans", "ap-east-1", "f"),
        ("shield", "ListProtections", "eu-west-1", "d"),
        ("waf", "ListWebACLs", "eu-west-1", "fd"),
        ("ecr", "DescribeRepositories", "dkr-us-east-1", ""),
        ("support", "DescribeServices", "aws-cn-global", "d"),
        ("importexport", "ListJobs", "us-west-2", ""),
        ("importexport", "ListJobs", "us-west-2", "u"),
        ("sts", "GetCallerIdentity", "aws-global", "f"),
        ("dynamodb", "ListTables", "local", ""),
        (
            "bedrock",
            "ListFoundationModels",
            "bedrock-ap-northeast-1",
            "",
        ),
        ("dynamodb", "ListTables", "eu-west-1", "d"),
    ];
    rows.iter()
        .map(|(service, operation, region, flags)| {
            case(
                service,
                operation,
                Some(*region).filter(|region| !region.is_empty()),
                flags.contains('f').then_some(true),
                flags.contains('d').then_some(true),
                flags.contains('u').then_some("http://localhost:4566"),
            )
        })
        .collect()
}

/// FIPS and dual-stack where `endpoints.json` may have no variant
/// (`EndpointResolver._resolve`'s `EndpointVariantError`): each iso
/// partition, the dual-stack skip of iso and iso-b, a region no partition
/// matches, a service `endpoints.json` lacks, both variants together, and
/// an endpoint URL, which does not stop the check.
fn variant_cases() -> Vec<Value> {
    let both = (Some(true), Some(true));
    let fips = (Some(true), None);
    let dual = (None, Some(true));
    let mut cases = Vec::new();
    for (service, operation) in [
        ("sts", "GetCallerIdentity"),
        ("dynamodb", "ListTables"),
        ("b2bi", "ListCapabilities"),
    ] {
        for (region, (use_fips, dualstack)) in [
            ("us-east-1", both),
            ("eu-isoe-west-1", both),
            ("eu-isoe-west-1", fips),
            ("us-iso-east-1", dual),
            ("us-iso-east-1", fips),
            ("us-isob-east-1", dual),
            ("us-isof-south-1", both),
            ("cn-north-1", fips),
            ("cn-north-1", both),
            ("us-gov-west-1", dual),
            ("eusc-de-east-1", both),
            ("mars-1", fips),
            ("mars-1", dual),
        ] {
            cases.push(case(
                service,
                operation,
                Some(region),
                use_fips,
                dualstack,
                None,
            ));
        }
    }
    cases.extend([
        case(
            "sts",
            "GetCallerIdentity",
            None,
            Some(true),
            Some(true),
            None,
        ),
        case(
            "sts",
            "GetCallerIdentity",
            Some("eu-isoe-west-1"),
            Some(true),
            Some(true),
            Some("http://localhost:4566"),
        ),
        case(
            "sts",
            "GetCallerIdentity",
            Some("fips-eu-isoe-west-1"),
            None,
            None,
            None,
        ),
    ]);
    cases
}

fn repository() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../aws-cli")
}

/// botocore's results for `cases`, from `oracle.py` in the toolchain's
/// CPython.
fn botocore(cases: &[Value]) -> TestResult<Vec<Value>> {
    let prefix = std::env::var_os("AWS_NATIVE_CPYTHON_PREFIX")
        .ok_or("AWS_NATIVE_CPYTHON_PREFIX must name the toolchain CPython")?;
    let oracle = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/endpoint/oracle.py");
    let mut child =
        std::process::Command::new(std::path::PathBuf::from(prefix).join("bin/python3"))
            .arg("-I")
            .arg(oracle)
            .arg(repository().join("awscli").parent().ok_or("parent")?)
            .env_clear()
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()?;
    let input = model::pyjson::dumps(
        &Value::List(cases.to_vec()),
        &model::pyjson::Options::compact(),
        None,
    )?;
    std::io::Write::write_all(&mut child.stdin.take().ok_or("stdin")?, input.as_bytes())?;
    let output = child.wait_with_output()?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned().into());
    }
    match Value::from_json(&output.stdout)? {
        Value::List(results) => Ok(results),
        other => Err(format!("{other:?}").into()),
    }
}

fn field<'a>(case: &'a Value, name: &str) -> Option<&'a Value> {
    match case {
        Value::Map(map) => map.get(name).filter(|value| **value != Value::Null),
        _ => None,
    }
}

fn text<'a>(case: &'a Value, name: &str) -> Option<&'a str> {
    match field(case, name) {
        Some(Value::String(text)) => Some(text),
        _ => None,
    }
}

fn flag(case: &Value, name: &str) -> Option<bool> {
    match field(case, name) {
        Some(Value::Bool(value)) => Some(*value),
        _ => None,
    }
}

/// The native result of `case`, in the oracle's shape.
fn native(case: &Value) -> TestResult<Value> {
    let source = DirSource::new(repository().join("awscli/botocore/data"));
    let service = text(case, "service").ok_or("service")?;
    let model = Model::load(&source, service)?;
    let data = EndpointData::load(&source, service, model.schema().service())?;
    let config = EndpointConfig::new(&EndpointInputs {
        region: text(case, "region"),
        use_fips: flag(case, "fips"),
        use_dual_stack: flag(case, "dualstack"),
        endpoint_url: text(case, "endpoint_url"),
        signing: true,
    });
    let mut result = Map::new();
    let outcome = config
        .check(&data)
        .and_then(|()| config.builtins(&data))
        .and_then(|builtins| {
            let operation = model
                .schema()
                .service()
                .operation(text(case, "operation").unwrap_or_default())
                .ok_or_else(|| CallError::Endpoint("no operation".into()))?;
            let params =
                provider_params(&data, operation, &Value::Map(Map::new()), &builtins, None);
            resolve(&data, &params)
        });
    match outcome {
        Ok(endpoint) => {
            let signing = endpoint.signing_context().map_err(|e| e.to_string())?;
            let opt = |value: Option<String>| value.map_or(Value::Null, Value::String);
            result.insert("url".into(), Value::String(endpoint.url));
            let defaults = config.signer_defaults(&data).map_err(|e| e.to_string())?;
            let schema = model.schema().service();
            let model_name = schema.sigv4_name().or(schema.endpoint_prefix());
            let model_name = model_name.unwrap_or(text(case, "service").unwrap_or_default());
            let region = signing.as_ref().and_then(|s| s.region.clone());
            let name = signing.as_ref().and_then(|s| s.name.clone());
            result.insert(
                "signer_region".into(),
                opt(region.clone().or(defaults.region)),
            );
            result.insert(
                "signer_name".into(),
                opt(Some(
                    name.clone()
                        .or(defaults.name)
                        .unwrap_or(model_name.to_owned()),
                )),
            );
            result.insert("signing_region".into(), opt(region));
            result.insert("signing_name".into(), opt(name));
        }
        Err(error) => {
            let name = match &error {
                CallError::NoRegion => "NoRegionError",
                CallError::Endpoint(text) if text.starts_with("Unable to construct a modeled") => {
                    "EndpointVariantError"
                }
                _ => "EndpointResolutionError",
            };
            result.insert("error".into(), Value::String(name.into()));
            result.insert("message".into(), Value::String(error.to_string()));
        }
    }
    Ok(Value::Map(result))
}

/// Each case resolves to the URL and signing context botocore resolves,
/// or fails with its error and text: sts across partitions, with FIPS,
/// dual-stack, a configured endpoint, a FIPS pseudo-region, `aws-global`,
/// a region `endpoints.json` lacks, one no partition matches, and none;
/// dynamodb with and without a region; iam's global endpoint; and the
/// region and name the request is signed with, the endpoint's else the
/// client signer's ([`signer_cases`]).
#[test]
#[cfg_attr(miri, ignore = "runs CPython and the CRT, which Miri cannot")]
fn endpoints_resolve_as_botocore_resolves_them() -> TestResult {
    let cases = cases();
    let expected = botocore(&cases)?;
    assert_eq!(expected.len(), cases.len());
    for (case, expected) in cases.iter().zip(&expected) {
        assert_eq!(&native(case)?, expected, "{case:?}");
    }
    Ok(())
}

/// `validate_region_name` (`Session.create_client`): the library refuses a
/// region that is no host label, as botocore does, though the router sends
/// such an invocation to Python first.
#[test]
fn a_region_that_is_no_host_label_is_refused() -> TestResult {
    let (_, data) = fixture()?;
    let config = EndpointConfig::new(&EndpointInputs {
        region: Some("bad region!"),
        signing: true,
        ..EndpointInputs::default()
    });
    let refused = config.check(&data).err().map(|error| error.to_string());
    assert_eq!(
        refused.as_deref(),
        Some("Provided region_name 'bad region!' doesn't match a supported format.")
    );
    Ok(())
}

/// `endpoints.json` is read only when a call needs it: no region (its
/// `partitionEndpoint`) or FIPS or dual-stack (the variant check). A call
/// with a region and neither never parses it, so a document that does not
/// parse fails only the calls that need it, and those as unsupported.
#[test]
fn endpoints_json_is_parsed_only_when_needed() -> TestResult {
    let (_, data) = fixture()?;
    let rules = data.rules.clone();
    let partitions = data.partitions.clone();
    let broken = EndpointData::from_documents(rules, partitions, Some((b"{not json", "sts")))?;
    let regional = EndpointConfig::new(&EndpointInputs {
        region: Some("us-west-2"),
        signing: true,
        ..EndpointInputs::default()
    });
    assert!(regional.check(&broken).is_ok());
    assert_eq!(
        regional.client_region(&broken)?,
        Some("us-west-2".to_owned())
    );
    let fips = EndpointConfig::new(&EndpointInputs {
        region: Some("us-west-2"),
        use_fips: Some(true),
        signing: true,
        ..EndpointInputs::default()
    });
    assert!(matches!(
        fips.check(&broken),
        Err(CallError::Unsupported(Unsupported::EndpointData))
    ));
    let none = EndpointConfig::new(&EndpointInputs {
        signing: true,
        ..EndpointInputs::default()
    });
    assert!(matches!(
        none.client_region(&broken),
        Err(CallError::Unsupported(Unsupported::EndpointData))
    ));
    Ok(())
}

/// A resolution that returns endpoint headers is refused: the client does
/// not send them, and sending without them would be a different request.
#[test]
fn an_endpoint_with_headers_is_refused() -> TestResult {
    let rules = r#"{"version": "1.0", "parameters": {
        "Region": {"type": "String", "builtIn": "AWS::Region", "required": false}},
        "rules": [{"conditions": [], "type": "endpoint", "endpoint":
            {"url": "https://zjson.example.com", "headers": {"x-amz-thing": ["on"]}}}]}"#;
    let partitions = r#"{"version": "1.1", "partitions": [{"id": "aws",
        "regionRegex": "^(us|eu)\\-\\w+\\-\\d+$", "regions": {},
        "outputs": {"name": "aws", "dnsSuffix": "example.com", "dualStackDnsSuffix": "example.com",
        "supportsFIPS": true, "supportsDualStack": true, "implicitGlobalRegion": "us-east-1"}}]}"#;
    let data = EndpointData::from_documents(
        rules.as_bytes().to_vec(),
        partitions.as_bytes().to_vec(),
        None,
    )?;
    let mut params = EndpointParams::default();
    params.set("Region", ParamValue::String("us-west-2".into()));
    assert_eq!(
        resolve(&data, &params).err(),
        Some(CallError::Unsupported(Unsupported::EndpointHeaders))
    );
    Ok(())
}

/// Every endpoint rule under `rules`, with whether a condition on the way
/// to it reads `AccountId`.
fn endpoint_rules<'a>(rules: &'a Value, under: bool, out: &mut Vec<(bool, &'a Value)>) {
    let Value::List(rules) = rules else {
        return;
    };
    for rule in rules {
        let conditions = field(rule, "conditions").map(model::pyrepr::py_repr);
        let reads = under || conditions.is_some_and(|text| text.contains("'AccountId'"));
        match text(rule, "type") {
            Some("tree") => {
                endpoint_rules(field(rule, "rules").unwrap_or(&Value::Null), reads, out)
            }
            Some("endpoint") => out.push((reads, rule)),
            _ => {}
        }
    }
}

/// Every shipped rule set, by its path.
fn shipped_rule_sets() -> TestResult<Vec<(std::path::PathBuf, Value)>> {
    let mut found = Vec::new();
    for service in std::fs::read_dir(repository().join("awscli/botocore/data"))? {
        let service = service?.path();
        if !service.is_dir() {
            continue;
        }
        for version in std::fs::read_dir(&service)? {
            let path = version?.path().join("endpoint-rule-set-1.json");
            if let Ok(bytes) = std::fs::read(&path) {
                found.push((path, Value::from_json(&bytes)?));
            }
        }
    }
    Ok(found)
}

/// How many endpoints of `rules` an `AccountId` condition leads to, each
/// checked to carry no headers and to sign with SigV4 or nothing.
fn check_account_endpoints(path: &std::path::Path, rules: &Value) -> TestResult<usize> {
    let mut endpoints = Vec::new();
    endpoint_rules(
        field(rules, "rules").unwrap_or(&Value::Null),
        false,
        &mut endpoints,
    );
    let account = endpoints.iter().filter(|(reads, _)| *reads);
    let mut count = 0;
    for (_, rule) in account {
        let endpoint = field(rule, "endpoint").ok_or("endpoint")?;
        let headers =
            matches!(field(endpoint, "headers"), Some(Value::Map(map)) if !map.is_empty());
        assert!(!headers, "{}", path.display());
        let schemes = field(endpoint, "properties").and_then(|props| field(props, "authSchemes"));
        if let Some(Value::List(schemes)) = schemes {
            let names: Vec<Option<&str>> =
                schemes.iter().map(|scheme| text(scheme, "name")).collect();
            assert!(
                names.iter().all(|name| *name == Some("sigv4")),
                "{}",
                path.display()
            );
        }
        count += 1;
    }
    Ok(count)
}

/// The deferred account id resolves only in `send`, after credentials, where
/// a refusal can no longer send the call to Python. So no shipped rule set
/// may give an account-id endpoint a refusal its other endpoints lack: none
/// carries headers, and each signs with SigV4 or nothing. Prints the
/// rule sets it checked.
#[test]
fn account_id_endpoints_refuse_nothing_more() -> TestResult {
    let account = |def: &Value| text(def, "builtIn") == Some("AWS::Auth::AccountId");
    let mut checked = String::from("account-id endpoints checked:\n");
    for (path, rules) in shipped_rule_sets()? {
        let reads = matches!(field(&rules, "parameters"), Some(Value::Map(parameters))
            if parameters.iter().any(|(_, def)| account(def)));
        if reads {
            let count = check_account_endpoints(&path, &rules)?;
            checked.push_str(&format!("{} {count}\n", path.display()));
        }
    }
    assert!(checked.lines().count() > 1);
    std::io::Write::write_all(&mut std::io::stderr(), checked.as_bytes())?;
    Ok(())
}

/// `UnknownSignatureVersionError` names the schemes as botocore has
/// rebound them, without their `sig` prefix (`auth_schemes_to_signing_ctx`
/// strips them before it builds `auth_type_options`).
#[test]
fn an_unknown_scheme_is_named_without_its_sig_prefix() {
    let scheme = |name: &str| SchemeProps {
        name: name.into(),
        ..SchemeProps::default()
    };
    let endpoint = ResolvedEndpoint {
        url: "https://zjson.example.com".into(),
        auth_schemes: vec![scheme("sigv5"), scheme("custom")],
    };
    assert_eq!(
        endpoint.signing_context().err().as_deref(),
        Some("Unknown Signature Version: v5, custom.")
    );
}

const CONTEXT_RULES: &str = r#"{"version": "1.0", "parameters": {
    "Region": {"type": "String", "builtIn": "AWS::Region", "required": false},
    "ServiceType": {"type": "String", "required": true}},
    "rules": [{"conditions": [], "error": "unused", "type": "error"}]}"#;

const CONTEXT_SERVICE: &str = r#"{"metadata": {"protocol": "json", "jsonVersion": "1.1"},
    "clientContextParams": {"ServiceType": {"type": "string"}},
    "operations": {
        "Pinned": {"name": "Pinned", "http": {"method": "POST", "requestUri": "/"},
            "staticContextParams": {"ServiceType": {"value": "ACM"}}},
        "Loose": {"name": "Loose", "http": {"method": "POST", "requestUri": "/"}}
    },
    "shapes": {}}"#;

/// `_resolve_param_as_client_context_param` comes after the operation's
/// context parameters and before the built-ins, and the CLI's client
/// context is empty: a required client-context parameter is supplied only
/// by an operation that sets it, and an operation that does not is refused
/// before any call (acm's `ServiceType` is set statically by every
/// operation).
#[test]
fn a_required_client_context_parameter_needs_the_operation() -> TestResult {
    let model = Model::from_json(CONTEXT_SERVICE.as_bytes())?;
    let data =
        EndpointData::from_documents(CONTEXT_RULES.as_bytes().to_vec(), b"{}".to_vec(), None)?;
    let pinned = model
        .schema()
        .service()
        .operation("Pinned")
        .ok_or("Pinned")?;
    let loose = model.schema().service().operation("Loose").ok_or("Loose")?;
    assert_eq!(missing_client_context(&data, &model, pinned), None);
    assert_eq!(
        missing_client_context(&data, &model, loose),
        Some("ServiceType".to_owned())
    );
    let builtins = Builtins::default();
    let params = provider_params(&data, loose, &Value::Null, &builtins, None);
    assert_eq!(params.get("ServiceType"), None);
    let params = provider_params(&data, pinned, &Value::Null, &builtins, None);
    assert_eq!(
        params.get("ServiceType"),
        Some(&ParamValue::String("ACM".into()))
    );
    Ok(())
}

const PARTITIONS: &str = r#"{"version": "1.1", "partitions": [{"id": "aws",
    "regionRegex": "^(us|eu)\\-\\w+\\-\\d+$", "regions": {},
    "outputs": {"name": "aws", "dnsSuffix": "example.com", "dualStackDnsSuffix": "example.com",
    "supportsFIPS": true, "supportsDualStack": true, "implicitGlobalRegion": "us-east-1"}}]}"#;

/// A rule set that reads its `Endpoint` with `parseURL`, else its region.
const PARSED: &str = r#"{"version": "1.0", "parameters": {
    "Region": {"type": "String", "builtIn": "AWS::Region", "required": false},
    "Endpoint": {"type": "String", "builtIn": "SDK::Endpoint", "required": false}},
    "rules": [
      {"conditions": [{"fn": "isSet", "argv": [{"ref": "Endpoint"}]},
                      {"fn": "parseURL", "argv": [{"ref": "Endpoint"}], "assign": "url"}],
       "type": "endpoint", "endpoint": {"url": "{url#scheme}://{url#authority}"}},
      {"conditions": [], "type": "endpoint",
       "endpoint": {"url": "https://zjson.{Region}.example.com",
       "properties": {"authSchemes": [{"name": "sigv4", "signingRegion": "{Region}",
         "signingName": "zjson", "disableDoubleEncoding": true}]}}}]}"#;

fn region(name: &str) -> EndpointParams {
    let mut params = EndpointParams::default();
    params.set("Region", ParamValue::String(name.into()));
    params
}

/// The rule set and partitions are decoded on the first resolution, not
/// before, and a clone made before then shares that decode: every client
/// (and page) of a call resolves with one decode.
#[test]
fn clones_share_one_lazy_decode() -> TestResult {
    let data = EndpointData::from_documents(
        PARSED.as_bytes().to_vec(),
        PARTITIONS.as_bytes().to_vec(),
        None,
    )?;
    assert!(data.program.get().is_none() && data.partition_table.get().is_none());
    let clone = data.clone();
    let resolved = resolve(&clone, &region("us-west-2"))?;
    assert_eq!(resolved.url, "https://zjson.us-west-2.example.com");
    let (Some(Ok(ours)), Some(Ok(theirs))) = (data.program.get(), clone.program.get()) else {
        return Err("the original did not see the clone's decode".into());
    };
    assert!(Arc::ptr_eq(ours, theirs));
    assert!(matches!(data.partition_table.get(), Some(Ok(_))));
    // A later resolution reuses it.
    resolve(&data, &region("eu-west-1"))?;
    let Some(Ok(again)) = data.program.get() else {
        return Err("the decode went away".into());
    };
    assert!(Arc::ptr_eq(ours, again));
    Ok(())
}

/// The `authSchemes` of the native engine's properties become the
/// endpoint's schemes, each member of its own type.
#[test]
fn auth_schemes_come_from_the_native_properties() -> TestResult {
    let data = EndpointData::from_documents(
        PARSED.as_bytes().to_vec(),
        PARTITIONS.as_bytes().to_vec(),
        None,
    )?;
    let resolved = resolve(&data, &region("us-west-2"))?;
    assert_eq!(
        resolved.auth_schemes,
        [SchemeProps {
            name: "sigv4".into(),
            signing_name: Some("zjson".into()),
            signing_region: Some("us-west-2".into()),
            signing_region_set: None,
            disable_double_encoding: Some(true),
        }]
    );
    let mut custom = region("us-west-2");
    custom.set(
        "Endpoint",
        ParamValue::String("http://localhost:4566/x".into()),
    );
    let resolved = resolve(&data, &custom)?;
    assert_eq!(resolved.url, "http://localhost:4566");
    assert!(resolved.auth_schemes.is_empty());
    Ok(())
}

/// A document the engine cannot decode leaves each resolution to Python,
/// the rule set read before the partitions; a parameter of the wrong type
/// fails with botocore's `validate_input` text.
#[test]
fn engine_failures_are_botocore_s() -> TestResult {
    let failure = |rules: &str, partitions: &str, params: &EndpointParams| {
        let data = EndpointData::from_documents(
            rules.as_bytes().to_vec(),
            partitions.as_bytes().to_vec(),
            None,
        )?;
        let result = resolve(&data, params);
        // A second resolution fails alike, from the cached error.
        assert_eq!(result, resolve(&data, params));
        match result {
            Err(error) => Ok::<_, Box<dyn std::error::Error>>(error),
            other => Err(format!("{other:?}").into()),
        }
    };
    let bad_rules = r#"{"version": "1.0", "parameters": {}, "rules": 5}"#;
    let params = region("us-west-2");
    assert_eq!(
        failure(bad_rules, "[]", &params)?,
        CallError::Unsupported(Unsupported::EndpointData)
    );
    assert_eq!(
        failure(PARSED, "[]", &params)?,
        CallError::Unsupported(Unsupported::EndpointData)
    );
    let mut wrong = region("us-west-2");
    wrong.set("Endpoint", ParamValue::Boolean(true));
    assert_eq!(
        failure(PARSED, PARTITIONS, &wrong)?,
        CallError::Endpoint("Value (Endpoint) is the wrong type. Must be <class 'str'>.".into())
    );
    Ok(())
}

/// `construct_endpoint`'s hostname: an endpoint's own `hostname`, expanded
/// with the service, the endpoint name and the partition's `dnsSuffix`
/// unless the endpoint names its own; `None` where a template of the
/// partition or the service applies.
#[test]
fn legacy_hostnames_are_the_endpoint_s_own() {
    let document = br#"{"partitions":[
        {"partition":"aws","dnsSuffix":"amazonaws.com","regionRegex":"^(us|eu)\\-\\w+\\-\\d+$",
         "regions":{"us-east-1":{}},
         "services":{"s3":{"partitionEndpoint":"aws-global","endpoints":{
            "aws-global":{"hostname":"s3.amazonaws.com"},
            "s3-external-1":{"hostname":"s3-external-1.amazonaws.com"},
            "us-west-9":{"hostname":"{service}.{region}.{dnsSuffix}"},
            "eu-west-9":{"hostname":"{service}.{region}.{dnsSuffix}","dnsSuffix":"example.eu"},
            "us-east-2":{},
            "us-odd-1":{"hostname":"{service}.{other}"}}}}},
        {"partition":"aws-cn","dnsSuffix":"amazonaws.com.cn","regionRegex":"^cn\\-\\w+\\-\\d+$",
         "regions":{},"services":{"s3":{"endpoints":{"cn-north-1":{"hostname":"cn.example"}}}}}
    ]}"#;
    let legacy = LegacyDocument::new(document.to_vec(), "s3");
    for (region, expected) in [
        ("aws-global", Some("s3.amazonaws.com")),
        ("s3-external-1", Some("s3-external-1.amazonaws.com")),
        ("us-west-9", Some("s3.us-west-9.amazonaws.com")),
        ("eu-west-9", Some("s3.eu-west-9.example.eu")),
        ("cn-north-1", Some("cn.example")),
        ("us-east-2", None),
        ("us-east-1", None),
        ("us-odd-1", None),
        ("nowhere", None),
    ] {
        assert_eq!(legacy.hostname(region).as_deref(), expected, "{region}");
    }
    assert_eq!(
        LegacyDocument::new(b"[]".to_vec(), "s3").hostname("aws-global"),
        None
    );
}

/// `ClientEndpointBridge.resolve`'s signer: the first `credentialScope`
/// `_resolve` merges (the variant asked for of the endpoint, the service's
/// defaults and the partition's, then the endpoint itself, the service's
/// defaults and the partition's), its region else the endpoint name, which
/// is the partition endpoint for a service that is not regionalized; with
/// an endpoint URL, the client's region but still the scope's service.
#[test]
fn the_signer_signs_with_the_legacy_credential_scope() -> TestResult {
    // An empty text is none; the flags are FIPS and an endpoint URL.
    let some = |text: &'static str| Some(text).filter(|text| !text.is_empty());
    for (prefix, region, flags, signing_region, signing_name) in [
        ("glob", "us-west-2", "", "us-east-1", ""),
        ("glob", "", "", "us-east-1", ""),
        ("glob", "us-west-2", "f", "us-east-2", ""),
        ("glob", "us-west-2", "u", "us-west-2", ""),
        ("bare", "eu-west-1", "", "aws-global", ""),
        ("reg", "us-west-2", "", "us-west-2", "other"),
        ("reg", "us-west-2", "f", "eu-west-9", ""),
        ("reg", "pseudo", "", "us-east-1", ""),
        ("reg", "scoped", "u", "scoped", "own"),
        ("absent", "mars-1", "", "mars-1", ""),
    ] {
        let data = EndpointData::from_documents(
            SIGNER_RULES.to_vec(),
            b"{}".to_vec(),
            Some((SIGNER_ENDPOINTS, prefix)),
        )?;
        let url = flags.contains('u').then_some("http://localhost:4566");
        let found = signer_of(&data, some(region), flags.contains('f'), url)?;
        let expected = (some(signing_region), some(signing_name));
        let expected = (expected.0.map(str::to_owned), expected.1.map(str::to_owned));
        assert_eq!(found, expected, "{prefix} {region} {flags}");
    }
    let data = EndpointData::from_documents(SIGNER_RULES.to_vec(), b"{}".to_vec(), None)?;
    let found = signer_of(&data, Some("us-west-2"), false, None)?;
    assert_eq!(found, (Some("us-west-2".to_owned()), None));
    Ok(())
}

const SIGNER_RULES: &[u8] = br#"{"version": "1.0", "parameters": {}, "rules": []}"#;

const SIGNER_ENDPOINTS: &[u8] = br#"{"partitions":[
    {"partition":"aws","dnsSuffix":"amazonaws.com","regionRegex":"^(us|eu)\\-\\w+\\-\\d+$",
     "regions":{"us-east-1":{}},
     "defaults":{"variants":[{"tags":["dualstack"],"hostname":"x"},
                             {"tags":["fips"],"hostname":"x"}]},
     "services":{
        "glob":{"partitionEndpoint":"aws-global","isRegionalized":false,"endpoints":{
            "aws-global":{"credentialScope":{"region":"us-east-1"},
                "variants":[{"tags":["fips"],"credentialScope":{"region":"us-east-2"}}]}}},
        "bare":{"partitionEndpoint":"aws-global","isRegionalized":false,
            "endpoints":{"aws-global":{}}},
        "reg":{"defaults":{"credentialScope":{"service":"other"},
                "variants":[{"tags":["fips"],"credentialScope":{"region":"eu-west-9"}}]},
            "endpoints":{"us-east-1":{},
                "pseudo":{"credentialScope":{"region":"us-east-1"}},
                "scoped":{"credentialScope":{"service":"own"}}}}}}
]}"#;

/// The signer defaults of a client of `data` with these settings.
fn signer_of(
    data: &EndpointData,
    region: Option<&str>,
    fips: bool,
    endpoint_url: Option<&str>,
) -> TestResult<(Option<String>, Option<String>)> {
    let config = EndpointConfig::new(&EndpointInputs {
        region,
        use_fips: Some(fips),
        endpoint_url,
        signing: true,
        ..EndpointInputs::default()
    });
    let defaults = config.signer_defaults(data)?;
    Ok((defaults.region, defaults.name))
}

/// The legacy resolver's view of `endpoints.json` for `prefix`: each
/// partition with only `prefix`'s entry among its services.
fn service_view(document: &Value, prefix: &str) -> Value {
    let mut document = document.clone();
    if let Value::Map(top) = &mut document
        && let Some(Value::List(partitions)) = top.get_mut("partitions")
    {
        for partition in partitions {
            if let Value::Map(partition) = partition
                && let Some(Value::Map(services)) = partition.get_mut("services")
            {
                let kept: Map = services
                    .iter()
                    .filter(|(key, _)| key.text() == prefix)
                    .map(|(key, value)| (key.clone(), value.clone()))
                    .collect();
                *services = kept;
            }
        }
    }
    document
}

/// The cut of the shipped `endpoints.json` is, for every service it lists
/// and one it does not, the document with only that service's entries.
#[test]
fn the_service_cut_is_the_document_s_view_of_the_service() -> TestResult {
    let bytes = std::fs::read(repository().join("awscli/botocore/data/endpoints.json"))?;
    let document = Value::from_json(&bytes)?;
    let mut prefixes = std::collections::BTreeSet::new();
    if let Some(Value::List(partitions)) = field(&document, "partitions") {
        for partition in partitions {
            if let Some(Value::Map(services)) = field(partition, "services") {
                prefixes.extend(services.keys().map(|key| key.text().into_owned()));
            }
        }
    }
    assert!(prefixes.len() > 300, "{}", prefixes.len());
    prefixes.insert("no-such-service".to_owned());
    for prefix in &prefixes {
        let cut = legacy::service_document(&bytes, prefix).ok_or("no cut")?;
        assert_eq!(
            Value::from_json(&cut)?,
            service_view(&document, prefix),
            "{prefix}"
        );
    }
    Ok(())
}

/// What the cut does not follow it leaves to the whole document's parse:
/// a document that is not an object, a `partitions` that is not a list of
/// objects, an escaped key, content after the document, or truncation. It
/// keeps strings whole, with brackets and escaped quotes in them, and
/// copies every other member as written.
#[test]
fn the_service_cut_declines_what_it_does_not_follow() -> TestResult {
    for document in [
        &br#"[]"#[..],
        br#"{"partitions": {}}"#,
        br#"{"partitions": [1]}"#,
        br#"{"partitions": [{"services": {"s\u0076c": {}}}]}"#,
        br#"{"partitions": []} x"#,
        br#"{"partitions": [{"services": {"svc": {"a": "#,
        br#"{"partitions": [{"services": {"svc": "unterminated}}]}"#,
        br#"{"partitions": [{"services": {"svc": }}]}"#,
        b"{not json",
    ] {
        assert_eq!(
            legacy::service_document(document, "svc"),
            None,
            "{}",
            String::from_utf8_lossy(document)
        );
    }
    let document = br#" { "version" : 3, "partitions" : [ { "dnsSuffix" : "x{]\"}",
        "services" : { "other" : { "hostname" : "{service}]" }, "svc" : {
        "a" : [1, {"b": "]}"}],
        "c" : true, "d" : null } } }, {} ] } "#;
    let cut = legacy::service_document(document, "svc").ok_or("no cut")?;
    let expected = br#"{"version":3,"partitions":[{"dnsSuffix":"x{]\"}","services":{"svc":{
        "a" : [1, {"b": "]}"}],
        "c" : true, "d" : null }}},{}]}"#;
    assert_eq!(Value::from_json(&cut)?, Value::from_json(expected)?);
    assert_eq!(
        String::from_utf8_lossy(&cut),
        String::from_utf8_lossy(expected)
    );
    Ok(())
}

/// [`resolve_rules`], which both client stacks run: an endpoint with its
/// auth schemes; a rule's error and the provider's own, as the rule set
/// gives them; and what the client leaves to Python, an evaluation
/// botocore raises another exception on and an endpoint with headers.
#[test]
fn one_resolution_gives_an_endpoint_an_error_or_a_refusal() -> TestResult {
    let partitions = Partitions::decode(PARTITIONS.as_bytes())?;
    let parsed = Program::decode(PARSED.as_bytes())?;
    let outcome = |program: &Program, params: &EndpointParams| {
        resolve_rules(program, &partitions, params.iter())
    };
    let Ok(Resolution::Endpoint(endpoint)) = outcome(&parsed, &region("us-west-2")) else {
        return Err("no endpoint".into());
    };
    assert_eq!(endpoint.url, "https://zjson.us-west-2.example.com");
    assert_eq!(
        endpoint.auth_schemes[0].signing_name.as_deref(),
        Some("zjson")
    );
    let mut wrong = region("us-west-2");
    wrong.set("Endpoint", ParamValue::Boolean(true));
    assert_eq!(
        outcome(&parsed, &wrong),
        Ok(Resolution::Error(
            "Value (Endpoint) is the wrong type. Must be <class 'str'>.".into()
        ))
    );
    let mut userinfo = region("us-west-2");
    userinfo.set("Endpoint", ParamValue::String("http://u@localhost".into()));
    assert_eq!(outcome(&parsed, &userinfo), Err(Unsupported::EndpointData));
    let error = Program::decode(
        br#"{"version": "1.0", "parameters": {}, "rules": [{"conditions": [],
            "type": "error", "error": "Invalid region in ARN: `a$b` (invalid DNS name)"}]}"#,
    )?;
    assert_eq!(
        outcome(&error, &region("us-west-2")),
        Ok(Resolution::Error(
            "Invalid region in ARN: `a$b` (invalid DNS name)".into()
        ))
    );
    let headers = Program::decode(
        br#"{"version": "1.0", "parameters": {}, "rules": [{"conditions": [],
            "type": "endpoint", "endpoint": {"url": "https://h", "headers": {"a": ["b"]}}}]}"#,
    )?;
    assert_eq!(
        outcome(&headers, &region("us-west-2")),
        Err(Unsupported::EndpointHeaders)
    );
    Ok(())
}

/// `ruleset_error_to_botocore_exception`: an invalid ARN region for every
/// service, then the service's own translations, an exact message before
/// the prefix that would also match it.
#[test]
fn rule_errors_are_botocore_s_exceptions() {
    const TABLE: [RuleTranslation; 2] = [
        RuleTranslation::exact("Old: whole", "Exact: "),
        RuleTranslation::prefix("Old:", "Prefixed: "),
    ];
    let arn = "Invalid region in ARN: `us-we$t-2` (invalid DNS name)";
    let label = "Invalid host label to be bound to the hostname of the endpoint: \"us-we$t-2\".";
    for table in [&TABLE[..], &[]] {
        assert_eq!(rule_error_text(arn, table), label);
        assert_eq!(rule_error_text("Other", table), "Other");
        assert_eq!(rule_error_text("old: case", table), "old: case");
    }
    assert_eq!(rule_error_text("Old: whole", &TABLE), "Exact: Old: whole");
    assert_eq!(
        rule_error_text("Old: whole!", &TABLE),
        "Prefixed: Old: whole!"
    );
    assert_eq!(rule_error_text("Old: whole", &[]), "Old: whole");
}
