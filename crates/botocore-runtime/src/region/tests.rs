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
