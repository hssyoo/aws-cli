//! URI and query encoding as botocore's canonical path and query do,
//! over `urllib.parse.quote` and botocore's path normalizing (`pytext::urllib`).
use pytext::urllib::{normalize_url_path, quote};

/// `SigV4Auth._canonical_query_string_url`: the pairs of an encoded query,
/// split at the first `=`, sorted, and joined again.
pub(crate) fn canonical_query(query: &str) -> String {
    if query.is_empty() {
        return String::new();
    }
    let mut pairs: Vec<(&str, &str)> = query
        .split('&')
        .map(|pair| pair.split_once('=').unwrap_or((pair, "")))
        .collect();
    pairs.sort_unstable();
    pairs
        .iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect::<Vec<_>>()
        .join("&")
}

/// `SigV4Auth._normalize_url_path`: `botocore.utils.normalize_url_path`
/// quoted with `/~` safe.
pub(crate) fn normalize_path(path: &str) -> String {
    quote(&normalize_url_path(path), "/~")
}
