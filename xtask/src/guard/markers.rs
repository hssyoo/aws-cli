//! The pytest markers that keep a Python test from checking anything:
//! `skip`, `skipif`, `xfail`, `importorskip` and the repo's `native_only`,
//! read from the code of a Python source with its comments and string
//! literals masked out.
//!
//! The `marker` rule reports a marker statement in a `tests/**/*.py` file
//! at head whose text (whitespace collapsed) the file did not have at base,
//! unless a commit touching the file has an `Asserts-changed:` trailer for
//! it, and reports a `native_only` marker that names no category
//! (`native_only(route=...)`) whatever the trailers say. A marker moved
//! unchanged is not new; one spelled through an alias (`skip =
//! pytest.mark.skip`) is caught where the alias is made, not where it is
//! used.

/// The identifiers that make a marker.
const MARKERS: [&str; 5] = ["skip", "skipif", "xfail", "importorskip", "native_only"];

/// What a `native_only` marker's arguments start with when it names a
/// category ([`crate::lint`] counts them).
pub const NATIVE_ONLY_ROUTE: &str = "native_only(route=";

/// A Python file the rule reads.
pub fn applies(path: &str) -> bool {
    path.starts_with("tests/") && path.ends_with(".py")
}

/// One line of code holding a marker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Marker {
    /// The 1-based line.
    pub line: usize,
    /// The line's code, comments and literals masked, whitespace collapsed.
    pub text: String,
    /// Whether it holds a `native_only` marker that names no category.
    pub uncategorized: bool,
}

/// The lines of `text` that hold a marker.
pub fn markers(text: &str) -> Vec<Marker> {
    let masked = mask(text);
    let uncategorized = uncategorized_lines(&masked);
    masked
        .lines()
        .enumerate()
        .filter(|(_, line)| identifiers(line).any(|(_, word)| MARKERS.contains(&word)))
        .map(|(index, line)| Marker {
            line: index + 1,
            text: line.split_whitespace().collect::<Vec<_>>().join(" "),
            uncategorized: uncategorized.contains(&(index + 1)),
        })
        .collect()
}

/// The `native_only(route=...)` markers in `text`.
pub fn route_markers(text: &str) -> usize {
    let masked = mask(text);
    let total = native_only_at(&masked).count();
    total - uncategorized_lines(&masked).len().min(total)
}

/// The lines of masked `text` where a `native_only` is not followed, past
/// any whitespace, by `(route=`; one entry per occurrence.
fn uncategorized_lines(masked: &str) -> Vec<usize> {
    native_only_at(masked)
        .filter(|&offset| {
            let rest: String = masked[offset + "native_only".len()..]
                .chars()
                .filter(|c| !c.is_whitespace())
                .take(NATIVE_ONLY_ROUTE.len() - "native_only".len())
                .collect();
            rest != NATIVE_ONLY_ROUTE["native_only".len()..]
        })
        .map(|offset| masked[..offset].matches('\n').count() + 1)
        .collect()
}

/// The byte offset of each `native_only` identifier in masked `text`.
fn native_only_at(masked: &str) -> impl Iterator<Item = usize> + '_ {
    identifiers(masked)
        .filter(|(_, word)| *word == "native_only")
        .map(|(offset, _)| offset)
}

/// Each identifier of `text` with its byte offset.
fn identifiers(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut start = None;
    let mut found = Vec::new();
    for (offset, c) in text.char_indices().chain([(text.len(), ' ')]) {
        let word = c.is_alphanumeric() || c == '_';
        match (start, word) {
            (None, true) => start = Some(offset),
            (Some(begin), false) => {
                found.push((begin, &text[begin..offset]));
                start = None;
            }
            _ => {}
        }
    }
    found.into_iter()
}

/// `text` with each comment and the contents of each string literal
/// replaced by spaces, so line numbers hold. A literal keeps its quotes.
pub fn mask(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut index = 0;
    while index < chars.len() {
        let c = chars[index];
        if c == '#' {
            while index < chars.len() && chars[index] != '\n' {
                out.push(' ');
                index += 1;
            }
            continue;
        }
        if c == '"' || c == '\'' {
            index = literal(&chars, index, &mut out);
            continue;
        }
        out.push(c);
        index += 1;
    }
    out
}

/// Masks the literal opening at `start`, returning the index past it.
fn literal(chars: &[char], start: usize, out: &mut String) -> usize {
    let quote = chars[start];
    let triple = chars.get(start + 1) == Some(&quote) && chars.get(start + 2) == Some(&quote);
    let width = if triple { 3 } else { 1 };
    for _ in 0..width {
        out.push(quote);
    }
    let mut index = start + width;
    while index < chars.len() {
        let c = chars[index];
        let closes = c == quote
            && (!triple
                || (chars.get(index + 1) == Some(&quote) && chars.get(index + 2) == Some(&quote)));
        if closes {
            for _ in 0..width {
                out.push(quote);
            }
            return index + width;
        }
        if c == '\n' && !triple {
            // An unterminated literal ends at its line.
            out.push('\n');
            return index + 1;
        }
        if c == '\\' && index + 1 < chars.len() {
            out.push(' ');
            out.push(if chars[index + 1] == '\n' { '\n' } else { ' ' });
            index += 2;
            continue;
        }
        out.push(if c == '\n' { '\n' } else { ' ' });
        index += 1;
    }
    index
}

#[cfg(test)]
mod tests;
