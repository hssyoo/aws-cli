use super::*;

#[test]
fn connect_timeout_reproduces_disabled_and_saturating_values() {
    assert_eq!(timeout_milliseconds(None), Some(60_000));
    assert_eq!(timeout_milliseconds(Some(0)), Some(u32::MAX));
    assert_eq!(timeout_milliseconds(Some(12)), Some(12000));
    assert_eq!(timeout_milliseconds(Some(-1)), None);
    assert_eq!(timeout_milliseconds(Some(i64::MAX)), None);
}
#[test]
fn source_names_match_diagnostic_contract() {
    for (source, display, name) in [
        (Source::Default, "default", "default"),
        (Source::Persona, "persona", "persona"),
        (
            Source::Flag("--ca-bundle"),
            "flag --ca-bundle",
            "--ca-bundle",
        ),
        (
            Source::Env("AWS_CA_BUNDLE"),
            "environment variable AWS_CA_BUNDLE",
            "AWS_CA_BUNDLE",
        ),
        (
            Source::Profile("ca_bundle"),
            "profile key ca_bundle",
            "ca_bundle",
        ),
        (
            Source::S3("target_bandwidth"),
            "profile key s3.target_bandwidth",
            "target_bandwidth",
        ),
    ] {
        assert_eq!(source.to_string(), display);
        assert_eq!(source.setting_name(), name);
    }
}

mod coercion;
