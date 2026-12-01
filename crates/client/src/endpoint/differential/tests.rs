use super::*;
use endpoint_rules::ParamType;

const REGIONS: &[&str] = &[
    "us-east-1",
    "us-gov-west-1",
    "cn-north-1",
    "us-iso-east-1",
    "us-isob-east-1",
    "eu-isoe-west-1",
    "us-isof-south-1",
    "eusc-de-east-1",
    "aws-global",
    "cn-north-1x",
    "cn-north1-1",
    "us-east-1-fips",
    "mars-1",
    "us-east-1\n",
];

const STRINGS: &[&str] = &[
    "us-east-1",
    "bucket-name",
    "a.b.c",
    "ab.cde.fgh",
    "my_bucket",
    "Upper",
    "192.168.0.1",
    "1.2.3.4.example",
    "arn:aws:s3:us-west-2:123456789012:accesspoint/ap",
    "arn:aws:s3-outposts:us-east-1:123456789012:outpost/op-01234567890123456/accesspoint/ap",
    "arn:aws:s3:::bucket",
    "https://example.com",
    "http://10.0.0.1:8080/a/../b//c",
    "HTTPS://Example.COM/x",
    "https://example.com:99999",
    "http://[::1]:4566",
    "https://example.com?x=1",
    "https://example.com/p?",
    "",
    "123456789012",
    "-x-",
    "label\n",
];

fn long_dotted() -> String {
    ["abcdefghijklmnop"; 5].join(".")
}

fn pool(ty: ParamType) -> Vec<ParamValue> {
    let strings = || {
        let mut all: Vec<_> = STRINGS
            .iter()
            .map(|s| ParamValue::String((*s).into()))
            .collect();
        all.push(ParamValue::String(long_dotted()));
        all
    };
    match ty {
        ParamType::String => {
            let mut all = strings();
            all.push(ParamValue::Boolean(true));
            all
        }
        ParamType::Boolean => vec![
            ParamValue::Boolean(true),
            ParamValue::Boolean(false),
            ParamValue::String("true".into()),
        ],
        ParamType::StringArray => vec![
            ParamValue::StringArray(vec!["a".into(), "b".into()]),
            ParamValue::StringArray(Vec::new()),
            ParamValue::String("a".into()),
        ],
    }
}

/// Generated cases for `program`: all unset; every region crossed with
/// FIPS and dual-stack; each parameter through its pool, a wrong-typed
/// value included, beside a region.
fn generated(program: &Program) -> Vec<Case> {
    let has = |name: &str| program.param(name).is_some();
    let mut cases = vec![Vec::new()];
    for region in REGIONS {
        for (fips, dual) in [(false, false), (true, false), (false, true), (true, true)] {
            let mut case = vec![("Region".to_owned(), ParamValue::String((*region).into()))];
            for (name, flag) in [("UseFIPS", fips), ("UseDualStack", dual)] {
                if has(name) {
                    case.push((name.to_owned(), ParamValue::Boolean(flag)));
                }
            }
            cases.push(case);
        }
    }
    for param in program.params() {
        for value in pool(param.ty()) {
            let mut case = vec![("Region".to_owned(), ParamValue::String("us-west-2".into()))];
            case.retain(|(name, _)| has(name) && name != param.name());
            case.push((param.name().to_owned(), value));
            cases.push(case);
        }
    }
    cases
}

fn param_value(json: &Value) -> Option<ParamValue> {
    Some(match json {
        Value::String(text) => ParamValue::String(text.clone()),
        Value::Bool(flag) => ParamValue::Boolean(*flag),
        Value::Array(items) => ParamValue::StringArray(
            items
                .iter()
                .map(|item| item.as_str().map(str::to_owned))
                .collect::<Option<_>>()?,
        ),
        _ => return None,
    })
}

