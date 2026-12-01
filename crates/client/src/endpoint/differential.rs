//! The differential between the endpoint rules engine and botocore's
//! `EndpointProvider` (`differential/provider.py`, run in the toolchain's
//! CPython): each case resolves in both, and the results must agree.
//!
//! An endpoint agrees when its url, properties and headers are equal. An
//! `EndpointResolutionError` agrees with a rule's error or an engine error
//! of the same text. Any other exception botocore raises (a `KeyError`, a
//! `TypeError`, ...) agrees only with an evaluation the engine leaves to
//! the Python route, and that only with such an exception.
use super::{ParamValue, evaluate_rules};
use endpoint_rules::{Outcome, Partitions, Program};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};

pub(super) type Error = Box<dyn std::error::Error>;

/// A case's parameters, by name, in the order given.
pub(super) type Case = Vec<(String, ParamValue)>;

/// One rule set and the cases to resolve with it.
pub(super) struct Job {
    pub(super) name: String,
    /// The rule set's file, or the rule set itself.
    pub(super) rules: Value,
    pub(super) cases: Vec<Case>,
}

pub(super) fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../aws-cli")
}

pub(super) fn partitions_path() -> PathBuf {
    repository().join("awscli/botocore/data/partitions.json")
}

fn json_value(value: &ParamValue) -> Value {
    match value {
        ParamValue::String(text) => Value::String(text.clone()),
        ParamValue::Boolean(flag) => Value::Bool(*flag),
        ParamValue::StringArray(items) => items.iter().map(|item| json!(item)).collect(),
    }
}

/// botocore's results for `jobs`: per job, per case.
pub(super) fn botocore(jobs: &[Job]) -> Result<Vec<Vec<Value>>, Error> {
    let prefix = std::env::var_os("AWS_NATIVE_CPYTHON_PREFIX")
        .ok_or("AWS_NATIVE_CPYTHON_PREFIX must name the toolchain CPython")?;
    let script =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("src/endpoint/differential/provider.py");
    let jobs: Vec<Value> = jobs
        .iter()
        .map(|job| {
            let cases = job.cases.iter().map(|case| {
                let params = case.iter().map(|(k, v)| (k.clone(), json_value(v)));
                Value::Object(params.collect())
            });
            json!({"rules": job.rules, "cases": cases.collect::<Vec<_>>()})
        })
        .collect();
    let input = serde_json::to_vec(&json!({"partitions": partitions_path(), "jobs": jobs}))?;
    let mut child = std::process::Command::new(PathBuf::from(prefix).join("bin/python3"))
        .arg("-I")
        .arg(script)
        .arg(repository())
        .env_clear()
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()?;
    let mut stdin = child.stdin.take().ok_or("stdin")?;
    let writer = std::thread::spawn(move || std::io::Write::write_all(&mut stdin, &input));
    let output = child.wait_with_output()?;
    writer.join().map_err(|_| "writer panicked")??;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned().into());
    }
    Ok(serde_json::from_slice(&output.stdout)?)
}

/// The engine's result for `case`, in the oracle's shape.
pub(super) fn native(
    program: Result<&Program, &str>,
    partitions: &Partitions,
    case: &Case,
) -> Value {
    let program = match program {
        Ok(program) => program,
        Err(detail) => return json!({"error": "unsupported", "message": detail}),
    };
    let outcome = evaluate_rules(
        program,
        partitions,
        case.iter().map(|(name, value)| (name.as_str(), value)),
    );
    match outcome {
        Ok(Outcome::Endpoint(endpoint)) => {
            let headers: Map<String, Value> = endpoint
                .headers
                .into_iter()
                .map(|(name, values)| (name, json!(values)))
                .collect();
            json!({"url": endpoint.url, "properties": endpoint.properties, "headers": headers})
        }
        Ok(Outcome::Error(message)) => {
            json!({"error": "EndpointResolutionError", "message": message})
        }
        Err(error) if error.is_unsupported() => {
            json!({"error": "unsupported", "message": error.to_string()})
        }
        Err(error) => json!({"error": "EndpointResolutionError", "message": error.to_string()}),
    }
}

/// Why `native` disagrees with botocore's `python`, if it does.
pub(super) fn disagreement(python: &Value, native: &Value) -> Option<String> {
    let class = |value: &Value| {
        value
            .get("error")
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    let agree = match (class(python).as_deref(), class(native).as_deref()) {
        (None, None) => ["url", "properties", "headers"]
            .iter()
            .all(|&key| python.get(key).is_some() && python.get(key) == native.get(key)),
        (Some("EndpointResolutionError"), Some("EndpointResolutionError")) => {
            python.get("message") == native.get("message")
        }
        (Some("EndpointResolutionError"), _) | (_, Some("EndpointResolutionError")) => false,
        (Some(_), Some("unsupported")) => true,
        _ => false,
    };
    (!agree).then(|| format!("botocore {python}\n    native {native}"))
}

/// The differences over `jobs`, with each job's rule set decoded from its
/// file or value, and how many cases ran. Each case's parameters go in the
/// rule set's order, as botocore's resolver passes them.
pub(super) fn differences(jobs: &mut [Job], source: &str) -> Result<(Vec<String>, usize), Error> {
    let partitions = Partitions::decode(&std::fs::read(partitions_path())?)?;
    let mut programs = Vec::new();
    for job in jobs.iter_mut() {
        let bytes = match &job.rules {
            Value::String(path) => std::fs::read(path)?,
            rules => serde_json::to_vec(rules)?,
        };
        let program = Program::decode(&bytes);
        if let Ok(program) = &program {
            let rank = |name: &str| {
                let at = program.params().iter().position(|p| p.name() == name);
                at.unwrap_or(usize::MAX)
            };
            for case in &mut job.cases {
                case.sort_by_key(|(name, _)| rank(name));
            }
        }
        programs.push(program);
    }
    let expected = botocore(jobs)?;
    if expected.len() != jobs.len() {
        return Err(format!("{} results for {} jobs", expected.len(), jobs.len()).into());
    }
    let mut found = Vec::new();
    let mut every = String::new();
    let mut ran = 0;
    for ((job, results), decoded) in jobs.iter().zip(&expected).zip(&programs) {
        let program = decoded.as_ref().map_err(|e| e.detail());
        if results.len() != job.cases.len() {
            return Err(format!("{}: {} results", job.name, results.len()).into());
        }
        for (index, (case, python)) in job.cases.iter().zip(results).enumerate() {
            ran += 1;
            let native = native(program, &partitions, case);
            every.push_str(&format!(
                "{} #{index} {case:?}\n    botocore {python}\n    native {native}\n",
                job.name
            ));
            if let Some(why) = disagreement(python, &native) {
                found.push(format!("{} #{index} {case:?}\n    {why}", job.name));
            }
        }
    }
    let all = std::env::temp_dir().join(format!("endpoint-provider-differential-{source}-all.txt"));
    std::fs::write(all, every)?;
    Ok((found, ran))
}

#[cfg(test)]
mod tests;
