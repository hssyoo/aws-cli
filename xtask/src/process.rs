//! Checked child process execution.

use crate::TaskError;
use crate::file_lock::FileLock;
use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::process::{Child, Command, Output};

/// Serialize CLI suites whose Python oracle contends for CRT's auto-selection lock.
pub fn cli_test_guard(root: &Path) -> Result<FileLock, TaskError> {
    let directory = root.join("target");
    fs::create_dir_all(&directory)?;
    let path = directory.join("cli-tests.lock");
    match FileLock::try_lock(&path) {
        Ok(lock) => Ok(lock),
        Err(std::fs::TryLockError::WouldBlock) => {
            writeln!(io::stderr(), "waiting for the other local CLI test suite")?;
            Ok(FileLock::lock(&path)?)
        }
        Err(std::fs::TryLockError::Error(error)) => Err(error.into()),
    }
}

/// Starts a checked child whose nonzero outcome or cancellation the caller owns.
pub fn spawn(command: &mut Command) -> Result<Child, TaskError> {
    validate(command)?;
    let child = command.spawn();
    started(command, child)
}

pub fn run(command: &mut Command) -> Result<(), TaskError> {
    validate(command)?;
    let status = command.status();
    let status = started(command, status)?;
    if !status.success() {
        return Err(TaskError::Message(format!(
            "command {:?} failed with {status}",
            command.get_program()
        )));
    }
    Ok(())
}

pub fn output(command: &mut Command) -> Result<Output, TaskError> {
    validate(command)?;
    let output = command.output();
    let output = started(command, output)?;
    if !output.status.success() {
        return Err(TaskError::Message(format!(
            "command {:?} failed: {}",
            command.get_program(),
            String::from_utf8_lossy(&output.stderr)
        )));
    }
    Ok(output)
}

/// `command`'s output whatever its exit status, which the caller judges;
/// only a failure to start it is an error.
pub fn output_unchecked(command: &mut Command) -> Result<Output, TaskError> {
    validate(command)?;
    let output = command.output();
    started(command, output)
}

/// `result`, or why `command` could not start: the program, and when it was
/// looked up on PATH and not found, the PATH searched, and for a tool
/// mise.toml pins, whether mise activated it.
fn started<T>(command: &Command, result: io::Result<T>) -> Result<T, TaskError> {
    result.map_err(|error| {
        let pins = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(|root| fs::read_to_string(root.join("mise.toml")).ok())
            .unwrap_or_default();
        // The kind stays, so a caller can still tell a missing program.
        let message = not_started(command, &error, search_path(command), &pins);
        TaskError::Io(io::Error::new(error.kind(), message))
    })
}

/// The PATH the child's program is looked up on: the child's own, when the
/// command sets one, else this process's.
fn search_path(command: &Command) -> Option<OsString> {
    for (name, value) in command.get_envs() {
        if name == "PATH" {
            return value.map(OsString::from);
        }
    }
    std::env::var_os("PATH")
}

/// The message for `command` failing to start with `error`, given the PATH
/// it was looked up on and the text of mise.toml.
pub fn not_started(
    command: &Command,
    error: &io::Error,
    path: Option<OsString>,
    mise: &str,
) -> String {
    let program = Path::new(command.get_program());
    let mut message = format!("unable to run {}: {error}", program.display());
    // A program with a directory is run as named; only a bare name is
    // looked up on PATH.
    let bare = program.components().count() == 1;
    if error.kind() != io::ErrorKind::NotFound || !bare {
        return message;
    }
    match path {
        Some(path) => message.push_str(&format!("; searched PATH={}", path.to_string_lossy())),
        None => message.push_str("; PATH is unset"),
    }
    let name = program.to_string_lossy();
    if let Some((tool, version)) = pinned(mise, &name) {
        message.push_str(&format!(
            ". mise.toml pins {tool} {version}: is mise.toml trusted (`mise trust`), \
             so mise puts its tools on PATH?"
        ));
    }
    message
}

/// The tool mise.toml's `[tools]` pins that `program` runs, and its
/// version: the tool itself, or a versioned name of it (`python3`,
/// `python3.14`).
fn pinned(mise: &str, program: &str) -> Option<(String, String)> {
    let document: toml::Value = toml::from_str(mise).ok()?;
    let tools = document.get("tools")?.as_table()?;
    tools.iter().find_map(|(tool, version)| {
        let rest = program.strip_prefix(tool.as_str())?;
        let versioned = rest.chars().all(|c| c.is_ascii_digit() || c == '.');
        let version = version
            .as_str()
            .map_or_else(|| version.to_string(), str::to_owned);
        versioned.then(|| (tool.clone(), version))
    })
}

fn validate(command: &Command) -> Result<(), TaskError> {
    for (name, value) in command.get_envs() {
        if name == "HOME" {
            return Err(TaskError::Message(format!(
                "child commands must preserve HOME (requested {value:?})"
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
