//! How the s3 commands print sizes, dates and the names of listed entries.
use std::io::{self, Write};

/// The name `s3 ls` prints for an object: its key after the last `/`.
pub fn basename_for_object(key: &[u8]) -> &[u8] {
    key.iter()
        .rposition(|&byte| byte == b'/')
        .map_or(key, |index| &key[index + 1..])
}
/// The name `s3 ls` prints for a common prefix: its last segment.
pub fn basename_for_common_prefix(prefix: &[u8]) -> &[u8] {
    let Some(index) = prefix.iter().rposition(|&byte| byte == b'/') else {
        return prefix;
    };
    let preceding = &prefix[..index];
    preceding
        .iter()
        .rposition(|&byte| byte == b'/')
        .map_or(preceding, |index| &preceding[index + 1..])
}
/// A size as the s3 commands print it: bytes, or `--human-readable`'s text.
pub fn format_size(size: u64, human_readable: bool) -> String {
    if human_readable {
        human_size(size)
    } else {
        size.to_string()
    }
}
/// `--summarize`'s total size, which may exceed any object's.
pub fn format_summary_size(size: u128, human_readable: bool) -> String {
    if human_readable {
        human_size(size.min(u128::from(u64::MAX)) as u64)
    } else {
        size.to_string()
    }
}
fn human_size(size: u64) -> String {
    format_human_readable_rate(size as f64)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EntryDate {
    pub present: bool,
    pub year: i32,
    pub month: i32,
    pub day: i32,
    pub hour: i32,
    pub minute: i32,
    pub second: i32,
}
pub fn entry_name(name: &[u8]) -> &[u8] {
    name
}
/// Writes `YYYY-MM-DD HH:MM:SS`, keeping a wide component whole and clamping a
/// negative one to zero; an absent date is all zeros.
///
/// # Errors
/// Propagates destination write failures.
pub fn print_entry_date(out: &mut impl Write, date: EntryDate) -> io::Result<()> {
    if !date.present {
        return out.write_all(b"0000-00-00 00:00:00");
    }
    write!(
        out,
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
        date.year.max(0),
        date.month.max(0),
        date.day.max(0),
        date.hour.max(0),
        date.minute.max(0),
        date.second.max(0)
    )
}
/// Right-aligns by byte length.
///
/// # Errors
/// Propagates destination write failures.
pub fn print_right_aligned(out: &mut impl Write, width: usize, value: &[u8]) -> io::Result<()> {
    for _ in value.len()..width {
        out.write_all(b" ")?;
    }
    out.write_all(value)
}
/// The Python CLI formats a byte rate and a human-readable size alike.
pub fn format_human_readable_rate(mut value: f64) -> String {
    if value == 1.0 {
        return "1 Byte".to_owned();
    }
    if value < 1024.0 {
        return format!("{} Bytes", value as u64);
    }
    let suffixes = ["KiB", "MiB", "GiB", "TiB", "PiB", "EiB"];
    let mut index = 0;
    value /= 1024.0;
    while value.round_ties_even() >= 1024.0 && index + 1 < suffixes.len() {
        index += 1;
        value /= 1024.0;
    }
    format!("{value:.1} {}", suffixes[index])
}

#[cfg(test)]
mod tests;
