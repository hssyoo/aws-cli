use super::*;

#[test]
fn patterns_match_as_the_prefix_trie_does() {
    for (pattern, event, matched) in [
        ("session-initialized", "session-initialized", true),
        (
            "building-argument-table",
            "building-argument-table.sts.get-caller-identity",
            true,
        ),
        (
            "building-argument-table.*",
            "building-argument-table.sts.get-caller-identity",
            true,
        ),
        (
            "building-argument-table.ec2.*",
            "building-argument-table.ec2.run-instances",
            true,
        ),
        (
            "building-argument-table.ec2.*",
            "building-argument-table.sts.get-caller-identity",
            false,
        ),
        ("doc-examples.*.*", "doc-examples.sts", false),
        ("after-call.s3", "after-call.s3.PutObject", true),
        ("after-call.s3", "after-call.s3-control.PutObject", false),
        (
            "calling-command.dynamodb.*",
            "calling-command.dynamodb",
            false,
        ),
    ] {
        assert_eq!(
            pattern_matches(pattern, event),
            matched,
            "{pattern} ~ {event}"
        );
    }
}

const DOCUMENT: &str = r#"{
  "plugin_registry": [
    ["session-initialized", [["awscli.paramfile", "register_init_uri_param_handler"]]],
    ["calling-command.zsvc.*", [["awscli.customizations.z", "fix"]]]
  ],
  "main_command_table_ops": [["rename", "old", "new"], ["add", "hand", "awscli.m", "C"]],
  "builtin_handlers": [["before-call.zsvc.Op", "botocore.handlers.h", "first"]],
  "client_handlers": {
    "generic": [
      ["request-created.{service_id}", "botocore.signers.RequestSigner.handler", "default"]
    ],
    "services": [["zsvc", [["before-parameter-build", "botocore.discovery.block", "default"]]]]
  },
  "command_table_edits": [
    [["awscli.r", "remove"], [
      ["building-command-table.zsvc", "awscli.r._remove", [["del", "gone"], ["del", "absent"]]],
      ["building-command-table.zunlisted", "awscli.r._remove", [["del", "op"]]]
    ]],
    [["awscli.w", "add"], [
      ["building-command-table.zother", "awscli.w._add", [["set", "wizard"]]],
      ["building-command-table.zsvc", "awscli.w._add", [["set", "wizard"]]]
    ]],
    [["awscli.n", "rename"], [
      ["building-command-table.zsvc", "awscli.n._rename", [["op", "new-op", "op"], ["del", "op"]]]
    ]]
  ]
}"#;