/// The latest API version's rule set, as botocore's loader picks it.
fn rule_set(service: &str) -> Result<Option<PathBuf>, Error> {
    let data = repository().join("awscli/botocore/data").join(service);
    let mut versions = Vec::new();
    for entry in std::fs::read_dir(&data)? {
        let path = entry?.path().join("endpoint-rule-set-1.json");
        if path.is_file() {
            versions.push(path);
        }
    }
    versions.sort();
    Ok(versions.pop())
}

/// Every shipped rule set's job: its `endpoint-tests-1.json` cases, then
/// the generated ones.
fn shipped() -> Result<(Vec<Job>, usize), Error> {
    let mut services: Vec<PathBuf> = std::fs::read_dir(repository().join("awscli/botocore/data"))?
        .map(|entry| entry.map(|e| e.path()))
        .collect::<Result<_, _>>()?;
    services.sort();
    let tests_root = repository().join("tests/functional/botocore/endpoint-rules");
    let (mut jobs, mut suite) = (Vec::new(), 0);
    for dir in services.iter().filter(|dir| dir.is_dir()) {
        let service = dir.file_name().and_then(|n| n.to_str()).ok_or("name")?;
        let Some(path) = rule_set(service)? else {
            continue;
        };
        let program = Program::decode(&std::fs::read(&path)?)?;
        let mut cases = Vec::new();
        let tests = tests_root.join(service).join("endpoint-tests-1.json");
        if tests.is_file() {
            let tests: Value = serde_json::from_slice(&std::fs::read(tests)?)?;
            for case in tests["testCases"].as_array().ok_or("testCases")? {
                let params = case["params"].as_object().cloned().unwrap_or_default();
                let params = params.iter().map(|(name, value)| {
                    let value = param_value(value).ok_or_else(|| format!("{service}: {value}"));
                    value.map(|value| (name.clone(), value))
                });
                cases.push(params.collect::<Result<Case, _>>()?);
            }
        }
        suite += cases.len();
        cases.extend(generated(&program));
        jobs.push(Job {
            name: service.to_owned(),
            rules: Value::String(path.to_string_lossy().into_owned()),
            cases,
        });
    }
    Ok((jobs, suite))
}

fn report(source: &str, found: &[String], ran: usize) -> Result<(), Error> {
    let path = std::env::temp_dir().join(format!("endpoint-provider-differential-{source}.txt"));
    std::fs::write(&path, found.join("\n"))?;
    if found.is_empty() {
        return Ok(());
    }
    let head = found
        .iter()
        .take(20)
        .cloned()
        .collect::<Vec<_>>()
        .join("\n");
    Err(format!(
        "{source}: {} of {ran} cases differ ({}):\n{head}",
        found.len(),
        path.display()
    )
    .into())
}

/// Every shipped rule set, over its own test cases and the generated ones,
/// resolves as botocore's provider resolves it.
#[test]
#[cfg_attr(miri, ignore = "runs CPython, which Miri cannot")]
fn shipped_rule_sets_resolve_as_botocore_s_provider() -> Result<(), Error> {
    let (mut jobs, suite) = shipped()?;
    assert!(jobs.len() >= 430, "{} rule sets", jobs.len());
    assert!(suite >= 14000, "{suite} suite cases");
    let (found, ran) = differences(&mut jobs, "shipped")?;
    assert!(ran >= 60000, "{ran} cases");
    report("shipped", &found, ran)
}

fn rules(params: Value, rules: Value) -> Value {
    json!({"version": "1.0", "parameters": params, "rules": rules})
}

fn endpoint(conditions: Value, url: &str) -> Value {
    json!({"type": "endpoint", "conditions": conditions, "endpoint": {"url": url}})
}

fn call(name: &str, argv: Value, assign: &str) -> Value {
    json!({"fn": name, "argv": argv, "assign": assign})
}

