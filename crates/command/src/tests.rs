#![expect(
    clippy::panic,
    reason = "unexpected fixture outcomes must fail the test"
)]
use super::*;
use awscli_argparse::chain::Outcome;
use awscli_argparse::tables::{CommandKind, Node, Roots};
use awscli_argparse::{Argument, Options, ParseResult};
use cli_core::cli_error::{Category, CommandFailure, PythonReason};
use std::borrow::Cow;
use std::path::Path;

/// An invocation that writes its bound text, so a test can tell which
/// binding produced it.
#[derive(Debug)]
struct Echo(String);
impl Invocation for Echo {
    fn run(&self, cx: &mut Context<'_>) -> Result<u8, CommandFailure> {
        writeln!(cx.stdout, "{}", self.0).map_err(|_| CommandFailure::new(Category::General))?;
        Ok(0)
    }
}

const THING_ARGUMENTS: &[Argument] = &[Argument {
    required: true,
    ..Argument::new("thing-id")
}];
/// A model source stand-in: one root, `zsvc`, whose operations come in
/// model order with tables built on demand.
#[derive(Debug)]
struct Fake;
impl OperationSource for Fake {
    fn is_root(&self, name: &str) -> bool {
        // A source that also claims an entry's root never shadows it.
        matches!(name, "zsvc" | "s3")
    }
    fn operations(&self, root: &str) -> Option<Cow<'_, [&str]>> {
        self.is_root(root)
            .then(|| vec!["get-thing", "list-things"].into())
    }
    fn arguments(&self, root: &str, operation: &str) -> Option<Cow<'_, [Argument<'_>]>> {
        match (root, operation) {
            ("zsvc", "get-thing") => Some(THING_ARGUMENTS.to_vec().into()),
            ("zsvc", "list-things") => Some(Cow::Borrowed(&[])),
            _ => None,
        }
    }
    fn overrides(
        &self,
        _root: &str,
        _operation: &str,
    ) -> Cow<'_, [awscli_argparse::tables::RequiredOverride<'_>]> {
        Cow::Borrowed(&[])
    }
    fn reproduces_failures(&self, _root: &str, _operation: Option<&str>) -> bool {
        true
    }
}
impl Binder for Fake {
    fn precedes_unpack_failure(&self, _parsed: &ParseResult<'_>) -> bool {
        false
    }
    fn bind(&self, parsed: &ParseResult<'_>) -> Result<Bound, Admission> {
        let echo = match parsed.values.string("thing_id") {
            Some("refused") => return Err(Admission::Python(PythonReason::UnsupportedValue)),
            Some(id) => Echo(id.to_owned()),
            None => Echo("all".into()),
        };
        Ok(Bound {
            invocation: Box::new(echo),
            needs: Needs {
                service: "zsvc".into(),
            },
        })
    }
}

/// An entry that supplies a root, `s3`, a group with the children `ls`
/// and `mb`, and declares none of them.
#[derive(Debug)]
struct Group;
const GROUP_CHILDREN: &[&str] = &["ls", "mb"];
impl Entry for Group {
    fn subcommand(&self, lineage: &[&str], name: &str) -> Option<Node<'_>> {
        let node = |subcommands: Option<&'static [&'static str]>| Node {
            name: Cow::Owned(name.to_owned()),
            kind: CommandKind::Basic,
            arguments: Cow::Borrowed(&[]),
            subcommands: subcommands.map(Cow::Borrowed),
            overrides: Cow::Borrowed(&[]),
        };
        match (lineage, name) {
            ([], "s3") => Some(node(Some(GROUP_CHILDREN))),
            (["s3"], child) if GROUP_CHILDREN.contains(&child) => Some(node(None)),
            _ => None,
        }
    }
    fn spec(&self, _lineage: &[&str]) -> Option<Spec> {
        None
    }
    fn binder(&self) -> &dyn Binder {
        self
    }
}
impl Binder for Group {
    fn precedes_unpack_failure(&self, _parsed: &ParseResult<'_>) -> bool {
        false
    }
    fn bind(&self, _parsed: &ParseResult<'_>) -> Result<Bound, Admission> {
        Err(Admission::Python(PythonReason::UnsupportedSubcommand))
    }
}
const GROUP: &[&dyn Entry] = &[&Group];

