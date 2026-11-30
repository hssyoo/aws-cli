use super::*;
use serde_json::json;
use std::fs;

/// `cargo metadata`'s shape for one package and its path dependencies.
fn package(
    name: &str,
    manifest: &Path,
    dependencies: &[(&str, Option<&str>)],
) -> serde_json::Value {
    let dependencies: Vec<_> = dependencies
        .iter()
        .map(|(on, kind)| json!({"name": on, "kind": kind, "rename": null, "path": "/crates"}))
        .collect();
    json!({"name": name, "manifest_path": manifest, "dependencies": dependencies})
}

/// `name`'s row; a crate without one allows nothing.
fn row(name: &str) -> &'static [&'static str] {
    let found = ALLOWED.iter().find(|(crate_name, ..)| *crate_name == name);
    assert!(found.is_some(), "{name} has no row");
    found.map_or(&[], |(_, _, allowed)| *allowed)
}

#[test]
fn a_planted_upward_dependency_fails_on_its_manifest_line() -> Result<(), TaskError> {
    let directory = std::env::temp_dir().join(format!("awscli-layers-{}", std::process::id()));
    fs::create_dir_all(&directory)?;
    let manifest = directory.join("Cargo.toml");
    let text = "[package]\nname = \"timestamp\"\n\n[dependencies]\npytext.workspace = true\n\
                client = { path = \"../client\" }\n";
    fs::write(&manifest, text)?;
    let metadata = json!({"packages": [
        package("timestamp", &manifest, &[("pytext", None), ("client", None)]),
        package("pytext", &manifest, &[("timestamp", Some("dev"))]),
    ]});
    let diagnostics = check(&metadata);
    fs::remove_dir_all(&directory)?;
    let diagnostics = diagnostics?;
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert_eq!(
        (diagnostics[0].line, diagnostics[0].rule),
        (6, Rule::Layering)
    );
    assert_eq!(
        diagnostics[0].detail,
        "timestamp may not depend on client: a crate depends only on lower layers (leaves; \
         credentials, crt, model; cli-core, client, format; the command API; the commands; \
         routing; the binary), as `ALLOWED` in xtask/src/lint/layers.rs lists them"
    );
    Ok(())
}

/// An allowance its crate no longer uses fails, as a dev-dependency does
/// not use it.
#[test]
fn an_allowance_without_its_dependency_fails() -> Result<(), TaskError> {
    let manifest = Path::new("/absent/Cargo.toml");
    let metadata = json!({"packages": [
        package(
            "sigv4",
            manifest,
            &[("pytext", None), ("sha256", None), ("timestamp", Some("dev"))],
        ),
    ]});
    let details: Vec<String> = check(&metadata)?
        .into_iter()
        .map(|diagnostic| diagnostic.detail)
        .collect();
    assert_eq!(
        details,
        [
            "the layer table lets sigv4 depend on timestamp, which it does not; drop timestamp \
          from its row in xtask/src/lint/layers.rs"
        ]
    );
    Ok(())
}

#[test]
fn a_crate_without_a_row_fails() -> Result<(), TaskError> {
    let manifest = Path::new("/absent/Cargo.toml");
    let metadata = json!({"packages": [package("new-crate", manifest, &[])]});
    let diagnostics = check(&metadata)?;
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(
        diagnostics[0].detail,
        "crate new-crate has no row in the layer table"
    );
    Ok(())
}

#[test]
fn registry_dependencies_are_not_layered() -> Result<(), TaskError> {
    let manifest = Path::new("/absent/Cargo.toml");
    let metadata = json!({"packages": [{
        "name": "pytext",
        "manifest_path": manifest,
        "dependencies": [{"name": "serde_json", "kind": null, "rename": null}],
    }]});
    assert!(check(&metadata)?.is_empty());
    Ok(())
}

/// The table keeps the rules the layering exists for: nothing below the
/// commands depends on `s3`, the router, the binary or the fallback; none
/// of the dynamic-client crates depends on `crt`; `command`,
/// `format` and `credentials` never depend on `client`; and neither
/// `customizations` nor `service-errors` depends on a command crate.
#[test]
fn the_table_keeps_the_dependency_rules() {
    let above = ["s3", "cli-router", "aws-cli", "python-fallback"];
    for name in ["model", "client", "format", "command"] {
        assert!(row(name).iter().all(|on| !above.contains(on)), "{name}");
    }
    let added = [
        "model",
        "client",
        "format",
        "command",
        "timestamp",
        "credentials",
    ];
    for name in added {
        assert!(!row(name).contains(&"crt"), "{name}");
    }
    for name in ["command", "format", "credentials"] {
        assert!(!row(name).contains(&"client"), "{name}");
    }
    assert!(!row("customizations").contains(&"s3"));
    assert!(!row("service-errors").contains(&"s3") && !row("service-errors").contains(&"command"));
}

