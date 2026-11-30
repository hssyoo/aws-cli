//! The XML declaration's pseudo-attributes, read as expat 2.8 reads them.
use super::is_space;

/// The names a declaration may carry, in the order it must carry them.
const NAMES: [&str; 3] = ["version", "encoding", "standalone"];

/// `body`, from `<?xml` up to its `?>`, is well-formed; otherwise the
/// offset expat reports.
pub(super) fn check(body: &str) -> Result<(), usize> {
    let mut at = "<?xml".len();
    let mut expected: &[&str] = &NAMES;
    loop {
        let spaced = space(body, at);
        at += spaced;
        if at == body.len() {
            break;
        }
        let (name, name_at, value_at) = name_and_equals(body, at)?;
        let index = expected
            .iter()
            .position(|known| *known == name)
            .ok_or(name_at)?;
        if spaced == 0 || (index > 0 && expected[0] == "version") {
            return Err(name_at);
        }
        expected = &expected[index + 1..];
        at = value(body, name, value_at)?;
    }
    if expected.first() == Some(&"version") {
        return Err(at);
    }
    Ok(())
}

/// The bytes of space at `at`.
fn space(body: &str, at: usize) -> usize {
    body[at..].len() - body[at..].trim_start_matches(is_space).len()
}

/// A name, read up to `=` or space as expat reads it, and the `=` after
/// it: the name, where it starts, and where its value may start.
fn name_and_equals(body: &str, at: usize) -> Result<(&str, usize, usize), usize> {
    let length = body[at..]
        .find(|c: char| c == '=' || is_space(c))
        .ok_or(body.len())?;
    let after = at + length;
    let equals = after + space(body, after);
    if !body[equals..].starts_with('=') {
        return Err(equals);
    }
    Ok((&body[at..after], at, equals + 1))
}

/// The quoted value of `name` after its `=`, and where it ends.
fn value(body: &str, name: &str, at: usize) -> Result<usize, usize> {
    let at = at + space(body, at);
    let quote = body[at..]
        .chars()
        .next()
        .filter(|c| matches!(c, '"' | '\''))
        .ok_or(at)?;
    let start = at + 1;
    let valid = |c: char| match name {
        "version" | "encoding" => c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'),
        _ => c.is_ascii_lowercase(),
    };
    let rest = &body[start..];
    let length = rest.find(|c: char| !valid(c)).unwrap_or(rest.len());
    if !rest[length..].starts_with(quote) {
        return Err(start + length);
    }
    let text = &rest[..length];
    let well_formed = match name {
        // XML 1.0's `VersionNum`, which expat 2.7 and later require.
        "version" => text
            .strip_prefix("1.")
            .is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())),
        "encoding" => text.starts_with(|c: char| c.is_ascii_alphabetic()),
        _ => matches!(text, "yes" | "no"),
    };
    if !well_formed {
        return Err(start);
    }
    let end = start + length + 1;
    if body[end..].starts_with(|c: char| !is_space(c)) {
        return Err(end);
    }
    Ok(end)
}
