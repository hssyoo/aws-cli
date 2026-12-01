//! One owner per shared primitive: Python truthiness, `OSError` text,
//! urllib quoting, HTTP reason phrases, civil-date arithmetic, Python's
//! `repr`, the expat-compatible XML reader, region-name validation, FIPS
//! pseudo-regions, the `TypeError` of `in` and botocore's exception texts
//! each live in one crate. A definition of one elsewhere in a product
//! crate's non-test source is a copy, a diagnostic unless
//! `xtask/lint/primitive-copies.tsv` lists it, by (concept, file, item),
//! with why the owner cannot be used. A listed copy that is gone fails
//! too, so the list only shrinks; its length is ratcheted as well.
use super::services::{context, is_product_source, literal_text};
use super::{Diagnostic, Report, Rule, TaskError, lexical_tokens, read_source, token_line};
use std::path::{Path, PathBuf};

/// How a concept's definition shows in source.
#[derive(Debug, Clone, Copy)]
enum Defines {
    /// A function with one of these names.
    Function(&'static [&'static str]),
    /// A string literal holding this text.
    Literal(&'static str),
}

/// A shared primitive: its name, how a definition shows, and its owners:
/// a crate directory (ending in `/`) or one file. A concept has more than
/// one owner only where it is defined per value type, and the file that
/// defines the type is the only one that can see it.
#[derive(Debug, Clone, Copy)]
struct Concept {
    name: &'static str,
    defines: Defines,
    owners: &'static [&'static str],
}

/// The concepts and their owners (the design review's Theme G); where no
/// owner exists yet, the prefix names where it will live.
const CONCEPTS: [Concept; 12] = [
    // `bool()` of each kind and of a `json.loads` value in pytext; of the
    // model's `Value` and argparse's `JsonValue` with each type, which
    // pytext cannot see, built on pytext's number rule.
    concept(
        "python-truthiness",
        Defines::Function(&["truthy", "py_truthy"]),
        &[
            "crates/pytext/",
            "crates/model/src/value.rs",
            "crates/awscli-argparse/src/json.rs",
        ],
    ),
    concept(
        "oserror-text",
        Defines::Literal(" (os error "),
        &["crates/pytext/"],
    ),
    concept(
        "oserror-strerror",
        Defines::Function(&["strerror", "os_error_text", "errno_text"]),
        &["crates/pytext/"],
    ),
    // `urllib.parse.quote` and botocore's `normalize_url_path`, which its
    // signer and its endpoint rules' `parseURL` apply before quoting.
    concept(
        "urllib-quote",
        Defines::Function(&[
            "quote",
            "url_quote",
            "urlquote",
            "quote_plus",
            "uri_quote",
            "normalize_url_path",
            "remove_dot_segments",
        ]),
        &["crates/pytext/"],
    ),
    concept(
        "http-reason-phrase",
        Defines::Function(&["reason_phrase", "http_reason"]),
        &["crates/pytext/"],
    ),
    concept(
        "civil-date",
        Defines::Function(&["days_from_civil", "civil_from_days", "is_leap_year"]),
        &["crates/timestamp/"],
    ),
    // `str` and `bytes` in pytext; the model's own `Value` with it, built
    // on pytext's `str_repr`.
    concept(
        "python-repr",
        Defines::Function(&["py_repr", "repr_str", "python_repr"]),
        &["crates/pytext/", "crates/model/src/pyrepr.rs"],
    ),
    concept(
        "expat-xml-reader",
        Defines::Function(&[
            "decode_entity",
            "decode_entities",
            "parse_xml_document",
            "parse_reference",
        ]),
        &["crates/expat-xml/"],
    ),
    // botocore's `validate_region_name` and `_normalize_fips_region`, which
    // both client stacks apply as a client is created.
    concept(
        "region-name-validation",
        Defines::Function(&[
            "is_valid_name",
            "valid_region",
            "is_valid_region",
            "validate_region_name",
        ]),
        &["crates/botocore-runtime/"],
    ),
    concept(
        "fips-pseudo-region",
        Defines::Function(&["normalize_fips_region", "fips_pseudo_region"]),
        &["crates/botocore-runtime/"],
    ),
    // The `TypeError` of `in` over a value that is neither a container
    // nor iterable, which several parsers and the output reach.
    concept(
        "in-not-a-container",
        Defines::Literal("is not a container or iterable"),
        &["crates/pytext/"],
    ),
    concept(
        "botocore-exception-text",
        Defines::Literal("Unable to locate credentials"),
        &["crates/botocore-runtime/"],
    ),
];

