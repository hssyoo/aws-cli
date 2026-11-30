//! The region names botocore accepts, and the FIPS pseudo-regions its
//! client creation rewrites. Both client stacks use these.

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

/// `ClientCreator._normalize_fips_region`: the region without `fips-` and
/// `-fips` (every `fips-`, then every `-fips`), and whether it had either,
/// which turns FIPS on.
pub fn normalize_fips_region(region: &str) -> (String, bool) {
    let normalized = region.replace("fips-", "").replace("-fips", "");
    let pseudo = normalized != region;
    (normalized, pseudo)
}

#[cfg(test)]
mod tests;