fn registry(source: &Fake) -> Registry<'_> {
    Registry::new(Some(source))
        .with_binder(source)
        .with_entries(GROUP)
}

#[test]
fn a_source_operation_resolves_to_its_operation() {
    let source = Fake;
    let registry = registry(&source);
    let Resolution::Command(operation) = registry.resolve(&["zsvc", "get-thing"]) else {
        panic!("a source operation resolves to an operation");
    };
    assert_eq!(operation.lineage, ["zsvc", "get-thing"]);
    assert_eq!(operation.spec, Spec::OPERATION);
}

#[test]
fn group_partial_and_unknown_lineages_resolve_to_nothing() {
    let source = Fake;
    let registry = registry(&source);
    for lineage in [
        &["zsvc"][..],
        &["zsvc", "nosuch"],
        &["zsvc", "get-thing", "deeper"],
        &["s3", "ls"],
        &["s3"],
        &["nosuch"],
        &[],
    ] {
        assert!(
            matches!(registry.resolve(lineage), Resolution::Unknown),
            "{lineage:?}"
        );
    }
}

fn root<'a>(registry: &Registry<'a>, name: &str) -> Node<'a> {
    registry
        .root(name)
        .unwrap_or_else(|| panic!("{name} is a root"))
}

#[test]
fn roots_are_entries_then_the_source() {
    let source = Fake;
    let registry = registry(&source);
    for name in ["s3", "zsvc"] {
        assert!(registry.is_root(name), "{name}");
    }
    assert!(!registry.is_root("ec2"));
    let group = root(&registry, "s3");
    assert_eq!(group.kind, CommandKind::Basic);
    assert_eq!(group.subcommands.as_deref(), Some(GROUP_CHILDREN));
    let service = root(&registry, "zsvc");
    assert_eq!(service.kind, CommandKind::Service);
    let operations = ["get-thing", "list-things"];
    assert_eq!(service.subcommands.as_deref(), Some(&operations[..]));
}

#[test]
fn children_come_from_the_tree_that_owns_the_root() {
    let source = Fake;
    let registry = registry(&source);
    let child = |lineage: &[&str], name: &str| {
        registry
            .subcommand(lineage, name)
            .unwrap_or_else(|| panic!("{lineage:?} has {name}"))
    };
    let operation = child(&["zsvc"], "get-thing");
    assert_eq!(operation.kind, CommandKind::Operation);
    assert_eq!(&*operation.arguments, THING_ARGUMENTS);
    assert!(operation.subcommands.is_none());
    assert_eq!(child(&["s3"], "ls").kind, CommandKind::Basic);
    // The model source also claims `s3`, but derives nothing below it.
    assert!(registry.subcommand(&["s3"], "get-thing").is_none());
    assert!(registry.subcommand(&["zsvc"], "nosuch").is_none());
    assert!(
        registry
            .subcommand(&["zsvc", "get-thing"], "deeper")
            .is_none()
    );
}

#[test]
fn failures_render_natively_only_where_the_registry_binds() {
    let source = Fake;
    let registry = registry(&source);
    for (lineage, native) in [
        (&["zsvc"][..], true),
        (&["zsvc", "get-thing"], true),
        (&["s3"], false),
        (&["s3", "ls"], false),
        (&["nosuch"], false),
    ] {
        assert_eq!(registry.reproduces_failures(lineage), native, "{lineage:?}");
    }
}

fn parse<'a>(registry: &'a Registry<'_>, args: &[&str]) -> ParseResult<'a> {
    let argv: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
    let mut parsed = awscli_argparse::parse(&argv, &Options::default(), &registry.tables());
    let variables = std::collections::HashMap::new();
    let environment = awscli_argparse::unpack::Environment {
        directory: Path::new("."),
        variables: &variables,
        files: &awscli_argparse::unpack::FsParamfiles,
        preferred_encoding: awscli_argparse::unpack::PreferredEncoding::Locale,
    };
    assert!(!awscli_argparse::complete(&mut parsed, &environment));
    parsed
}

fn run(invocation: &dyn Invocation) -> (Result<u8, CommandFailure>, Vec<u8>) {
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let mut cx = Context {
        env: &cli_core::SnapshotEnv::default(),
        shared_files: &awscli_config::ParsedFiles::default(),
        globals: &cli_core::command::Globals::default(),
        directory: Path::new("."),
        stdout: &mut stdout,
        stderr: &mut stderr,
    };
    let status = invocation.run(&mut cx);
    (status, stdout)
}

