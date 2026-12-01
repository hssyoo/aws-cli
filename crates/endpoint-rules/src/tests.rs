use super::*;
use serde_json::json;

type Error = Box<dyn std::error::Error>;

/// A rule set of `params` and `rules`.
fn program(params: serde_json::Value, rules: serde_json::Value) -> Result<Program, DecodeError> {
    let doc = json!({"version": "1.0", "parameters": params, "rules": rules});
    Program::decode(doc.to_string().as_bytes())
}

fn evaluate(program: &Program, args: &[(&str, EvalValue)]) -> Result<Outcome, EvalError> {
    let mut params = Params::new(program);
    for (name, value) in args {
        if let Some(param) = program.param(name) {
            params.set(param.slot(), value.clone());
        }
    }
    let partitions = Partitions::empty();
    program.evaluate(
        &params,
        &Library {
            partitions: &partitions,
        },
    )
}

fn region() -> serde_json::Value {
    json!({"Region": {"type": "String"}})
}

fn endpoint_rule(conditions: serde_json::Value, url: serde_json::Value) -> serde_json::Value {
    json!({"type": "endpoint", "conditions": conditions, "endpoint": {"url": url}})
}

fn url(outcome: Result<Outcome, EvalError>) -> Result<String, Error> {
    match outcome? {
        Outcome::Endpoint(endpoint) => Ok(endpoint.url),
        Outcome::Error(message) => Err(format!("rule error {message:?}").into()),
    }
}

/// The url `template` renders to with `Region` set to `r`.
fn render(template: &str) -> Result<String, Error> {
    let program = program(region(), json!([endpoint_rule(json!([]), json!(template))]))?;
    url(evaluate(&program, &[("Region", EvalValue::str("r"))]))
}

/// A string is a template only where `{letters}` appears; one splits as
/// `string.Formatter.parse` splits it, `{{` and `}}` each one brace, and a
/// value renders as `str` makes it.
#[test]
fn templates_split_as_botocore_s_formatter_does() -> Result<(), Error> {
    assert_eq!(render("a{{b}}{Region}c}}")?, "a{b}rc}");
    assert_eq!(
        render("{{0}}")?,
        "{{0}}",
        "no `{{letters}}`: not a template"
    );
    assert_eq!(render("{Region}{Region}")?, "rr");
    assert_eq!(render("plain}text")?, "plain}text");
    assert_eq!(render("{Region")?, "{Region", "not a template either");
    for bad in [
        "a}{Region}",
        "{Region}{R",
        "{Other}",
        "{Region}{Region!r}",
        "{Region#}",
    ] {
        let decoded = program(region(), json!([endpoint_rule(json!([]), json!(bad))]));
        assert!(decoded.is_err(), "{bad}");
    }
    Ok(())
}

/// Properties resolve as `resolve_properties` walks them: each template
/// string, at any depth, keys and other values as written.
#[test]
fn properties_resolve_their_template_strings() -> Result<(), Error> {
    let rule = json!({"type": "endpoint", "conditions": [], "endpoint": {
        "url": "https://x",
        "properties": {"authSchemes": [{"name": "sigv4", "signingRegion": "{Region}",
                                        "literal": "{{a}}", "flag": true, "n": 1.5}],
                       "{Region}": "key"},
        "headers": {"b": ["{Region}", "two"], "a": ["one"]}}});
    let program = program(region(), json!([rule]))?;
    let Outcome::Endpoint(endpoint) = evaluate(&program, &[("Region", EvalValue::str("a\"b"))])?
    else {
        return Err("no endpoint".into());
    };
    let expected = json!({"authSchemes": [{"name": "sigv4", "signingRegion": "a\"b",
                                           "literal": "{a}", "flag": true, "n": 1.5}],
                          "{Region}": "key"});
    assert_eq!(endpoint.properties, expected);
    let headers = [("b", vec!["a\"b", "two"]), ("a", vec!["one"])];
    let headers = headers.map(|(n, v)| (n.to_owned(), v.into_iter().map(String::from).collect()));
    assert_eq!(endpoint.headers, headers);
    // An unset name in a template is a `KeyError`, left to Python.
    let unset = evaluate(&program, &[]);
    assert!(unset.is_err_and(|e| e.is_unsupported()));
    Ok(())
}

