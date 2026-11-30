//! Shrink-only ratchets: counts that may only fall, each recorded in
//! `xtask/lint/ratchets.txt` (a protected path). A count above its record
//! fails until the record is raised, which the guard reports as a protected
//! change; a count below it fails until the record is lowered, so it cannot
//! rise back unseen. The counts: the service-name exemptions, the listed
//! primitive copies, the carve-outs (a comment or reason that says a
//! structure "stays only while", "stays until", "stay empty until", "until
//! s3 joins", is "transitional", or is so "for now"), and the global
//! options only the Python route runs, the forbidden crate edges still
//! reached through other crates (`layers::REACHED`), and the blackbox route
//! checks (`native_only(route=...)` markers in the repo's blackbox tests),
//! beside which a `native_only` marker that names no category fails
//! outright (`guard::markers`). A phrase is matched across a
//! comment's line breaks, and overlapping phrases count once.
//!
//! Bare "until", "temporary" and "temporarily" are not phrases: nearly
//! every use in the tree is a lifetime ("live until shutdown"), a
//! temporary file or `EAGAIN`'s text.
use super::services::is_product_source;
use super::{Diagnostic, Report, Rule, TaskError, read_source};
use crate::guard::markers;
use std::path::{Path, PathBuf};

const RECORD: &str = "xtask/lint/ratchets.txt";
const RECORDED: &str = include_str!("../../lint/ratchets.txt");

/// The phrases that mark a carve-out, matched without case.
const CARVE_OUTS: [&str; 8] = [
    "stays only while",
    "stay only while",
    "stays until",
    "stay until",
    "stay empty until",
    "until s3 joins",
    "transitional",
    "for now",
];

/// The table of global options and what marks one the Python route alone runs.
const GLOBALS: &str = "crates/cli-router/src/globals.rs";
/// The repo's blackbox tests, whose `native_only` markers are counted.
const BLACKBOX_TESTS: &str = "tests/blackbox/tests";
const PYTHON_ONLY: &str = "GlobalSupport::PythonOnly)";

/// Each ratchet's name and its count in the tree under `root`.
fn counts(root: &Path, sources: &[PathBuf]) -> Result<Vec<(&'static str, usize)>, TaskError> {
    let rows = |text: &str| {
        let rows = text
            .lines()
            .filter(|line| !line.trim().is_empty() && !line.starts_with('#'));
        rows.count()
    };
    let mut carve_outs = in_table(super::services::EXEMPTIONS);
    for path in sources {
        let relative = path
            .strip_prefix(root)
            .unwrap_or(path)
            .to_string_lossy()
            .replace('\\', "/");
        let counted = relative.ends_with(".rs")
            && is_product_source(&relative)
            && relative != "xtask/src/lint/ratchets.rs";
        if counted {
            carve_outs += carve_outs_in(&read_source(path)?);
        }
    }
    let globals = read_source(&root.join(GLOBALS))?;
    let mut routes = 0;
    for path in python_files(&root.join(BLACKBOX_TESTS))? {
        routes += markers::route_markers(&read_source(&path)?);
    }
    Ok(vec![
        ("service-name-exemptions", rows(super::services::EXEMPTIONS)),
        ("primitive-copies", rows(super::concepts::COPIES)),
        ("carve-outs", carve_outs),
        ("python-only-globals", globals.matches(PYTHON_ONLY).count()),
        ("never-reached", super::layers::REACHED.len()),
        ("native-only-routes", routes),
    ])
}

/// The `.py` files under `directory`, sorted; none when it is absent.
fn python_files(directory: &Path) -> Result<Vec<PathBuf>, TaskError> {
    let mut found = Vec::new();
    let mut pending = vec![directory.to_path_buf()];
    while let Some(directory) = pending.pop() {
        let entries = match std::fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error.into()),
        };
        for entry in entries {
            let entry = entry?;
            let path = entry.path();
            if entry.file_type()?.is_dir() {
                pending.push(path);
            } else if path.extension().is_some_and(|extension| extension == "py") {
                found.push(path);
            }
        }
    }
    found.sort();
    Ok(found)
}

