use super::*;
use std::fs::File;

#[test]
fn cli_suites_hold_an_exclusive_lock_until_the_guard_is_dropped() -> Result<(), TaskError> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_nanos();
    let root =
        std::env::temp_dir().join(format!("awscli-suite-lock-{}-{stamp}", std::process::id()));
    let guard = cli_test_guard(&root)?;
    let observer = File::options()
        .read(true)
        .write(true)
        .open(root.join("target/cli-tests.lock"))?;
    assert!(matches!(
        observer.try_lock(),
        Err(std::fs::TryLockError::WouldBlock)
    ));
    drop(guard);
    observer.try_lock().map_err(io::Error::other)?;
    drop(observer);
    fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn accepts_built_binaries_and_compilers() {
    for path in ["target/release-safe/aws", "clang", "cargo"] {
        assert!(validate(&Command::new(path)).is_ok());
    }
}

#[test]
fn rejects_home_mutation() {
    assert!(validate(Command::new("cargo").env("HOME", "/tmp/fake")).is_err());
    assert!(validate(Command::new("cargo").env_remove("HOME")).is_err());
}

const MISE: &str = "[tools]\ncmake = \"3.25.1\"\npython = \"3.14.6\"\n";

fn missing() -> io::Error {
    io::Error::from(io::ErrorKind::NotFound)
}

#[test]
fn a_missing_pinned_tool_names_itself_its_path_and_asks_about_mise() {
    let message = not_started(
        &Command::new("cmake"),
        &missing(),
        Some("/a:/b".into()),
        MISE,
    );
    assert!(message.starts_with("unable to run cmake: "), "{message}");
    assert!(message.contains("searched PATH=/a:/b"), "{message}");
    assert!(
        message.contains("mise.toml pins cmake 3.25.1: is mise.toml trusted"),
        "{message}"
    );
    let python = not_started(&Command::new("python3"), &missing(), None, MISE);
    assert!(python.contains("PATH is unset"), "{python}");
    assert!(python.contains("mise.toml pins python 3.14.6"), "{python}");
}

/// Cases that must not blame mise or PATH: the hint is only for a bare,
/// pinned name that PATH did not hold.
#[test]
fn the_mise_question_is_only_for_a_pinned_tool_missing_from_path() {
    let path = || Some(OsString::from("/a"));
    // An unpinned tool names the PATH, but not mise.
    let unpinned = not_started(&Command::new("ninja"), &missing(), path(), MISE);
    assert!(unpinned.contains("searched PATH=/a"), "{unpinned}");
    assert!(!unpinned.contains("mise"), "{unpinned}");
    // A name a pin only prefixes is another tool.
    let prefixed = not_started(&Command::new("cmake-gui"), &missing(), path(), MISE);
    assert!(!prefixed.contains("mise"), "{prefixed}");
    // A program with a directory is not looked up on PATH.
    let direct = not_started(&Command::new("/opt/cmake"), &missing(), path(), MISE);
    assert_eq!(direct, format!("unable to run /opt/cmake: {}", missing()));
    // A program that exists but cannot run is not missing.
    let denied = io::Error::from(io::ErrorKind::PermissionDenied);
    let message = not_started(&Command::new("cmake"), &denied, path(), MISE);
    assert_eq!(message, format!("unable to run cmake: {denied}"));
    // A mise.toml that does not parse gives no hint, and no failure.
    let broken = not_started(&Command::new("cmake"), &missing(), path(), "[tools");
    assert!(!broken.contains("mise"), "{broken}");
}

#[test]
fn a_spawn_failure_reports_the_program_and_the_child_path() {
    let mut command = Command::new("awscli-no-such-tool");
    command.env("PATH", "/awscli-nowhere");
    let message = run(&mut command)
        .err()
        .map(|error| error.to_string())
        .unwrap_or_default();
    assert!(
        message.starts_with("unable to run awscli-no-such-tool: "),
        "{message}"
    );
    assert!(
        message.ends_with("; searched PATH=/awscli-nowhere"),
        "{message}"
    );
    // The error keeps its kind, which callers match on.
    let missing = output_unchecked(&mut command);
    assert!(
        matches!(missing, Err(TaskError::Io(error)) if error.kind() == io::ErrorKind::NotFound)
    );
}