/// A tree whose rules all fail falls through to its siblings, its
/// assignments undone; with no rule left, the error lists what was given.
#[test]
fn a_tree_falls_through_to_its_siblings() -> Result<(), Error> {
    let never = json!([{"fn": "booleanEquals", "argv": [true, false]}]);
    let assign = json!([{"fn": "parseURL", "argv": ["https://h"], "assign": "u"}]);
    let leaked = json!([{"fn": "isSet", "argv": [{"ref": "u"}]}]);
    let rules = json!([
        {"type": "tree", "conditions": assign,
         "rules": [endpoint_rule(never.clone(), json!("https://a"))]},
        endpoint_rule(leaked, json!("https://leaked")),
        endpoint_rule(json!([]), json!("https://b")),
    ]);
    assert_eq!(url(evaluate(&program(region(), rules)?, &[]))?, "https://b");
    let rules = json!([{"type": "tree", "conditions": [],
                        "rules": [endpoint_rule(never, json!("https://a"))]}]);
    let error = evaluate(
        &program(region(), rules)?,
        &[("Region", EvalValue::str("r"))],
    )
    .err()
    .ok_or("matched")?;
    assert_eq!(
        error.to_string(),
        "No endpoint found for parameters:\nRegion: r"
    );
    Ok(())
}

/// A condition's assignment is visible to the rule's later conditions and
/// its result; a sibling rule reuses the slot for its own name.
#[test]
fn assignments_scope_to_their_rule() -> Result<(), Error> {
    let assign =
        |name: &str| json!({"fn": "parseURL", "argv": [{"ref": "Region"}], "assign": name});
    let not_http = json!({"fn": "stringEquals",
                          "argv": [{"fn": "getAttr", "argv": [{"ref": "u"}, "scheme"]}, "http"]});
    let rules = json!([
        endpoint_rule(json!([assign("u"), not_http]), json!("{u#authority}-first")),
        endpoint_rule(
            json!([assign("v")]),
            json!("{v#authority}{v#normalizedPath}")
        ),
    ]);
    let program = program(region(), rules)?;
    let Program::Tree(rules) = &program;
    assert_eq!(rules.scope_len, 2);
    let got = evaluate(&program, &[("Region", EvalValue::str("https://h:1/p"))]);
    assert_eq!(url(got)?, "h:1/p/");
    let got = evaluate(&program, &[("Region", EvalValue::str("http://h"))]);
    assert_eq!(url(got)?, "h-first");
    Ok(())
}

/// Every unset parameter takes its default; a required one with neither
/// is botocore's `TypeError`; a value is checked against its type.
#[test]
fn defaults_apply_to_every_parameter() -> Result<(), Error> {
    let params = json!({"Fips": {"type": "Boolean", "required": true, "default": true},
                        "Region": {"type": "string", "required": true}});
    let fips = json!([{"fn": "booleanEquals", "argv": [{"ref": "Fips"}, true]}]);
    let fips_rules = program(
        params,
        json!([endpoint_rule(fips, json!("https://{Region}"))]),
    )?;
    assert_eq!(
        url(evaluate(&fips_rules, &[("Region", EvalValue::str("r"))]))?,
        "https://r"
    );
    assert!(evaluate(&fips_rules, &[]).is_err_and(|e| e.is_unsupported()));
    let unrequired = json!({"Region": {"type": "string", "default": "d"}});
    let set = json!([{"fn": "isSet", "argv": [{"ref": "Region"}]}]);
    let rules = json!([
        endpoint_rule(set, json!("https://set.{Region}")),
        endpoint_rule(json!([]), json!("https://unset"))
    ]);
    let unrequired = program(unrequired, rules)?;
    assert_eq!(url(evaluate(&unrequired, &[]))?, "https://set.d");
    let wrong = evaluate(&unrequired, &[("Region", EvalValue::Bool(true))]).err();
    assert_eq!(
        wrong.map(|e| e.to_string()).as_deref(),
        Some("Value (Region) is the wrong type. Must be <class 'str'>.")
    );
    Ok(())
}