fn subject(service: &'static str, packed: bool) -> Subject<'static> {
    Subject {
        service,
        endpoint_prefix: service,
        service_id: service,
        command: service,
        operation: "Op",
        cli_operation: "op",
        arguments: &["thing"],
        packed,
    }
}

#[test]
fn the_entry_reads_as_the_generator_writes_it() -> Result<(), PatternError> {
    let patterns = Patterns::parse(DOCUMENT.as_bytes())?;
    assert_eq!(patterns.registry.len(), 2);
    assert_eq!(
        patterns.table_ops,
        [
            TableOp::Rename {
                from: "old".into(),
                to: "new".into()
            },
            TableOp::Add {
                name: "hand".into(),
                module: "awscli.m".into(),
                class: "C".into()
            },
        ]
    );
    assert_eq!(patterns.builtins[0].section, Section::First);
    assert_eq!(patterns.client.generic.len(), 1);
    assert_eq!(&*patterns.client.services[0].0, "zsvc");
    for broken in [&b"{}"[..], b"[]", br#"{"plugin_registry": 1}"#, b"not json"] {
        assert!(Patterns::parse(broken).is_err(), "{broken:?}");
    }
    Ok(())
}

/// Every awscli entry and botocore handler that touches `subject`, by name.
fn touching(patterns: &Patterns, subject: &Subject<'_>) -> BTreeSet<String> {
    patterns
        .matches(subject)
        .into_iter()
        .map(|found| found.name)
        .collect()
}

/// A root's table edits are its listed editors' handlers on its own event,
/// in the registry's order; an editor's handler on a root it is not listed
/// under is never initialized for it, so it edits nothing there.
#[test]
fn table_edits_follow_the_editors_listed_under_the_root_s_event() -> Result<(), PatternError> {
    let mut document: Json =
        serde_json::from_str(DOCUMENT).map_err(|error| PatternError::Json(error.to_string()))?;
    document["plugin_registry"] = serde_json::json!([
        [
            "building-command-table.zsvc",
            [
                ["awscli.r", "remove"],
                ["awscli.w", "add"],
                ["awscli.n", "rename"]
            ]
        ],
        ["building-command-table.zother", [["awscli.w", "add"]]]
    ]);
    let patterns = Patterns::parse(document.to_string().as_bytes())?;
    let set = |name: &str| TableEdit::Set(name.into());
    let delete = |name: &str| TableEdit::Delete(name.into());
    let edits = |command| -> Vec<TableEdit> {
        patterns.table_edits(command).into_iter().cloned().collect()
    };
    let operation = TableEdit::Operation {
        name: "new-op".into(),
        operation: "op".into(),
    };
    assert_eq!(
        edits("zsvc"),
        [
            delete("gone"),
            delete("absent"),
            set("wizard"),
            operation,
            delete("op")
        ]
    );
    assert_eq!(edits("zother"), [set("wizard")]);
    assert_eq!(edits("zunlisted"), []);
    assert_eq!(edits("nosuch"), []);
    for broken in [
        serde_json::json!([["a", "f"], []]),
        serde_json::json!([[["a", "f"], [["e", "h", [["move", "x"]]]]]]),
        serde_json::json!([[["a", "f"], [["e", "h", [["op", "x"]]]]]]),
        serde_json::json!([[["a", "f"], [["e", "h", [["op", "x", 1]]]]]]),
        Json::Null,
    ] {
        document["command_table_edits"] = broken.clone();
        let bytes = document.to_string();
        assert!(Patterns::parse(bytes.as_bytes()).is_err(), "{broken}");
    }
    Ok(())
}

#[test]
fn a_subject_meets_its_service_s_entries_and_the_session_s() -> Result<(), PatternError> {
    let patterns = Patterns::parse(DOCUMENT.as_bytes())?;
    let touched = touching(&patterns, &subject("zsvc", true));
    let expected = [
        "awscli.customizations.z.fix",
        "awscli.paramfile.register_init_uri_param_handler",
        "botocore.discovery.block",
        "botocore.handlers.h",
        "botocore.signers.RequestSigner.handler",
    ];
    assert_eq!(
        touched.iter().map(String::as_str).collect::<Vec<_>>(),
        expected
    );
    let other = touching(&patterns, &subject("other", true));
    assert_eq!(other.len(), 2);
    Ok(())
}

/// A client's generic rows name its own service where the pack wrote
/// `{service_id}`; its service's rows apply only to the model the pack
/// observed, so a user model of the same name meets the generic rows alone.
#[test]
fn client_rows_follow_the_service_and_the_observed_model() -> Result<(), PatternError> {
    let patterns = Patterns::parse(DOCUMENT.as_bytes())?;
    let rows = |subject: &Subject<'_>| {
        let handlers = patterns.client_handlers(subject, &subject.client_events());
        handlers.into_iter().collect::<Vec<_>>()
    };
    let generic = ["botocore.signers.RequestSigner.handler"];
    assert_eq!(rows(&subject("other", true)), generic);
    assert_eq!(rows(&subject("zsvc", false)), generic);
    assert_eq!(
        rows(&subject("zsvc", true)),
        [
            "botocore.discovery.block",
            "botocore.signers.RequestSigner.handler"
        ]
    );
    assert!(!pattern_matches(
        &patterns.client.generic[0].pattern,
        "request-created.zsvc.Op"
    ));
    Ok(())
}

