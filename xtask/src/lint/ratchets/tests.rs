use super::*;

fn details(counts: &[(&str, usize)], recorded: &[(&str, usize)]) -> Vec<String> {
    compare(counts, recorded, Path::new("r"))
        .unwrap_or_default()
        .into_iter()
        .map(|diagnostic| diagnostic.detail)
        .collect()
}

/// Each evasion fails: a count that rises, one that falls without its
/// record, a ratchet with no record, a record of no ratchet, and a
/// malformed record.
#[test]
fn a_count_must_equal_its_record() {
    assert!(details(&[("a", 2)], &[("a", 2)]).is_empty());
    let rose = details(&[("a", 3)], &[("a", 2)]);
    assert!(rose[0].starts_with("a rose from 2 to 3"), "{rose:?}");
    let fell = details(&[("a", 1)], &[("a", 2)]);
    assert!(fell[0].starts_with("a fell from 2 to 1"), "{fell:?}");
    assert!(details(&[("a", 1)], &[])[0].starts_with("a has no recorded count"));
    assert_eq!(
        details(&[], &[("b", 1)]),
        ["b is recorded but counts nothing"]
    );
    for bad in ["a", "a x", "a -1"] {
        assert!(recorded(bad).is_err(), "{bad}");
    }
    assert_eq!(recorded("# c\na 3\n").ok(), Some(vec![("a", 3)]));
}

#[test]
fn carve_out_phrases_are_counted_without_case() {
    let text = "Stays only while x; until S3 joins; a Transitional row; stay only while";
    assert_eq!(carve_outs_in(text), 4);
    assert_eq!(in_table("# stays only while\nrow\tstays only while\n"), 1);
}

/// The evasions of the phrase list: the newer phrasings, a phrase split
/// over comment lines, and overlapping phrases, which count once.
#[test]
fn carve_out_evasions_are_counted() {
    for text in [
        "the slots stay empty until the providers are ported",
        "the edge stays until s3 moves",
        "they stay until ported",
        "native for now",
        "// the edge stays\n    // only while s3 is routed",
        "/// it is\n/// transitional",
        "//! until\n//! S3 joins",
    ] {
        assert_eq!(carve_outs_in(text), 1, "{text:?}");
    }
    assert_eq!(carve_outs_in("it stays until s3 joins the rest"), 1);
    assert_eq!(carve_outs_in("for now; and transitional"), 2);
    for text in [
        "live until shutdown",
        "a temporary file",
        "Resource temporarily unavailable",
    ] {
        assert_eq!(carve_outs_in(text), 0, "{text:?}");
    }
}

#[test]
fn the_committed_record_reads() -> Result<(), TaskError> {
    let names: Vec<&str> = recorded(RECORDED)?
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    assert_eq!(
        names,
        [
            "service-name-exemptions",
            "primitive-copies",
            "carve-outs",
            "python-only-globals",
            "never-reached",
            "native-only-routes"
        ]
    );
    Ok(())
}