/// The value of `call` as a condition: `Ok(true)` when it holds.
fn holds(call: serde_json::Value, args: &[(&str, EvalValue)]) -> Result<bool, EvalError> {
    let params = json!({"Region": {"type": "String"}, "List": {"type": "stringArray"}});
    let rules = json!([
        endpoint_rule(json!([call]), json!("https://yes")),
        endpoint_rule(json!([]), json!("https://no"))
    ]);
    let program = program(params, rules).map_err(|e| EvalError::unsupported(e.detail()))?;
    match evaluate(&program, args)? {
        Outcome::Endpoint(endpoint) => Ok(endpoint.url == "https://yes"),
        Outcome::Error(message) => Err(EvalError::resolution(message)),
    }
}

/// Functions take `None` for an unset argument; the comparisons raise
/// botocore's texts on another type, and `not` reads Python's truthiness.
#[test]
fn functions_take_python_s_values() -> Result<(), Error> {
    let r = || json!({"ref": "Region"});
    let text = |e: EvalError| e.to_string();
    assert!(!holds(json!({"fn": "isSet", "argv": [r()]}), &[])?);
    assert_eq!(
        holds(json!({"fn": "stringEquals", "argv": [r(), "x"]}), &[]).map_err(text),
        Err("Both values must be strings, not <class 'NoneType'> and <class 'str'>.".into())
    );
    assert!(holds(json!({"fn": "not", "argv": [r()]}), &[])?);
    let empty = [("Region", EvalValue::str(""))];
    assert!(holds(json!({"fn": "not", "argv": [r()]}), &empty)?);
    assert!(holds(
        json!({"fn": "not", "argv": [{"fn": "isSet", "argv": [r()]}]}),
        &[]
    )?);
    Ok(())
}

/// `getAttr`: keys index dicts (a missing one is a `KeyError`); the first
/// `name[index]` segment ends the walk, unset past the end.
#[test]
fn get_attr_walks_as_botocore_does() -> Result<(), Error> {
    let list = [(
        "List",
        EvalValue::Array([EvalValue::str("a"), EvalValue::str("b")].into()),
    )];
    let at = |path: &str, want: &str| {
        let attr = json!({"fn": "getAttr", "argv": [{"ref": "List"}, path]});
        holds(json!({"fn": "stringEquals", "argv": [attr, want]}), &list)
    };
    assert!(at("[1]", "b")?);
    assert!(at("[1].ignored", "b")?);
    assert!(
        at("[2]", "b").is_err_and(|e| !e.is_unsupported()),
        "None into stringEquals"
    );
    assert!(
        at("[-1]", "b").is_err_and(|e| e.is_unsupported()),
        "list[str]"
    );
    assert!(at("x", "b").is_err_and(|e| e.is_unsupported()));
    let url = [("Region", EvalValue::str("https://h"))];
    let parsed = json!({"fn": "parseURL", "argv": [{"ref": "Region"}]});
    let attr = |path: &str| json!({"fn": "getAttr", "argv": [parsed.clone(), path]});
    assert!(holds(
        json!({"fn": "isSet", "argv": [attr("scheme")]}),
        &url
    )?);
    assert!(
        holds(json!({"fn": "isSet", "argv": [attr("scheme[0]")]}), &url)?,
        "a string's character"
    );
    assert!(holds(json!({"fn": "isSet", "argv": [attr("nope")]}), &url).is_err());
    let string = json!({"fn": "getAttr", "argv": [{"ref": "Region"}, "x"]});
    assert!(holds(json!({"fn": "isSet", "argv": [string]}), &url).is_err());
    Ok(())
}