/// A waiter's events: the session's and the service's, `wait`'s as a
/// `BasicCommand`, then the waiter's as the operation's under `wait`;
/// `load-cli-arg` names the waiter, `process-cli-arg` the operation.
#[test]
fn a_waiter_s_events_are_wait_s_then_its_own() {
    let subject = subject("zsvc", true);
    assert_eq!(
        subject.lineage_events(&["zsvc", "wait", "ready"]),
        [
            "building-top-level-params",
            "building-command-table.main",
            "top-level-args-parsed",
            "session-initialized",
            "building-command-table.zsvc",
            "building-command-table.zsvc_wait",
            "building-arg-table.zsvc_wait",
            "before-building-argument-table-parser.zsvc.wait",
            "building-command-table.zsvc_wait_ready",
            "before-building-argument-table-parser.wait.ready",
            "building-argument-table.wait.ready",
            "operation-args-parsed.wait.ready",
            "load-cli-arg.zsvc.ready.thing",
            "process-cli-arg.zsvc.op",
            "calling-command.wait.ready",
        ]
    );
    assert_eq!(
        subject.cli_events(),
        subject.lineage_events(&["zsvc", "op"])
    );
}

#[test]
fn help_s_events_are_never_emitted() {
    let subject = subject("zsvc", true);
    let events = subject.cli_events();
    assert!(events.iter().all(|event| !event.starts_with("doc-")));
    assert!(events.contains(&"load-cli-arg.zsvc.op.thing".to_owned()));
    assert!(events.contains(&"building-command-table.zsvc_op".to_owned()));
    let client = subject.client_events();
    assert!(client.contains(&"after-call.zsvc.Op".to_owned()));
    assert!(client.iter().all(|event| !event.starts_with("getattr.")));
}

/// Each match names the pattern it matched by and where it came from, so
/// coverage can be judged per pattern: a registry entry matched by two
/// patterns is two matches.
#[test]
fn matches_carry_their_pattern_and_origin() -> Result<(), PatternError> {
    let patterns = Patterns::parse(DOCUMENT.as_bytes())?;
    let matches = patterns.matches(&subject("zsvc", true));
    let found: Vec<(MatchKind, &str, &str)> = matches
        .iter()
        .map(|found| (found.kind, &*found.pattern, &*found.name))
        .collect();
    assert_eq!(
        found,
        [
            (
                MatchKind::Registry,
                "session-initialized",
                "awscli.paramfile.register_init_uri_param_handler"
            ),
            (
                MatchKind::Registry,
                "calling-command.zsvc.*",
                "awscli.customizations.z.fix"
            ),
            (
                MatchKind::Builtin,
                "before-call.zsvc.Op",
                "botocore.handlers.h"
            ),
            (
                MatchKind::Client,
                "request-created.zsvc",
                "botocore.signers.RequestSigner.handler"
            ),
            (
                MatchKind::Client,
                "before-parameter-build",
                "botocore.discovery.block"
            ),
        ]
    );
    Ok(())
}

/// The event names of the registry's patterns that no native invocation
/// emits, each with why.
const NEVER_EMITTED: [(&str, &str); 5] = [
    (
        "doc-description",
        "help runs under Python, whatever the patterns say",
    ),
    (
        "doc-examples",
        "help runs under Python, whatever the patterns say",
    ),
    (
        "doc-option",
        "help runs under Python, whatever the patterns say",
    ),
    (
        "doc-output",
        "help runs under Python, whatever the patterns say",
    ),
    (
        "doc-title",
        "help runs under Python, whatever the patterns say",
    ),
];

/// The keys of `PLUGIN_REGISTRY` in `source`, each a line `    '<pattern>': [`
/// at the dict's top level; any other top-level line but a closing one
/// fails, so a key the scan cannot read is never skipped.
fn registry_patterns(source: &str) -> Result<Vec<String>, String> {
    let body = source
        .split_once("\nPLUGIN_REGISTRY = {\n")
        .and_then(|(_, rest)| rest.split_once("\n}\n"))
        .map_or("", |(body, _)| body);
    let mut patterns = Vec::new();
    for line in body.lines() {
        let Some(top) = line
            .strip_prefix("    ")
            .filter(|top| !top.starts_with(' '))
        else {
            continue;
        };
        if top.starts_with(['#', ']']) {
            continue;
        }
        let key = top
            .strip_prefix('\'')
            .and_then(|rest| rest.strip_suffix("': ["))
            .filter(|key| !key.contains(['\'', '"']));
        patterns.push(
            key.ok_or(format!("unread registry line {line:?}"))?
                .to_owned(),
        );
    }
    Ok(patterns)
}