/// `V`, a string, and `W`, a flag, each unset or through a pool.
fn crossed() -> Vec<Case> {
    let mut values: Vec<Option<ParamValue>> = vec![None];
    let strings = STRINGS.iter().chain(REGIONS).copied();
    values.extend(strings.map(|s| Some(ParamValue::String(s.into()))));
    values.push(Some(ParamValue::String(long_dotted())));
    let flags = [None, Some(true), Some(false)];
    let mut cases = Vec::new();
    for value in &values {
        for flag in flags {
            let mut case = Vec::new();
            case.extend(value.clone().map(|v| ("V".to_owned(), v)));
            case.extend(flag.map(|f| ("W".to_owned(), ParamValue::Boolean(f))));
            cases.push(case);
        }
    }
    cases
}

/// One rule set per function: its result in the url, or which way it
/// went, with `V` and `W` as its arguments.
fn function_jobs() -> Vec<Job> {
    let params = json!({"V": {"type": "String"}, "W": {"type": "Boolean"}});
    let v = json!({"ref": "V"});
    let w = json!({"ref": "W"});
    let calls: Vec<(&str, Value, &str)> = vec![
        ("isSet", json!([v]), "https://{r}"),
        ("not", json!([v]), "https://{r}"),
        ("not", json!([w]), "https://{r}"),
        ("booleanEquals", json!([w, true]), "https://{r}"),
        ("stringEquals", json!([v, "us-east-1"]), "https://{r}"),
        ("isValidHostLabel", json!([v, w]), "https://{r}"),
        (
            "aws.isVirtualHostableS3Bucket",
            json!([v, w]),
            "https://{r}",
        ),
        ("uriEncode", json!([v]), "https://x/{r}"),
        ("uriEncode", json!([w]), "https://x/{r}"),
        ("substring", json!([v, 1, 4, w]), "https://x/{r}"),
        ("substring", json!([v, 0, 63, true]), "https://x/{r}"),
        (
            "parseURL",
            json!([v]),
            "https://x/{r#scheme}/{r#authority}/{r#path}/{r#normalizedPath}/{r#isIp}",
        ),
        (
            "aws.parseArn",
            json!([v]),
            "https://x/{r#partition}/{r#service}/{r#region}/{r#accountId}",
        ),
        (
            "aws.partition",
            json!([v]),
            "https://x/{r#name}/{r#dnsSuffix}/{r#supportsFIPS}/{r#implicitGlobalRegion}",
        ),
        (
            "getAttr",
            json!([{"fn": "aws.parseArn", "argv": [v]}, "resourceId[1]"]),
            "https://{r}",
        ),
        (
            "getAttr",
            json!([{"fn": "aws.parseArn", "argv": [v]}, "resourceId[9]"]),
            "https://{r}",
        ),
        (
            "getAttr",
            json!([{"fn": "aws.partition", "argv": [v]}, "name"]),
            "https://{r}",
        ),
        (
            "getAttr",
            json!([{"fn": "aws.partition", "argv": [v]}, "missing"]),
            "https://{r}",
        ),
    ];
    calls
        .into_iter()
        .map(|(name, argv, url)| Job {
            name: format!("{name}{argv}"),
            rules: rules(
                params.clone(),
                json!([
                    endpoint(json!([call(name, argv, "r")]), url),
                    endpoint(json!([]), "https://unmatched")
                ]),
            ),
            cases: crossed(),
        })
        .collect()
}

/// A tree whose rules all fail, nested, its assignment `p` then read by
/// a sibling.
fn trees() -> Value {
    let v = json!({"ref": "V"});
    rules(
        json!({"V": {"type": "String"}, "W": {"type": "Boolean"}}),
        json!([
            {"type": "tree", "conditions": [call("aws.partition", json!([v]), "p")], "rules": [
                endpoint(
                    json!([{"fn": "stringEquals", "argv": [v, "us-east-1"]}]),
                    "https://east.{p#dnsSuffix}"
                ),
                {"type": "tree", "conditions": [{"fn": "isSet", "argv": [{"ref": "W"}]}], "rules": [
                    {"type": "error",
                     "conditions": [{"fn": "booleanEquals", "argv": [{"ref": "W"}, false]}],
                     "error": "W is false in {p#name}"}
                ]}
            ]},
            endpoint(json!([{"fn": "isSet", "argv": [{"ref": "p"}]}]), "https://leaked"),
            endpoint(json!([{"fn": "isSet", "argv": [v]}]), "https://sibling.{V}")
        ]),
    )
}