/// Every crate a row allows has a row of its own.
#[test]
fn every_allowed_crate_has_a_row() {
    for (name, _, allowed) in ALLOWED {
        for on in *allowed {
            assert!(
                ALLOWED.iter().any(|(crate_name, ..)| crate_name == on),
                "{name}: {on}"
            );
        }
    }
}

/// The committed table's order holds, and each evasion of it fails: an
/// upward edge, a same-layer edge not listed as a sibling, a forbidden edge
/// the layers allow (the doc's `command` never reaches `client`), and an
/// edge to a crate with no row.
#[test]
fn the_table_orders_its_edges_down() {
    assert_eq!(
        order_problems(ALLOWED, SIBLINGS, NEVER),
        Vec::<String>::new()
    );
    let planted: [(&str, u8, &[&str]); 5] = [
        ("client", 2, &[]),
        ("command", 3, &["client"]),
        ("model", 1, &["command", "format"]),
        ("format", 1, &["absent"]),
        ("cli-core", 1, &[]),
    ];
    let siblings = [("format", "cli-core", "x"), ("client", "model", "x")];
    let never = [("command", "client", "x")];
    assert_eq!(
        order_problems(&planted, &siblings, &never),
        [
            "command may never depend on client",
            "model (L1) may not depend on command (L3): edges point down",
            "model and format share L1; list the edge in SIBLINGS with why",
            "format's row names absent, which has no row",
            "the sibling edge client -> model is not within one layer",
        ]
    );
}

/// The committed table reaches no forbidden edge but the ones `REACHED`
/// lists, and the client reaches neither the CLI, its parser nor the CRT
/// by any path.
#[test]
fn the_table_reaches_no_forbidden_edge() {
    assert_eq!(
        transitive_problems(ALLOWED, NEVER, REACHED),
        Vec::<String>::new()
    );
    for on in ["cli-core", "awscli-argparse", "crt"] {
        assert_eq!(path_between(ALLOWED, "client", on), None, "{on}");
    }
    assert_eq!(
        path_between(ALLOWED, "client", "pyload"),
        Some(vec!["client", "model", "pyload"])
    );
}

/// Each evasion of the transitive rule fails: a forbidden edge reached
/// through one crate or through several, a listed edge that excuses only
/// itself, a stale entry, an entry that is no forbidden edge, an entry for
/// a direct edge, and a table with a cycle, which still ends.
#[test]
fn a_forbidden_edge_reached_through_other_crates_fails() {
    let table: [(&str, u8, &'static [&str]); 7] = [
        ("client", 2, &["credentials", "model"]),
        ("credentials", 1, &["process", "cli-core"]),
        ("cli-core", 1, &["parser"]),
        ("model", 1, &["payload"]),
        ("process", 0, &["parser"]),
        ("payload", 0, &["model"]),
        ("parser", 0, &[]),
    ];
    let never = [
        ("client", "cli-core", "x"),
        ("client", "parser", "x"),
        ("client", "payload", "x"),
        ("model", "payload", "x"),
    ];
    assert_eq!(
        transitive_problems(&table, &never, &[]),
        [
            "client may never depend on cli-core, which it reaches through client -> \
             credentials -> cli-core",
            "client may never depend on parser, which it reaches through client -> \
             credentials -> process -> parser",
            "client may never depend on payload, which it reaches through client -> model -> \
             payload",
        ]
    );
    let reached = [
        ("client", "payload", "listed"),
        ("client", "process", "not forbidden"),
        ("model", "payload", "direct"),
    ];
    let mut stale = never;
    stale[0] = ("client", "absent", "x");
    let reached_stale = [("client", "absent", "gone")];
    assert_eq!(
        transitive_problems(&table, &never, &reached),
        [
            "client may never depend on cli-core, which it reaches through client -> \
             credentials -> cli-core",
            "client may never depend on parser, which it reaches through client -> \
             credentials -> process -> parser",
            "REACHED lists client -> process, which is no NEVER edge",
            "REACHED lists model -> payload, a direct edge it cannot excuse",
        ]
    );
    assert_eq!(
        transitive_problems(&table, &stale, &reached_stale),
        [
            "client may never depend on parser, which it reaches through client -> \
             credentials -> process -> parser",
            "client may never depend on payload, which it reaches through client -> model -> \
             payload",
            "client no longer reaches absent; drop the entry from REACHED and lower \
             never-reached in xtask/lint/ratchets.txt",
        ]
    );
}