#[test]
fn a_parsed_lineage_binds_through_its_source() {
    let source = Fake;
    let registry = registry(&source);
    for (args, text) in [
        (&["zsvc", "get-thing", "--thing-id", "t-1"][..], "t-1\n"),
        (&["zsvc", "list-things"], "all\n"),
    ] {
        let parsed = parse(&registry, args);
        assert_eq!(parsed.outcome, Outcome::Parsed, "{args:?}");
        let names: Vec<_> = parsed.lineage.iter().map(|node| &*node.name).collect();
        let bound = match registry.resolve(&names) {
            Resolution::Command(operation) => operation.bind(&parsed),
            other => panic!("{args:?}: {other:?}"),
        };
        let Ok(bound) = bound else {
            panic!("{args:?} binds");
        };
        assert_eq!(bound.needs.service, "zsvc");
        let (status, stdout) = run(bound.invocation.as_ref());
        assert_eq!(status, Ok(0));
        assert_eq!(stdout, text.as_bytes(), "{args:?}");
    }
    let parsed = parse(&registry, &["zsvc", "get-thing", "--thing-id", "refused"]);
    let Resolution::Command(operation) = registry.resolve(&["zsvc", "get-thing"]) else {
        panic!("get-thing resolves");
    };
    assert!(matches!(
        operation.bind(&parsed),
        Err(Admission::Python(PythonReason::UnsupportedValue))
    ));
}

#[test]
fn a_model_operation_formats_its_output() {
    let source = Fake;
    let registry = registry(&source);
    let Resolution::Command(operation) = registry.resolve(&["zsvc", "list-things"]) else {
        panic!("list-things resolves");
    };
    assert_eq!(operation.streams(), StreamPolicy::Formatted);
}

/// A hand-written entry over the fake root: it replaces `zsvc
/// list-things` with a group whose child `deep` it binds, and replaces
/// the [`Group`] entry's `s3 mb`, which it binds too.
#[derive(Debug)]
struct Overlay;
const DEEP: Spec = Spec {
    streams: StreamPolicy::Listing,
    honours: &[Global::Output],
    output: Output::Raw,
    scope: Scope::S3,
};
impl Entry for Overlay {
    fn subcommand(&self, lineage: &[&str], name: &str) -> Option<Node<'_>> {
        let node = |kind, subcommands: Option<&'static [&'static str]>| Node {
            name: Cow::Owned(name.to_owned()),
            kind,
            arguments: Cow::Borrowed(&[]),
            subcommands: subcommands.map(Cow::Borrowed),
            overrides: Cow::Borrowed(&[]),
        };
        match (lineage, name) {
            (["zsvc"], "list-things") => Some(node(CommandKind::Basic, Some(&["deep"]))),
            (["zsvc", "list-things"], "deep") | (["s3"], "mb") => {
                Some(node(CommandKind::Basic, None))
            }
            _ => None,
        }
    }
    fn spec(&self, lineage: &[&str]) -> Option<Spec> {
        matches!(lineage, ["zsvc", "list-things", "deep"] | ["s3", "mb"]).then_some(DEEP)
    }
    fn reproduces_failures(&self, lineage: &[&str]) -> bool {
        lineage.len() == 3
    }
    fn binder(&self) -> &dyn Binder {
        self
    }
}
impl Binder for Overlay {
    fn precedes_unpack_failure(&self, _parsed: &ParseResult<'_>) -> bool {
        false
    }
    fn bind(&self, parsed: &ParseResult<'_>) -> Result<Bound, Admission> {
        let names: Vec<&str> = parsed.lineage.iter().map(|node| &*node.name).collect();
        Ok(Bound {
            invocation: Box::new(Echo(names.join(" "))),
            needs: Needs {
                service: "zsvc".into(),
            },
        })
    }
}

fn overlaid<'s>(source: &'s Fake, entries: &'s [&'s dyn Entry]) -> Registry<'s> {
    registry(source).with_entries(entries)
}

