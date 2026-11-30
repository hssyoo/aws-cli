use super::*;

#[test]
fn oracle_receives_explicit_binaries_sources_and_ledger() {
    let command = oracle_command(
        Path::new("/workspace"),
        Path::new("/rust/argparse-tool"),
        Path::new("/rust/capture/aws"),
        Path::new("/pinned/aws-cli"),
        Path::new("/tables.json"),
        Path::new("/results"),
    );
    // Compared as paths, which a Windows join spells with `\`.
    let arguments: Vec<_> = command.get_args().map(Path::new).collect();
    assert_eq!(
        arguments,
        [
            "-B",
            "/workspace/tests/argparse/parse_oracle.py",
            "--capture-binary",
            "/rust/capture/aws",
            "--native-parser",
            "/rust/argparse-tool",
            "--aws-cli-source",
            "/pinned/aws-cli",
            "--native-tables",
            "/tables.json",
            "--ledger",
            "/results/divergences.jsonl",
        ]
        .map(Path::new)
    );
    assert_eq!(command.get_envs().count(), 0);
}

#[test]
fn table_check_provisions_its_own_venv() {
    let root = Path::new("/workspace");
    let command = table_check_command(
        root,
        Path::new("/pinned/aws-cli"),
        Path::new("/tables.json"),
    );
    let arguments: Vec<_> = command.get_args().map(PathBuf::from).collect();
    assert_eq!(
        arguments,
        [
            PathBuf::from("-B"),
            root.join("tests/argparse/argtables.py"),
            PathBuf::from("--aws-cli-source"),
            PathBuf::from("/pinned/aws-cli"),
            PathBuf::from("--cache-dir"),
            root.join("target/argtables"),
            PathBuf::from("--native-tables"),
            PathBuf::from("/tables.json"),
        ]
    );
    assert_eq!(command.get_current_dir(), Some(root));
    assert_eq!(command.get_envs().count(), 0);
}

#[test]
fn options_reject_missing_values_and_invalid_fuzz_counts() {
    for args in [
        vec!["--capture-binary"],
        vec!["--aws-binary", "target/aws"],
        vec!["--fuzz", "0"],
        vec!["--fuzz", "-1"],
        vec!["--seed", "invalid"],
        vec!["--other", "value"],
    ] {
        assert!(options(&args.into_iter().map(str::to_owned).collect::<Vec<_>>()).is_err());
    }
}

#[test]
fn parser_runner_preserves_forwarded_arguments_and_baseline_mode_defaults() -> Result<(), TaskError>
{
    let options = options(&["--", "--seed", "42", "--fuzz", "7"].map(str::to_owned))?;
    let mut command = Command::new("python3");
    configure_mode(&mut command, "fuzz-argparse", &options)?;
    assert_eq!(
        command.get_args().collect::<Vec<_>>(),
        ["--fuzz", "3000", "--seed", "42", "--fuzz", "7"]
    );
    let mut command = Command::new("python3");
    configure_mode(&mut command, "check-argparse", &options)?;
    assert_eq!(
        command.get_args().collect::<Vec<_>>(),
        ["--seed", "42", "--fuzz", "7"]
    );
    let mut command = Command::new("python3");
    configure_mode(&mut command, "check-argparse", &Options::default())?;
    assert_eq!(command.get_args().collect::<Vec<_>>(), ["--check"]);
    Ok(())
}

#[test]
fn check_failures_combine_so_drift_does_not_hide_the_replay() {
    let failed = |message: &str| Err(deps::error(message));
    let combined = |results| combine(results).map_err(|error| error.to_string());
    assert_eq!(combined([Ok(()), Ok(())]), Ok(()));
    assert_eq!(
        combined([
            failed("argument table drift: command \"python3\" failed with exit status: 1"),
            failed("corpus replay: command \"python3\" failed with exit status: 1"),
        ]),
        Err(
            "argument table drift: command \"python3\" failed with exit status: 1\n\
             corpus replay: command \"python3\" failed with exit status: 1"
                .to_owned()
        )
    );
    assert_eq!(
        combined([Ok(()), failed("corpus replay: diverged")]),
        Err("corpus replay: diverged".to_owned())
    );
    let drift = combine([Err(TaskError::Io(io::Error::other("drift"))), Ok(())]);
    assert!(matches!(drift, Err(TaskError::Io(error)) if error.to_string() == "drift"));
}

#[test]
fn model_tools_build_for_the_shipped_target_and_are_found_under_it() {
    let root = Path::new("/workspace");
    let command = derived::build_command(root, "eligibility");
    assert_eq!(command.get_program(), "cargo");
    assert_eq!(
        command.get_args().collect::<Vec<_>>(),
        [
            "build",
            "--locked",
            "--target",
            deps::TARGET,
            "--package",
            "model-tools",
            "--bin",
            "eligibility",
        ]
    );
    assert_eq!(command.get_current_dir(), Some(root));
    assert_eq!(command.get_envs().count(), 0);
    assert_eq!(
        derived::built_bin(Path::new("/cargo-target"), "derive-tables"),
        Path::new("/cargo-target")
            .join(deps::TARGET)
            .join("debug/derive-tables")
            .with_extension(std::env::consts::EXE_EXTENSION)
    );
}

#[test]
fn the_default_derived_set_names_each_root_once_and_every_command_adder() {
    let mut names: Vec<&str> = derived::DEFAULT_COMMANDS.concat();
    let count = names.len();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), count);
    // The corpus generator's list of the command adders' roots.
    let generator = include_str!("../../../tests/diff/gen_corpus.py");
    let listed = generator
        .split_once("ADDERS: Final = [")
        .and_then(|(_, rest)| rest.split_once(']'))
        .map_or("", |(listed, _)| listed);
    let adders: Vec<&str> = listed
        .split(',')
        .map(|name| name.trim().trim_matches('"'))
        .filter(|name| !name.is_empty())
        .collect();
    assert_eq!(adders.len(), 24);
    assert!(
        adders
            .iter()
            .all(|adder| names.binary_search(adder).is_ok())
    );
}

/// `--all` checks the roots a dump lists, and refuses a dump that lists
/// none, is no JSON, or holds a root that is no string, rather than
/// checking nothing.
#[test]
fn every_root_is_the_dump_s_roots_and_an_empty_list_fails() {
    let found = derived::roots(br#"{"roots": ["sts", "zjson"], "services": {}}"#);
    assert_eq!(found.ok(), Some(vec!["sts".to_owned(), "zjson".to_owned()]));
    for broken in [
        &br#"{"roots": [], "services": {}}"#[..],
        br#"{"services": {}}"#,
        br#"{"roots": ["sts", 1]}"#,
        b"not json",
    ] {
        assert!(derived::roots(broken).is_err(), "{broken:?}");
    }
}

/// `--all` stands alone: a list naming it among others is refused before
/// anything is built.
#[test]
fn all_names_no_other_command() {
    let mixed = ["sts".to_owned(), derived::ALL.to_owned()];
    let refused = derived::check(Path::new("/nonexistent"), &mixed);
    assert!(
        matches!(&refused, Err(TaskError::Message(text)) if text.contains("names no other")),
        "{refused:?}"
    );
}
