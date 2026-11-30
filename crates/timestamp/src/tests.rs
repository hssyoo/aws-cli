use super::*;

/// An ISO 8601 text's instant: its zoned reading with the zone taken away,
/// `None` for a naive one.
fn iso8601_instant(text: &str) -> Option<Timestamp> {
    Timestamp::parse_iso8601_zoned(text)?.instant()
}

/// 2015-08-30T12:36:00Z, the AWS SigV4 test suite's date: a Sunday.
const SUITE: i64 = 1_440_938_160;
/// 2024-02-29T12:34:56Z, a leap day: a Thursday.
const LEAP_DAY: i64 = 1_709_210_096;
/// 0001-01-01T00:00:00Z and 9999-12-31T23:59:59Z, the ends of Python's
/// `datetime` range.
const FIRST: i64 = -62_135_596_800;
const LAST: i64 = 253_402_300_799;

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn at(seconds: i64) -> Result<Timestamp, String> {
    Timestamp::from_unix_seconds(seconds).ok_or(format!("{seconds} is out of range"))
}

fn at_micros(micros: i64) -> Result<Timestamp, String> {
    Timestamp::from_unix_micros(micros).ok_or(format!("{micros} µs is out of range"))
}

fn civil(year: i32, month: u8, day: u8, hour: u8, minute: u8, second: u8) -> Civil {
    Civil {
        year,
        month,
        day,
        hour,
        minute,
        second,
        microsecond: 0,
    }
}

#[test]
fn instants_have_their_civil_date_and_time() -> TestResult {
    assert_eq!(at(0)?.civil(), civil(1970, 1, 1, 0, 0, 0));
    assert_eq!(at(SUITE)?.civil(), civil(2015, 8, 30, 12, 36, 0));
    assert_eq!(at(LEAP_DAY)?.civil(), civil(2024, 2, 29, 12, 34, 56));
    assert_eq!(at(-1)?.civil(), civil(1969, 12, 31, 23, 59, 59));
    assert_eq!(at(FIRST)?.civil(), civil(1, 1, 1, 0, 0, 0));
    assert_eq!(at(LAST)?.civil(), civil(9999, 12, 31, 23, 59, 59));
    let before = at_micros(-1)?.civil();
    assert_eq!(
        before,
        Civil {
            microsecond: 999_999,
            ..civil(1969, 12, 31, 23, 59, 59)
        }
    );
    Ok(())
}

#[test]
fn the_range_is_python_s_datetime_range() {
    assert!(Timestamp::from_unix_seconds(FIRST - 1).is_none());
    assert!(Timestamp::from_unix_seconds(LAST + 1).is_none());
    assert!(Timestamp::from_unix_micros(LAST * 1_000_000 + 999_999).is_some());
    assert!(Timestamp::from_unix_micros(LAST * 1_000_000 + 1_000_000).is_none());
    assert!(Timestamp::from_unix_seconds(i64::MAX).is_none());
    assert!(Timestamp::from_unix_seconds(i64::MIN).is_none());
}

/// Every day of the range, sampled, survives the trip to a civil date and
/// back, and consecutive days are consecutive dates.
#[test]
fn civil_dates_round_trip_across_the_range() -> TestResult {
    let mut seconds = FIRST;
    while seconds <= LAST {
        let instant = at(seconds)?;
        assert_eq!(Timestamp::from_civil(instant.civil()), Some(instant));
        let next = at(seconds + 86_400).map(|next| next.civil());
        if let Ok(next) = next {
            let today = instant.civil();
            let advanced = (next.year, next.month, next.day) > (today.year, today.month, today.day);
            assert!(advanced, "{today:?} then {next:?}");
        }
        seconds += 86_400 * 97 + 3_601;
    }
    Ok(())
}

