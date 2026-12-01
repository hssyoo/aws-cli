use super::*;
use std::path::PathBuf;

fn names() -> Vec<String> {
    ["sts", "dynamodb", "location", "s3", "swf"]
        .map(String::from)
        .to_vec()
}

fn found_with(relative: &str, source: &str, table: &str) -> Result<Vec<String>, TaskError> {
    let names = names();
    let exemptions = exemptions(table)?;
    let mut checker = Checker {
        names: &names,
        exemptions: &exemptions,
        used: vec![false; exemptions.len()],
        report: Report::default(),
    };
    checker.file(Path::new(relative), relative, source)?;
    Ok(checker
        .finish(Path::new("table"))?
        .iter()
        .map(|diagnostic| format!("{} {}", diagnostic.line, diagnostic.detail))
        .collect())
}

fn found(relative: &str, source: &str) -> Result<Vec<String>, TaskError> {
    found_with(relative, source, "")
}

/// A planted name is found in a plain, a raw and a byte string, with its
/// line and item, and not in a comment, a character literal or an
/// identifier.
#[test]
fn a_planted_service_name_is_found() -> Result<(), TaskError> {
    let source = concat!(
        "// \"sts\" in a comment is fine\n",
        "fn f() {\n",
        "let quote = '\"';\n",
        "let service = \"dynamodb\";\n",
        "let raw = r#\"sts\"#;\n",
        "let bytes = b\"s3\";\n",
        "let sts = \"not-a-service\";\n",
        "}\n",
    );
    assert_eq!(
        found("crates/client/src/x.rs", source)?,
        [
            "4 names the service \"dynamodb\" in `f`",
            "5 names the service \"sts\" in `f`",
            "6 names the service \"s3\" in `f`"
        ]
    );
    Ok(())
}

/// The evasions of an exact match are found: a dotted key, an event, a
/// module path and a URL; a file extension, a joined word and a lifetime
/// or argument `impl` that would misplace the item are not evasions.
#[test]
fn dotted_and_prefixed_names_are_found() -> Result<(), TaskError> {
    let source = concat!(
        "const A: &str = \"s3.ls\";\n",
        "const B: &str = \"building-command-table.sts\";\n",
        "const C: &str = \"awscli.customizations.dynamodb.register\";\n",
        "fn g(x: &'static str, e: &impl Env) -> &'static str { \"s3://bucket\" }\n",
        "const D: &str = \".swf\";\n",
        "const E: &str = \"location_name\";\n",
        "const F: &str = \"s3-external-1\";\n",
    );
    assert_eq!(
        found("crates/client/src/x.rs", source)?,
        [
            "1 names the service \"s3\" in \"s3.ls\" in `A`",
            "2 names the service \"sts\" in \"building-command-table.sts\" in `B`",
            concat!(
                "3 names the service \"dynamodb\" in ",
                "\"awscli.customizations.dynamodb.register\" in `C`"
            ),
            "4 names the service \"s3\" in \"s3://bucket\" in `g`",
        ]
    );
    Ok(())
}

/// An exemption holds for its own file, literal and item only: the same
/// literal in a new function of the same file fails, and a row that
/// matches nothing fails.
#[test]
fn an_exemption_names_its_file_literal_and_item() -> Result<(), TaskError> {
    let table = "# c\nx.rs\tlocation\tkey\twhy\nx.rs\tsts\tgone\twhy\n";
    let source = "fn key() { \"location\" }\nfn other() { \"location\" }\n";
    assert_eq!(
        found_with("x.rs", source, table)?,
        [
            "2 names the service \"location\" in `other`",
            "0 the exemption of \"sts\" in `gone` of x.rs matches no literal; drop it",
        ]
    );
    assert_eq!(
        found_with("y.rs", source, &table[..table.len() - 19])?.len(),
        3
    );
    Ok(())
}

/// A `*` row covers one constant table, and only a table.
#[test]
fn a_table_row_covers_only_its_table() -> Result<(), TaskError> {
    let table = "x.rs\t*\tRENAMES\twhy\n";
    let source = "const RENAMES: [&str; 2] = [\"s3.a\", \"sts.b\"];\nfn f() { \"s3\" }\n";
    assert_eq!(
        found_with("x.rs", source, table)?,
        ["2 names the service \"s3\" in `f`"]
    );
    for bad in [
        "x.rs\t*\tlower\twhy\n",
        "x.rs\ts3\tf\n",
        "x.rs\ts3\tf\t \n",
        "x.rs s3 f why\n",
    ] {
        assert!(exemptions(bad).is_err(), "{bad:?}");
    }
    Ok(())
}

#[test]
fn the_scope_is_the_generic_code_without_its_tests() {
    for inside in [
        "crates/model/src/shapes.rs",
        "crates/service-errors/src/lib.rs",
        "crates/cli-router/src/lib.rs",
        "crates/cli-router/src/globals.rs",
        "crates/cli-router/src/generic.rs",
        "crates/cli-router/src/effective_config/settings.rs",
        "crates/s3/src/lib.rs",
        "crates/crt/src/http.rs",
        "crates/credentials/src/lib.rs",
        "crates/awscli-argparse/src/unpack.rs",
    ] {
        assert!(in_scope(inside), "{inside}");
    }
    for outside in [
        "crates/customizations/src/lib.rs",
        "crates/cli-router/src/tests.rs",
        "crates/client/src/call/tests.rs",
        "crates/client/src/testing.rs",
        "crates/client/src/testing/fuzz.rs",
        "crates/client/tests/protocol_suite.rs",
    ] {
        assert!(!in_scope(outside), "{outside}");
    }
}

/// Every committed exemption reads and sits in scope.
#[test]
fn every_exemption_is_in_scope() -> Result<(), TaskError> {
    for row in exemptions(EXEMPTIONS)? {
        assert!(in_scope(row.file), "{}", row.file);
        assert!(!row.reason.is_empty());
    }
    assert!(!in_scope(&PathBuf::from("x").to_string_lossy()));
    Ok(())
}