/// A subject whose names are the pattern's parts, so that each event the
/// native route emits with that arity can meet it: the command and the
/// operation (or a subcommand table's `command_operation`), then an
/// argument. The route's lineages are an operation's and a waiter's, whose
/// `wait` is a `BasicCommand` between the root and it.
fn emits_a_match(pattern: &str) -> bool {
    let parts: Vec<&str> = pattern
        .split('.')
        .map(|part| part.replace('*', "x"))
        .map(leak)
        .collect();
    let part = |index: usize| parts.get(index).copied().unwrap_or("x");
    let (command, operation) = match part(1).split_once('_') {
        Some((command, operation)) if parts.len() == 2 => (command, operation),
        _ => (part(1), part(2)),
    };
    let subject = Subject {
        service: command,
        endpoint_prefix: command,
        service_id: command,
        command,
        operation,
        cli_operation: operation,
        arguments: &[],
        packed: true,
    };
    let argument = [part(3)];
    let subject = Subject {
        arguments: &argument,
        ..subject
    };
    let events = (subject.lineage_events(&[command, operation]).into_iter())
        .chain(subject.lineage_events(&[command, operation, "x"]))
        .chain(subject.client_events());
    events
        .into_iter()
        .any(|event| pattern_matches(pattern, &event))
}

fn leak(text: String) -> &'static str {
    Box::leak(text.into_boxed_str())
}

/// Every pattern of the Python CLI's handler registry is one an event the
/// native route emits can match, or its event is listed as never emitted:
/// an event upstream adds or renames then fails here, where it would
/// otherwise stop matching and its handlers silently not run natively.
#[test]
fn every_registry_pattern_is_emitted_or_listed() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../aws-cli/awscli/handlers_registry.py");
    let patterns = registry_patterns(&std::fs::read_to_string(path)?)?;
    assert!(patterns.len() >= 200, "{} patterns read", patterns.len());
    let mut listed_used = BTreeSet::new();
    for pattern in &patterns {
        let name = pattern.split('.').next().unwrap_or_default();
        if let Some((listed, _)) = NEVER_EMITTED.iter().find(|(listed, _)| *listed == name) {
            assert!(!emits_a_match(pattern), "{pattern} is emitted but listed");
            listed_used.insert(*listed);
            continue;
        }
        assert!(emits_a_match(pattern), "no native event matches {pattern}");
    }
    assert_eq!(
        listed_used.len(),
        NEVER_EMITTED.len(),
        "a stale never-emitted row"
    );
    Ok(())
}

/// The completeness check's own evasions: a pattern on an event the route
/// does not emit, one of the wrong arity, a renamed event, a key the scan
/// cannot read, and a registry it cannot find all fail.
#[test]
fn the_registry_check_fails_closed() {
    for pattern in [
        "building-waiter-table.ec2",
        "after-call.ecs.CreateThing.extra",
        "calling-command.s3.cp.extra.more",
        "process-cli-args.s3.cp",
        "doc-title",
        "building-arg-table.ec2.wait",
        "building-arg-table.ec2_wait.extra",
    ] {
        assert!(!emits_a_match(pattern), "{pattern}");
    }
    for pattern in [
        "building-command-table.s3_sync",
        "building-argument-table.ec2.*",
        "after-call.ecs.CreateExpressGatewayService",
        "load-cli-arg.lambda.create-function.code",
        "session-initialized",
        "building-arg-table.ec2_wait",
        "building-command-table.ec2_wait_instance-running",
        "before-building-argument-table-parser.wait.instance-running",
    ] {
        assert!(emits_a_match(pattern), "{pattern}");
    }
    let source = "x\nPLUGIN_REGISTRY = {\n    'a.b': [\n        ('m', 'f')\n    ],\n}\n";
    assert_eq!(registry_patterns(source), Ok(vec!["a.b".to_owned()]));
    assert_eq!(registry_patterns("no registry"), Ok(Vec::new()));
    for unread in ["    \"a.b\": [", "    'a' 'b': [", "    PATTERN: ["] {
        let source = format!("PLUGIN_REGISTRY = {{\n{unread}\n}}\n");
        assert!(
            registry_patterns(&format!("\n{source}")).is_err(),
            "{unread}"
        );
    }
}
