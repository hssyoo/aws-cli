//! The crate layering rule: the workspace's crates stand in layers, from
//! the leaves (L0) up to the binary (L6), and a crate may depend only on
//! crates in lower layers, plus the few siblings its row names. So the
//! model, the formatter and the command API never pull in the network
//! client, nothing below the commands pulls in a command or the router,
//! and none of the dynamic-client crates reaches the CRT: the binary
//! builds the transport the client sends through. A
//! workspace crate's normal and build dependencies on other workspace
//! crates must appear in its row of [`ALLOWED`], every workspace crate
//! must have a row, and a row names no crate its crate does not depend on,
//! so an allowance outlives no dependency. The table itself is checked:
//! each row carries its layer, a row may name only lower layers, or a
//! sibling in its own layer that [`SIBLINGS`] lists with why, and no row
//! may name an edge [`NEVER`] forbids, whatever the layers allow, nor reach
//! one through other rows unless [`REACHED`] lists it.
//!
//! Dev-dependencies are not checked: a crate's tests may assemble layers
//! above it (the parity test renders `client`'s results with `format`).
//! Which source may name a service is the `service_name` rule's
//! (`services.rs`), not this one.
use super::{Diagnostic, Report, Rule, TaskError, read_source};
use std::path::Path;

/// Each workspace crate, its layer, and the workspace crates it may depend
/// on.
/// Dependencies point down, so a row names only lower layers, plus the
/// siblings it lists. No crate added for the dynamic client may depend on
/// `crt`, `client` included; `command` and `format` never depend on
/// `client`; `credentials` never does; and nothing below the commands may
/// depend on `s3`, `cli-router`, `aws-cli` or `python-fallback`.
const ALLOWED: &[(&str, u8, &[&str])] = &[
    // L0: leaves.
    ("awscli-argparse", 0, &["pytext"]),
    ("awscli-config", 0, &[]),
    // botocore's runtime behaviour both client stacks share: exception
    // texts, standard retry and the User-Agent. It knows no CLI.
    ("botocore-runtime", 0, &[]),
    ("build-support", 0, &[]),
    ("crt-sys", 0, &["build-support"]),
    // The endpoint rules engine: a rule set's decoder and evaluator, and
    // the partitions it reads, over `serde_json` and CPython's text
    // primitives.
    ("endpoint-rules", 0, &["pytext"]),
    // The expat-compatible XML reader: ElementTree's tree and expat's
    // errors, for every XML body either client stack reads.
    ("expat-xml", 0, &[]),
    // HTTP as botocore's session puts it on the wire: the request and
    // response values, a URL's location, and the one transport trait every
    // sender implements, with no network of its own.
    ("http-wire", 0, &[]),
    // The JMESPath engine: a parser and an evaluator over any object
    // model that implements its runtime trait.
    ("jmespath", 0, &[]),
    ("numa", 0, &[]),
    // The process's facts every layer reads: the environment snapshot,
    // SIGINT, randomness, child programs, the proxy environment, worker
    // threads and the binary's versions. It knows no CLI.
    ("process", 0, &["botocore-runtime"]),
    ("pyload", 0, &["sha256"]),
    // CPython's text primitives, one implementation each.
    ("pytext", 0, &[]),
    ("sha256", 0, &[]),
    ("sigv4", 0, &["pytext", "sha256", "timestamp"]),
    ("timestamp", 0, &["pytext"]),
    // L1: credentials, model and crt, over the leaves and the process's
    // facts; none knows the CLI.
    (
        "credentials",
        1,
        &[
            "awscli-config",
            "botocore-runtime",
            "http-wire",
            "process",
            "pytext",
            "timestamp",
        ],
    ),
    (
        "crt",
        1,
        &[
            "botocore-runtime",
            "crt-sys",
            "expat-xml",
            "http-wire",
            "numa",
            "process",
            "pytext",
        ],
    ),
    ("model", 1, &["jmespath", "pyload", "pytext", "timestamp"]),
    // L2: cli-core, client and format. `cli-core` holds the CLI's
    // settings, which name the credential provider they predict. The
    // client knows no CLI and no CRT: it stands on botocore-runtime, is
    // built from a plain `ClientConfig` the CLI resolves its settings into,
    // and sends through the transport its caller gives it.
    (
        "cli-core",
        2,
        &[
            "awscli-argparse",
            "awscli-config",
            "botocore-runtime",
            "credentials",
            "process",
            "pyload",
            "pytext",
        ],
    ),
    ("client", 2, CLIENT),
    ("format", 2, &["model", "process", "pytext", "timestamp"]),
    // L3: the command API, over format and the model, never the client.
    ("command", 3, COMMAND),
    // The CLI's rendering of a call's errors (`errorhandler.py`): over the
    // client's errors, format and the command API's floor, never a command
    // crate.
    ("service-errors", 3, SERVICE_ERRORS),
    // L4: the command crates. `customizations` holds the per-service
    // edits and hooks, over the client and the model; it depends on no
    // command crate. `s3` evaluates its endpoint rules and reads their auth
    // schemes through the client's endpoint module.
    ("s3", 4, S3),
    ("customizations", 4, CUSTOMIZATIONS),
    // The generic service command: admission, binding and the call, over
    // the command API, the client and the CLI's error rendering.
    ("service-command", 4, SERVICE_COMMAND),
    // L5: routing. The binary assembles the registry, and the router
    // resolves a parse against it (its `command` edge); it names no
    // command crate.
    ("cli-router", 5, ROUTER),
    // L6: the binary and the embedded interpreter.
    ("aws-cli", 6, BINARY),
    ("python-fallback", 6, &["build-support", "pyload"]),
    ("xtask", 6, &["build-support"]),
    // Tooling over the derived tables (`derive-tables`, the census), which
    // the product build never compiles.
    ("model-tools", 6, MODEL_TOOLS),
];