/// What the decoder refuses: what botocore refuses when it builds the
/// provider, and what it raises on only when an evaluation reaches it.
#[test]
fn the_decoder_refuses_what_cannot_evaluate() {
    let call = |call: serde_json::Value| {
        program(
            region(),
            json!([endpoint_rule(json!([call]), json!("https://x"))]),
        )
    };
    let cases = [
        call(json!({"fn": "isSet", "argv": ["{Nope}"]})),
        call(json!({"fn": "isSet", "argv": [{"ref": "Region"}], "assign": "Region"})),
        call(json!({"fn": "aws.nothing", "argv": []})),
        call(json!({"fn": "isSet", "argv": []})),
        call(json!({"fn": "getAttr", "argv": [{"ref": "Region"}, {"ref": "Region"}]})),
        call(json!({"fn": "getAttr", "argv": [{"ref": "Region"}, "{Region}"]})),
        call(json!({"fn": "getAttr", "argv": [{"ref": "Region"}, "é"]})),
        program(
            region(),
            json!([{"type": "Endpoint", "conditions": [], "endpoint": {"url": "x"}}]),
        ),
        call(json!({"fn": "substring", "argv": [{"ref": "Region"}, 0.5, 2, false]})),
        program(json!({"R": {"type": "Number"}}), json!([])),
        program(json!({"R": {"type": "String", "default": true}}), json!([])),
        program(region(), json!([{"type": "other", "conditions": []}])),
        program(
            region(),
            json!([{"type": "error", "conditions": [], "error": "e", "x": 1}]),
        ),
        Program::decode(b"not json"),
    ];
    for (index, case) in cases.into_iter().enumerate() {
        let error = case.err();
        assert_eq!(
            error.map(|e| e.to_string()).as_deref(),
            Some("invalid endpoint ruleset"),
            "{index}"
        );
    }
}

#[test]
fn host_labels() {
    use stdlib::is_valid_host_label as label;
    let (no, yes) = (Some(false), Some(true));
    assert!(label("a", no) && label("a-1", no) && label(&"a".repeat(63), no));
    assert!(!label("", no) && !label("-a", no) && !label("a-", no));
    assert!(!label(&"a".repeat(64), no) && !label("a.b", no) && !label("a_b", no));
    assert!(label("a.b-c.d", yes) && !label("a..b", yes) && !label(".a", yes) && !label("a.", yes));
    assert!(!label("a-.b", yes) && !label("a.-b", yes));
    assert!(
        label("ab\n", no) && !label("a.b", None),
        "`$` before a final newline"
    );
}

