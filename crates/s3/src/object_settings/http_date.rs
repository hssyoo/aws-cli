//! The HTTP date botocore sends for a timestamp header such as `Expires`.
//!
//! botocore's merged S3 model types `Expires` as a timestamp
//! (data/s3/2006-03-01/service-2.sdk-extras.json). Its serializer reads the
//! value with `parse_to_aware_datetime`, which takes an epoch or anything
//! `dateutil.parser.parse` reads, with UTC for a value without a zone, then
//! sends the instant's whole seconds as an RFC 822 date
//! (`Serializer._timestamp_rfc822`).
//!
//! Only the forms whose instant depends on neither dateutil's guesses nor
//! the local zone are read here:
//!
//! * an ISO 8601 date, `2037-10-21`, or date and time,
//!   `2037-10-21T07:28[:00[.5]]`, with an optional `Z`, `+05:30`, or `-0530`
//! * an IMF-fixdate, `Wed, 21 Oct 2037 07:28:00 GMT`, whose weekday dateutil
//!   ignores
//!
//! An epoch is left out: botocore reads it in the local zone. So is a year
//! before 1000, which dateutil reads as a two-digit year in some forms, and an
//! instant on or after 9999-12-31, which botocore cannot convert from every
//! local zone back to UTC.
use std::fmt;
use std::str::FromStr;

/// An instant botocore sends as an HTTP date, to the whole second.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct HttpDate {
    seconds: i64,
}

/// A timestamp outside the forms [`HttpDate`] reads as botocore does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct UnconvertedTimestamp;
impl fmt::Display for UnconvertedTimestamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("timestamp is not in a form native converts")
    }
}
impl std::error::Error for UnconvertedTimestamp {}

impl FromStr for HttpDate {
    type Err = UnconvertedTimestamp;
    /// The instant `text` names, as botocore reads it.
    fn from_str(text: &str) -> Result<Self, UnconvertedTimestamp> {
        let text = text.as_bytes();
        iso_8601(text)
            .or_else(|| imf_fixdate(text))
            .filter(|&seconds| seconds < LAST_DAY * SECONDS_PER_DAY)
            .map(|seconds| Self { seconds })
            .ok_or(UnconvertedTimestamp)
    }
}

/// The IMF-fixdate `formatdate(..., usegmt=True)` writes.
impl fmt::Display for HttpDate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let days = self.seconds.div_euclid(SECONDS_PER_DAY);
        let time = self.seconds.rem_euclid(SECONDS_PER_DAY);
        let (year, month, day) = timestamp::civil_from_days(days);
        let weekday = WEEKDAYS[usize::try_from((days + 3).rem_euclid(7)).unwrap_or(0)];
        write!(
            f,
            "{weekday}, {day:02} {} {year:04} {:02}:{:02}:{:02} GMT",
            MONTHS[usize::from(month) - 1],
            time / 3600,
            time / 60 % 60,
            time % 60,
        )
    }
}

const SECONDS_PER_DAY: i64 = 86_400;
/// The days from the epoch to 9999-12-31, where an instant stops converting
/// back to UTC in a zone east of UTC.
const LAST_DAY: i64 = 2_932_896;
const WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

fn iso_8601(text: &[u8]) -> Option<i64> {
    let mut rest = Cursor(text);
    let year = rest.digits(4)?;
    rest.expect(b'-')?;
    let month = rest.digits(2)?;
    rest.expect(b'-')?;
    let date = date_seconds(year, month, rest.digits(2)?)?;
    if rest.0.is_empty() {
        return Some(date);
    }
    rest.expect(b'T')?;
    let hour = rest.digits(2)?;
    rest.expect(b':')?;
    let minute = rest.digits(2)?;
    let second = if rest.eat(b':') { rest.seconds()? } else { 0 };
    Some(date + clock(hour, minute, second)? - zone_offset(rest.0)?)
}

fn zone_offset(zone: &[u8]) -> Option<i64> {
    let (sign, rest) = match zone {
        [] | [b'Z'] => return Some(0),
        [b'+', rest @ ..] => (1, rest),
        [b'-', rest @ ..] => (-1, rest),
        _ => return None,
    };
    let mut rest = Cursor(rest);
    let hours = rest.digits(2)?;
    rest.eat(b':');
    let minutes = rest.digits(2)?;
    (rest.0.is_empty() && hours < 24 && minutes < 60)
        .then(|| sign * i64::from(hours * 3600 + minutes * 60))
}

fn imf_fixdate(text: &[u8]) -> Option<i64> {
    let mut rest = Cursor(text);
    rest.name(&WEEKDAYS)?;
    rest.literal(b", ")?;
    let day = rest.digits(2)?;
    rest.expect(b' ')?;
    let month = rest.name(&MONTHS)?;
    rest.expect(b' ')?;
    let year = rest.digits(4)?;
    rest.expect(b' ')?;
    let time = rest.clock()?;
    (rest.0 == b" GMT").then_some(())?;
    Some(date_seconds(year, month, day)? + time)
}

/// The instant a date of a year from 1000 on starts; `None` for a date no
/// calendar has.
fn date_seconds(year: u32, month: u32, day: u32) -> Option<i64> {
    let year = i32::try_from(year).ok().filter(|year| *year >= 1000)?;
    let (month, day) = (u8::try_from(month).ok()?, u8::try_from(day).ok()?);
    Some(timestamp::checked_days_from_civil(year, month, day)? * SECONDS_PER_DAY)
}

fn clock(hour: u32, minute: u32, second: u32) -> Option<i64> {
    (hour < 24 && minute < 60 && second < 60).then(|| i64::from(hour * 3600 + minute * 60 + second))
}

struct Cursor<'a>(&'a [u8]);
impl Cursor<'_> {
    fn digits(&mut self, count: usize) -> Option<u32> {
        let (digits, rest) = self.0.split_at_checked(count)?;
        let mut value = 0;
        for &digit in digits {
            digit.is_ascii_digit().then_some(())?;
            value = value * 10 + u32::from(digit - b'0');
        }
        self.0 = rest;
        Some(value)
    }
    fn eat(&mut self, byte: u8) -> bool {
        let Some((&first, rest)) = self.0.split_first() else {
            return false;
        };
        let matched = first == byte;
        if matched {
            self.0 = rest;
        }
        matched
    }
    fn expect(&mut self, byte: u8) -> Option<()> {
        self.eat(byte).then_some(())
    }
    fn literal(&mut self, text: &[u8]) -> Option<()> {
        self.0 = self.0.strip_prefix(text)?;
        Some(())
    }
    fn name(&mut self, names: &[&str]) -> Option<u32> {
        let (number, name) = (1..)
            .zip(names)
            .find(|(_, name)| self.0.starts_with(name.as_bytes()))?;
        self.0 = &self.0[name.len()..];
        Some(number)
    }
    fn seconds(&mut self) -> Option<u32> {
        let second = self.digits(2)?;
        if self.eat(b'.') {
            let fraction = self
                .0
                .iter()
                .take_while(|byte| byte.is_ascii_digit())
                .count();
            (1..=6).contains(&fraction).then_some(())?;
            self.0 = &self.0[fraction..];
        }
        Some(second)
    }
    fn clock(&mut self) -> Option<i64> {
        let hour = self.digits(2)?;
        self.expect(b':')?;
        let minute = self.digits(2)?;
        self.expect(b':')?;
        clock(hour, minute, self.digits(2)?)
    }
}

#[cfg(test)]
mod tests;
