//! The rules language's standard library and the AWS functions, as
//! botocore's `RuleSetStandardLibary` implements them: an unset argument
//! is `None`, most functions take it, and a wrong type either raises
//! `EndpointResolutionError` with botocore's text or raises something
//! else, which is left to Python. Python's `re` reads `\d` and `\w` as
//! Unicode classes and `$` as the end or a final newline, so a string
//! that is not ASCII is left to Python where a pattern reads it.
use crate::Partitions;
use crate::error::EvalError;
use crate::eval::py_str;
use crate::ir::{EvalValue, FnId};
use std::sync::Arc;

type Arg = Option<EvalValue>;
type Result<T> = std::result::Result<T, EvalError>;

fn raises(what: &str) -> EvalError {
    EvalError::unsupported(format!("{what} raises"))
}

/// `<class 'T'>` for `type(value)`.
fn class(value: &Arg, what: &str) -> Result<String> {
    let name = match value {
        None => "NoneType",
        Some(value) => value.type_name().ok_or_else(|| raises(what))?,
    };
    Ok(format!("<class '{name}'>"))
}

/// A string argument, `None` when unset; anything else raises.
fn string<'a>(arg: &'a Arg, what: &str) -> Result<Option<&'a Arc<str>>> {
    match arg {
        None => Ok(None),
        Some(EvalValue::Str(text)) => Ok(Some(text)),
        Some(_) => Err(raises(what)),
    }
}

/// A string a Python regex will read: ASCII, so that its classes are.
fn ascii<'a>(arg: &'a Arg, what: &str) -> Result<Option<&'a str>> {
    match string(arg, what)? {
        Some(text) if !text.is_ascii() => Err(EvalError::unsupported(format!("{what}: not ASCII"))),
        text => Ok(text.map(|t| &**t)),
    }
}

/// Calls `id` on its evaluated arguments; `None` is an unset result.
pub(crate) fn call(id: FnId, args: &[Arg], partitions: &Partitions) -> Result<Option<EvalValue>> {
    let bool_of = |flag| Ok(Some(EvalValue::Bool(flag)));
    match (id, args) {
        (FnId::IsSet, [value]) => bool_of(value.is_some()),
        (FnId::Not, [value]) => bool_of(!value.as_ref().is_some_and(EvalValue::truthy)),
        (FnId::BooleanEquals, [a, b]) => match (a, b) {
            (Some(EvalValue::Bool(a)), Some(EvalValue::Bool(b))) => bool_of(a == b),
            _ => Err(EvalError::resolution(format!(
                "Both arguments must be bools, not {} and {}.",
                class(a, "booleanEquals")?,
                class(b, "booleanEquals")?
            ))),
        },
        (FnId::StringEquals, [a, b]) => match (a, b) {
            (Some(EvalValue::Str(a)), Some(EvalValue::Str(b))) => bool_of(a == b),
            _ => Err(EvalError::resolution(format!(
                "Both values must be strings, not {} and {}.",
                class(a, "stringEquals")?,
                class(b, "stringEquals")?
            ))),
        },
        (FnId::IsValidHostLabel, [label, subdomains]) => {
            let Some(label) = ascii(label, "isValidHostLabel")? else {
                return bool_of(false);
            };
            bool_of(is_valid_host_label(label, flag(subdomains)))
        }
        (FnId::ParseUrl, [url]) => match string(url, "parseURL")? {
            None => Ok(None),
            Some(url) => parse_url(url),
        },
        (FnId::UriEncode, [text]) => Ok(match text {
            None => None,
            Some(value) => Some(EvalValue::Str(
                quote(py_str(value)?.as_bytes(), b"-_.~").into(),
            )),
        }),
        (FnId::Substring, [text, start, stop, reverse]) => {
            let Some(EvalValue::Str(text)) = text else {
                return Err(EvalError::resolution(format!(
                    "Input must be a string, not {}.",
                    class(text, "substring")?
                )));
            };
            let (Some(start), Some(stop)) = (int(start), int(stop)) else {
                return Err(raises("substring"));
            };
            Ok(substring(text, start, stop, flag(reverse) == Some(true)))
        }
        (FnId::AwsPartition, [region]) => {
            partitions.lookup(ascii(region, "aws.partition")?).map(Some)
        }
        (FnId::AwsParseArn, [arn]) => Ok(string(arn, "aws.parseArn")?.and_then(|a| parse_arn(a))),
        (FnId::AwsIsVirtualHostableS3Bucket, [bucket, subdomains]) => {
            let name = "aws.isVirtualHostableS3Bucket";
            let Some(bucket) = ascii(bucket, name)? else {
                return bool_of(false);
            };
            bool_of(is_virtual_hostable_bucket(bucket, flag(subdomains)))
        }
        _ => Err(raises(&format!("{id:?} with {} arguments", args.len()))),
    }
}

/// A flag botocore compares with `is True` or `is False`.
fn flag(arg: &Arg) -> Option<bool> {
    match arg {
        Some(EvalValue::Bool(flag)) => Some(*flag),
        _ => None,
    }
}