/// The same-layer edges a row may name, each with why.
const SIBLINGS: &[(&str, &str, &str)] = &[
    (
        "awscli-argparse",
        "pytext",
        "CPython's text primitives are the leaves' own",
    ),
    (
        "timestamp",
        "pytext",
        "CPython's text primitives are the leaves' own",
    ),
    (
        "endpoint-rules",
        "pytext",
        "CPython's text primitives are the leaves' own",
    ),
    (
        "crt-sys",
        "build-support",
        "the build script's shared support",
    ),
    ("pyload", "sha256", "the payload's digest"),
    (
        "process",
        "botocore-runtime",
        "the proxy routes are botocore's session's",
    ),
    (
        "sigv4",
        "pytext",
        "CPython's text primitives are the leaves' own",
    ),
    ("sigv4", "sha256", "the signature's digest"),
    ("sigv4", "timestamp", "the signing date"),
    (
        "aws-cli",
        "python-fallback",
        "the binary embeds the interpreter",
    ),
];

/// The edges no row may name, whatever the layers allow, each with why.
const NEVER: &[(&str, &str, &str)] = &[
    (
        "client",
        "cli-core",
        "the client knows no CLI: it is built from a plain ClientConfig",
    ),
    (
        "client",
        "awscli-argparse",
        "the client knows no CLI, so not its argument parser",
    ),
    (
        "client",
        "crt",
        "the client sends through the transport its caller gives it",
    ),
    (
        "client",
        "pyload",
        "the client knows no payload: the CLI loads the models it is built from",
    ),
    (
        "command",
        "client",
        "the command API never reaches the network client",
    ),
    (
        "format",
        "client",
        "the formatter never reaches the network client",
    ),
    (
        "credentials",
        "client",
        "credentials never reach the network client",
    ),
    (
        "model",
        "crt",
        "the dynamic-client crates never reach the CRT; the binary builds the transport",
    ),
    (
        "format",
        "crt",
        "the dynamic-client crates never reach the CRT; the binary builds the transport",
    ),
    (
        "command",
        "crt",
        "the dynamic-client crates never reach the CRT; the binary builds the transport",
    ),
    (
        "service-errors",
        "crt",
        "the dynamic-client crates never reach the CRT; the binary builds the transport",
    ),
    (
        "customizations",
        "crt",
        "the dynamic-client crates never reach the CRT; the binary builds the transport",
    ),
    (
        "service-command",
        "crt",
        "the dynamic-client crates never reach the CRT; the binary builds the transport",
    ),
];

/// The [`NEVER`] edges a crate still reaches through other crates, each
/// with the path and why it stays. The list only shrinks: its length is a
/// ratchet (`never-reached` in `xtask/lint/ratchets.txt`), an entry whose
/// edge is no longer reached fails until it is dropped, and an entry names
/// a [`NEVER`] edge, never a direct one.
pub(super) const REACHED: &[(&str, &str, &str)] = &[(
    "client",
    "pyload",
    "through model, whose payload source (`model::payload`) reads the embedded models",
)];

