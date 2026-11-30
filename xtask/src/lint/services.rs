//! No service name in the generic code: what is particular to a service
//! lives in the `customizations` crate, keyed by model directory names, so
//! the generic crates serve any service the models describe.
//!
//! The names are the directories of botocore's data in the repository. A
//! string literal that names one ([`named_service`]: the literal, a part of
//! a dotted key, or a URL scheme or path's first part), in the non-test
//! source of a [`SCOPE`] entry, is a diagnostic unless a row of
//! [`EXEMPTIONS`] gives that file, literal and enclosing item a reason; a
//! row that matches nothing is a diagnostic too. Tests (`tests.rs`,
//! `testing.rs`, and anything under a `tests` or `testing` directory) may
//! name services.
use super::{Diagnostic, Report, Rule, TaskError, lexical_tokens, read_source, token_line};
use std::path::Path;

/// The generic code, relative to the repository root: whole crates, and
/// of `cli-router` the generic model-command path and the settings both
/// paths share. `cli-router/src/lib.rs` is outside: it holds the s3
/// commands' own path (`S3_SERVICE`), which stays until s3 joins the
/// generic one.
const SCOPE: &[&str] = &[
    "crates/model/src",
    "crates/client/src",
    "crates/command/src",
    "crates/format/src",
    "crates/service-command/src",
    "crates/service-errors/src",
    "crates/cli-core/src",
    "crates/process/src",
    "crates/cli-router/src/generic.rs",
    "crates/cli-router/src/effective_config.rs",
    "crates/cli-router/src/effective_config",
    "crates/crt/src",
    "crates/s3/src",
    "crates/credentials/src",
    "crates/awscli-argparse/src",
];

/// The exemptions, one per (file, literal, context), with their reasons.
pub(super) const EXEMPTIONS: &str = include_str!("../../lint/service-exemptions.tsv");

/// One exemption row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Exemption<'a> {
    pub(super) file: &'a str,
    pub(super) literal: &'a str,
    pub(super) context: &'a str,
    pub(super) reason: &'a str,
}

impl Exemption<'_> {
    fn covers(&self, relative: &str, literal: &str, context: &str) -> bool {
        let table = self.literal == "*" && is_table(self.context);
        self.file == relative && self.context == context && (table || self.literal == literal)
    }
}

/// An UPPER_CASE item: a constant or static table.
fn is_table(context: &str) -> bool {
    context
        .chars()
        .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

/// The rows of `text`: four tab-separated fields, each nonempty, a `*`
/// literal only for a table; `#` lines are comments.
pub(super) fn exemptions(text: &str) -> Result<Vec<Exemption<'_>>, TaskError> {
    let rows = text
        .lines()
        .filter(|line| !line.trim().is_empty() && !line.starts_with('#'));
    rows.map(|line| {
        let fields: Vec<&str> = line.split('\t').collect();
        match fields[..] {
            [file, literal, context, reason]
                if [file, literal, context, reason]
                    .iter()
                    .all(|field| !field.trim().is_empty())
                    && (literal != "*" || is_table(context)) =>
            {
                Ok(Exemption {
                    file,
                    literal,
                    context,
                    reason,
                })
            }
            _ => Err(TaskError::Message(format!(
                "lint: bad service exemption row {line:?}"
            ))),
        }
    })
    .collect()
}

/// botocore's data directory, whose subdirectories name the services.
const DATA: &str = "aws-cli/awscli/botocore/data";

/// The service-name diagnostics of `sources`, files under `root`.
pub(super) fn check(
    root: &Path,
    sources: &[std::path::PathBuf],
) -> Result<Vec<Diagnostic>, TaskError> {
    let names = service_names(&root.join(DATA))?;
    let exemptions = exemptions(EXEMPTIONS)?;
    let mut checker = Checker {
        names: &names,
        exemptions: &exemptions,
        used: vec![false; exemptions.len()],
        report: Report::default(),
    };
    for path in sources {
        let Ok(relative) = path.strip_prefix(root) else {
            continue;
        };
        let relative = relative.to_string_lossy().replace('\\', "/");
        if in_scope(&relative) {
            checker.file(path, &relative, &read_source(path)?)?;
        }
    }
    checker.finish(&root.join("xtask/lint/service-exemptions.tsv"))
}

/// The service directory names, which the rule needs: a tree without them
/// fails rather than passing unchecked.
fn service_names(data: &Path) -> Result<Vec<String>, TaskError> {
    let mut names = Vec::new();
    for entry in std::fs::read_dir(data)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            names.push(entry.file_name().to_string_lossy().into_owned());
        }
    }
    if names.is_empty() {
        return Err(TaskError::Message(format!(
            "lint: no services under {DATA}"
        )));
    }
    Ok(names)
}