/// An `int`, which a `bool` is too.
fn int(arg: &Arg) -> Option<i64> {
    match arg {
        Some(EvalValue::Int(number)) => Some(*number),
        Some(EvalValue::Bool(flag)) => Some(i64::from(*flag)),
        _ => None,
    }
}

/// `aws_parse_arn`: `arn:partition:service:region:account:resource`, the
/// partition, service and resource not empty, the resource split at each
/// `/` and `:`.
fn parse_arn(arn: &str) -> Option<EvalValue> {
    let parts: Vec<&str> = arn.splitn(6, ':').collect();
    let [prefix, partition, service, region, account, resource] = parts[..] else {
        return None;
    };
    if prefix != "arn" || partition.is_empty() || service.is_empty() || resource.is_empty() {
        return None;
    }
    let ids = resource
        .split(['/', ':'])
        .map(EvalValue::str)
        .collect::<Vec<_>>();
    let fields: [(&str, EvalValue); 5] = [
        ("partition", EvalValue::str(partition)),
        ("service", EvalValue::str(service)),
        ("region", EvalValue::str(region)),
        ("accountId", EvalValue::str(account)),
        ("resourceId", EvalValue::Array(ids.into())),
    ];
    Some(EvalValue::Record(fields.map(|(k, v)| (k.into(), v)).into()))
}

/// Text before a final `\n`, which `$` matches before.
fn before_newline(text: &str) -> &str {
    text.strip_suffix('\n').unwrap_or(text)
}

/// `aws_is_virtual_hostable_s3_bucket`: at least 3 characters, no
/// capital, not an IPv4 address, and a host label; with `subdomains`
/// (`is True`), each `.`-separated label all of that.
fn is_virtual_hostable_bucket(bucket: &str, subdomains: Option<bool>) -> bool {
    if bucket.len() < 3 || bucket.bytes().any(|b| b.is_ascii_uppercase()) || is_ipv4(bucket) {
        return false;
    }
    if subdomains == Some(true) {
        return bucket
            .split('.')
            .all(|label| is_virtual_hostable_bucket(label, Some(false)));
    }
    is_valid_host_label(bucket, Some(false))
}

/// `is_valid_host_label`: `^(?!-)[a-zA-Z\d-]{1,63}(?<!-)$`; with
/// `subdomains` `is False` no `.` at all, with it `is True` each
/// `.`-separated label that.
pub(crate) fn is_valid_host_label(label: &str, subdomains: Option<bool>) -> bool {
    match subdomains {
        Some(false) if label.contains('.') => false,
        Some(true) => label
            .split('.')
            .all(|part| is_valid_host_label(part, Some(false))),
        _ => {
            let text = before_newline(label);
            (1..=63).contains(&text.len())
                && !text.starts_with('-')
                && !text.ends_with('-')
                && text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        }
    }
}

/// `IPV4_RE`: `^(?:[0-9]{1,3}\.){3}[0-9]{1,3}$`.
fn is_ipv4(text: &str) -> bool {
    let octets: Vec<&str> = before_newline(text).split('.').collect();
    octets.len() == 4
        && octets
            .iter()
            .all(|o| (1..=3).contains(&o.len()) && o.bytes().all(|b| b.is_ascii_digit()))
}

/// `substring`: unset if `start >= stop`, the text is shorter than
/// `stop` or not ASCII; else Python's slice `[start:stop]`, or with
/// `reverse` the same span counted from the end.
fn substring(text: &str, start: i64, stop: i64, reverse: bool) -> Option<EvalValue> {
    let len = i64::try_from(text.len()).ok()?;
    if start >= stop || len < stop || !text.is_ascii() {
        return None;
    }
    let (from, to) = if reverse {
        (len - stop, len - start)
    } else {
        (start, stop)
    };
    let clamp = |at: i64| {
        let at = if at < 0 {
            (at + len).max(0)
        } else {
            at.min(len)
        };
        usize::try_from(at).unwrap_or_default()
    };
    let (from, to) = (clamp(from), clamp(to));
    Some(EvalValue::str(text.get(from..to.max(from))?))
}

/// `urllib.parse.quote(text, safe)`: every byte but letters, digits,
/// `_.-~` and `safe` as `%XX`.
fn quote(text: &[u8], safe: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(text.len());
    for &byte in text {
        if byte.is_ascii_alphanumeric() || b"_.-~".contains(&byte) || safe.contains(&byte) {
            out.push(char::from(byte));
        } else {
            out.push('%');
            out.push(char::from(HEX[usize::from(byte >> 4)]));
            out.push(char::from(HEX[usize::from(byte & 15)]));
        }
    }
    out
}