/// Templates in a url, properties and headers, `{{` and a name with `_`.
fn templates() -> Value {
    let v = json!({"ref": "V"});
    rules(
        json!({
            "V": {"type": "String"},
            "W": {"type": "Boolean"},
            "V_1": {"type": "String", "default": "u"}
        }),
        json!([
            {"type": "endpoint", "conditions": [{"fn": "isSet", "argv": [v]}], "endpoint": {
                "url": "https://{V}.{{brace}}.{W}",
                "properties": {
                    "a": "{V}",
                    "{V}": "key",
                    "b": ["{V}", 1, 1.5, null, true, {"c": "x{V_1}{V}"}],
                    "plain": "{{0}}",
                    "under": "{V_1}"
                },
                "headers": {"h": ["{V}", v]}
            }},
            endpoint(json!([]), "https://{V_1}/{{0}}")
        ]),
    )
}

/// The rule sets the review of the CRT semantics named: optional
/// parameters' defaults, a tree that falls through to its siblings, and
/// botocore's error texts; then templates and properties.
fn semantic_jobs() -> Vec<Job> {
    let v = json!({"ref": "V"});
    let defaults = rules(
        json!({
            "V": {"type": "String", "default": "dflt"},
            "W": {"type": "Boolean", "default": true},
            "R": {"type": "String", "required": true, "default": "req"}
        }),
        json!([
            endpoint(
                json!([{"fn": "booleanEquals", "argv": [{"ref": "W"}, true]}]),
                "https://{V}.{R}"
            ),
            {"type": "error", "conditions": [], "error": "W is off: {V}"}
        ]),
    );
    let required = rules(
        json!({"V": {"type": "String", "required": true}, "W": {"type": "Boolean"}}),
        json!([endpoint(json!([]), "https://{V}")]),
    );
    let unmatched = rules(
        json!({"V": {"type": "String"}, "W": {"type": "Boolean"}, "L": {"type": "StringArray"}}),
        json!([endpoint(
            json!([{"fn": "isSet", "argv": [v]}, {"fn": "stringEquals", "argv": [v, "never"]}]),
            "https://never"
        )]),
    );
    let mut unmatched_cases = crossed();
    unmatched_cases.push(vec![(
        "L".into(),
        ParamValue::StringArray(vec!["a".into(), "b".into()]),
    )]);
    unmatched_cases.push(vec![(
        "L".into(),
        ParamValue::StringArray(vec!["a".into()]),
    )]);
    unmatched_cases.push(vec![("L".into(), ParamValue::StringArray(Vec::new()))]);
    for item in ["it's", "say \"it's\"", "back\\slash", "\"q\""] {
        unmatched_cases.push(vec![(
            "L".into(),
            ParamValue::StringArray(vec![item.into()]),
        )]);
    }
    let job = |name: &str, rules, cases| Job {
        name: name.to_owned(),
        rules,
        cases,
    };
    vec![
        job("defaults", defaults, crossed()),
        job("required", required, crossed()),
        job("trees", trees(), crossed()),
        job("unmatched", unmatched, unmatched_cases),
        job("templates", templates(), crossed()),
    ]
}

/// Synthetic rule sets over every function and the semantics the shipped
/// ones do not reach resolve as botocore's provider resolves them.
#[test]
#[cfg_attr(miri, ignore = "runs CPython, which Miri cannot")]
fn synthetic_rule_sets_resolve_as_botocore_s_provider() -> Result<(), Error> {
    let mut jobs = semantic_jobs();
    jobs.extend(function_jobs());
    let (found, ran) = differences(&mut jobs, "synthetic")?;
    assert!(ran >= 2500, "{ran} cases");
    report("synthetic", &found, ran)
}