const fn concept(name: &'static str, defines: Defines, owners: &'static [&'static str]) -> Concept {
    Concept {
        name,
        defines,
        owners,
    }
}

/// The listed copies, one per (concept, file, item), with their reasons.
pub(super) const COPIES: &str = include_str!("../../lint/primitive-copies.tsv");
const COPIES_PATH: &str = "xtask/lint/primitive-copies.tsv";

/// A copy row: concept, file, item, reason.
type Copy<'a> = [&'a str; 4];

/// The rows of `text`: four nonempty tab-separated fields naming a known
/// concept; `#` lines are comments.
fn copies(text: &str) -> Result<Vec<Copy<'_>>, TaskError> {
    let rows = text
        .lines()
        .filter(|line| !line.trim().is_empty() && !line.starts_with('#'));
    rows.map(|line| {
        let fields: Vec<&str> = line.split('\t').collect();
        match fields[..] {
            [concept, file, item, reason]
                if [concept, file, item, reason]
                    .iter()
                    .all(|field| !field.trim().is_empty())
                    && CONCEPTS.iter().any(|known| known.name == concept) =>
            {
                Ok([concept, file, item, reason])
            }
            _ => Err(TaskError::Message(format!(
                "lint: bad primitive copy row {line:?}"
            ))),
        }
    })
    .collect()
}

/// Each definition of a concept in `source` outside its owner: the
/// concept, the item and the line.
fn definitions<'s>(relative: &str, source: &'s str) -> Vec<(&'static str, &'s str, usize)> {
    let tokens = lexical_tokens(source);
    let mut found = Vec::new();
    for concept in CONCEPTS
        .iter()
        .filter(|concept| !concept.owners.iter().any(|owner| owns(owner, relative)))
    {
        for (index, token) in tokens.iter().enumerate() {
            let hit = match concept.defines {
                Defines::Function(names) => {
                    index > 0 && tokens[index - 1] == "fn" && names.contains(token)
                }
                Defines::Literal(text) => literal_text(token).is_some_and(|got| got.contains(text)),
            };
            if hit {
                let item = match concept.defines {
                    Defines::Function(_) => token,
                    Defines::Literal(_) => context(&tokens[..index]),
                };
                found.push((concept.name, item, token_line(source, token)));
            }
        }
    }
    found
}

/// Whether `owner`, a crate directory (ending in `/`) or one file, holds
/// `relative`.
fn owns(owner: &str, relative: &str) -> bool {
    if owner.ends_with('/') {
        relative.starts_with(owner)
    } else {
        relative == owner
    }
}

/// The concept-owner diagnostics of `sources`, files under `root`.
pub(super) fn check(root: &Path, sources: &[PathBuf]) -> Result<Vec<Diagnostic>, TaskError> {
    let rows = copies(COPIES)?;
    let mut used = vec![false; rows.len()];
    let mut report = Report::default();
    for path in sources {
        let Ok(relative) = path.strip_prefix(root) else {
            continue;
        };
        let relative = relative.to_string_lossy().replace('\\', "/");
        if !relative.starts_with("crates/") || !is_product_source(&relative) {
            continue;
        }
        let source = read_source(path)?;
        check_file(path, &relative, &source, &rows, &mut used, &mut report)?;
    }
    for (row, used) in rows.iter().zip(&used) {
        if !used {
            let detail = format!(
                "the listed {} copy `{}` in {} is gone; drop its row",
                row[0], row[2], row[1]
            );
            report.add(&root.join(COPIES_PATH), 0, Rule::ConceptOwner, detail)?;
        }
    }
    Ok(report.diagnostics)
}

fn check_file(
    path: &Path,
    relative: &str,
    source: &str,
    rows: &[Copy<'_>],
    used: &mut [bool],
    report: &mut Report,
) -> Result<(), TaskError> {
    for (concept, item, line) in definitions(relative, source) {
        let listed = rows
            .iter()
            .position(|row| *row == [concept, relative, item, row[3]]);
        if let Some(index) = listed {
            used[index] = true;
            continue;
        }
        let owner = CONCEPTS
            .iter()
            .find(|known| known.name == concept)
            .map_or(String::new(), |c| c.owners.join(", "));
        let detail = format!(
            "`{item}` defines {concept} outside its owner {owner}; extend the owner, or list \
             the copy with why in {COPIES_PATH}"
        );
        report.add(path, line, Rule::ConceptOwner, detail)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
