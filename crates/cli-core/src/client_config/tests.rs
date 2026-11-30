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

#[test]
fn missing_or_invalid_payload_has_no_bundle_and_present_bundle_is_borrowed()
-> Result<(), Box<dyn std::error::Error>> {
    let without = pyload::format::testing::blob(
        &[
            pyload::format::testing::entry(
                b"awscli/data/cli.json",
                b"{}",
                pyload::format::flags::RESOURCE,
            ),
            pyload::format::testing::entry(
                b"botocore/data/endpoints.json",
                b"{}",
                pyload::format::flags::RESOURCE,
            ),
        ],
        false,
        2,
    );
    assert!(pyload::View::new(&without).is_ok());
    assert_eq!(embedded_ca_bundle(&without), None);
    assert_eq!(embedded_ca_bundle(b""), None);
    let pem = b"-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n";
    let with = pyload::format::testing::blob(
        &[
            pyload::format::testing::entry(
                b"awscli/data/cli.json",
                b"{}",
                pyload::format::flags::RESOURCE,
            ),
            pyload::format::testing::entry(
                CACERT_ENTRY_NAME.as_bytes(),
                pem,
                pyload::format::flags::RESOURCE,
            ),
        ],
        false,
        2,
    );
    let found = embedded_ca_bundle(&with).ok_or("fixture bundle was not found")?;
    assert_eq!(found, pem);
    assert!(found.as_ptr() >= with.as_ptr());
    assert!((found.as_ptr() as usize) < with.as_ptr() as usize + with.len());
    Ok(())
}

#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "the packer stores the CA bundle uncompressed")]
fn compressed_bundle_breaks_the_packer_invariant() {
    let pem = b"compressed bytes";
    let compressed = pyload::format::testing::TestEntry {
        raw_len: 4 * pem.len() as u32,
        flags: (pyload::format::flags::RESOURCE | pyload::format::flags::COMPRESSED) as u16,
        ..pyload::format::testing::entry(
            CACERT_ENTRY_NAME.as_bytes(),
            pem,
            pyload::format::flags::RESOURCE,
        )
    };
    let payload = pyload::format::testing::blob(&[compressed], false, 2);
    let _ = embedded_ca_bundle(&payload);
}