/// A non-test Rust source: not `tests.rs`, `testing.rs` or under a
/// `tests` or `testing` directory.
pub(super) fn is_product_source(relative: &str) -> bool {
    let test = relative
        .split('/')
        .any(|part| matches!(part, "tests" | "testing" | "tests.rs" | "testing.rs"));
    relative.ends_with(".rs") && !test
}

/// A non-test Rust source under a [`SCOPE`] entry.
fn in_scope(relative: &str) -> bool {
    is_product_source(relative)
        && SCOPE
            .iter()
            .any(|scope| relative == *scope || relative.starts_with(&format!("{scope}/")))
}

/// The rule's state over a run: which exemptions matched.
pub(super) struct Checker<'a> {
    pub(super) names: &'a [String],
    pub(super) exemptions: &'a [Exemption<'a>],
    pub(super) used: Vec<bool>,
    pub(super) report: Report,
}

impl Checker<'_> {
    pub(super) fn file(
        &mut self,
        path: &Path,
        relative: &str,
        source: &str,
    ) -> Result<(), TaskError> {
        let tokens = lexical_tokens(source);
        for (index, token) in tokens.iter().enumerate() {
            let Some(text) = literal_text(token) else {
                continue;
            };
            let Some(name) = named_service(text, self.names) else {
                continue;
            };
            let context = context(&tokens[..index]);
            let exempt = self
                .exemptions
                .iter()
                .position(|row| row.covers(relative, text, context));
            if let Some(row) = exempt {
                self.used[row] = true;
                continue;
            }
            let line = token_line(source, token);
            let detail = if name == text {
                format!("names the service {text:?} in `{context}`")
            } else {
                format!("names the service {name:?} in {text:?} in `{context}`")
            };
            self.report.add(path, line, Rule::ServiceName, detail)?;
        }
        Ok(())
    }

    /// The diagnostics, with one for each exemption no literal matched.
    pub(super) fn finish(mut self, table: &Path) -> Result<Vec<Diagnostic>, TaskError> {
        for (row, used) in self.exemptions.iter().zip(&self.used) {
            if !used {
                let detail = format!(
                    "the exemption of {:?} in `{}` of {} matches no literal; drop it",
                    row.literal, row.context, row.file
                );
                self.report.add(table, 0, Rule::ServiceName, detail)?;
            }
        }
        Ok(self.report.diagnostics)
    }
}

/// The service `text` names: the whole literal, a part of a dotted key
/// whose parts are all nonempty (an event, `building-command-table.s3`, or
/// a module path), or its prefix before a `:` or `/` (a URL scheme, a
/// path). A file extension (`.swf`) or a word joined by `_` or `-`
/// (`account_id`) names none.
fn named_service<'n>(text: &str, names: &'n [String]) -> Option<&'n str> {
    let is_name = |part: &str| names.iter().find(|name| *name == part).map(String::as_str);
    if text.split('.').all(|part| !part.is_empty())
        && let Some(name) = text.split('.').find_map(is_name)
    {
        return Some(name);
    }
    let prefix = text
        .split([':', '/'])
        .next()
        .filter(|prefix| prefix.len() < text.len());
    prefix.and_then(is_name)
}

/// The item a token sits in: the name of the nearest `fn`, `const`,
/// `static`, `struct`, `enum`, `trait`, `mod` or `impl` item before it
/// (an `impl`'s first type after its generics), or `file` at the top. A
/// lifetime's `'static` and an argument's `impl Trait` start no item.
pub(super) fn context<'s>(before: &[&'s str]) -> &'s str {
    const ITEMS: [&str; 8] = [
        "fn", "const", "static", "struct", "enum", "impl", "trait", "mod",
    ];
    let starts_item = |index: usize| {
        let previous = index.checked_sub(1).map(|at| before[at]);
        match before[index] {
            "impl" => {
                previous.is_none_or(|token| matches!(token, "}" | ";" | "]" | "{" | "unsafe"))
            }
            keyword => ITEMS.contains(&keyword) && previous != Some("'"),
        }
    };
    let Some(start) = (0..before.len()).rev().find(|index| starts_item(*index)) else {
        return "file";
    };
    let mut depth = 0_usize;
    for token in &before[start + 1..] {
        match *token {
            "<" => depth += 1,
            ">" => depth = depth.saturating_sub(1),
            "mut" => {}
            token
                if depth == 0
                    && token.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') =>
            {
                return token;
            }
            _ => {}
        }
    }
    "file"
}

/// The text of a string literal token (`"…"`, `r#"…"#`, `b"…"`), or `None`
/// for any other token, a character literal included.
pub(super) fn literal_text(token: &str) -> Option<&str> {
    let token = token.strip_prefix(['b', 'c']).unwrap_or(token);
    let token = match token.strip_prefix('r') {
        Some(raw) => raw.trim_matches('#'),
        None => token,
    };
    token.strip_prefix('"')?.strip_suffix('"')
}

#[cfg(test)]
mod tests;
