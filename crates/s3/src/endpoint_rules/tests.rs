use super::*;
use pyload::format::{flags, testing};
/// `Rules::load` reads through `model::source`, so its failures are the
/// loader's.
#[test]
fn rule_loading_failures_are_the_loader_s() -> Result<(), Box<dyn std::error::Error>> {
    use model::payload::PayloadSource;
    use model::source::LoadError;
    let rules = br#"{"version":"1.0"}"#;
    let frame = testing::raw_zstd_frame(rules)?;
    let name = b"awscli/botocore/data/s3/2099-01-01/endpoint-rule-set-1.json";
    let mut over_long = testing::entry(name, &frame, flags::RESOURCE | flags::COMPRESSED);
    over_long.raw_len = u32::try_from(rules.len() - 1)?;
    let blob = testing::blob(&[over_long], false, 2);
    let source = PayloadSource::botocore(pyload::View::new(&blob)?);
    assert!(matches!(
        Rules::load(&source, "s3"),
        Err(RulesError::Load(_))
    ));
    for service in ["s3/../ec2", "ec2"] {
        assert!(
            matches!(
                Rules::load(&source, service),
                Err(RulesError::Load(LoadError::UnknownService(_)))
            ),
            "{service}"
        );
    }
    let plain = testing::entry(name, rules, flags::RESOURCE);
    let blob = testing::blob(&[plain], false, 2);
    let error = Rules::load(&PayloadSource::botocore(pyload::View::new(&blob)?), "s3")
        .err()
        .ok_or("no partitions loaded")?;
    assert!(
        matches!(&error, RulesError::Load(LoadError::DataNotFound(name)) if name == "partitions"),
        "{error:?}"
    );
    Ok(())
}
/// A rule set on the search path ahead of the payload's
/// (`AWS_DATA_PATH`, `~/.aws/models`) is the one the commands evaluate, as
/// botocore's `Loader` takes the first location's.
#[test]
#[cfg_attr(miri, ignore = "reads the payload and a directory")]
fn a_data_path_rule_set_wins_over_the_payload_s() -> Result<(), Box<dyn std::error::Error>> {
    let payload = payload()?;
    let view = pyload::View::new(&payload)?;
    let dir = std::env::temp_dir().join(format!("s3-rules-{}", std::process::id()));
    let version = dir.join("s3").join("2006-03-01");
    std::fs::create_dir_all(&version)?;
    std::fs::write(
        version.join("endpoint-rule-set-1.json"),
        concat!(
            r#"{"version":"1.0","#,
            r#""parameters":{"Region":{"type":"String","builtIn":"AWS::Region"}},"#,
            r#""rules":[{"conditions":[],"type":"endpoint","#,
            r#""endpoint":{"url":"https://custom.example"}}]}"#,
        ),
    )?;
    let search = model::search::SearchSource::for_cli(view, Some(dir.as_os_str()), &|path| {
        Some(path.to_vec())
    })?;
    let resolved =
        Rules::load(&search, "s3")?.resolve(&[("Region", ParamValue::String("us-west-2".into()))]);
    std::fs::remove_dir_all(&dir)?;
    let url = match &resolved {
        Ok(Resolution::Endpoint(endpoint)) => Some(endpoint.url.as_str()),
        _ => None,
    };
    assert_eq!(url, Some("https://custom.example"), "{resolved:?}");
    Ok(())
}
/// The S3 client's settings, as a plain client sets them.
const SETTINGS: [(&str, ParamValue); 6] = [
    ("UseFIPS", ParamValue::Boolean(false)),
    ("UseDualStack", ParamValue::Boolean(false)),
    ("ForcePathStyle", ParamValue::Boolean(false)),
    ("Accelerate", ParamValue::Boolean(false)),
    ("UseGlobalEndpoint", ParamValue::Boolean(false)),
    ("DisableMultiRegionAccessPoints", ParamValue::Boolean(false)),
];
pub(crate) fn payload() -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let prefix = std::env::var_os("AWS_NATIVE_FALLBACK_PREFIX")
        .ok_or("AWS_NATIVE_FALLBACK_PREFIX must name the fallback payload prefix")?;
    Ok(std::fs::read(
        std::path::PathBuf::from(prefix).join("awscli-v2.blob"),
    )?)
}
#[test]
#[cfg_attr(miri, ignore = "calls the CRT, which Miri cannot run")]
fn embedded_s3_bucket_partition_endpoint_variants() -> Result<(), Box<dyn std::error::Error>> {
    let payload = payload()?;
    let rules = Rules::load(
        &model::payload::PayloadSource::botocore(pyload::View::new(&payload)?),
        "s3",
    )?;
    for (region, bucket, url) in [
        (
            "us-west-2",
            Some("plain-bucket"),
            "https://plain-bucket.s3.us-west-2.amazonaws.com",
        ),
        (
            "us-east-1",
            Some("bucket.with.dots"),
            "https://s3.us-east-1.amazonaws.com/bucket.with.dots",
        ),
        ("cn-north-1", None, "https://s3.cn-north-1.amazonaws.com.cn"),
        ("us-east-1", None, "https://s3.us-east-1.amazonaws.com"),
    ] {
        let mut parameters = vec![("Region", ParamValue::String(region.into()))];
        parameters.extend(bucket.map(|bucket| ("Bucket", ParamValue::String(bucket.into()))));
        parameters.extend(SETTINGS);
        let resolved = rules
            .resolve(&parameters)
            .map_err(|error| error.to_string())?;
        assert!(
            matches!(
                &resolved,
                Resolution::Endpoint(endpoint) if endpoint.url == url
            ),
            "{resolved:?}"
        );
    }
    Ok(())
}
#[test]
#[cfg_attr(miri, ignore = "calls the CRT, which Miri cannot run")]
fn resolutions_survive_runtime_libraries_released_around_them()
-> Result<(), Box<dyn std::error::Error>> {
    let payload = payload()?;
    let rules = Rules::load(
        &model::payload::PayloadSource::botocore(pyload::View::new(&payload)?),
        "s3",
    )?;
    let mut parameters = vec![
        ("Region", ParamValue::String("us-west-2".into())),
        ("Bucket", ParamValue::String("plain-bucket".into())),
    ];
    parameters.extend(SETTINGS);
    std::thread::scope(|scope| {
        let resolving: Vec<_> = (0..2)
            .map(|_| {
                scope.spawn(|| {
                    (0..50)
                        .all(|_| matches!(rules.resolve(&parameters), Ok(Resolution::Endpoint(_))))
                })
            })
            .collect();
        for _ in 0..2 {
            scope.spawn(|| {
                for _ in 0..50 {
                    drop(crt::runtime::Library::acquire());
                }
            });
        }
        for resolver in resolving {
            assert!(matches!(resolver.join(), Ok(true)));
        }
    });
    Ok(())
}
