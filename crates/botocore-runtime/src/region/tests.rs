use super::*;

#[test]
fn region_names_reproduce_botocore_regex_boundaries() {
    for value in [
        "us-east-1",
        "fips-us-east-1",
        "US-EAST-1",
        "x",
        "a0",
        "",
        "us-east-1\n",
    ] {
        assert!(is_valid_name(value), "{value:?}");
    }
    for value in [
        "123",
        "-us-east-1",
        "us-east-1-",
        "a.b",
        " a",
        "a_1",
        "é",
        "a\n\n",
    ] {
        assert!(!is_valid_name(value), "{value:?}");
    }
    assert!(is_valid_name(&"a".repeat(63)));
    assert!(!is_valid_name(&"a".repeat(64)));
}

/// `fips-` and `-fips` go, wherever they are, and FIPS is then on.
#[test]
fn fips_pseudo_regions_normalize_and_turn_fips_on() {
    for (region, normalized, pseudo) in [
        ("us-east-1", "us-east-1", false),
        ("fips-us-east-1", "us-east-1", true),
        ("us-east-1-fips", "us-east-1", true),
        ("fips-us-gov-west-1-fips", "us-gov-west-1", true),
        ("aws-global", "aws-global", false),
    ] {
        assert_eq!(
            normalize_fips_region(region),
            (normalized.to_owned(), pseudo),
            "{region}"
        );
    }
}