#[test]
fn only_dates_and_times_that_exist_are_civil() {
    for valid in [
        civil(2024, 2, 29, 0, 0, 0),
        civil(2000, 2, 29, 23, 59, 59),
        civil(2023, 12, 31, 0, 0, 0),
    ] {
        assert!(Timestamp::from_civil(valid).is_some(), "{valid:?}");
    }
    for invalid in [
        civil(2023, 2, 29, 0, 0, 0),
        civil(1900, 2, 29, 0, 0, 0),
        civil(2023, 13, 1, 0, 0, 0),
        civil(2023, 0, 1, 0, 0, 0),
        civil(2023, 4, 31, 0, 0, 0),
        civil(2023, 1, 0, 0, 0, 0),
        civil(2023, 1, 1, 24, 0, 0),
        civil(2023, 1, 1, 0, 60, 0),
        civil(2023, 1, 1, 0, 0, 60),
        civil(0, 1, 1, 0, 0, 0),
        civil(10_000, 1, 1, 0, 0, 0),
        Civil {
            microsecond: 1_000_000,
            ..civil(2023, 1, 1, 0, 0, 0)
        },
    ] {
        assert_eq!(Timestamp::from_civil(invalid), None, "{invalid:?}");
    }
}

#[test]
fn the_basic_form_is_sigv4_s_and_drops_the_fraction() -> TestResult {
    assert_eq!(at(0)?.iso8601_basic(), "19700101T000000Z");
    assert_eq!(at(SUITE)?.iso8601_basic(), "20150830T123600Z");
    assert_eq!(at(LEAP_DAY)?.basic_date(), "20240229");
    assert_eq!(
        at_micros(SUITE * 1_000_000 + 999_999)?.iso8601_basic(),
        "20150830T123600Z"
    );
    assert_eq!(at(FIRST)?.iso8601_basic(), "00010101T000000Z");
    Ok(())
}

#[test]
fn the_basic_form_parses_only_instants_that_exist() -> TestResult {
    for seconds in [0, SUITE, LEAP_DAY, FIRST, LAST] {
        let instant = at(seconds)?;
        assert_eq!(
            Timestamp::parse_iso8601_basic(&instant.iso8601_basic()),
            Some(instant)
        );
    }
    for text in [
        "nope",
        "",
        "20161318T143303Z",
        "20160832T143303Z",
        "20230229T000000Z",
        "20160818T243303Z",
        "20160818T146003Z",
        "20160818T143360Z",
        "00000101T000000Z",
        "+0160818T143303Z",
        "20160818 143303Z",
        "20160818T143303",
        "20160818T143303z",
        "20160818T14330３Z",
        "20160818T143303Z ",
    ] {
        assert_eq!(Timestamp::parse_iso8601_basic(text), None, "{text}");
    }
    Ok(())
}

/// botocore's `_timestamp_iso8601`: a fraction only when there are
/// microseconds, and then six digits.
#[test]
fn the_extended_form_is_botocore_s() -> TestResult {
    assert_eq!(at(SUITE)?.iso8601(), "2015-08-30T12:36:00Z");
    assert_eq!(
        at_micros(SUITE * 1_000_000 + 123_456)?.iso8601(),
        "2015-08-30T12:36:00.123456Z"
    );
    assert_eq!(
        at_micros(SUITE * 1_000_000 + 500_000)?.iso8601(),
        "2015-08-30T12:36:00.500000Z"
    );
    assert_eq!(at_micros(-1)?.iso8601(), "1969-12-31T23:59:59.999999Z");
    Ok(())
}

#[test]
fn the_extended_form_parses_with_a_zone_and_a_fraction() -> TestResult {
    let suite = at(SUITE)?;
    let micros = |extra: i64| at_micros(SUITE * 1_000_000 + extra).map(Some);
    for (text, expected) in [
        ("2015-08-30T12:36:00Z", Some(suite)),
        ("2015-08-30t12:36:00z", Some(suite)),
        ("2015-08-30 12:36:00Z", Some(suite)),
        ("2015-08-30T12:36:00+00:00", Some(suite)),
        ("2015-08-30T13:36:00+01:00", Some(suite)),
        ("2015-08-30T11:06:00-0130", Some(suite)),
        ("2015-08-31T00:36:00+12:00", Some(suite)),
        ("2015-08-30T12:36:00.123456Z", micros(123_456)?),
        ("2015-08-30T12:36:00.1Z", micros(100_000)?),
        ("2015-08-30T12:36:00.1234567Z", micros(123_456)?),
        ("2015-08-30T12:36:00.000001+00:00", micros(1)?),
    ] {
        assert_eq!(iso8601_instant(text), expected, "{text}");
    }
    for text in [
        "2015-08-30T12:36:00",
        "2015-08-30T12:36Z",
        "2015-08-30T12:36:00.Z",
        "2015-02-29T12:36:00Z",
        "2015-08-30T12:36:00+24:00",
        "2015-08-30T12:36:00+0:00",
        "2015-08-30T12:36:00Zjunk",
        "20150830T123600Z",
        "0001-01-01T00:00:00+00:01",
        "9999-12-31T23:59:59-00:01",
    ] {
        assert_eq!(iso8601_instant(text), None, "{text}");
    }
    Ok(())
}

