use std::process::Command;

use serde_json::{Value, json};

use super::*;
use crate::diff::{corpus, report};

const PRINTED: &str = "{\n    \"ThingId\": \"thing-0\"\n}\n";
const SEEDED: &str = "{\n    \"ThingId\": \"thing-X\"\n}\n";

/// A run of row `id` as the capture writes it.
fn run_of(id: &str, fields: Value) -> Result<Capture, TaskError> {
    let mut value = json!({"id": id, "side": "a", "exit": 0, "timed_out": false,
                           "stdout": "", "stderr": "", "requests": [], "files": []});
    if let (Some(value), Some(fields)) = (value.as_object_mut(), fields.as_object()) {
        value.extend(fields.clone());
    }
    capture::parse(&value.to_string())?
        .pop()
        .ok_or_else(|| deps::error("no capture"))
}

/// A run of row `id` that printed `stdout` and sent one request with
/// `amz-sdk-request` max=`max`.
fn sent(id: &str, stdout: &str, max: &str) -> Result<Capture, TaskError> {
    let header = ["amz-sdk-request", &format!("attempt=1; max={max}")];
    let request = json!({"method": "POST", "target": "/", "version": "1.1", "headers": [header],
                         "body": "", "complete": true});
    run_of(id, json!({"stdout": stdout, "requests": [request]}))
}

fn report_of(pairs: Vec<(Capture, Capture)>) -> Result<Report, TaskError> {
    report_with(pairs, &[])
}

/// `report_of`, the rows `silent` names declaring they send no request.
fn report_with(pairs: Vec<(Capture, Capture)>, silent: &[&str]) -> Result<Report, TaskError> {
    let side = |label: &str| Side {
        label: label.to_owned(),
        binary: PathBuf::from(label),
        route: Route::Native,
    };
    let run = Run {
        a: side("candidate"),
        b: side("seeded"),
        corpus: Vec::new(),
        filter: None,
        known: None,
        out: PathBuf::new(),
    };
    let lines: Vec<String> = pairs
        .iter()
        .map(|(a, _)| format!("{{\"id\":\"{}\",\"argv\":[\"x\"],\"responses\":[]}}", a.id))
        .collect();
    let mut rows = corpus::parse("rows", &lines.join("\n"))?;
    for row in &mut rows {
        if silent.contains(&row.id.as_str()) {
            row.requests = Some(0);
        }
    }
    Ok(report::build(&run, &rows, &pairs, &[]))
}

fn caught_error(report: &Report) -> String {
    check_caught(report)
        .err()
        .map(|error| error.to_string())
        .unwrap_or_default()
}

#[test]
fn the_seeded_defect_must_be_named_by_its_two_fingerprints_alone() -> Result<(), TaskError> {
    assert!(
        check_caught(&report_of(vec![(
            sent("r", PRINTED, "3")?,
            sent("r", SEEDED, "7")?
        )])?)
        .is_ok()
    );
    let cases = [sent("r", PRINTED, "3")?, sent("r", PRINTED, "7")?, {
        let mut failed = sent("r", SEEDED, "7")?;
        failed.exit = Some(255);
        failed
    }];
    for case in cases {
        let error = caught_error(&report_of(vec![(sent("r", PRINTED, "3")?, case)])?);
        assert!(
            error.starts_with("diff self-test: the seeded defect must make"),
            "{error}"
        );
    }
    Ok(())
}

/// G-018: each row must show both fingerprints, not the rows between them.
#[test]
fn each_row_must_show_both_fingerprints() -> Result<(), TaskError> {
    let header_only = (sent("r1", PRINTED, "3")?, sent("r1", PRINTED, "7")?);
    let stdout_only = (sent("r2", PRINTED, "3")?, sent("r2", SEEDED, "3")?);
    let error = caught_error(&report_of(vec![header_only, stdout_only])?);
    assert!(
        error.starts_with("diff self-test: the seeded defect must make"),
        "{error}"
    );
    Ok(())
}

/// The stand-in's runs on A, each row's as `fields` give it.
fn standin(rows: &[(&str, Value)]) -> Result<Vec<Capture>, TaskError> {
    rows.iter()
        .map(|(id, fields)| run_of(id, fields.clone()))
        .collect()
}

