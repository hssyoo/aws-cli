#![expect(
    clippy::panic,
    reason = "unexpected fixture outcomes must fail the test"
)]
use super::*;
use ::command::{Registry, Resolution};
use awscli_argparse::Options;
use awscli_argparse::tables::CommandKind;
use std::cell::Cell;
use std::path::Path;

fn registry<'a>(entries: &'a [&'a dyn Entry]) -> Registry<'a> {
    Registry::new(None).with_entries(entries)
}

/// The entry supplies the `s3` root and every child its table holds, and
/// declares the five commands it binds and the root.
#[test]
fn the_entry_supplies_the_s3_root_and_declares_what_it_binds() {
    let s3 = S3Commands::new(Host::detached());
    let entries: [&dyn Entry; 1] = [&s3];
    let registry = registry(&entries);
    assert!(registry.is_root("s3"));
    assert!(!registry.is_root("s3api"));
    let root = registry.tables().roots.root("s3");
    let children = root.and_then(|node| node.subcommands.map(|names| names.to_vec()));
    let pinned = tables::S3
        .subcommands
        .map(|children| children.iter().map(|child| child.name).collect::<Vec<_>>());
    assert_eq!(children, pinned);
    for (lineage, spec) in [
        (&["s3"][..], Some(GROUP)),
        (&["s3", "ls"], Some(LISTING)),
        (&["s3", "cp"], Some(TRANSFER)),
        (&["s3", "mv"], Some(TRANSFER)),
        (&["s3", "rm"], Some(TRANSFER)),
        (&["s3", "sync"], Some(TRANSFER)),
        (&["s3", "mb"], None),
        (&["s3", "presign"], None),
    ] {
        let resolved = match registry.resolve(lineage) {
            Resolution::Command(command) => Some(command.spec),
            Resolution::Unknown => None,
        };
        assert_eq!(resolved, spec, "{lineage:?}");
        assert_eq!(
            registry.reproduces_failures(lineage),
            spec.is_some(),
            "{lineage:?}"
        );
    }
    let mb = registry.tables().roots.subcommand(&["s3"], "mb");
    assert_eq!(mb.map(|node| node.kind), Some(CommandKind::Basic));
    assert!(
        registry
            .tables()
            .roots
            .subcommand(&["s3"], "nosuch")
            .is_none()
    );
}

/// The listing honors the output globals and the transfers do not; none
/// of them formats a response.
#[test]
fn the_specs_declare_what_each_command_honors() {
    assert!(LISTING.honours(Global::Output) && LISTING.honours(Global::Pagination));
    assert!(!TRANSFER.honours(Global::Output) && TRANSFER.honours(Global::Presentation));
    assert!(GROUP.honours.is_empty());
    for spec in [GROUP, LISTING, TRANSFER] {
        assert_eq!(spec.output, Output::Raw);
        assert!(!spec.honours(Global::Query) && !spec.honours(Global::ReadTimeout));
    }
}

fn parsed<'r>(registry: &'r Registry<'_>, args: &[&str]) -> ParseResult<'r> {
    let argv: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
    let mut parsed = awscli_argparse::parse(&argv, &Options::default(), &registry.tables());
    let variables = std::collections::HashMap::new();
    let environment = awscli_argparse::unpack::Environment {
        directory: Path::new("."),
        variables: &variables,
        files: &awscli_argparse::unpack::FsParamfiles,
        preferred_encoding: awscli_argparse::unpack::PreferredEncoding::Locale,
    };
    assert!(
        !awscli_argparse::complete(&mut parsed, &environment),
        "{args:?}"
    );
    parsed
}

fn bound(s3: &S3Commands, args: &[&str]) -> Result<Bound, Admission> {
    let entries: [&dyn Entry; 1] = [s3];
    let registry = registry(&entries);
    s3.bind(&parsed(&registry, args))
}

/// The binder refuses a supplied option its handler does not bind, and
/// what the handler's admission refuses, by the router's reasons.
#[test]
fn the_binder_names_why_python_runs_a_command() {
    let s3 = S3Commands::new(Host::detached());
    let refused = |args: &[&str]| match bound(&s3, args) {
        Ok(_) => None,
        Err(Admission::Python(reason)) => Some(reason),
    };
    assert_eq!(refused(&["s3", "ls", "s3://bucket"]), None);
    assert_eq!(
        refused(&["s3", "ls", "s3://bucket", "--page-size", "0"]),
        Some(PythonReason::UnsupportedValue)
    );
    assert_eq!(
        refused(&["s3", "cp", "a", "b"]),
        Some(PythonReason::UnsupportedOperand)
    );
    let Ok(Bound { invocation, needs }) = bound(&s3, &["s3", "rm", "s3://bucket/key"]) else {
        panic!("rm binds");
    };
    assert_eq!(needs.service, "s3");
    let invocation: &dyn std::any::Any = invocation.as_ref();
    let rm = invocation.downcast_ref::<S3Invocation>();
    assert!(matches!(rm.map(S3Invocation::args), Some(Args::Rm(_))));
    assert!(rm.and_then(S3Invocation::client).is_none());
}

/// An option the handler binds is native whatever its value; any other is
/// Python's.
#[test]
fn the_binder_defers_the_options_its_handler_does_not_bind() {
    let s3 = S3Commands::new(Host::detached());
    let entries: [&dyn Entry; 1] = [&s3];
    let registry = registry(&entries);
    let ls = parsed(&registry, &["s3", "ls"]);
    assert!(!s3.defers_option(&ls, "page_size"));
    assert!(s3.defers_option(&ls, "metadata"));
}

fn stage<'a>(
    env: &'a SnapshotEnv,
    files: &'a awscli_config::ParsedFiles,
    globals: &'a cli_core::command::Globals,
) -> ClientStage<'a> {
    ClientStage {
        env,
        files,
        globals,
        directory: Path::new("."),
        embedded_trust: true,
        service: "s3",
        command: "s3",
    }
}

