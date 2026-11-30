//! The waiters file as `WaiterModel` reads it, and the waiters the native
//! runner refuses.
use super::*;

fn waiters(text: &str) -> Option<Waiters> {
    Waiters::from_value(&Value::from_json(text.as_bytes()).ok()?)
}

/// One waiter `W` with one acceptor `acceptor`: whether the runner runs it.
fn runs(acceptor: &str) -> bool {
    let text = format!(
        r#"{{"version": 2, "waiters": {{"W": {{"operation": "Op", "delay": 1,
            "maxAttempts": 2, "acceptors": [{acceptor}]}}}}}}"#
    );
    waiters(&text).is_some_and(|found| matches!(found.get("W"), Some(Ok(_))))
}

fn path(argument: &str) -> String {
    let argument = serde_json::Value::String(argument.into());
    format!(r#"{{"matcher": "path", "argument": {argument}, "expected": 1, "state": "success"}}"#)
}

const TWO: &str = r#"{"version": 2, "waiters": {
    "Zed": {"operation": "Z", "delay": 3, "maxAttempts": 4, "acceptors": [
        {"matcher": "status", "expected": 404, "state": "failure"},
        {"matcher": "pathAny", "argument": "A[].B", "expected": "x", "state": "retry"}]},
    "Abc": {"operation": "A", "delay": 1, "maxAttempts": 1, "acceptors": []}}}"#;

#[test]
fn names_sort_as_waiter_names_sorts_them() -> Result<(), String> {
    let found = waiters(TWO).ok_or("a version 2 file reads")?;
    assert_eq!(found.names().collect::<Vec<_>>(), ["Abc", "Zed"]);
    Ok(())
}

#[test]
fn each_waiter_reads_its_operation_delay_attempts_and_acceptors() -> Result<(), String> {
    let found = waiters(TWO).ok_or("a version 2 file reads")?;
    let zed = match found.get("Zed") {
        Some(Ok(zed)) => zed,
        other => return Err(format!("{other:?}")),
    };
    assert_eq!(
        (zed.operation.as_str(), zed.delay, zed.max_attempts),
        ("Z", 3, 4)
    );
    let [status, any] = &zed.acceptors[..] else {
        return Err("two acceptors".into());
    };
    assert!(matches!(status.matcher, Matcher::Status));
    assert_eq!(
        (status.state, &status.expected),
        (State::Failure, &Value::Integer(404))
    );
    assert!(matches!(any.matcher, Matcher::PathAny(_)));
    assert_eq!(any.argument.as_deref(), Some("A[].B"));
    Ok(())
}

#[test]
fn a_file_that_is_not_version_2_is_refused() {
    for text in [
        r#"{"version": 1, "waiters": {}}"#,
        r#"{"waiters": {}}"#,
        r#"{"version": "2", "waiters": {}}"#,
        r#"{"version": 2}"#,
    ] {
        assert!(waiters(text).is_none(), "{text}");
    }
}

#[test]
fn an_entry_or_acceptor_the_runner_cannot_run_is_refused() {
    assert!(runs(
        r#"{"matcher": "error", "expected": "Gone", "state": "success"}"#
    ));
    for acceptor in [
        r#"{"matcher": "regex", "expected": "x", "state": "success"}"#,
        r#"{"matcher": "status", "expected": 200, "state": "done"}"#,
        r#"{"matcher": "status", "state": "success"}"#,
        r#"{"matcher": "path", "expected": 1, "state": "success"}"#,
        r#"{"matcher": "path", "argument": 3, "expected": 1, "state": "success"}"#,
    ] {
        assert!(!runs(acceptor), "{acceptor}");
    }
    let entry = |delay: &str| {
        let text = format!(
            r#"{{"version": 2, "waiters": {{"W": {{"operation": "Op", "delay": {delay},
                "maxAttempts": 2, "acceptors": []}}}}}}"#
        );
        waiters(&text).is_some_and(|found| matches!(found.get("W"), Some(Ok(_))))
    };
    assert!(entry("0"));
    for delay in ["-1", "1.5", "\"1\"", "null"] {
        assert!(!entry(delay), "{delay}");
    }
}

/// A `path` expression runs only when it reads the response through the
/// members it names: botocore's response holds `ResponseMetadata`, which
/// the native one does not, so an expression that can see the dict
/// whole, or that member, could differ.
#[test]
fn a_path_that_may_read_the_whole_response_is_refused() {
    for argument in [
        "Table.Status",
        "length(Jobs[?State == 'done']) > `0`",
        "Jobs[].State",
        "Jobs[*].State",
        "contains(Jobs[].State, 'x') && !(Count == `0`)",
        "[A, B]",
        "{a: A}",
        "A | @",
        "sort_by(Jobs, &State)[0].State",
        "A.*",
        "[*].A",
        "[0]",
        "[]",
    ] {
        assert!(runs(&path(argument)), "{argument}");
    }
    for argument in [
        "ResponseMetadata.HTTPStatusCode",
        "\"ResponseMetadata\".RequestId",
        "@",
        "*",
        "length(@)",
        "keys(@)",
        "values(@)[0]",
        "@ | A",
        "[A, @]",
        "not_null(A, @)",
        "A || @",
        "to_string(@)",
        "[",
    ] {
        assert!(!runs(&path(argument)), "{argument}");
    }
}