const UUID_A: &str = "0f8fad5b-d9cb-469f-a165-70867728950e";
const UUID_B: &str = "7c9e6679-7425-40de-944b-e07fc1f90ae7";

fn standin_runs(env: &str, limit: &str) -> Result<Vec<Capture>, TaskError> {
    let get = json!({"method": "GET", "target": "/", "version": "1.1", "headers": [], "body": "",
                     "complete": true});
    let requests = |count: usize| vec![get.clone(); count];
    let chunked = json!({"method": "PUT", "target": "/chunked", "version": "1.1", "headers": [],
                         "body": "hello", "framing": ["3", "2", "0"], "complete": true});
    let token = |side: &str, uuid: &str| {
        let request = json!({"method": "POST", "target": "/token", "version": "1.1",
                             "headers": [["X-Token", uuid]], "body": "", "complete": true});
        json!({"side": side, "requests": [request]})
    };
    let mut runs = metadata_runs(&METADATA_IMDS_STDOUT.replace("{secret}", "metadata-secret"))?;
    runs.extend(standin(&[
        ("standin-header-uuid", token("a", UUID_A)),
        ("standin-header-uuid", token("b", UUID_B)),
        ("standin-chunked", json!({"requests": [chunked]})),
        ("standin-env", json!({"stdout": env})),
        (
            "standin-replies",
            json!({"stdout": "200 one\n201 two\n201 two\n", "requests": requests(3)}),
        ),
        (
            "standin-limit",
            json!({"stdout": limit, "requests": requests(66)}),
        ),
    ])?);
    for side in ["a", "b"] {
        runs.push(run_of(
            "standin-files",
            json!({"side": side, "files": written("123456789012")}),
        )?);
    }
    Ok(runs)
}