/// A transfer takes the CRT process lock once its session started, and is
/// Python's when another process holds it and its persona is automatic;
/// a listing, which builds no CRT client, takes nothing.
#[test]
fn a_transfer_takes_the_crt_process_lock_once_its_session_started() {
    let acquisitions = Rc::new(Cell::new(0_usize));
    let counted = Rc::clone(&acquisitions);
    let s3 = S3Commands::new(Host {
        acquire_process_lock: Rc::new(move || {
            counted.set(counted.get() + 1);
            false
        }),
        ..Host::detached()
    });
    let (env, files) = (
        SnapshotEnv::default(),
        awscli_config::ParsedFiles::default(),
    );
    let globals = cli_core::command::Globals::default();
    for (args, refused) in [
        (&["s3", "ls"][..], None),
        (
            &["s3", "cp", "a", "s3://bucket/key"],
            Some(PythonReason::CrtClientRunning),
        ),
    ] {
        let Ok(Bound { mut invocation, .. }) = bound(&s3, args) else {
            panic!("{args:?} binds");
        };
        assert!(invocation.client(&stage(&env, &files, &globals)).is_ok());
        let before = acquisitions.get();
        assert_eq!(invocation.session_started().err(), refused, "{args:?}");
        assert_eq!(acquisitions.get() - before, usize::from(refused.is_some()));
    }
}

/// An invocation whose client stage did not run fails the command rather
/// than running without a record.
#[test]
fn a_command_without_its_client_s_record_fails() {
    let s3 = S3Commands::new(Host::detached());
    let Ok(Bound { invocation, .. }) = bound(&s3, &["s3", "ls"]) else {
        panic!("ls binds");
    };
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let failed = invocation.run(&mut Context {
        env: &SnapshotEnv::default(),
        shared_files: &awscli_config::ParsedFiles::default(),
        globals: &cli_core::command::Globals::default(),
        directory: Path::new("."),
        stdout: &mut stdout,
        stderr: &mut stderr,
    });
    assert!(failed.is_err());
    assert!(stdout.is_empty() && stderr.is_empty());
}

/// The client stage's refusal of `args` under the default profile's `s3`
/// block holding `block`.
fn client_refusal(block: &str, args: &[&str]) -> Option<PythonReason> {
    let s3 = S3Commands::new(Host::detached());
    let env = SnapshotEnv::default();
    let globals = cli_core::command::Globals::default();
    let text = format!("[default]\ns3 =\n  {block}\n");
    let files = awscli_config::ParsedFiles::parse(awscli_config::Inputs {
        config: Some(awscli_config::Contents {
            source: "config",
            bytes: text.as_bytes(),
        }),
        ..Default::default()
    });
    let Ok(Bound { mut invocation, .. }) = bound(&s3, args) else {
        panic!("{args:?} binds");
    };
    invocation.client(&stage(&env, &files, &globals)).err()
}

const DOWNLOADS: [&[&str]; 3] = [
    &["s3", "cp", "s3://bucket/key", "a"],
    &["s3", "sync", "s3://bucket/p", "a"],
    &["s3", "mv", "s3://bucket/key", "a"],
];

/// Upstream ignores the `s3` keys only native reads, so a download key
/// whose value native refuses, alone or beside another, is Python's before
/// any request; an upload, a removal or a listing never reads it.
#[test]
fn a_download_key_native_refuses_is_python_s() {
    let others: [&[&str]; 3] = [
        &["s3", "cp", "a", "s3://bucket/key"],
        &["s3", "rm", "s3://bucket/key"],
        &["s3", "ls"],
    ];
    for block in [
        "download_writer = other",
        "download_writer_copy = other",
        "download_writer_prefault = yes",
        "download_writer_numa = other",
        "download_writer_node = bad",
        "download_numa_pool = other",
        "io_workers = 0",
        "download_writer = crt\n  io_workers = 2",
    ] {
        for args in DOWNLOADS {
            let refused = client_refusal(block, args);
            assert_eq!(
                refused,
                Some(PythonReason::TransferSetting),
                "{block} {args:?}"
            );
        }
        for args in others {
            assert_eq!(client_refusal(block, args), None, "{block} {args:?}");
        }
    }
}

/// `max_in_flight` is read by every transfer and removal, not a listing;
/// valid values stay native.
#[test]
fn an_in_flight_limit_native_refuses_is_python_s_and_valid_keys_stay_native() {
    let readers: [&[&str]; 3] = [
        DOWNLOADS[0],
        &["s3", "cp", "a", "s3://bucket/key"],
        &["s3", "rm", "s3://bucket/key"],
    ];
    for args in readers {
        let refused = client_refusal("max_in_flight = 0", args);
        assert_eq!(refused, Some(PythonReason::TransferSetting), "{args:?}");
        assert_eq!(client_refusal("max_in_flight = 8", args), None, "{args:?}");
    }
    assert_eq!(client_refusal("max_in_flight = 0", &["s3", "ls"]), None);
    for block in [
        "download_writer = pwrite",
        "io_workers = 4",
        "download_numa_pool = disabled",
    ] {
        assert_eq!(client_refusal(block, DOWNLOADS[0]), None, "{block}");
    }
}
