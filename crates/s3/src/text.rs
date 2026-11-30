//! How the s3 commands print sizes and the names of listed entries.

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
    cli_core::output::format_human_readable_rate(size as f64)
}

#[cfg(test)]
mod tests;
