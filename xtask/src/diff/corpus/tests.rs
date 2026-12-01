use super::*;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
}

const SEED: &str = "tests/diff/corpus/seed.jsonl";

fn failure(text: &str) -> String {
    parse("rows.jsonl", text)
        .err()
        .map(|error| error.to_string())
        .unwrap_or_default()
}

#[test]
fn a_row_takes_defaults_for_what_it_leaves_out() -> Result<(), TaskError> {
    let rows = parse(
        "rows.jsonl",
        "\n{\"id\":\"r\",\"argv\":[\"sts\",\"get-caller-identity\"],\
         \"env\":{\"A\":\"1\",\"B\":null},\
         \"responses\":[{\"headers\":[[\"X\",\"1\"],[\"A\",\"2\"]],\"body\":\"{}\"}]}\n",
    )?;
    let [row] = rows.as_slice() else {
        return Err(deps::error(format!("expected one row, not {rows:?}")));
    };
    assert_eq!(row.id, "r");
    assert_eq!(row.data_path, None);
    assert_eq!(row.env.get("B"), Some(&None));
    let reply = row
        .responses
        .first()
        .map(|reply| (reply.status, reply.headers.clone()));
    let headers = vec![
        ("X".to_owned(), "1".to_owned()),
        ("A".to_owned(), "2".to_owned()),
    ];
    assert_eq!(reply, Some((200, headers)));
    assert_eq!(
        row.inputs().collect::<Vec<_>>(),
        ["sts", "get-caller-identity", "1", "1", "2", "{}"]
    );
    Ok(())
}

#[test]
fn a_malformed_row_is_named_by_its_line() {
    let row = |fields: &str| format!("{{\"id\":\"r\",\"argv\":[\"x\"],\"responses\":[]{fields}}}");
    assert!(failure(&row(",\"stdin\":\"\"")).starts_with("rows.jsonl:1: unknown field `stdin`"));
    assert_eq!(
        failure("\n{\"id\":\"r\",\"argv\":[],\"responses\":[]}"),
        "rows.jsonl:2: row r: no argv"
    );
    assert_eq!(
        failure(
            "{\"id\":\"r\",\"argv\":[\"x\"],\"responses\":[{\"body\":\"\",\"body_base64\":\"\"}]}"
        ),
        "rows.jsonl:1: row r: a reply has both body and body_base64"
    );
    assert_eq!(
        failure(&row(",\"timeout_s\":0")),
        "rows.jsonl:1: row r: timeout_s must be at least 1"
    );
    for name in OWNED {
        let owned = row(&format!(",\"env\":{{\"{name}\":\"x\"}}"));
        assert_eq!(
            failure(&owned),
            format!("rows.jsonl:1: row r: the harness owns {name}")
        );
    }
}

#[test]
fn a_reply_the_cli_may_echo_is_an_input() -> Result<(), TaskError> {
    let text = "{\"id\":\"r\",\"argv\":[\"x\"],\"responses\":[\
                {\"headers\":[[\"N\",\"h\"]],\"body\":\"b\"},\
                {\"body_base64\":\"YQ==\"}]}";
    let rows = parse("rows.jsonl", text)?;
    let inputs: Vec<&str> = rows.iter().flat_map(Row::inputs).collect();
    assert_eq!(inputs, ["x", "h", "b"]);
    Ok(())
}

#[test]
fn the_seed_corpus_loads_and_filters_by_id() -> Result<(), TaskError> {
    let files = files(&root(), Path::new("tests/diff/corpus"))?;
    assert!(files.contains(&PathBuf::from(SEED)), "{files:?}");
    let seed = [PathBuf::from(SEED)];
    assert_eq!(load(&root(), &seed, None)?.len(), 3);
    let query = load(&root(), &seed, Some("query"))?;
    assert_eq!(
        query.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
        ["seed-query-get-thing"]
    );
    let failure =
        |filter, files: &[PathBuf]| load(&root(), files, filter).err().map(|e| e.to_string());
    assert_eq!(
        failure(Some("absent"), &seed).as_deref(),
        Some("no corpus row was selected")
    );
    let twice = [PathBuf::from(SEED), PathBuf::from(SEED)];
    assert_eq!(
        failure(None, &twice).as_deref(),
        Some("corpus row id seed-json-get-thing is not unique")
    );
    Ok(())
}

#[test]
fn the_parity_corpus_holds_one_row_per_parity_case() -> Result<(), TaskError> {
    let rows = load(&root(), &[PathBuf::from(crate::diff::PARITY_CORPUS)], None)?;
    assert_eq!(rows.len(), 86);
    let source = |row: &Row| {
        let source = row.source.as_deref().unwrap_or_default();
        let (case, masks) = source.split_once("; argparse: ").unwrap_or((source, ""));
        (case.to_owned(), masks.to_owned())
    };
    let from_cases = |row: &Row| {
        let (case, _) = source(row);
        case.starts_with("tests/parity/cases/") && case.ends_with(&format!("#{}", row.id))
    };
    assert!(rows.iter().all(from_cases));
    // The cases argparse stops before botocore's validator. zjson-measure
    // leaves out its required Unit, so botocore's call fails validation too.
    let masked: Vec<&str> = rows
        .iter()
        .filter(|row| !source(row).1.is_empty())
        .map(|row| row.id.as_str())
        .collect();
    assert_eq!(
        masked,
        [
            "dynamodb-validation",
            "dynamodb-validation-type",
            "zjson-measure",
            "zjson-validation-each-kind",
            "zjson11-validation",
            "zquery-validation-each-kind",
            "zquery-validation-missing-required",
            "zquery-validation-get-thing",
            "zrestjson-validation-missing-label"
        ]
    );
    let fake = rows.iter().filter(|row| row.data_path.is_some()).count();
    assert_eq!(fake, 58);
    Ok(())
}