/// An entry adds a lineage at any depth under a model root, which keeps
/// its operations, and its node and its declaration win over the model's
/// and those of the entries after it.
#[test]
fn an_entry_overlays_the_roots_at_any_depth() {
    let (source, overlay) = (Fake, Overlay);
    let entries: [&dyn Entry; 2] = [&overlay, &Group];
    let registry = overlaid(&source, &entries);
    let service = root(&registry, "zsvc");
    assert_eq!(
        service.subcommands.as_deref(),
        Some(&["get-thing", "list-things"][..])
    );
    let child = |lineage: &[&str], name: &str| registry.subcommand(lineage, name).map(|n| n.kind);
    assert_eq!(child(&["zsvc"], "get-thing"), Some(CommandKind::Operation));
    assert_eq!(child(&["zsvc"], "list-things"), Some(CommandKind::Basic));
    assert_eq!(
        child(&["zsvc", "list-things"], "deep"),
        Some(CommandKind::Basic)
    );
    assert_eq!(child(&["s3"], "mb"), Some(CommandKind::Basic));
    assert_eq!(child(&["s3"], "ls"), Some(CommandKind::Basic));
}

/// The entry that supplies a command's node says what it is.
#[test]
fn an_entry_s_lineage_resolves_to_what_it_declares() {
    let (source, overlay) = (Fake, Overlay);
    let entries: [&dyn Entry; 2] = [&overlay, &Group];
    let registry = overlaid(&source, &entries);
    for (lineage, spec) in [
        (&["zsvc", "get-thing"][..], Some(Spec::OPERATION)),
        (&["zsvc", "list-things", "deep"], Some(DEEP)),
        (&["s3", "mb"], Some(DEEP)),
        // The replaced operation is the entry's group, which binds nothing.
        (&["zsvc", "list-things"], None),
        (&["s3", "ls"], None),
    ] {
        let found = match registry.resolve(lineage) {
            Resolution::Command(command) => Some(command.spec),
            Resolution::Unknown => None,
        };
        assert_eq!(found, spec, "{lineage:?}");
    }
    for (lineage, native) in [
        (&["zsvc", "list-things", "deep"][..], true),
        (&["zsvc", "list-things"], false),
        (&["zsvc", "get-thing"], true),
        (&["s3", "mb"], false),
    ] {
        assert_eq!(registry.reproduces_failures(lineage), native, "{lineage:?}");
    }
}

#[test]
fn an_entry_s_command_parses_and_binds_through_its_own_binder() {
    let (source, overlay) = (Fake, Overlay);
    let entries: [&dyn Entry; 2] = [&overlay, &Group];
    let registry = overlaid(&source, &entries);
    for (args, text) in [
        (
            &["zsvc", "list-things", "deep"][..],
            "zsvc list-things deep\n",
        ),
        (&["zsvc", "get-thing", "--thing-id", "t"], "t\n"),
    ] {
        let parsed = parse(&registry, args);
        assert_eq!(parsed.outcome, Outcome::Parsed, "{args:?}");
        let lineage: Vec<&str> = parsed.lineage.iter().map(|node| &*node.name).collect();
        let Resolution::Command(command) = registry.resolve(&lineage) else {
            panic!("{args:?} resolves");
        };
        let Ok(bound) = command.bind(&parsed) else {
            panic!("{args:?} binds");
        };
        assert_eq!(
            run(bound.invocation.as_ref()).1,
            text.as_bytes(),
            "{args:?}"
        );
    }
}

/// A grammar entry supplies its tree's root and nodes, so the model
/// derives nothing below that root, and binds none of them.
#[test]
fn a_grammar_supplies_its_tree_and_binds_nothing() {
    let source = Fake;
    let grammar = Grammar(&awscli_argparse::tables::S3);
    let entries: [&dyn Entry; 1] = [&grammar];
    let registry = Registry::new(Some(&source)).with_entries(&entries);
    assert!(registry.is_root("s3"));
    let children = root(&registry, "s3").subcommands.map(|names| names.len());
    assert_eq!(
        children,
        awscli_argparse::tables::S3.subcommands.map(<[_]>::len)
    );
    assert_eq!(
        registry.subcommand(&["s3"], "ls").map(|node| node.kind),
        Some(CommandKind::Basic)
    );
    assert!(registry.subcommand(&["s3"], "get-thing").is_none());
    for lineage in [&["s3"][..], &["s3", "ls"]] {
        assert!(matches!(registry.resolve(lineage), Resolution::Unknown));
        assert!(!registry.reproduces_failures(lineage));
    }
}
