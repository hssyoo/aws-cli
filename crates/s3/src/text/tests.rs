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
#[test]
fn rates_truncate_below_a_kib_and_round_the_exact_double_above() {
    for (rate, expected) in [
        (0.0, "0 Bytes"),
        (0.5, "0 Bytes"),
        (1.0, "1 Byte"),
        (1.5, "1 Bytes"),
        (2.5, "2 Bytes"),
        (5.9, "5 Bytes"),
        (1023.9, "1023 Bytes"),
        (1075.2, "1.1 KiB"),
        (1280.0, "1.2 KiB"),
        (1536.0, "1.5 KiB"),
        (1587.2, "1.6 KiB"),
        (1587.1999999999998, "1.5 KiB"),
        (7168.0, "7.0 KiB"),
        (1048063.9, "1023.5 KiB"),
        (1048063.99, "1023.5 KiB"),
    ] {
        assert_eq!(format_human_readable_rate(rate), expected, "{rate}");
    }
}
#[test]
fn right_alignment_only_pads_short_values() -> std::io::Result<()> {
    for (width, expected) in [(5, b"  abc".as_slice()), (3, b"abc"), (2, b"abc")] {
        let mut out = Vec::new();
        print_right_aligned(&mut out, width, b"abc")?;
        assert_eq!(out, expected);
    }
    Ok(())
}
#[test]
fn entry_dates_handle_present_missing_negative_wide_components() -> std::io::Result<()> {
    for (date, expected) in [
        (
            EntryDate {
                present: true,
                year: 2026,
                month: 7,
                day: 2,
                hour: 3,
                minute: 4,
                second: 5,
            },
            "2026-07-02 03:04:05",
        ),
        (
            EntryDate {
                year: 9999,
                month: 99,
                ..EntryDate::default()
            },
            "0000-00-00 00:00:00",
        ),
        (
            EntryDate {
                present: true,
                year: -1,
                month: -2,
                day: -3,
                hour: -4,
                minute: -5,
                second: -6,
            },
            "0000-00-00 00:00:00",
        ),
        (
            EntryDate {
                present: true,
                year: 12345,
                month: 123,
                day: 456,
                hour: 78,
                minute: 901,
                second: 2345,
            },
            "12345-123-456 78:901:2345",
        ),
    ] {
        let mut out = Vec::new();
        print_entry_date(&mut out, date)?;
        assert_eq!(out, expected.as_bytes());
    }
    Ok(())
}
#[test]
fn empty_and_nonempty_entry_names() {
    assert_eq!(entry_name(b""), b"");
    assert_eq!(entry_name(b"prefix/object.txt"), b"prefix/object.txt");
}
