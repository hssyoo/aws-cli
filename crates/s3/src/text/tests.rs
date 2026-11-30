use super::*;

#[test]
fn raw_sizes() {
    for (size, text) in [
        (0, "0"),
        (1, "1"),
        (1023, "1023"),
        (1024, "1024"),
        (u64::MAX, "18446744073709551615"),
    ] {
        assert_eq!(format_size(size, false), text);
    }
}
#[test]
fn human_readable_bytes_singular_and_plural() {
    for (size, text) in [
        (0, "0 Bytes"),
        (1, "1 Byte"),
        (2, "2 Bytes"),
        (1023, "1023 Bytes"),
        (1024, "1.0 KiB"),
        (u64::MAX, "16.0 EiB"),
    ] {
        assert_eq!(format_size(size, true), text);
    }
}
#[test]
fn suffix_transitions_round_at_boundaries() {
    for (power, suffix) in [
        (10, "KiB"),
        (20, "MiB"),
        (30, "GiB"),
        (40, "TiB"),
        (50, "PiB"),
        (60, "EiB"),
    ] {
        let boundary = 1_u64 << power;
        assert_eq!(
            format_size(boundary - 1, true),
            if power == 10 {
                "1023 Bytes".into()
            } else {
                format!("1.0 {suffix}")
            }
        );
        assert_eq!(format_size(boundary, true), format!("1.0 {suffix}"));
        assert_eq!(format_size(boundary + 1, true), format!("1.0 {suffix}"));
    }
}
#[test]
fn sizes_round_to_nearest_tenth() {
    for (power, suffix) in [
        (10, "KiB"),
        (20, "MiB"),
        (30, "GiB"),
        (40, "TiB"),
        (50, "PiB"),
        (60, "EiB"),
    ] {
        let unit = 1_u64 << power;
        assert_eq!(
            format_size(unit + unit / 20, true),
            format!("{} {suffix}", if power == 60 { "1.1" } else { "1.0" })
        );
        assert_eq!(
            format_size(unit + unit / 20 + 1, true),
            format!("1.1 {suffix}")
        );
    }
}
#[test]
fn sizes_match_awscli_at_ties_and_unit_boundaries() {
    for (size, expected) in [
        (1075, "1.0 KiB"),
        (1076, "1.1 KiB"),
        (1280, "1.2 KiB"),
        (1331, "1.3 KiB"),
        (1433, "1.4 KiB"),
        (7168, "7.0 KiB"),
        (1_048_063, "1023.5 KiB"),
        (1_048_064, "1.0 MiB"),
        (1_048_166, "1.0 MiB"),
        (1_310_720, "1.2 MiB"),
        (1_363_148, "1.3 MiB"),
        (20_971_520, "20.0 MiB"),
        (1_342_177_280, "1.2 GiB"),
        (1_098_974_756_863, "1023.5 GiB"),
        (1_098_974_756_864, "1.0 TiB"),
        (1_125_350_151_028_736, "1.0 PiB"),
        (1_151_796_154_455_818_240, "1023.0 PiB"),
        (9_007_199_254_740_993, "8.0 PiB"),
        (17_293_822_569_102_704_640, "15.0 EiB"),
    ] {
        assert_eq!(format_size(size, true), expected, "{size}");
    }
}
#[test]
fn summary_sizes_above_object_range() {
    assert_eq!(
        format_summary_size(u128::from(u64::MAX) + 1, false),
        "18446744073709551616"
    );
    assert_eq!(
        format_summary_size(u128::MAX, false),
        "340282366920938463463374607431768211455"
    );
    assert_eq!(
        format_summary_size(u128::from(u64::MAX) + 1, true),
        "16.0 EiB"
    );
    assert_eq!(format_summary_size(u128::MAX, true), "16.0 EiB");
}
#[test]
fn object_and_prefix_basename_semantics() {
    for (input, expected) in [
        ("file.txt", "file.txt"),
        ("dir/file.txt", "file.txt"),
        ("dir///file.txt", "file.txt"),
        ("dir/", ""),
    ] {
        assert_eq!(basename_for_object(input.as_bytes()), expected.as_bytes());
    }
    for (input, expected) in [("dir/", "dir"), ("parent/dir////", ""), ("////", "")] {
        assert_eq!(
            basename_for_common_prefix(input.as_bytes()),
            expected.as_bytes()
        );
    }
}