/// A `native_only` marker in the blackbox tests that names no category.
fn uncategorized(root: &Path) -> Result<Vec<Diagnostic>, TaskError> {
    let mut report = Report::default();
    for path in python_files(&root.join(BLACKBOX_TESTS))? {
        for marker in markers::markers(&read_source(&path)?) {
            if marker.uncategorized {
                report.add(
                    &path,
                    marker.line,
                    Rule::Ratchet,
                    "a native_only marker names its category, `native_only(route=\"...\")`; \
                     a native difference users see is a failures.txt native-divergence"
                        .into(),
                )?;
            }
        }
    }
    Ok(report.diagnostics)
}

/// The carve-out phrases in a table's rows.
fn in_table(text: &str) -> usize {
    text.lines()
        .filter(|line| !line.starts_with('#'))
        .map(carve_outs_in)
        .sum()
}

/// The carve-outs in `text`: its words joined by single spaces with a
/// comment's markers (`//`, `///`, `//!`) dropped, so a phrase that a line
/// break splits still counts, and phrases that overlap ("stays until s3
/// joins") counted once.
fn carve_outs_in(text: &str) -> usize {
    let lower = text.to_lowercase();
    let words: Vec<&str> = lower
        .split_whitespace()
        .filter(|word| !word.chars().all(|c| c == '/' || c == '!'))
        .collect();
    let joined = words.join(" ");
    let mut spans: Vec<(usize, usize)> = CARVE_OUTS
        .iter()
        .flat_map(|phrase| {
            let found = joined.match_indices(phrase);
            found.map(|(start, matched)| (start, start + matched.len()))
        })
        .collect();
    spans.sort_unstable();
    let mut count = 0;
    let mut end = 0;
    for (start, finish) in spans {
        if count == 0 || start >= end {
            count += 1;
            end = finish;
        } else {
            end = end.max(finish);
        }
    }
    count
}

/// The recorded counts: `name count` lines; `#` lines are comments.
fn recorded(text: &str) -> Result<Vec<(&str, usize)>, TaskError> {
    let lines = text
        .lines()
        .filter(|line| !line.trim().is_empty() && !line.starts_with('#'));
    lines
        .map(|line| {
            let parsed = line
                .split_once(' ')
                .and_then(|(name, count)| Some((name, count.parse().ok()?)));
            parsed.ok_or_else(|| TaskError::Message(format!("lint: bad ratchet line {line:?}")))
        })
        .collect()
}

/// The ratchet diagnostics: a count that differs from its record, and a
/// ratchet with no record or a record of no ratchet.
fn compare(
    counts: &[(&str, usize)],
    recorded: &[(&str, usize)],
    record: &Path,
) -> Result<Vec<Diagnostic>, TaskError> {
    let mut report = Report::default();
    for (name, count) in counts {
        let detail = match recorded.iter().find(|(known, _)| known == name) {
            None => format!("{name} has no recorded count; record {count} in {RECORD}"),
            Some((_, was)) if count > was => format!(
                "{name} rose from {was} to {count}: shrink it, or raise its record in {RECORD} \
                 with the approval a protected change needs"
            ),
            Some((_, was)) if count < was => format!(
                "{name} fell from {was} to {count}: lower its record in {RECORD} so it cannot \
                 rise back"
            ),
            Some(_) => continue,
        };
        report.add(record, 0, Rule::Ratchet, detail)?;
    }
    for (name, _) in recorded
        .iter()
        .filter(|(name, _)| !counts.iter().any(|(n, _)| n == name))
    {
        report.add(
            record,
            0,
            Rule::Ratchet,
            format!("{name} is recorded but counts nothing"),
        )?;
    }
    Ok(report.diagnostics)
}

/// The ratchet diagnostics of the tree under `root`.
pub(super) fn check(root: &Path, sources: &[PathBuf]) -> Result<Vec<Diagnostic>, TaskError> {
    let mut diagnostics = compare(
        &counts(root, sources)?,
        &recorded(RECORDED)?,
        &root.join(RECORD),
    )?;
    diagnostics.extend(uncategorized(root)?);
    Ok(diagnostics)
}

#[cfg(test)]
mod tests;