/// `parse_url` over `urlparse`, which first drops leading controls and
/// spaces and every tab and line break, for a URL then of printable ASCII
/// with no userinfo, percent escape, `;` parameters or backslash:
/// unset unless the scheme is `http` or `https` (in any case), the port
/// (if any) is at most 65535 and there is no query. A bracketed host must
/// be an IPv6 address of hex digits and colons. What `urlparse` would do
/// with the rest, and a URL with no host, which makes `isIp` raise, is
/// left to Python.
fn parse_url(url: &str) -> Result<Option<EvalValue>> {
    let unsupported = || {
        Err(EvalError::unsupported(
            "parseURL: a URL urlparse reads its own way",
        ))
    };
    // `is_valid_ipv6_endpoint_url` reads no address in a URL with these.
    let ipv6_ok = !url.contains(['\t', '\r', '\n']);
    let url: String = url
        .trim_start_matches(|c: char| c <= ' ')
        .chars()
        .filter(|c| !matches!(c, '\t' | '\r' | '\n'))
        .collect();
    if !url.bytes().all(|b| b.is_ascii_graphic()) || url.contains(['@', '%', ';', '\\']) {
        return unsupported();
    }
    let url = url.as_str();
    let (scheme, rest) = match url.split_once(':') {
        Some((scheme, rest))
            if scheme.starts_with(|c: char| c.is_ascii_alphabetic())
                && scheme
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b)) =>
        {
            (scheme.to_ascii_lowercase(), rest)
        }
        _ => (String::new(), url),
    };
    let (authority, rest) = match rest.strip_prefix("//") {
        Some(after) => after.split_at(after.find(['/', '?', '#']).unwrap_or(after.len())),
        None => ("", rest),
    };
    let rest = rest.split_once('#').map_or(rest, |(rest, _)| rest);
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    let Some((host, port)) = host_port(authority) else {
        return unsupported();
    };
    let port_ok = port.is_empty()
        || (port.bytes().all(|b| b.is_ascii_digit())
            && port.trim_start_matches('0').len() <= 5
            && port.parse::<u32>().is_ok_and(|p| p <= 65535));
    if !port_ok || !matches!(scheme.as_str(), "http" | "https") || !query.is_empty() {
        return Ok(None);
    }
    if host.is_empty() {
        return unsupported();
    }
    let mut normalized = quote(remove_dot_segments(path).as_bytes(), b"/");
    if !normalized.ends_with('/') {
        normalized.push('/');
    }
    let is_ip = (authority.starts_with('[') && ipv6_ok) || is_ipv4(&host.to_ascii_lowercase());
    let fields: [(&str, EvalValue); 5] = [
        ("scheme", EvalValue::str(&scheme)),
        ("authority", EvalValue::str(authority)),
        ("path", EvalValue::str(path)),
        ("normalizedPath", EvalValue::Str(normalized.into())),
        ("isIp", EvalValue::Bool(is_ip)),
    ];
    Ok(Some(EvalValue::Record(
        fields.map(|(k, v)| (k.into(), v)).into(),
    )))
}

/// The host and port of a netloc with no userinfo, as `_hostinfo` splits
/// them; `None` for brackets other than around an IPv6 address of hex
/// digits and colons, followed by nothing or a port.
fn host_port(authority: &str) -> Option<(&str, &str)> {
    if !authority.contains(['[', ']']) {
        return Some(authority.split_once(':').unwrap_or((authority, "")));
    }
    let (host, after) = authority.strip_prefix('[')?.split_once(']')?;
    let fits = !host.contains(['[', ']']) && is_ipv6(host);
    match after.strip_prefix(':') {
        Some(port) if fits => Some((host, port)),
        None if fits && after.is_empty() => Some((host, "")),
        _ => None,
    }
}

/// botocore's `normalize_url_path`: `/` for an empty path, else the path
/// with empty, `.` and `..` segments resolved, its leading and trailing
/// `/` kept.
fn remove_dot_segments(path: &str) -> String {
    if path.is_empty() {
        return "/".into();
    }
    let mut out: Vec<&str> = Vec::new();
    for segment in path.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            segment => out.push(segment),
        }
    }
    let first = if path.starts_with('/') { "/" } else { "" };
    let last = if path.ends_with('/') && !out.is_empty() {
        "/"
    } else {
        ""
    };
    format!("{first}{}{last}", out.join("/"))
}

/// An IPv6 address `ipaddress` accepts, of hex digits and colons only: up
/// to eight groups of at most four digits, at most one `::`, which stands
/// for at least one group.
pub(crate) fn is_ipv6(host: &str) -> bool {
    if !host.bytes().all(|b| b.is_ascii_hexdigit() || b == b':') {
        return false;
    }
    let group = |g: &str| (1..=4).contains(&g.len());
    match host.split_once("::") {
        Some((head, tail)) => {
            let side = |s: &str| -> Option<usize> {
                if s.is_empty() {
                    return Some(0);
                }
                let groups: Vec<&str> = s.split(':').collect();
                groups.iter().all(|g| group(g)).then_some(groups.len())
            };
            matches!((side(head), side(tail)), (Some(a), Some(b)) if a + b <= 7)
        }
        None => {
            let groups: Vec<&str> = host.split(':').collect();
            groups.len() == 8 && groups.iter().all(|g| group(g))
        }
    }
}