/// `parseURL`'s fields, from `urlparse` and botocore's path normalizing.
#[test]
fn parse_url_splits_as_urlparse_does() -> Result<(), Error> {
    let fields = |url: &str| -> Result<Option<Vec<String>>, EvalError> {
        let parsed = stdlib::call(
            ir::FnId::ParseUrl,
            &[Some(EvalValue::str(url))],
            &Partitions::empty(),
        )?;
        let Some(EvalValue::Record(fields)) = parsed else {
            return Ok(None);
        };
        Ok(Some(
            fields
                .iter()
                .map(|(_, value)| format!("{value:?}"))
                .collect(),
        ))
    };
    let joined = |url: &str| fields(url).ok().flatten().map(|f| f.join(" "));
    assert_eq!(
        joined("https://h:8443/a/b").as_deref(),
        Some(r#"Str("https") Str("h:8443") Str("/a/b") Str("/a/b/") Bool(false)"#)
    );
    assert_eq!(
        joined("http://1.2.3.4").as_deref(),
        Some(r#"Str("http") Str("1.2.3.4") Str("") Str("/") Bool(true)"#)
    );
    assert_eq!(
        joined("https://[fe80::1]:443/").as_deref(),
        Some(r#"Str("https") Str("[fe80::1]:443") Str("/") Str("/") Bool(true)"#)
    );
    assert_eq!(
        joined("HTTPS://H/a/./b/../c//d").as_deref(),
        Some(r#"Str("https") Str("H") Str("/a/./b/../c//d") Str("/a/c/d/") Bool(false)"#)
    );
    assert_eq!(
        joined("http://h/a:b#f").as_deref(),
        Some(r#"Str("http") Str("h") Str("/a:b") Str("/a%3Ab/") Bool(false)"#)
    );
    Ok(())
}

/// `parseURL` is unset for what botocore rejects, and raises (left to
/// Python) where `urlparse` or `isIp` raises or reads the URL its own way.
#[test]
fn parse_url_refuses_as_botocore_does() -> Result<(), Error> {
    let fields = |url: &str| {
        let args = [Some(EvalValue::str(url))];
        stdlib::call(ir::FnId::ParseUrl, &args, &Partitions::empty()).map(|v| v.is_some())
    };
    assert!(fields("https://h/p?")?, "an empty query is no query");
    assert!(fields("https://h:0065535")?);
    for none in [
        "https://h?/p",
        "https://h/p?q=1",
        "ftp://h",
        "h:80/p",
        "https://h:x",
        "https://h:65536",
    ] {
        assert!(!fields(none)?, "{none}");
    }
    for raises in [
        "https://",
        "https:///p",
        "http:/h",
        "https://[::1",
        "https://u@h",
        "https://h/%41",
    ] {
        assert!(
            fields(raises).is_err_and(|e| e.is_unsupported()),
            "{raises}"
        );
    }
    Ok(())
}

#[test]
fn ip_addresses() {
    use stdlib::is_ipv6;
    let bucket = |text: &str| {
        let args = [Some(EvalValue::str(text)), Some(EvalValue::Bool(false))];
        stdlib::call(
            ir::FnId::AwsIsVirtualHostableS3Bucket,
            &args,
            &Partitions::empty(),
        )
    };
    for ipv4 in [
        "1.2.3.4",
        "255.255.255.255",
        "001.2.3.4",
        "999.1.1.1",
        "1.2.3.4\n",
    ] {
        assert_eq!(
            bucket(ipv4).ok(),
            Some(Some(EvalValue::Bool(false))),
            "{ipv4}"
        );
    }
    for yes in ["::1", "1:2:3:4:5:6:7:8", "1::", "::"] {
        assert!(is_ipv6(yes), "{yes}");
    }
    for no in [
        "",
        ":1",
        "1:2:3:4:5:6:7",
        "1::2::3",
        "12345::",
        "fe80::1%25en0",
        "g::1",
        "1:::2",
    ] {
        assert!(!is_ipv6(no), "{no}");
    }
}

#[test]
fn substring_and_uri_encode() -> Result<(), Error> {
    let sub = |text: &str, start, stop, reverse| {
        let args = [
            Some(EvalValue::str(text)),
            Some(EvalValue::Int(start)),
            Some(EvalValue::Int(stop)),
            Some(EvalValue::Bool(reverse)),
        ];
        stdlib::call(ir::FnId::Substring, &args, &Partitions::empty())
    };
    assert_eq!(sub("abcdef", 1, 3, false)?, Some(EvalValue::str("bc")));
    assert_eq!(sub("abcdef", 1, 3, true)?, Some(EvalValue::str("de")));
    for (start, stop) in [(3, 3), (0, 7)] {
        assert_eq!(sub("abcdef", start, stop, false)?, None);
    }
    assert_eq!(
        sub("abcdef", -1, 2, false)?,
        Some(EvalValue::str("")),
        "Python's slice"
    );
    assert_eq!(sub("abcdef", -3, -1, false)?, Some(EvalValue::str("de")));
    assert_eq!(sub("abcdé", 0, 1, false)?, None);
    let encoded = stdlib::call(
        ir::FnId::UriEncode,
        &[Some(EvalValue::str("a b/é~-_."))],
        &Partitions::empty(),
    )?;
    assert_eq!(encoded, Some(EvalValue::str("a%20b%2F%C3%A9~-_.")));
    Ok(())
}

/// Engine failures display botocore's texts; a decode error names its
/// document.
#[test]
fn errors_display_botocore_s_texts() {
    assert_eq!(
        DecodeError::rule_set("x").to_string(),
        "invalid endpoint ruleset"
    );
    assert_eq!(EvalError::resolution("x").to_string(), "x");
    assert!(!EvalError::resolution("x").is_unsupported());
    assert_eq!(EvalError::unsupported("x").detail(), "x");
}

fn aws(
    id: ir::FnId,
    args: &[EvalValue],
    partitions: &Partitions,
) -> Result<Option<EvalValue>, EvalError> {
    let args: Vec<_> = args.iter().cloned().map(Some).collect();
    stdlib::call(id, &args, partitions)
}

#[test]
fn arns_parse_as_botocore_does() -> Result<(), Error> {
    let parse = |arn: &str| {
        aws(
            ir::FnId::AwsParseArn,
            &[EvalValue::str(arn)],
            &Partitions::empty(),
        )
    };
    let Some(parsed) = parse("arn:aws:s3:us-west-2:123:accesspoint/a:b//c")? else {
        return Err("no arn".into());
    };
    let field = |key: &str| parsed.field(key).cloned();
    assert_eq!(field("partition"), Some(EvalValue::str("aws")));
    assert_eq!(field("region"), Some(EvalValue::str("us-west-2")));
    assert_eq!(field("accountId"), Some(EvalValue::str("123")));
    let ids = ["accesspoint", "a", "b", "", "c"].map(EvalValue::str);
    assert_eq!(field("resourceId"), Some(EvalValue::Array(ids.into())));
    assert!(
        parse("arn:aws:s3:::r")?.is_some(),
        "region and account may be empty"
    );
    for none in [
        "arn:aws:s3:r:a",
        "arx:aws:s3:r:a:x",
        "arn::s3:r:a:x",
        "arn:aws::r:a:x",
        "arn:aws:s3:r:a:",
    ] {
        assert_eq!(parse(none)?, None, "{none}");
    }
    Ok(())
}

#[test]
fn virtual_hostable_buckets() -> Result<(), Error> {
    let hostable = |bucket: &str, subdomains| {
        let args = [EvalValue::str(bucket), EvalValue::Bool(subdomains)];
        aws(
            ir::FnId::AwsIsVirtualHostableS3Bucket,
            &args,
            &Partitions::empty(),
        )
    };
    let yes = Some(EvalValue::Bool(true));
    let no = Some(EvalValue::Bool(false));
    assert_eq!(hostable("abc", false)?, yes);
    assert_eq!(hostable(&"a".repeat(63), false)?, yes);
    assert_eq!(hostable("abc.def", true)?, yes);
    assert_eq!(
        hostable(&format!("abc.{}", "b".repeat(62)), true)?,
        yes,
        "each label 3 to 63, the whole unbounded"
    );
    for (bucket, subdomains) in [
        ("ab", false),
        (&"a".repeat(64)[..], false),
        ("aBc", false),
        ("a.bc", false),
        ("a.b.c", true),
        ("1.2.3.4", true),
        ("a..b", true),
    ] {
        assert_eq!(hostable(bucket, subdomains)?, no, "{bucket}");
    }
    Ok(())
}

/// A partitions document with a region override, which botocore does not
/// read, and two regexes.
fn partitions() -> Result<Partitions, DecodeError> {
    let doc = json!({"version": "1.1", "partitions": [
        {"id": "aws", "regionRegex": "^(us|eu)\\-\\w+\\-\\d+$",
         "outputs": {"dnsSuffix": "amazonaws.com", "name": "x", "supportsFIPS": true},
         "regions": {"us-east-1": {"description": "N. Virginia"},
                     "o-global": {"description": "global", "dnsSuffix": "global.example"}}},
        {"id": "other", "regionRegex": "^o\\-\\w+\\-\\d+$",
         "outputs": {"dnsSuffix": "o.example"}, "regions": {}},
    ]});
    Partitions::decode(doc.to_string().as_bytes())
}

#[test]
fn partitions_match_regions_as_botocore_does() -> Result<(), Error> {
    let partitions = partitions()?;
    let suffix = |region: &str| -> Result<Option<EvalValue>, EvalError> {
        let found = aws(
            ir::FnId::AwsPartition,
            &[EvalValue::str(region)],
            &partitions,
        )?;
        Ok(found.and_then(|p| p.field("dnsSuffix").cloned()))
    };
    let s = EvalValue::str;
    assert_eq!(
        suffix("o-global")?,
        Some(s("amazonaws.com")),
        "listed in the first partition; no override"
    );
    assert_eq!(suffix("o-west-2")?, Some(s("o.example")));
    assert_eq!(
        suffix("o-west-2\n")?,
        Some(s("o.example")),
        "`$` before a final newline"
    );
    assert_eq!(
        suffix("o-west-2x")?,
        Some(s("amazonaws.com")),
        "`$` ends the match"
    );
    assert_eq!(
        suffix("o-we5t_2-2")?,
        Some(s("o.example")),
        "\\w is a word character"
    );
    assert_eq!(suffix("")?, Some(s("amazonaws.com")));
    let unset = stdlib::call(ir::FnId::AwsPartition, &[None], &partitions)?.ok_or("none")?;
    let EvalValue::Record(fields) = unset else {
        return Err("not a record".into());
    };
    let keys: Vec<(&str, &EvalValue)> = fields.iter().map(|(k, v)| (&**k, v)).collect();
    assert_eq!(keys[1], ("name", &s("aws")), "`name` is the id, in place");
    let none = aws(
        ir::FnId::AwsPartition,
        &[s("us-east-1")],
        &Partitions::empty(),
    );
    assert!(
        none.is_err_and(|e| e.is_unsupported()),
        "partitions[0] raises"
    );
    Ok(())
}

fn one_partition(regex: &str) -> serde_json::Value {
    json!({"partitions": [{"id": "aws", "regionRegex": regex, "outputs": {}, "regions": {}}]})
}

/// Regexes outside the subset of `re` the engine reads are refused.
#[test]
fn partitions_refuse_unsupported_regexes() {
    for regex in [
        "^us$x",
        "^(us|u.e)\\-\\d+$",
        "^+a$",
        "^(a)+$",
        "^(a|b)?$",
        "^a**$",
        "^[a]$",
        "^a{2}$",
        "^\\D$",
    ] {
        let error = Partitions::decode(one_partition(regex).to_string().as_bytes()).err();
        assert_eq!(
            error.map(|e| e.to_string()).as_deref(),
            Some("invalid endpoint partitions"),
            "{regex}"
        );
    }
    for regex in ["^a*$", "us-east", "^a.+\\-b$", "^(a|b-c)x?$", "^a\\$"] {
        assert!(
            Partitions::decode(one_partition(regex).to_string().as_bytes()).is_ok(),
            "{regex}"
        );
    }
    for bad in [
        json!({"partitions": {}}),
        json!({"partitions": [{"outputs": {}}]}),
        json!({"partitions": [
            {"id": "a", "regionRegex": "^a$", "outputs": {"x": null}, "regions": {}}
        ]}),
    ] {
        assert!(
            Partitions::decode(bad.to_string().as_bytes()).is_err(),
            "{bad}"
        );
    }
}

/// The shipped partitions decode.
#[test]
fn the_shipped_partitions_decode() -> Result<(), Error> {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../aws-cli/awscli/botocore/data/partitions.json"
    );
    let partitions = Partitions::decode(&std::fs::read(path)?)?;
    let name = |region: &str| -> Result<Option<EvalValue>, EvalError> {
        let found = aws(
            ir::FnId::AwsPartition,
            &[EvalValue::str(region)],
            &partitions,
        )?;
        Ok(found.and_then(|p| p.field("name").cloned()))
    };
    for (region, partition) in [
        ("us-gov-west-1", "aws-us-gov"),
        ("cn-north-9", "aws-cn"),
        ("eusc-de-east-9", "aws-eusc"),
        ("us-isob-east-9", "aws-iso-b"),
        ("mars-east-1", "aws"),
        ("cn-north-1x", "aws"),
        ("cn-north1-1", "aws-cn"),
    ] {
        assert_eq!(name(region)?, Some(EvalValue::str(partition)), "{region}");
    }
    Ok(())
}