/// botocore's `_timestamp_unixtimestamp`: whole seconds as an integer,
/// else the float Python computes, as `repr` prints it.
#[test]
fn epoch_seconds_print_as_python_prints_them() -> TestResult {
    for (micros, text) in [
        (0, "0"),
        (SUITE * 1_000_000, "1440938160"),
        (-1_000_000, "-1"),
        (SUITE * 1_000_000 + 500_000, "1440938160.5"),
        (SUITE * 1_000_000 + 123_456, "1440938160.123456"),
        // The case botocore's comment names: 1 + 3691 / 10**6 would not do.
        (1_003_691, "1.003691"),
        (-1_500_000, "-1.5"),
        // Python's repr turns to an exponent below 1e-4.
        (1, "1e-06"),
        (-1, "-1e-06"),
        (99, "9.9e-05"),
        (100, "0.0001"),
        // Past 2**33 seconds a float no longer holds every microsecond.
        (LAST * 1_000_000 + 999_999, "253402300800.0"),
    ] {
        assert_eq!(at_micros(micros)?.epoch_seconds(), text, "{micros}");
    }
    Ok(())
}

/// botocore's `_timestamp_rfc822`: `formatdate(..., usegmt=True)`, whole
/// seconds.
#[test]
fn rfc_822_is_email_utils_formatdate_in_gmt() -> TestResult {
    assert_eq!(at(0)?.rfc822(), "Thu, 01 Jan 1970 00:00:00 GMT");
    assert_eq!(at(SUITE)?.rfc822(), "Sun, 30 Aug 2015 12:36:00 GMT");
    assert_eq!(at(LEAP_DAY)?.rfc822(), "Thu, 29 Feb 2024 12:34:56 GMT");
    assert_eq!(
        at_micros(SUITE * 1_000_000 + 999_999)?.rfc822(),
        "Sun, 30 Aug 2015 12:36:00 GMT"
    );
    assert_eq!(at(FIRST)?.rfc822(), "Mon, 01 Jan 0001 00:00:00 GMT");
    Ok(())
}

#[test]
fn rfc_822_parses_the_dates_services_send() -> TestResult {
    let suite = Some(at(SUITE)?);
    for text in [
        "Sun, 30 Aug 2015 12:36:00 GMT",
        "30 Aug 2015 12:36:00 GMT",
        "Sun, 30 Aug 2015 12:36:00 UTC",
        "Sun, 30 Aug 2015 12:36:00 +0000",
        "Sun, 30 Aug 2015 13:36:00 +0100",
        "Sun, 30 Aug 2015 12:36:00 -0000",
    ] {
        assert_eq!(Timestamp::parse_rfc822(text), suite, "{text}");
    }
    assert_eq!(
        Timestamp::parse_rfc822("Mon, 3 Aug 2015 00:00:00 GMT"),
        Some(at(1_438_560_000)?)
    );
    for text in [
        "",
        "Sun, 30 Aug 2015 12:36:00",
        "Sun, 31 Feb 2015 12:36:00 GMT",
        "Sun, 30 Foo 2015 12:36:00 GMT",
        "Sunday, 30 Aug 2015 12:36:00 GMT",
        "Sun 30 Aug 2015 12:36:00 GMT",
        "Sun, 30 Aug 15 12:36:00 GMT",
        "Sun, 30 Aug 2015 12:36 GMT",
        "Sun, 30 Aug 2015 12:36:00 EST",
        "Sun, 30 Aug 2015 12:36:00 GMT junk",
    ] {
        assert_eq!(Timestamp::parse_rfc822(text), None, "{text}");
    }
    Ok(())
}

