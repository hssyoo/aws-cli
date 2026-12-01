use super::*;
use crate::diff::corpus;

const CAPTURE: &str = concat!(
    r#"{"id": "r", "side": "a", "exit": 0, "timed_out": false, "stdout": "\u00ff{}", "#,
    r#""stderr": "", "requests": [{"method": "GET", "target": "/", "version": "1.1", "#,
    r#""headers": [["Host", "h\u00e9"]], "body": "\u0000", "complete": true}], "files": []}"#
);

fn capture(id: &str, side: &str) -> Result<Capture, TaskError> {
    let text =
        CAPTURE
            .replacen("\"r\"", &format!("{id:?}"), 1)
            .replacen("\"a\"", &format!("{side:?}"), 1);
    parse(&text)?.pop().ok_or_else(|| deps::error("no capture"))
}

#[test]
fn byte_strings_arrive_as_latin_1_text() -> Result<(), TaskError> {
    let capture = capture("r", "a")?;
    assert_eq!(capture.stdout, b"\xff{}");
    let request = capture.requests.first().cloned();
    assert_eq!(request.as_ref().map(|r| r.body.clone()), Some(vec![0]));
    assert_eq!(
        request.map(|r| r.headers),
        Some(vec![("Host".to_owned(), "h\u{e9}".to_owned())])
    );
    let wide = CAPTURE.replace("\\u00ff{}", "\\u0100");
    let error = parse(&wide)
        .err()
        .map(|error| error.to_string())
        .unwrap_or_default();
    assert!(error.starts_with("diff capture: "), "{error}");
    Ok(())
}

#[test]
fn each_row_pairs_its_run_on_a_with_its_run_on_b() -> Result<(), TaskError> {
    let rows = corpus::parse(
        "rows",
        concat!(
            "{\"id\":\"r\",\"argv\":[\"x\"],\"responses\":[]}\n",
            "{\"id\":\"s\",\"argv\":[\"x\"],\"responses\":[]}",
        ),
    )?;
    let captures = vec![
        capture("r", "a")?,
        capture("r", "b")?,
        capture("s", "a")?,
        capture("s", "b")?,
    ];
    let pairs = pair(&rows, captures)?;
    let ids: Vec<_> = pairs
        .iter()
        .map(|(a, b)| (a.id.as_str(), b.side.as_str()))
        .collect();
    assert_eq!(ids, [("r", "b"), ("s", "b")]);
    let missing = pair(
        &rows,
        vec![capture("r", "a")?, capture("r", "b")?, capture("s", "a")?],
    );
    assert_eq!(
        missing.err().map(|error| error.to_string()).as_deref(),
        Some("the diff capture does not hold each row once per side")
    );
    let unknown = pair(&rows, vec![capture("r", "c")?]);
    assert_eq!(
        unknown.err().map(|error| error.to_string()).as_deref(),
        Some("diff capture of unknown side c")
    );
    Ok(())
}

#[test]
fn a_run_records_harness_errors_connects_and_framing() -> Result<(), TaskError> {
    let text = CAPTURE
        .replacen(
            "\"exit\"",
            "\"harness\": [\"protocol_error: x\"], \"connects\": [\"h\"], \"exit\"",
            1,
        )
        .replacen(
            "\"complete\"",
            "\"framing\": [\"5\", \"0\"], \"complete\"",
            1,
        );
    let capture = parse(&text)?
        .pop()
        .ok_or_else(|| deps::error("no capture"))?;
    assert_eq!(capture.harness, ["protocol_error: x"]);
    assert_eq!(capture.connects, ["h"]);
    let framing = capture
        .requests
        .first()
        .and_then(|request| request.framing.clone());
    assert_eq!(framing, Some(vec!["5".to_owned(), "0".to_owned()]));
    Ok(())
}

/// A scratch corpus directory holding `files`.
fn corpus_directory(files: &[&str]) -> Result<PathBuf, TaskError> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(std::io::Error::other)?
        .as_nanos();
    let directory =
        std::env::temp_dir().join(format!("awscli-corpora-{}-{stamp}", std::process::id()));
    fs::create_dir_all(&directory)?;
    for file in files {
        fs::write(directory.join(file), "")?;
    }
    Ok(directory)
}

