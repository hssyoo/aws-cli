//! Shrink-only ratchets: counts that may only fall, each recorded in
//! `xtask/lint/ratchets.txt` (a protected path). A count above its record
//! fails until the record is raised, which the guard reports as a protected
//! change; a count below it fails until the record is lowered, so it cannot
//! rise back unseen. The counts: the service-name exemptions, the listed
//! primitive copies, the carve-outs (a comment or reason that says a
//! structure "stays only while", "until s3 joins" or is "transitional"),
//! and the global options only the Python route runs.
use super::services::is_product_source;
use super::{Diagnostic, Report, Rule, TaskError, read_source};
use std::path::{Path, PathBuf};

const RECORD: &str = "xtask/lint/ratchets.txt";
const RECORDED: &str = include_str!("../../lint/ratchets.txt");

/// The phrases that mark a carve-out, matched without case.
const CARVE_OUTS: [&str; 4] = [
    "stays only while",
    "stay only while",
    "until s3 joins",
    "transitional",
];

/// The table of global options and what marks one the Python route alone runs.
const GLOBALS: &str = "crates/cli-router/src/globals.rs";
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
    Ok(vec![
        ("service-name-exemptions", rows(super::services::EXEMPTIONS)),
        ("primitive-copies", rows(super::concepts::COPIES)),
        ("carve-outs", carve_outs),
        ("python-only-globals", globals.matches(PYTHON_ONLY).count()),
    ])
}

/// The carve-out phrases in a table's rows.
fn in_table(text: &str) -> usize {
    text.lines()
        .filter(|line| !line.starts_with('#'))
        .map(carve_outs_in)
        .sum()
}

/// The carve-out phrases in `text`.
fn carve_outs_in(text: &str) -> usize {
    let lower = text.to_lowercase();
    CARVE_OUTS
        .iter()
        .map(|phrase| lower.matches(phrase).count())
        .sum()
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
    compare(
        &counts(root, sources)?,
        &recorded(RECORDED)?,
        &root.join(RECORD),
    )
}

#[cfg(test)]
mod tests;