/// What is wrong with `table`'s order: a row naming a crate with no row, a
/// higher layer, an unlisted sibling or a forbidden edge, and a sibling or
/// forbidden edge that is not a same-layer pair or names no crate.
/// An edge list: from, to, why.
type Edges<'a> = &'a [(&'a str, &'a str, &'a str)];

fn order_problems(
    table: &[(&str, u8, &[&str])],
    siblings: Edges<'_>,
    never: Edges<'_>,
) -> Vec<String> {
    let layer = |name: &str| table.iter().find(|row| row.0 == name).map(|row| row.1);
    let mut problems = Vec::new();
    for (name, own, allowed) in table {
        for on in *allowed {
            let listed =
                |list: &[(&str, &str, &str)]| list.iter().any(|row| (row.0, row.1) == (*name, *on));
            match layer(on) {
                None => problems.push(format!("{name}'s row names {on}, which has no row")),
                Some(theirs) if theirs > *own => problems.push(format!(
                    "{name} (L{own}) may not depend on {on} (L{theirs}): edges point down"
                )),
                Some(theirs) if theirs == *own && !listed(siblings) => problems.push(format!(
                    "{name} and {on} share L{own}; list the edge in SIBLINGS with why"
                )),
                _ => {}
            }
            if listed(never) {
                problems.push(format!("{name} may never depend on {on}"));
            }
        }
    }
    for (name, on, _) in siblings {
        if layer(name).is_none() || layer(name) != layer(on) {
            problems.push(format!(
                "the sibling edge {name} -> {on} is not within one layer"
            ));
        }
    }
    problems
}

/// What is wrong with `table`'s closure: a [`NEVER`] edge one crate
/// reaches through others, which `reached` does not list, and a `reached`
/// entry that is no [`NEVER`] edge or that the table no longer reaches.
/// Every normal and build dependency appears in its crate's row and every
/// row's entry is a dependency ([`check_package`]), so the table's closure
/// is the workspace's.
fn transitive_problems(
    table: &[(&str, u8, &'static [&str])],
    never: Edges<'_>,
    reached: Edges<'_>,
) -> Vec<String> {
    let mut problems = Vec::new();
    for (from, to, _) in never {
        let Some(path) = path_between(table, from, to) else {
            continue;
        };
        let listed = reached.iter().any(|row| (row.0, row.1) == (*from, *to));
        if path.len() > 2 && !listed {
            problems.push(format!(
                "{from} may never depend on {to}, which it reaches through {}",
                path.join(" -> ")
            ));
        }
    }
    for (from, to, _) in reached {
        let forbidden = never.iter().any(|row| (row.0, row.1) == (*from, *to));
        match path_between(table, from, to) {
            _ if !forbidden => problems.push(format!(
                "REACHED lists {from} -> {to}, which is no NEVER edge"
            )),
            Some(path) if path.len() > 2 => {}
            Some(_) => problems.push(format!(
                "REACHED lists {from} -> {to}, a direct edge it cannot excuse"
            )),
            None => problems.push(format!(
                "{from} no longer reaches {to}; drop the entry from REACHED and lower \
                 never-reached in xtask/lint/ratchets.txt"
            )),
        }
    }
    problems
}

/// The shortest chain of rows from `from` to `to`, both ends included, or
/// `None` when `to` is out of reach.
fn path_between<'a>(
    table: &[(&'a str, u8, &'a [&'a str])],
    from: &'a str,
    to: &str,
) -> Option<Vec<&'a str>> {
    // Each crate seen, with the crate whose row first named it.
    let mut parents: Vec<(&'a str, &'a str)> = vec![(from, from)];
    let mut queue = std::collections::VecDeque::from([from]);
    while let Some(name) = queue.pop_front() {
        let row = table.iter().find(|row| row.0 == name);
        for &on in row.map_or(&[][..], |row| row.2) {
            if parents.iter().any(|(seen, _)| *seen == on) {
                continue;
            }
            parents.push((on, name));
            if on == to {
                let mut path = vec![on];
                let mut at = name;
                while at != from {
                    path.push(at);
                    at = parents.iter().find(|(seen, _)| *seen == at)?.1;
                }
                path.push(from);
                path.reverse();
                return Some(path);
            }
            queue.push_back(on);
        }
    }
    None
}

const CLIENT: &[&str] = &[
    "botocore-runtime",
    "credentials",
    "endpoint-rules",
    "expat-xml",
    "http-wire",
    "jmespath",
    "model",
    "pytext",
    "sigv4",
    "timestamp",
];
const COMMAND: &[&str] = &[
    "awscli-argparse",
    "awscli-config",
    "cli-core",
    "format",
    "model",
    "pyload",
];
const CUSTOMIZATIONS: &[&str] = &["client", "model"];
const MODEL_TOOLS: &[&str] = &[
    "awscli-argparse",
    "cli-core",
    "client",
    "command",
    "customizations",
    "pyload",
    "service-command",
];
const SERVICE_ERRORS: &[&str] = &["cli-core", "client", "format", "model"];
const SERVICE_COMMAND: &[&str] = &[
    "awscli-argparse",
    "awscli-config",
    "botocore-runtime",
    "cli-core",
    "client",
    "command",
    "credentials",
    "format",
    "jmespath",
    "model",
    "pytext",
    "service-errors",
    "timestamp",
];
const S3: &[&str] = &[
    "awscli-argparse",
    "awscli-config",
    "botocore-runtime",
    "cli-core",
    "client",
    "command",
    "credentials",
    "crt",
    "endpoint-rules",
    "model",
    "numa",
    "pyload",
    "pytext",
    "timestamp",
];
const ROUTER: &[&str] = &[
    "awscli-argparse",
    "awscli-config",
    "botocore-runtime",
    "cli-core",
    "command",
    "credentials",
];
const BINARY: &[&str] = &[
    "awscli-argparse",
    "awscli-config",
    "build-support",
    "cli-core",
    "cli-router",
    "command",
    "crt",
    "crt-sys",
    "customizations",
    "http-wire",
    "pyload",
    "python-fallback",
    "s3",
    "service-command",
];

/// The layering diagnostics for `cargo metadata`'s workspace `packages`.
pub(super) fn check(metadata: &serde_json::Value) -> Result<Vec<Diagnostic>, TaskError> {
    let mut report = Report::default();
    let problems = order_problems(ALLOWED, SIBLINGS, NEVER);
    for problem in problems
        .into_iter()
        .chain(transitive_problems(ALLOWED, NEVER, REACHED))
    {
        report.add(
            Path::new("xtask/src/lint/layers.rs"),
            0,
            Rule::Layering,
            problem,
        )?;
    }
    for package in metadata["packages"].as_array().into_iter().flatten() {
        check_package(package, &mut report)?;
    }
    Ok(report.diagnostics)
}

/// One package's diagnostics: a missing row, each workspace dependency its
/// row does not allow, and each allowance it does not use.
fn check_package(package: &serde_json::Value, report: &mut Report) -> Result<(), TaskError> {
    let name = package["name"].as_str().unwrap_or_default();
    let manifest = Path::new(package["manifest_path"].as_str().unwrap_or_default());
    let Some((_, _, allowed)) = ALLOWED.iter().find(|(crate_name, ..)| *crate_name == name) else {
        let detail = format!("crate {name} has no row in the layer table");
        return report.add(manifest, 0, Rule::Layering, detail);
    };
    let mut used = Vec::new();
    for dependency in package["dependencies"].as_array().into_iter().flatten() {
        let on = dependency["name"].as_str().unwrap_or_default();
        if dependency["kind"].as_str() == Some("dev") || !dependency["path"].is_string() {
            continue;
        }
        used.push(on);
        if !allowed.contains(&on) {
            let key = dependency["rename"].as_str().unwrap_or(on);
            let line = declared_line(manifest, key)?;
            let detail = format!(
                "{name} may not depend on {on}: a crate depends only on lower layers \
                 (leaves; credentials, crt, model; cli-core, client, format; the command \
                 API; the commands; routing; the binary), as `ALLOWED` in \
                 xtask/src/lint/layers.rs lists them"
            );
            report.add(manifest, line, Rule::Layering, detail)?;
        }
    }
    for on in allowed.iter().filter(|on| !used.contains(on)) {
        let detail = format!(
            "the layer table lets {name} depend on {on}, which it does not; drop {on} \
             from its row in xtask/src/lint/layers.rs"
        );
        report.add(manifest, 0, Rule::Layering, detail)?;
    }
    Ok(())
}

/// The line declaring dependency `key` in `manifest`, or zero when the
/// manifest cannot be read or does not spell it as `key = …`.
fn declared_line(manifest: &Path, key: &str) -> Result<usize, TaskError> {
    if !manifest.is_file() {
        return Ok(0);
    }
    let text = read_source(manifest)?;
    let declares = |line: &str| {
        line.strip_prefix(key)
            .is_some_and(|rest| rest.trim_start().starts_with(['=', '.']))
    };
    Ok(text.lines().position(declares).map_or(0, |index| index + 1))
}

#[cfg(test)]
mod tests;