/// The entries `standin-files` leaves, `fresh` its fresh digits.
fn written(fresh: &str) -> Value {
    let entry = |path: &str, kind: &str, content: &str| json!({"path": path, "kind": kind, "content": content});
    json!([
        entry("d", "dir", ""),
        entry("d/nested.json", "file", r#"{"a": 1}"#),
        entry("empty", "dir", ""),
        entry("fresh.txt", "file", fresh),
        entry("link", "symlink", "out.bin"),
        entry("out.bin", "file", "\u{ff}\u{0}bin"),
    ])
}

/// The stand-in file rows' pairs, differing as `STANDIN_DIFFERS` says.
fn file_pairs() -> Result<Vec<(Capture, Capture)>, TaskError> {
    let limit = json!({"harness": ["files_limit: big.bin is past 4194304 bytes"]});
    Ok(vec![
        (
            run_of("standin-files", json!({"files": written("123456789012")}))?,
            run_of("standin-files", json!({"files": written("210987654321")}))?,
        ),
        (
            run_of("standin-files-limit", limit.clone())?,
            run_of("standin-files-limit", limit)?,
        ),
    ])
}

/// Each way the written files could reach the capture wrong fails the
/// stand-in check: a stale directory, an entry lost, a kind or content
/// changed, a row run on one side only.
#[test]
fn the_written_files_must_reach_the_capture_as_documented() -> Result<(), TaskError> {
    let env = format!("{}\nHOME=/h\n", ENV_HOLDS.join("\n"));
    let limit = format!("{}{}", "200 x\n".repeat(64), "closed\n".repeat(2));
    let report = standin_report()?;
    let runs = standin_runs(&env, &limit)?;
    assert!(check_standin(&report, &runs).is_ok());
    let edited = |side: &str, edit: &dyn Fn(&mut Vec<capture::File>)| -> Vec<Capture> {
        let mut runs = runs.clone();
        for run in runs
            .iter_mut()
            .filter(|run| run.id == "standin-files" && run.side == side)
        {
            edit(&mut run.files);
        }
        runs
    };
    let evasions: Vec<(&str, Vec<Capture>)> = vec![
        (
            "a stale directory",
            edited("b", &|files| {
                files.push(capture::File {
                    path: "leaked".to_owned(),
                    kind: "file".to_owned(),
                    content: Vec::new(),
                });
            }),
        ),
        (
            "no empty directory",
            edited("a", &|files| files.retain(|f| f.path != "empty")),
        ),
        ("nothing", edited("a", &Vec::clear)),
        (
            "a symlink as a file",
            edited("a", &|files| {
                files
                    .iter_mut()
                    .filter(|f| f.path == "link")
                    .for_each(|f| f.kind = "file".to_owned());
            }),
        ),
        (
            "binary content",
            edited("b", &|files| {
                files
                    .iter_mut()
                    .filter(|f| f.path == "out.bin")
                    .for_each(|f| f.content = b"bin".to_vec());
            }),
        ),
        (
            "not fresh digits",
            edited("a", &|files| {
                files
                    .iter_mut()
                    .filter(|f| f.path == "fresh.txt")
                    .for_each(|f| f.content.clear());
            }),
        ),
        (
            "one side",
            runs.iter()
                .filter(|r| r.id != "standin-files" || r.side == "a")
                .cloned()
                .collect(),
        ),
    ];
    for (name, runs) in evasions {
        assert!(check_standin(&report, &runs).is_err(), "{name}");
    }
    // A file difference left unnamed, or a limit left unreported, fails too.
    let unnamed = report_with(
        vec![(
            run_of("standin-files", json!({}))?,
            run_of("standin-files", json!({}))?,
        )],
        &[],
    )?;
    assert!(check_standin(&unnamed, &runs).is_err());
    Ok(())
}

/// What `standin-imds` prints, `{secret}` standing for the served key.
const METADATA_IMDS_STDOUT: &str = "200 diff-imds-token\n200 diff-role\n\
    200 {\"Code\": \"Success\", \"SecretAccessKey\": \"{secret}\"}\n401 \n";

/// The metadata rows' runs on each side: `standin-imds` printing
/// `imds_stdout`, with the requests and environment they should have.
fn metadata_runs(imds_stdout: &str) -> Result<Vec<Capture>, TaskError> {
    let request = |method: &str, target: &str| {
        json!({"method": method, "target": target, "version": "1.1", "headers": [],
               "body": "", "complete": true})
    };
    let path = "/latest/meta-data/iam/security-credentials/";
    let imds = json!({"stdout": imds_stdout, "metadata": [
        request("PUT", "/latest/api/token"),
        request("GET", path),
        request("GET", &format!("{path}diff-role")),
        request("GET", path),
    ]});
    let container = json!({"stdout": "200 {\"AccessKeyId\": \"ASIADIFFMETADATA\"}\n",
                           "metadata": [request("GET", "/container/credentials")]});
    let env = "AWS_CONTAINER_CREDENTIALS_FULL_URI=http://127.0.0.1:9/container/credentials\n\
               AWS_EC2_METADATA_DISABLED=true\nHOME=/h\n";
    let mut runs = Vec::new();
    for side in ["a", "b"] {
        let on = |fields: &Value| {
            let mut fields = fields.clone();
            fields["side"] = json!(side);
            fields
        };
        runs.extend(standin(&[
            ("standin-imds", on(&imds)),
            ("standin-container", on(&container)),
            ("standin-container-env", on(&json!({"stdout": env}))),
        ])?);
    }
    Ok(runs)
}

#[test]
fn the_stand_in_must_see_what_the_capture_promises() -> Result<(), TaskError> {
    let env = format!("{}\nHOME=/h\n", ENV_HOLDS.join("\n"));
    let limit = format!("{}{}", "200 x\n".repeat(64), "closed\n".repeat(2));
    let unparsed = json!({"harness": ["protocol_error: a connection closed in request_headers"]});
    let hung = json!({"exit": null, "timed_out": true});
    let get = json!({"method": "GET", "target": "/0", "version": "1.1", "headers": [],
                     "body": "", "complete": true});
    let pairs = vec![
        (
            run_of("standin-declared-none", json!({"requests": [get.clone()]}))?,
            run_of("standin-declared-none", json!({"requests": [get]}))?,
        ),
        (
            run_of("standin-malformed", unparsed.clone())?,
            run_of("standin-malformed", unparsed)?,
        ),
        (
            run_of("standin-no-request", json!({}))?,
            run_of("standin-no-request", json!({}))?,
        ),
        (
            run_of("standin-timeout", hung.clone())?,
            run_of("standin-timeout", hung)?,
        ),
    ];
    let report = report_with(
        [pairs, file_pairs()?].concat(),
        &[
            "standin-declared-none",
            "standin-files",
            "standin-files-limit",
        ],
    )?;
    let result = check_standin(&report, &standin_runs(&env, &limit)?);
    assert!(result.is_ok(), "{result:?}");
    // The header's token must be fresh on each side, and a UUID.
    for (a, b) in [(UUID_A, UUID_A), (UUID_A, "not-a-uuid")] {
        let mut runs = standin_runs(&env, &limit)?;
        runs.retain(|run| run.id != "standin-header-uuid");
        let token = |side: &str, uuid: &str| {
            let request = json!({"method": "POST", "target": "/token", "version": "1.1",
                                 "headers": [["X-Token", uuid]], "body": "", "complete": true});
            run_of(
                "standin-header-uuid",
                json!({"side": side, "requests": [request]}),
            )
        };
        runs.extend([token("a", a)?, token("b", b)?]);
        assert!(check_standin(&report, &runs).is_err(), "{a} {b}");
    }
    let failures = [
        standin_runs(&format!("{env}AWS_DEFAULT_REGION=us-west-2\n"), &limit)?,
        standin_runs(&env.replace("AWS_PAGER=\n", ""), &limit)?,
        standin_runs(&env, &"200 x\n".repeat(66))?,
    ];
    for runs in failures {
        let error = check_standin(&report, &runs)
            .err()
            .map(|error| error.to_string())
            .unwrap_or_default();
        assert!(error.starts_with("diff self-test: "), "{error}");
    }
    let quiet = report_of(vec![(
        run_of("standin-timeout", json!({}))?,
        run_of("standin-timeout", json!({}))?,
    )])?;
    assert!(check_standin(&quiet, &standin_runs(&env, &limit)?).is_err());
    Ok(())
}

#[test]
fn the_scripts_quote_their_paths() {
    let script = wrapper_script(Path::new("/a b/it's/aws"));
    assert!(script.starts_with("#!/bin/bash\n"), "{script}");
    assert!(
        script.contains("\n'/a b/it'\\''s/aws' \"$@\" | sed "),
        "{script}"
    );
    let script = standin_script(Path::new("/a b/it's/standin.py"));
    assert_eq!(
        script,
        "#!/bin/bash\nexec python3 -I -B '/a b/it'\\''s/standin.py' \"$@\"\n"
    );
}

/// The wrapper, around a stand-in CLI, changes one stdout byte and the
/// attempts, and keeps the exit status.
#[cfg(unix)]
#[test]
fn the_wrapper_changes_one_byte_and_the_attempts() -> Result<(), TaskError> {
    let directory = std::env::temp_dir().join(format!("xtask-diff-seeded-{}", std::process::id()));
    let cli = directory.join("cli");
    let printed = "{\n    \"ThingId\": \"thing-0\",\n    \"Name\": \"n1\"\n}\n";
    let script = format!(
        "#!/bin/bash\nprintf '%s' '{printed}'\necho \"$AWS_MAX_ATTEMPTS $*\" >&2\nexit 3\n"
    );
    // Both scripts run right after they're written, while other tests fork.
    fs::create_dir_all(&directory)?;
    deps::write_executable_out_of_process(&cli, &script)?;
    let wrapper = directory.join("seeded");
    deps::write_executable_out_of_process(&wrapper, &wrapper_script(&cli))?;
    let output = Command::new(&wrapper).args(["a", "b c"]).output()?;
    fs::remove_dir_all(&directory)?;
    assert_eq!(output.status.code(), Some(3));
    assert_eq!(String::from_utf8_lossy(&output.stderr), "7 a b c\n");
    let expected = printed.replacen("thing-0", "thing-X", 1);
    assert_eq!(String::from_utf8_lossy(&output.stdout), expected);
    Ok(())
}

/// Each way the metadata endpoint's stand-in rows could reach the capture
/// wrong, and the check still pass.
#[test]
fn the_metadata_endpoint_must_reach_the_capture_as_documented() -> Result<(), TaskError> {
    let env = format!("{}\nHOME=/h\n", ENV_HOLDS.join("\n"));
    let limit = format!("{}{}", "200 x\n".repeat(64), "closed\n".repeat(2));
    let report = standin_report()?;
    let runs = standin_runs(&env, &limit)?;
    assert!(check_standin(&report, &runs).is_ok());
    for (name, runs) in metadata_evasions(&runs, &env, &limit)? {
        assert!(check_standin(&report, &runs).is_err(), "{name}");
    }
    Ok(())
}

/// The report of the stand-in rows that differ as `STANDIN_DIFFERS` says.
fn standin_report() -> Result<Report, TaskError> {
    let unparsed = json!({"harness": ["protocol_error: a connection closed in request_headers"]});
    let hung = json!({"exit": null, "timed_out": true});
    let get = json!({"method": "GET", "target": "/0", "version": "1.1", "headers": [],
                     "body": "", "complete": true});
    let pair = |id: &str, fields: &Value| -> Result<(Capture, Capture), TaskError> {
        Ok((run_of(id, fields.clone())?, run_of(id, fields.clone())?))
    };
    let pairs = vec![
        pair("standin-declared-none", &json!({"requests": [get]}))?,
        pair("standin-malformed", &unparsed)?,
        pair("standin-no-request", &json!({}))?,
        pair("standin-timeout", &hung)?,
    ];
    report_with(
        [pairs, file_pairs()?].concat(),
        &[
            "standin-declared-none",
            "standin-files",
            "standin-files-limit",
        ],
    )
}

/// `runs` changed each way the metadata rows could reach the capture wrong.
fn metadata_evasions(
    runs: &[Capture],
    env: &str,
    limit: &str,
) -> Result<Vec<(&'static str, Vec<Capture>)>, TaskError> {
    let others = |runs: &[Capture], id: &str| -> Vec<Capture> {
        runs.iter().filter(|run| run.id != id).cloned().collect()
    };
    let edited = |id: &str, side: &str, edit: &dyn Fn(&mut Capture)| -> Vec<Capture> {
        let mut runs = runs.to_vec();
        for run in runs
            .iter_mut()
            .filter(|run| run.id == id && run.side == side)
        {
            edit(run);
        }
        runs
    };
    let evasions: Vec<(&str, Vec<Capture>)> = vec![
        // A row missing from the run, or run on one side only.
        ("imds absent", others(runs, "standin-imds")),
        (
            "container env absent",
            others(runs, "standin-container-env"),
        ),
        (
            "imds on one side",
            runs.iter()
                .filter(|run| run.id != "standin-imds" || run.side == "a")
                .cloned()
                .collect(),
        ),
        // The endpoint saw nothing: the CLI fetched elsewhere.
        (
            "no metadata requests",
            edited("standin-imds", "b", &|run| run.metadata.clear()),
        ),
        // The token GET was not refused: the endpoint checks no token.
        (
            "no token check",
            edited("standin-imds", "a", &|run| {
                run.stdout = METADATA_IMDS_STDOUT
                    .replace("401 ", "200 diff-role")
                    .into_bytes();
            }),
        ),
        // The container row got keys, or instance metadata.
        (
            "container keys",
            edited("standin-container-env", "a", &|run| {
                run.stdout
                    .extend_from_slice(b"AWS_ACCESS_KEY_ID=AKIDEXAMPLE\n");
            }),
        ),
        (
            "container imds",
            edited("standin-container-env", "a", &|run| {
                run.stdout
                    .extend_from_slice(b"AWS_EC2_METADATA_SERVICE_ENDPOINT=http://127.0.0.1:9/\n");
            }),
        ),
        // The container credentials were fetched off the loopback.
        (
            "container off the loopback",
            edited("standin-container-env", "a", &|run| {
                run.stdout = b"AWS_CONTAINER_CREDENTIALS_FULL_URI=http://169.254.170.2/c\n\
                    AWS_EC2_METADATA_DISABLED=true\n"
                    .to_vec();
            }),
        ),
        // The base environment names a metadata endpoint.
        (
            "base endpoint",
            standin_runs(
                &format!("{env}AWS_EC2_METADATA_SERVICE_ENDPOINT=http://127.0.0.1:9/\n"),
                limit,
            )?,
        ),
    ];
    Ok(evasions)
}
