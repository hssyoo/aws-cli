//! The region names botocore accepts.

/// botocore's `validate_region_name`, which its session raises
/// InvalidRegionError for when it creates any client: `re.match` of
/// `^(?![0-9]+$)(?!-)[a-zA-Z0-9-]{,63}(?<!-)$`, whose `$` also matches
/// before one final newline.
pub fn is_valid_name(region: &str) -> bool {
    let label = region.strip_suffix('\n').unwrap_or(region);
    label.len() <= 63
        && !label.starts_with('-')
        && !label.ends_with('-')
        && label
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-')
        && (label.is_empty() || !label.bytes().all(|c| c.is_ascii_digit()))
}

#[cfg(test)]
mod tests;