/// Each form reads back what it writes.
#[test]
fn every_form_reads_back_what_it_writes() -> TestResult {
    for micros in [
        0,
        SUITE * 1_000_000,
        SUITE * 1_000_000 + 123_456,
        LEAP_DAY * 1_000_000 + 1,
        -1,
        -1_500_000,
        FIRST * 1_000_000,
        LAST * 1_000_000 + 999_999,
    ] {
        let instant = at_micros(micros)?;
        let whole = at(instant.unix_seconds())?;
        assert_eq!(iso8601_instant(&instant.iso8601()), Some(instant));
        assert_eq!(
            Timestamp::parse_iso8601_basic(&instant.iso8601_basic()),
            Some(whole)
        );
        assert_eq!(Timestamp::parse_rfc822(&instant.rfc822()), Some(whole));
        // botocore reads the number back through `float` and
        // `fromtimestamp`; a double holds every microsecond to 2**33
        // seconds.
        if instant.unix_seconds().abs() < 1 << 33 {
            let seconds: f64 = instant.epoch_seconds().parse()?;
            assert_eq!(
                Timestamp::from_epoch_float(seconds),
                Some(instant),
                "{}",
                instant.epoch_seconds()
            );
        }
    }
    Ok(())
}

#[test]
fn seconds_and_microseconds_split_toward_the_past() -> TestResult {
    let instant = at_micros(-1_500_000)?;
    assert_eq!(instant.unix_seconds(), -2);
    assert_eq!(instant.subsec_micros(), 500_000);
    assert_eq!(instant.unix_micros(), -1_500_000);
    assert!(Timestamp::now().unix_seconds() > SUITE);
    Ok(())
}

/// The range ends are public: callers bound epoch values with them.
#[test]
fn the_range_ends_are_datetime_min_and_max() -> TestResult {
    assert_eq!(Timestamp::MIN.civil(), civil(1, 1, 1, 0, 0, 0));
    let last = Civil {
        microsecond: 999_999,
        ..civil(9999, 12, 31, 23, 59, 59)
    };
    assert_eq!(Timestamp::MAX.civil(), last);
    let (min, max) = (Timestamp::MIN.unix_micros(), Timestamp::MAX.unix_micros());
    assert_eq!(Timestamp::from_unix_micros(min), Some(Timestamp::MIN));
    assert_eq!(Timestamp::from_unix_micros(max), Some(Timestamp::MAX));
    assert_eq!(Timestamp::from_unix_micros(min - 1), None);
    assert_eq!(Timestamp::from_unix_micros(max + 1), None);
    Ok(())
}

/// Anchors from the model crate's former copy: a leap day, the day after a
/// leap February, the last day of the range, and RFC 822 before the epoch.
#[test]
fn civil_anchors_and_an_instant_before_the_epoch() -> TestResult {
    let leap = Timestamp::from_civil(civil(2020, 2, 29, 12, 34, 56));
    assert_eq!(leap.map(|t| t.unix_seconds()), Some(1_582_979_696));
    let march = Timestamp::from_civil(civil(2000, 3, 1, 0, 0, 0));
    assert_eq!(march.map(|t| t.unix_seconds()), Some(11_017 * 86_400));
    let last_day = Timestamp::from_civil(civil(9999, 12, 31, 0, 0, 0));
    assert_eq!(last_day.map(|t| t.unix_seconds()), Some(2_932_896 * 86_400));
    assert_eq!(at(-1)?.civil(), civil(1969, 12, 31, 23, 59, 59));
    assert_eq!(at(-1)?.rfc822(), "Wed, 31 Dec 1969 23:59:59 GMT");
    assert_eq!(Timestamp::from_civil(civil(2021, 2, 29, 0, 0, 0)), None);
    Ok(())
}

/// `datetime.datetime.fromtimestamp(value, timezone.utc)` in CPython 3.14:
/// the float's fraction rounds half to even at the microsecond.
#[test]
fn float_epochs_round_as_fromtimestamp_does() {
    let at = |value: f64| {
        Timestamp::from_epoch_float(value).map(|t| (t.unix_seconds(), t.subsec_micros()))
    };
    for (value, expected) in [
        (1.5, Some((1, 500_000))),
        (-1.5, Some((-2, 500_000))),
        (0.000_000_5, Some((0, 0))),
        (0.000_001_5, Some((0, 2))),
        (1_582_979_696.999_999_9, Some((1_582_979_697, 0))),
        (-0.000_000_1, Some((0, 0))),
        (f64::NAN, None),
        (f64::INFINITY, None),
        (1e20, None),
    ] {
        assert_eq!(at(value), expected, "{value}");
    }
}