/// Each way two results can differ is a difference, and only agreeing
/// results agree (the evasions the comparison must not let through).
#[test]
fn every_kind_of_difference_is_a_difference() {
    let at =
        |url: &str, properties: Value| json!({"url": url, "properties": properties, "headers": {}});
    let ere = |text: &str| json!({"error": "EndpointResolutionError", "message": text});
    let crash = json!({"error": "KeyError", "message": "'x'"});
    let declined = json!({"error": "unsupported", "message": "left to Python"});
    let base = at("https://a.example/", json!({"n": 1, "l": ["x", "y"]}));
    assert_eq!(disagreement(&base, &base.clone()), None);
    assert_eq!(disagreement(&ere("t"), &ere("t")), None);
    assert_eq!(disagreement(&crash, &declined), None);
    let pairs = [
        (
            "a url's trailing slash",
            base.clone(),
            at("https://a.example", json!({"n": 1, "l": ["x", "y"]})),
        ),
        (
            "a url's case",
            base.clone(),
            at("https://A.example/", json!({"n": 1, "l": ["x", "y"]})),
        ),
        (
            "an extra property",
            base.clone(),
            at(
                "https://a.example/",
                json!({"n": 1, "l": ["x", "y"], "z": null}),
            ),
        ),
        (
            "1 against 1.0",
            base.clone(),
            at("https://a.example/", json!({"n": 1.0, "l": ["x", "y"]})),
        ),
        (
            "an array's order",
            base.clone(),
            at("https://a.example/", json!({"n": 1, "l": ["y", "x"]})),
        ),
        (
            "a header",
            base.clone(),
            json!({
                "url": "https://a.example/",
                "properties": {"n": 1, "l": ["x", "y"]},
                "headers": {"h": ["v"]}
            }),
        ),
        ("an error's text", ere("t"), ere("u")),
        ("an error for an endpoint", base.clone(), ere("t")),
        ("an endpoint for an error", ere("t"), base.clone()),
        ("declining a provider error", ere("t"), declined.clone()),
        ("declining an endpoint", base.clone(), declined.clone()),
        ("a provider error for a crash", crash.clone(), ere("'x'")),
        ("an endpoint for a crash", crash.clone(), base.clone()),
        (
            "an oracle result with no url",
            json!({"properties": {}, "headers": {}}),
            json!({"url": null, "properties": {}, "headers": {}}),
        ),
    ];
    for (what, python, native) in pairs {
        assert!(disagreement(&python, &native).is_some(), "{what}");
    }
}

/// A seeded change to what the engine resolves is caught: botocore
/// resolves the shipped rule set, the engine one whose every `https`
/// endpoint is `http`.
#[test]
#[cfg_attr(miri, ignore = "runs CPython, which Miri cannot")]
fn a_seeded_change_is_caught() -> Result<(), Error> {
    let path = rule_set("sts")?.ok_or("no sts rule set")?;
    let text = std::fs::read_to_string(&path)?;
    let program = Program::decode(&std::fs::read(&path)?)?;
    let cases = generated(&program);
    let job = Job {
        name: "sts".into(),
        rules: Value::String(path.to_string_lossy().into_owned()),
        cases,
    };
    let seeded = text.replace("\"url\": \"https://", "\"url\": \"http://");
    assert_ne!(seeded, text);
    let seeded = Program::decode(seeded.as_bytes())?;
    let partitions = Partitions::decode(&std::fs::read(partitions_path())?)?;
    let expected = botocore(std::slice::from_ref(&job))?;
    let results = expected.first().ok_or("no results")?;
    let caught = job
        .cases
        .iter()
        .zip(results)
        .filter(|(case, python)| {
            disagreement(python, &native(Ok(&seeded), &partitions, case)).is_some()
        })
        .count();
    let unchanged = job
        .cases
        .iter()
        .zip(results)
        .filter(|(case, python)| {
            disagreement(python, &native(Ok(&program), &partitions, case)).is_some()
        })
        .count();
    assert_eq!(unchanged, 0);
    assert!(
        caught * 2 > job.cases.len(),
        "{caught} of {} cases caught",
        job.cases.len()
    );
    Ok(())
}