#[test]
fn a_row_declares_only_that_it_sends_no_request() {
    // B3.3 (G-042b).
    let row = |fields: &str| format!("{{\"id\":\"r\",\"argv\":[\"x\"],\"responses\":[]{fields}}}");
    for count in ["1", "2"] {
        assert_eq!(
            failure(&row(&format!(",\"requests\":{count}"))),
            "rows.jsonl:1: row r: requests may only declare 0, a row that sends none"
        );
    }
    for value in ["-1", "\"0\""] {
        let error = failure(&row(&format!(",\"requests\":{value}")));
        assert!(error.starts_with("rows.jsonl:1: "), "{value}: {error}");
    }
    let declared = |value: &str| {
        parse("rows.jsonl", &row(&format!(",\"requests\":{value}")))
            .ok()
            .and_then(|rows| rows.first().map(|row| row.requests))
    };
    assert_eq!(declared("0"), Some(Some(0)));
    assert_eq!(declared("null"), Some(None));
}

#[test]
fn a_row_names_its_credentials_source_from_a_closed_set() -> Result<(), TaskError> {
    let parsed = |source: &str| {
        parse(
            "rows.jsonl",
            &format!("{{\"id\":\"r\",\"argv\":[\"x\"],\"responses\":[],\"credentials\":{source}}}"),
        )
    };
    let sources: Vec<Option<Credentials>> = ["\"imds\"", "\"container\""]
        .into_iter()
        .map(|source| Ok(parsed(source)?.pop().and_then(|row| row.credentials)))
        .collect::<Result<_, TaskError>>()?;
    assert_eq!(
        sources,
        [Some(Credentials::Imds), Some(Credentials::Container)]
    );
    // A source the harness does not serve, such as a real host's, is refused.
    for source in ["\"IMDS\"", "\"env\"", "\"http://169.254.169.254\"", "1"] {
        assert!(parsed(source).is_err(), "{source}");
    }
    Ok(())
}

/// The refusal list sets each listed row's reason and no other's; the
/// evasions (a line with no tab, an empty or decorated reason, a row listed
/// twice, an entry naming no row of a whole run) all fail, and a partial
/// run ignores an entry for a row it did not select.
#[test]
fn the_refusal_list_names_each_declined_row_once() -> Result<(), TaskError> {
    let text = "{\"id\":\"a\",\"argv\":[\"x\"],\"responses\":[]}\n\
                {\"id\":\"b\",\"argv\":[\"x\"],\"responses\":[]}";
    let mut rows = parse("rows", text)?;
    apply_refusals(
        &mut rows,
        "# c\n\na\tunsupported_option\n",
        true,
        &BTreeSet::new(),
    )?;
    let reasons: Vec<_> = rows.iter().map(|row| row.refusal.as_deref()).collect();
    assert_eq!(reasons, [Some("unsupported_option"), None]);
    for bad in [
        "a unsupported_option\n",
        "a\t\n",
        "a\tunsupported option\n",
        "a\t(unsupported_option)\n",
        "a\tx\na\ty\n",
        "gone\tx\n",
    ] {
        assert!(
            apply_refusals(&mut rows, bad, true, &BTreeSet::new()).is_err(),
            "{bad:?}"
        );
    }
    assert!(apply_refusals(&mut rows, "gone\tx\n", false, &BTreeSet::new()).is_ok());
    assert!(
        parse(
            "rows",
            "{\"id\":\"a\",\"argv\":[],\"responses\":[],\"refusal\":\"x\"}"
        )
        .is_err()
    );
    Ok(())
}

#[test]
fn the_committed_refusal_list_names_only_corpus_rows() -> Result<(), TaskError> {
    let root = root();
    let mut files = files(&root, Path::new("tests/diff/corpus"))?;
    files.extend(super::files(&root, Path::new("tests/diff/corpus-nightly"))?);
    let mut rows = load(&root, &files, None)?;
    let text = fs::read_to_string(root.join("tests/diff/refusals.tsv"))?;
    apply_refusals(&mut rows, &text, true, &BTreeSet::new())
}

/// A whole run of the default corpus keeps an entry naming a nightly row,
/// and still fails one that names no row of either.
#[test]
fn a_refusal_of_a_nightly_row_stands_beside_the_default_corpus() -> Result<(), TaskError> {
    let mut rows = parse("rows", "{\"id\":\"a\",\"argv\":[\"x\"],\"responses\":[]}")?;
    let nightly: BTreeSet<String> = ["n".to_owned()].into();
    let listed = "a\tunsupported_option\nn\tunsupported_auth\n";
    assert!(apply_refusals(&mut rows, listed, true, &nightly).is_ok());
    assert!(apply_refusals(&mut rows, listed, true, &BTreeSet::new()).is_err());
    let stale = format!("{listed}gone\tunsupported_auth\n");
    assert!(apply_refusals(&mut rows, &stale, true, &nightly).is_err());
    Ok(())
}