/// A corpus is found in the nightly directory as in the default one, but
/// one with a file in both, or in neither, fails.
#[test]
fn a_nightly_corpus_is_checked_in_its_own_directory() -> Result<(), TaskError> {
    let default = corpus_directory(&["ec2.jsonl", "services-sample.jsonl"])?;
    let nightly = corpus_directory(&["services.jsonl"])?;
    let corpora = generated("services\nservices-sample\n", &[&default, &nightly])?;
    assert_eq!(
        corpora,
        vec![
            ("services".to_owned(), nightly.join("services.jsonl")),
            (
                "services-sample".to_owned(),
                default.join("services-sample.jsonl")
            ),
        ]
    );
    fs::write(default.join("services.jsonl"), "")?;
    for (listing, expected) in [
        ("services\n", "more than one directory"),
        ("structured\n", "missing"),
    ] {
        let error = generated(listing, &[&default, &nightly])
            .err()
            .map(|error| error.to_string())
            .unwrap_or_default();
        assert!(error.contains(expected), "{listing:?}: {error:?}");
    }
    fs::remove_dir_all(default)?;
    fs::remove_dir_all(nightly)?;
    Ok(())
}

#[test]
fn each_listed_corpus_is_checked_against_its_file() -> Result<(), TaskError> {
    let directory = corpus_directory(&["ec2.jsonl", "command-adders.jsonl", "fakes.jsonl"])?;
    let corpora = generated("command-adders\nec2\n", &[&directory])?;
    assert_eq!(
        corpora,
        vec![
            (
                "command-adders".to_owned(),
                directory.join("command-adders.jsonl")
            ),
            ("ec2".to_owned(), directory.join("ec2.jsonl")),
        ]
    );
    fs::remove_dir_all(directory)?;
    Ok(())
}

/// The listings `generated` must refuse, each a way a generated corpus
/// could go unchecked or the check could look at the wrong file.
#[test]
fn a_listing_that_would_leave_a_corpus_unchecked_is_refused() -> Result<(), TaskError> {
    let directory = corpus_directory(&["ec2.jsonl", "parity.jsonl"])?;
    let evasions = [
        // A generator that lists nothing checks nothing.
        ("", "names no corpus"),
        // A new corpus whose file was never generated, or was deleted.
        ("ec2\nstructured\n", "structured.jsonl is missing"),
        // A name that escapes the corpus directory.
        ("../ec2\n", "not a corpus name"),
        ("/tmp/ec2\n", "not a corpus name"),
        // Noise on stdout (a provisioning line) instead of names.
        ("harness: provisioning\n", "not a corpus name"),
        // An option smuggled in as a name.
        ("--help\n", "not a corpus name"),
        // A blank line in the middle.
        ("ec2\n\nec2\n", "not a corpus name"),
        // A name twice, which hides that another is missing.
        ("ec2\nec2\n", "twice"),
        // The parity corpus, which convert_parity.py checks, not this.
        ("parity\n", "parity corpus"),
    ];
    for (listing, expected) in evasions {
        let error = generated(listing, &[&directory])
            .err()
            .map(|error| error.to_string())
            .unwrap_or_default();
        assert!(error.contains(expected), "{listing:?}: {error:?}");
    }
    fs::remove_dir_all(directory)?;
    Ok(())
}

#[test]
fn a_capture_that_names_no_files_is_refused() {
    let silent = CAPTURE.replace(r#", "files": []"#, "");
    assert_ne!(silent, CAPTURE);
    let error = parse(&silent)
        .err()
        .map(|error| error.to_string())
        .unwrap_or_default();
    assert!(error.contains("missing field `files`"), "{error}");
    let written = CAPTURE.replace(
        r#""files": []"#,
        r#""files": [{"path": "o", "kind": "file", "content": "ÿ"}]"#,
    );
    let files = parse(&written).map(|mut c| c.pop().map(|c| c.files));
    assert_eq!(
        files
            .ok()
            .flatten()
            .and_then(|f| f.first().map(|e| e.content.clone())),
        Some(vec![0xff])
    );
}
