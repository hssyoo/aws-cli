use super::*;
use client::endpoint::ParamValue;
mod native;
/// The scheme botocore signs with is read as the client reads it: the
/// first scheme it knows, whose region is the signing region; only SigV4
/// for `s3` signs natively.
#[test]
fn signing_scheme_and_optional_region() -> Result<(), serde_json::Error> {
    let parse = |text: &str| {
        serde_json::from_str(text).map(|value| {
            signing_region(&ResolvedEndpoint {
                url: "https://h".into(),
                auth_schemes: client::endpoint::auth_schemes(&value),
            })
        })
    };
    assert_eq!(parse(r#"{}"#)?.ok(), Some(None));
    assert_eq!(parse(r#"{"authSchemes":[]}"#)?.ok(), Some(None));
    assert_eq!(parse(r#"{"authSchemes":4}"#)?.ok(), Some(None));
    assert_eq!(
        parse(
            r#"{
            "authSchemes": [
                {"name":"sigv4","signingName":"s3","signingRegion":"us-east-1",
                 "disableDoubleEncoding":true},
                {"name":"sigv4","signingRegion":"ignored"}
            ]
        }"#
        )?
        .ok(),
        Some(Some("us-east-1".into()))
    );
    assert_eq!(
        parse(
            r#"{"authSchemes":[{"name":"bogus"},{"name":"sigv4","signingRegion":"eu-west-1"}]}"#
        )?
        .ok(),
        Some(Some("eu-west-1".into()))
    );
    for refused in [
        r#"{"authSchemes":[{"name":"sigv4-s3express","signingName":"s3express"}]}"#,
        r#"{"authSchemes":[{"name":"sigv4","signingName":"s3express"}]}"#,
        r#"{"authSchemes":[{"name":"sigv4a","signingName":"s3","signingRegionSet":["*"]}]}"#,
        r#"{"authSchemes":[{"name":"sigv4","signingName":"s3-outposts"}]}"#,
        r#"{"authSchemes":[{"name":"sigv4","signingName":"s3","disableDoubleEncoding":false}]}"#,
        r#"{"authSchemes":[{"name":"bogus"}]}"#,
        r#"{"authSchemes":[{}]}"#,
    ] {
        assert!(
            matches!(
                parse(refused)?,
                Err(EndpointError::Unsupported(Unsupported::Auth(_)))
            ),
            "{refused}"
        );
    }
    Ok(())
}
/// The S3 rule set's own schemes: a directory bucket's or an S3 Express
/// access point's endpoint is refused, with or without session auth.
#[test]
#[cfg_attr(miri, ignore = "calls the CRT, which Miri cannot run")]
fn express_buckets_resolve_to_schemes_native_refuses() -> Result<(), Box<dyn std::error::Error>> {
    let bytes = payload()?;
    let rules = &rules_of(&bytes)?;
    for bucket in ["b--usw2-az1--x-s3", "myap--usw2-az1--xa-s3"] {
        let resolved = resolve(rules, "us-west-2", Some(bucket), Options::default());
        assert!(
            matches!(
                resolved,
                Err(EndpointError::Unsupported(Unsupported::Auth(_)))
            ),
            "{bucket}: {resolved:?}"
        );
    }
    for bucket in ["plain", "a-s3alias", "a--ol-s3", "x.mrap", "t--table-s3"] {
        let endpoint = test_resolve(rules, "us-west-2", Some(bucket), Options::default())?;
        assert_eq!(
            endpoint.signing_region.as_deref(),
            Some("us-west-2"),
            "{bucket}"
        );
    }
    Ok(())
}
/// The rule set over the payload's own data.
fn rules_of(bytes: &[u8]) -> Result<crate::endpoint_rules::Rules, Box<dyn std::error::Error>> {
    let view = pyload::View::new(bytes)?;
    Ok(crate::endpoint_rules::Rules::load(
        &model::payload::PayloadSource::botocore(view),
        "s3",
    )?)
}
/// The value `parameters` gives the rule parameter `name`, if any.
fn parameter<'a>(parameters: &'a [(&str, ParamValue)], name: &str) -> Option<&'a ParamValue> {
    parameters
        .iter()
        .find(|(given, _)| *given == name)
        .map(|(_, value)| value)
}
#[test]
fn explicit_endpoint_presence_alone_forces_path_style() {
    use client::endpoint::ParamValue::{Boolean, String};
    assert_eq!(
        parameter(
            &parameters("us-east-1", Some("b"), Options::default()),
            "ForcePathStyle"
        ),
        Some(&Boolean(false))
    );
    for endpoint in ["", "http://localhost:4566/base"] {
        let params = parameters(
            "us-east-1",
            Some("b"),
            Options {
                endpoint: Some(endpoint),
                ..Options::default()
            },
        );
        assert_eq!(parameter(&params, "ForcePathStyle"), Some(&Boolean(true)));
        assert_eq!(
            parameter(&params, "Endpoint"),
            Some(&String(endpoint.into()))
        );
    }
}
/// The S3 rule parameters, by name and in the order the engine is given
/// them: the region, the bucket when there is one, FIPS and dual-stack, the
/// endpoint when one is configured, then the S3 client's settings. Those
/// the client leaves unset, such as `UseArnRegion`, are absent.
#[test]
fn the_s3_rule_parameters_are_a_named_list() {
    use client::endpoint::ParamValue::{Boolean, String};
    assert_eq!(
        parameters("us-east-1", None, Options::default()),
        [
            ("Region", String("us-east-1".into())),
            ("UseFIPS", Boolean(false)),
            ("UseDualStack", Boolean(false)),
            ("ForcePathStyle", Boolean(false)),
            ("Accelerate", Boolean(false)),
            ("UseGlobalEndpoint", Boolean(false)),
            ("DisableMultiRegionAccessPoints", Boolean(false)),
        ]
    );
    let options = Options {
        use_fips: true,
        use_dual_stack: true,
        accelerate: true,
        endpoint: Some("http://localhost:4566"),
        ..Options::default()
    };
    assert_eq!(
        parameters("eu-west-1", Some("bucket"), options),
        [
            ("Region", String("eu-west-1".into())),
            ("Bucket", String("bucket".into())),
            ("UseFIPS", Boolean(true)),
            ("UseDualStack", Boolean(true)),
            ("Endpoint", String("http://localhost:4566".into())),
            // Acceleration takes the bucket out of the path.
            ("ForcePathStyle", Boolean(false)),
            ("Accelerate", Boolean(true)),
            ("UseGlobalEndpoint", Boolean(false)),
            ("DisableMultiRegionAccessPoints", Boolean(false)),
        ]
    );
}
#[test]
fn client_netloc_is_selected_only_for_a_bypass_list() {
    assert_eq!(ClientNetloc::select(false, true), ClientNetloc::None);
    assert_eq!(ClientNetloc::select(false, false), ClientNetloc::None);
    assert_eq!(
        ClientNetloc::select(true, true),
        ClientNetloc::ConfiguredRegion
    );
    assert_eq!(
        ClientNetloc::select(true, false),
        ClientNetloc::DefaultRegion
    );
}
#[test]
fn configured_missing_services_diagnostic() {
    let files = awscli_config::ParsedFiles::parse(awscli_config::Inputs {
        config: Some(awscli_config::Contents {
            source: "config",
            bytes: b"[profile dev]\nservices = missing\n",
        }),
        ..Default::default()
    });
    let env = std::collections::BTreeMap::<String, String>::new();
    let mut stderr = Vec::new();
    let result = configured_values(&env, &files, None, Some("dev"), &mut stderr);
    assert!(matches!(result, Err(EndpointError::UserVisibleFailure)));
    assert_eq!(
        stderr,
        b"The profile is configured to use the services section but the \"m\
            issing\" services configuration does not exist.\n"
    );
}
fn payload() -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let prefix = std::env::var_os("AWS_NATIVE_FALLBACK_PREFIX")
        .ok_or("fallback payload prefix is required")?;
    Ok(std::fs::read(
        std::path::PathBuf::from(prefix).join("awscli-v2.blob"),
    )?)
}
fn expect_endpoint(resolved: Resolved) -> Result<Endpoint, Box<dyn std::error::Error>> {
    match resolved {
        Resolved::Endpoint(endpoint) => Ok(endpoint),
        Resolved::RuleError(error) => {
            Err(format!("unexpected rule error: {}", error.message).into())
        }
    }
}
fn expect_rule_error(resolved: Resolved) -> Result<RuleError, Box<dyn std::error::Error>> {
    match resolved {
        Resolved::RuleError(error) => Ok(error),
        Resolved::Endpoint(endpoint) => Err(format!(
            "expected a rule error, got {}",
            String::from_utf8_lossy(&endpoint.url)
        )
        .into()),
    }
}
fn test_resolve(
    rules: &crate::endpoint_rules::Rules,
    region: &str,
    bucket: Option<&str>,
    options: Options<'_>,
) -> Result<Endpoint, Box<dyn std::error::Error>> {
    expect_endpoint(resolve(rules, region, bucket, options)?)
}
#[test]
#[cfg_attr(miri, ignore = "calls the CRT, which Miri cannot run")]
fn s3_fips_dualstack_custom_endpoint() -> Result<(), Box<dyn std::error::Error>> {
    let bytes = payload()?;
    let rules = &rules_of(&bytes)?;
    for (options, expected) in [
        (
            Options {
                use_fips: true,
                ..Default::default()
            },
            "https://bucket.s3-fips.us-east-1.amazonaws.com",
        ),
        (
            Options {
                use_dual_stack: true,
                ..Default::default()
            },
            "https://bucket.s3.dualstack.us-east-1.amazonaws.com",
        ),
        (
            Options {
                endpoint: Some("http://localhost:4566/base"),
                ..Default::default()
            },
            "http://localhost:4566/base/bucket",
        ),
    ] {
        let endpoint = test_resolve(rules, "us-east-1", Some("bucket"), options)?;
        assert_eq!(endpoint.url, expected.as_bytes());
    }
    Ok(())
}
#[test]
#[cfg_attr(miri, ignore = "calls the CRT, which Miri cannot run")]
fn s3_endpoint_signing_region() -> Result<(), Box<dyn std::error::Error>> {
    let bytes = payload()?;
    let endpoint = test_resolve(
        &rules_of(&bytes)?,
        "aws-global",
        Some("bucket"),
        Options::default(),
    )?;
    assert_eq!(endpoint.url, b"https://bucket.s3.amazonaws.com");
    assert_eq!(endpoint.signing_region.as_deref(), Some("us-east-1"));
    Ok(())
}

#[test]
fn addressing_style_and_acceleration_follow_botocore() {
    use AddressingStyle::{Auto, Path, Virtual};
    let local = Some("http://localhost:4566");
    let accelerate = Some("https://s3-accelerate.amazonaws.com");
    for (style, accelerated, endpoint, expected) in [
        (Auto, false, None, false),
        (Virtual, false, None, false),
        (Path, false, None, true),
        (Path, true, None, false),
        (Auto, false, local, true),
        (Path, false, local, true),
        (Virtual, false, local, false),
        (Path, true, local, false),
        (Auto, false, accelerate, false),
        (Path, false, accelerate, true),
    ] {
        assert_eq!(
            force_path_style(style, accelerated, endpoint),
            expected,
            "{style:?} {accelerated} {endpoint:?}"
        );
    }
    for (url, expected) in [
        ("https://s3-accelerate.amazonaws.com", true),
        ("http://s3-accelerate.amazonaws.com/base", true),
        ("HTTPS://s3-accelerate.amazonaws.com", true),
        ("https://s3-accelerate.dualstack.amazonaws.com", true),
        ("http://s3-accelerate.dualstack.amazonaws.com/path", true),
        ("https://s3-accelerate.fooamazonaws.com", true),
        (
            "https://s3-accelerate.dualstack.dualstack.amazonaws.com",
            false,
        ),
        ("https://s3-accelerate.fips.amazonaws.com", false),
        ("https://s3-accelerate.foo.amazonaws.com", false),
        ("https://s3-accelerate.dualstack.foo.amazonaws.com", false),
        ("https://s3-accelerate.amazonaws.com:443", false),
        ("https://S3-Accelerate.amazonaws.com", false),
        ("https://S3-accelerate.amazonaws.com", false),
        ("https://bucket.s3-accelerate.amazonaws.com", false),
        ("ftp://s3-accelerate.amazonaws.com", false),
        ("https://s3.amazonaws.com", false),
        ("s3-accelerate.amazonaws.com", false),
        ("https:/x://s3-accelerate.amazonaws.com", false),
        ("http:x://s3-accelerate.amazonaws.com", false),
    ] {
        assert_eq!(is_s3_accelerate_url(url), expected, "{url}");
    }
}
#[test]
fn netloc_keeps_target_string_semantics() {
    for (url, expected) in [
        ("https://s3.amazonaws.com", "s3.amazonaws.com"),
        ("http://user:pw@host:80/base?x=1#y", "user:pw@host:80"),
        ("https://[::1]:8443", "[::1]:8443"),
        ("http://host?query", "host"),
        ("http://host#fragment", "host"),
        ("localhost:4566", ""),
        ("s3.amazonaws.com", ""),
        ("https://user@host:443/path?q", "user@host:443"),
        ("http://[::1]:9000/", "[::1]:9000"),
        ("https://h:1/p?q", "h:1"),
        ("host/path", ""),
        ("http:x://host/p", ""),
        ("https:/x://host", ""),
    ] {
        assert_eq!(netloc(url), expected, "{url}");
    }
}
#[test]
fn rule_messages_preserve_botocore_translations_and_preempted_errors()
-> Result<(), Box<dyn std::error::Error>> {
    const ACCELERATE_FIPS: &str =
        "Unsupported configuration when using S3: Accelerate cannot be used with FIPS";
    const LAMBDA_ACCELERATE: &str = concat!(
        "Unsupported configuration when using S3: ",
        "S3 Object Lambda does not support S3 Accelerate"
    );
    const MRAP_FIPS: &str = concat!(
        "Unsupported configuration when using S3 access-points: ",
        "S3 MRAP does not support FIPS"
    );
    const LAMBDA_FIPS: &str = concat!(
        "Unsupported configuration when using S3 access-points: ",
        "S3 Object Lambda does not support FIPS"
    );
    const INVALID_CONFIGURATION: &str = concat!(
        "Unsupported configuration when using S3 access-points: ",
        "Invalid configuration: detail"
    );
    let path_style = "Path-style addressing cannot be used with S3 Accelerate";
    let invalid_region = "Invalid region: region was not a valid DNS name.";
    for (rule, expected) in [
        (path_style, Some(path_style)),
        ("Accelerate cannot be used with FIPS", Some(ACCELERATE_FIPS)),
        (
            "S3 Object Lambda does not support S3 Accelerate",
            Some(LAMBDA_ACCELERATE),
        ),
        ("S3 Object Lambda does not support FIPS", Some(LAMBDA_FIPS)),
        ("S3 MRAP does not support FIPS", Some(MRAP_FIPS)),
        ("Invalid configuration: detail", Some(INVALID_CONFIGURATION)),
        (
            "Partition does not support FIPS",
            Some("Partition does not support FIPS"),
        ),
        (invalid_region, Some(invalid_region)),
        ("ordinary rule error", Some("ordinary rule error")),
        ("Custom endpoint `x` was not a valid URI", None),
        ("A region must be set when sending requests to S3.", None),
        ("Invalid region in ARN: `x` (invalid DNS name)", None),
        ("Invalid ARN: Missing account id", None),
        ("invalid arn: wrong", None),
    ] {
        match (rule_error(rule), expected) {
            (Ok(error), Some(expected)) => {
                assert_eq!(error.message, expected, "{rule}");
                assert_eq!(error.client_url, None, "{rule}");
            }
            (Err(EndpointError::InvalidEndpoint), None) => {}
            (result, _) => return Err(format!("{rule}: unexpected {result:?}").into()),
        }
    }
    Ok(())
}
/// A rule set whose bucket endpoint carries headers in `eu-west-1` alone.
const REDIRECT_RULES: &str = concat!(
    r#"{"version":"1.0","parameters":{"#,
    r#""Region":{"type":"String","builtIn":"AWS::Region"},"#,
    r#""Bucket":{"type":"String"}},"rules":["#,
    r#"{"conditions":[{"fn":"stringEquals","argv":[{"ref":"Region"},"eu-west-1"]}],"#,
    r#""type":"endpoint","endpoint":{"url":"https://h.example","headers":{"x-a":["b"]}}},"#,
    r#"{"conditions":[],"type":"endpoint","#,
    r#""endpoint":{"url":"https://{Bucket}.s3.{Region}.example"}}]}"#,
);
/// A redirect re-resolves the bucket after credentials, so an endpoint
/// the client leaves to Python there fails the redirect, as an exception
/// of botocore's re-resolution fails the request, and never hands the
/// command to Python; admission refuses the same endpoint for the
/// client's own region.
#[test]
#[cfg_attr(miri, ignore = "reads the payload and a directory")]
fn a_redirect_fails_where_admission_would_refuse() -> Result<(), Box<dyn std::error::Error>> {
    use crt::redirect::Resolver;
    let bytes = payload()?;
    let dir = std::env::temp_dir().join(format!("s3-redirect-{}", std::process::id()));
    let version = dir.join("s3").join("2006-03-01");
    std::fs::create_dir_all(&version)?;
    std::fs::write(version.join("endpoint-rule-set-1.json"), REDIRECT_RULES)?;
    let source = model::search::SearchSource::for_cli(
        pyload::View::new(&bytes)?,
        Some(dir.as_os_str()),
        &|path| Some(path.to_vec()),
    );
    let rules = source.map_err(Into::into).and_then(|source| {
        crate::endpoint_rules::Rules::load(&source, SERVICE)
            .map_err(Box::<dyn std::error::Error>::from)
    });
    std::fs::remove_dir_all(&dir)?;
    let rules = rules?;
    let options = Options::default();
    let recipe = expect_endpoint(resolve(&rules, "us-west-2", Some("bucket"), options)?)?
        .recipe
        .ok_or("no redirect recipe")?;
    assert_eq!(
        recipe.resolve("us-east-2").map(|endpoint| endpoint.url),
        Ok("https://bucket.s3.us-east-2.example".to_owned())
    );
    assert_eq!(
        recipe.resolve("eu-west-1"),
        Err(ResolveError::InvalidEndpoint)
    );
    assert!(matches!(
        resolve(&rules, "eu-west-1", Some("bucket"), options),
        Err(EndpointError::Unsupported(Unsupported::EndpointHeaders))
    ));
    Ok(())
}
/// The shipped rule set gives a bucket the same kind of outcome in every
/// region of a partition, so a redirect within the partition of a bucket
/// admission resolved resolves too: for each setting the s3 commands
/// pass, either every region's endpoint resolves or none does.
#[test]
#[cfg_attr(miri, ignore = "calls the CRT, which Miri cannot run")]
fn shipped_redirects_resolve_wherever_admission_did() -> Result<(), Box<dyn std::error::Error>> {
    use cli_core::endpoint_config::AddressingStyle;
    let bytes = payload()?;
    let source = model::payload::PayloadSource::botocore(pyload::View::new(&bytes)?);
    let rules = crate::endpoint_rules::Rules::load(&source, SERVICE)?;
    let partitions: serde_json::Value =
        serde_json::from_slice(&model::source::load_data_bytes(&source, "partitions")?)?;
    let partitions = partitions["partitions"].as_array().ok_or("no partitions")?;
    let mut checked = 0;
    for partition in partitions {
        let regions = partition["regions"].as_object().ok_or("no regions")?;
        let regions: Vec<&str> = regions
            .keys()
            .map(String::as_str)
            .filter(|region| !region.ends_with("-global"))
            .collect();
        for bits in 0..48_u32 {
            let style = [
                AddressingStyle::Auto,
                AddressingStyle::Path,
                AddressingStyle::Virtual,
            ][(bits / 16) as usize];
            let options = Options {
                use_fips: bits & 1 != 0,
                use_dual_stack: bits & 2 != 0,
                accelerate: bits & 4 != 0,
                endpoint: (bits & 8 != 0).then_some("https://custom.example"),
                addressing_style: style,
                ..Options::default()
            };
            for bucket in ["plain-bucket", "bucket.with.dots"] {
                let resolves: Vec<bool> = regions
                    .iter()
                    .map(|region| {
                        matches!(
                            resolve(&rules, region, Some(bucket), options),
                            Ok(Resolved::Endpoint(_))
                        )
                    })
                    .collect();
                checked += resolves.len();
                assert!(
                    resolves.iter().all(|&ok| ok) || !resolves.iter().any(|&ok| ok),
                    "{}: {bucket} {options:?}: {:?}",
                    partition["id"],
                    regions.iter().zip(&resolves).collect::<Vec<_>>()
                );
            }
        }
    }
    assert!(checked > 1000, "{checked}");
    Ok(())
}
