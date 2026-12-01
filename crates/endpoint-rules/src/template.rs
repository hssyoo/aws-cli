//! Template strings as botocore resolves them (`RuleSetStandardLibary`):
//! a string is a template only where `TEMPLATE_STRING_RE`
//! (`\{[a-zA-Z#]+\}`) finds a match, and a template splits as
//! `string.Formatter.parse` splits it: `{{` is `{`, `}}` is `}`, and
//! `{field}` a reference. A lone `}`, an unclosed `{`, and a field that is
//! empty or has a conversion, a format spec, an attribute or an index are
//! refused: botocore raises on each, or looks up a name no rule binds.
use crate::error::DecodeError;
use crate::ir::TemplatePart;

/// `is_template`: whether some `{`, letters or `#`, `}` appears.
pub(crate) fn is_template(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.iter().enumerate().any(|(at, &byte)| {
        let name = |b: &u8| b.is_ascii_alphabetic() || *b == b'#';
        let run = bytes[at + 1..].iter().take_while(|b| name(b)).count();
        byte == b'{' && run > 0 && bytes.get(at + 1 + run) == Some(&b'}')
    })
}

/// Splits `text` into literal pieces and the references `resolve` makes of
/// each field.
pub(crate) fn split(
    text: &str,
    mut resolve: impl FnMut(&str) -> Result<TemplatePart, DecodeError>,
) -> Result<Box<[TemplatePart]>, DecodeError> {
    let fail = |what: &str| Err(DecodeError::rule_set(format!("{what} in {text:?}")));
    let mut parts = Vec::new();
    let mut literal = String::new();
    let mut rest = text;
    while let Some(at) = rest.find(['{', '}']) {
        literal.push_str(&rest[..at]);
        let tail = &rest[at..];
        if tail.starts_with("{{") || tail.starts_with("}}") {
            literal.push_str(&tail[..1]);
            rest = &tail[2..];
            continue;
        }
        if tail.starts_with('}') {
            return fail("a lone `}`");
        }
        let Some(close) = tail.find('}') else {
            return fail("an unclosed `{`");
        };
        let field = &tail[1..close];
        if field.is_empty() || field.contains(['{', '!', ':', '.', '[']) {
            return fail("a field botocore cannot look up");
        }
        if !literal.is_empty() {
            parts.push(TemplatePart::Lit(std::mem::take(&mut literal).into()));
        }
        parts.push(resolve(field)?);
        rest = &tail[close + 1..];
    }
    literal.push_str(rest);
    if !literal.is_empty() {
        parts.push(TemplatePart::Lit(literal.into()));
    }
    Ok(parts.into())
}
