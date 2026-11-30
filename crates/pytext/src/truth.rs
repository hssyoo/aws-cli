//! `bool(value)` for the values CPython builds from text it reads: a JSON
//! number's literal, and (feature `serde_json`) a `json.loads` value. A
//! value type a crate of its own defines answers on that type, built on
//! these: `model::value::Value::truthy`, `awscli_argparse`'s namespace
//! `Value::truthy`.

/// `bool(json.loads(text))` for a JSON number literal, or `json.dumps`'s
/// spelling of one that is not finite: an integer is false when every digit
/// is zero, at any magnitude; a float when it rounds to zero, so `1e-400` is
/// false and `1e400`, read as infinity, true; NaN is true.
pub fn number(text: &str) -> bool {
    let integer = text
        .bytes()
        .all(|byte| byte.is_ascii_digit() || byte == b'-');
    if integer {
        return text.bytes().any(|byte| matches!(byte, b'1'..=b'9'));
    }
    text.parse::<f64>().map_or(true, |value| value != 0.0)
}

/// `bool(value)` of what `json.loads` gives for `value`.
#[cfg(feature = "serde_json")]
pub fn json(value: &serde_json::Value) -> bool {
    use serde_json::Value;
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(literal) => number(&literal.to_string()),
        Value::String(text) => !text.is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Object(members) => !members.is_empty(),
    }
}

#[cfg(test)]
mod tests;
