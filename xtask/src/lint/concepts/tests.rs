use super::*;

fn found(relative: &str, source: &str, table: &str) -> Result<Vec<String>, TaskError> {
    let rows = copies(table)?;
    let mut used = vec![false; rows.len()];
    let mut report = Report::default();
    check_file(
        Path::new(relative),
        relative,
        source,
        &rows,
        &mut used,
        &mut report,
    )?;
    let mut found: Vec<String> = (report.diagnostics.iter())
        .map(|diagnostic| format!("{} {}", diagnostic.line, diagnostic.detail))
        .collect();
    found.extend(
        (rows.iter().zip(used))
            .filter(|(_, used)| !used)
            .map(|(row, _)| row[2].into()),
    );
    Ok(found)
}

/// A planted copy of each kind is found outside its owner and not inside
/// it; a near name is no copy.
#[test]
fn copies_outside_the_owner_fail_unless_listed() -> Result<(), TaskError> {
    let source = concat!(
        "fn truthy(v: &V) -> bool { true }\n",
        "fn show(e: E) -> String { e.split(\" (os error \").next() }\n",
        "pub(crate) fn days_from_civil(y: i64) -> i64 { y }\n",
        "fn truthy_ish() {}\n",
    );
    let found_here = found("crates/client/src/x.rs", source, "")?;
    assert_eq!(found_here.len(), 3, "{found_here:?}");
    assert!(found_here[0].starts_with("1 `truthy` defines python-truthiness outside"));
    assert!(found_here[1].starts_with("2 `show` defines oserror-text"));
    assert!(found_here[2].starts_with("3 `days_from_civil` defines civil-date"));
    assert_eq!(
        found("crates/pytext/src/lib.rs", "fn truthy() {}", "")?.len(),
        0
    );
    assert_eq!(found("crates/timestamp/src/x.rs", source, "")?.len(), 2);
    Ok(())
}

/// A listed copy passes only for its own concept, file and item, and a
/// listed copy that is gone shows.
#[test]
fn a_listed_copy_passes_for_its_own_item_only() -> Result<(), TaskError> {
    let source = concat!(
        "fn truthy(v: &V) -> bool { true }\n",
        "fn show(e: E) -> String { e.split(\" (os error \").next() }\n",
        "pub(crate) fn days_from_civil(y: i64) -> i64 { y }\n",
    );
    let table = "python-truthiness\tcrates/client/src/x.rs\ttruthy\twhy\n\
                 civil-date\tcrates/client/src/x.rs\tother\twhy\n";
    let listed = found("crates/client/src/x.rs", source, table)?;
    assert_eq!(listed.len(), 3, "{listed:?}");
    assert!(listed[0].starts_with("2 "));
    assert!(listed[1].starts_with("3 "));
    assert_eq!(listed[2], "other");
    Ok(())
}

#[test]
fn a_copy_row_names_a_known_concept_and_a_reason() {
    for bad in [
        "python-truthiness\tf.rs\ttruthy\n",
        "python-truthiness\tf.rs\ttruthy\t \n",
        "no-such-concept\tf.rs\ttruthy\twhy\n",
    ] {
        assert!(copies(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn the_committed_copies_read() -> Result<(), TaskError> {
    assert!(!copies(COPIES)?.is_empty());
    Ok(())
}

/// Evasions of a per-type owner: a sibling whose name starts with the
/// owner file, a crate whose name starts with an owner crate, an owner
/// file defining another concept, and a copy behind a platform cfg, each
/// fail; the owner file itself and the owner crate pass.
#[test]
fn an_owner_holds_its_own_concept_in_its_own_file_only() -> Result<(), TaskError> {
    let truthy = "pub fn truthy(&self) -> bool { true }\n";
    assert!(found("crates/model/src/value.rs", truthy, "")?.is_empty());
    assert!(found("crates/awscli-argparse/src/json.rs", truthy, "")?.is_empty());
    assert!(found("crates/pytext/src/truth.rs", truthy, "")?.is_empty());
    for evading in [
        "crates/model/src/value_extra.rs",
        "crates/model/src/value.rs.in/x.rs",
        "crates/awscli-argparse/src/jsonx.rs",
        "crates/pytext-extra/src/lib.rs",
    ] {
        let hits = found(evading, truthy, "")?;
        assert_eq!(hits.len(), 1, "{evading}: {hits:?}");
    }
    let strerror = "fn strerror(n: i32) -> String { String::new() }\n";
    assert_eq!(found("crates/model/src/value.rs", strerror, "")?.len(), 1);
    let repr = "fn py_repr(v: &V) -> String { String::new() }\n";
    assert!(found("crates/model/src/pyrepr.rs", repr, "")?.is_empty());
    assert_eq!(found("crates/model/src/value.rs", repr, "")?.len(), 1);
    let windows = "#[cfg(windows)]\nfn strerror(n: i32) -> String { String::new() }\n";
    assert_eq!(found("crates/s3/src/transfer.rs", windows, "")?.len(), 1);
    Ok(())
}

/// urllib's `quote` under its own name, botocore's path normalizing, and
/// the `in` TypeError's text are copies outside pytext, in any visibility;
/// pytext's own and a test's are not, and neither is a near name.
#[test]
fn quote_path_normalizing_and_the_in_text_are_pytext_s() -> Result<(), TaskError> {
    let source = concat!(
        "fn quote(text: &[u8], safe: &[u8]) -> String { todo!() }\n",
        "pub(crate) fn normalize_url_path(path: &str) -> String { todo!() }\n",
        "pub fn remove_dot_segments(path: &str) -> String { todo!() }\n",
        "fn e(c: &str) -> String {\n",
        "    format!(\"argument of type '{c}' is not a container or iterable\")\n",
        "}\n",
        "fn quoted(text: &str) -> String { todo!() }\n",
        "fn f() { quote(b\"a\", b\"/\"); }\n",
    );
    let found_here = found("crates/endpoint-rules/src/x.rs", source, "")?;
    assert_eq!(found_here.len(), 4, "{found_here:?}");
    assert!(found_here[0].starts_with("1 `quote` defines urllib-quote outside"));
    assert!(found_here[1].starts_with("2 `normalize_url_path` defines urllib-quote"));
    assert!(found_here[2].starts_with("3 `remove_dot_segments` defines urllib-quote"));
    assert!(found_here[3].starts_with("5 `e` defines in-not-a-container"));
    assert_eq!(found("crates/pytext/src/x.rs", source, "")?.len(), 0);
    assert!(!is_product_source("crates/client/src/x/tests.rs"));
    Ok(())
}