/// The wall time and zone as written, for `datetime.isoformat` of what
/// dateutil reads; the plain parsers still require a zone.
#[test]
fn zoned_parses_keep_the_wall_time_and_the_written_zone() -> TestResult {
    let cases = [
        (
            "2015-08-30T13:36:00.123+01:00",
            "2015-08-30T13:36:00.123000+01:00",
        ),
        ("2015-08-30T12:36:00Z", "2015-08-30T12:36:00+00:00"),
        ("2015-08-30T11:06:00-0130", "2015-08-30T11:06:00-01:30"),
        ("2015-08-30 12:36:00", "2015-08-30T12:36:00"),
        ("2015-08-30T12:36:00.000001", "2015-08-30T12:36:00.000001"),
        ("2015-08-30", "2015-08-30T00:00:00"),
    ];
    for (text, iso) in cases {
        let zoned = Timestamp::parse_iso8601_zoned(text).ok_or(text)?;
        assert_eq!(zoned.isoformat(), iso, "{text}");
    }
    assert_eq!(iso8601_instant("2015-08-30 12:36:00"), None);
    assert_eq!(iso8601_instant("2015-08-30"), None);
    let rfc = Timestamp::parse_rfc822_zoned("Sun, 30 Aug 2015 13:36:00 +0100").ok_or("rfc")?;
    assert_eq!(rfc.isoformat(), "2015-08-30T13:36:00+01:00");
    let gmt = Timestamp::parse_rfc822_zoned("30 Aug 2015 12:36:00 GMT").ok_or("gmt")?;
    assert_eq!(gmt.isoformat(), "2015-08-30T12:36:00+00:00");
    for text in [
        "2015-08-30T12:36Z",
        "2015-02-29T00:00:00",
        "2015-08-30T12:36:00+24:00",
    ] {
        assert_eq!(Timestamp::parse_iso8601_zoned(text), None, "{text}");
    }
    Ok(())
}

/// `fromtimestamp(t, tz).isoformat()` for a fixed offset, seconds included.
#[test]
fn an_instant_in_a_fixed_zone_prints_its_wall_time() -> TestResult {
    let instant = at_micros(SUITE * 1_000_000 + 500_000)?;
    let cases = [
        (0, "2015-08-30T12:36:00.500000+00:00"),
        (19_800, "2015-08-30T18:06:00.500000+05:30"),
        (-37_815, "2015-08-30T02:05:45.500000-10:30:15"),
    ];
    for (offset, iso) in cases {
        let zoned = instant.zoned(offset).ok_or("zoned")?;
        assert_eq!(zoned.isoformat(), iso, "{offset}");
    }
    assert_eq!(Timestamp::MAX.zoned(3_600), None);
    Ok(())
}

/// Every day of a 400-year era survives the trip to a civil date and back,
/// and only dates that exist have days: around each kind of leap year, as
/// `datetime.date` counts them in the toolchain CPython.
#[test]
fn civil_days_are_python_s_ordinals() -> TestResult {
    let first = days_from_civil(2000, 1, 1);
    assert_eq!(first, 10_957);
    for days in first..first + 146_097 {
        let (year, month, day) = civil_from_days(days);
        assert_eq!(
            checked_days_from_civil(year, month, day),
            Some(days),
            "{days}"
        );
    }
    let script = r"
import datetime
for y in (1, 1000, 1600, 1700, 1900, 1969, 2000, 2023, 2024, 2100, 9999):
    for m in range(0, 14):
        for d in range(0, 33):
            try:
                print(datetime.date(y, m, d).toordinal() - 719163)
            except ValueError:
                print('-')
";
    let expected = pytext::testing::python(script, b"")?;
    let mut got = String::new();
    for year in [
        1, 1000, 1600, 1700, 1900, 1969, 2000, 2023, 2024, 2100, 9999,
    ] {
        for month in 0..14 {
            for day in 0..33 {
                let line = checked_days_from_civil(year, month, day)
                    .map_or_else(|| "-".to_owned(), |days| days.to_string());
                got.push_str(&line);
                got.push('\n');
            }
        }
    }
    assert_eq!(String::from_utf8_lossy(&expected), got);
    Ok(())
}
