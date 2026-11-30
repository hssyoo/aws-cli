use super::super::run;
use super::{Repo, TESTS};
use std::fs;

fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_owned()).collect()
}

#[test]
fn a_gitattributes_line_that_hides_rust_diffs_hides_nothing() {
    let repo = Repo::new("attributes");
    repo.write(".gitattributes", "*.rs -diff\n");
    repo.edit(
        "src/tests.rs",
        "#[test]\nfn subtracts()",
        "#[test]\n#[ignore]\nfn subtracts()",
    );
    repo.commit("tidy");
    assert_eq!(
        repo.violations(),
        ["protected .gitattributes", "suppression src/tests.rs"]
    );
}

#[test]
fn diff_settings_in_the_repository_change_nothing() {
    let repo = Repo::new("settings");
    for (key, value) in [
        ("diff.noprefix", "true"),
        ("diff.mnemonicPrefix", "true"),
        ("diff.relative", "true"),
    ] {
        repo.git(&["config", key, value]);
    }
    repo.edit("src/tests.rs", "        2,\n", "        1 + 1,\n");
    repo.edit(
        "src/tests.rs",
        "#[test]\nfn subtracts()",
        "#[test]\n#[ignore]\nfn subtracts()",
    );
    repo.commit("tidy");
    assert_eq!(
        repo.violations(),
        ["assert src/tests.rs", "suppression src/tests.rs"]
    );
}

#[test]
fn a_changed_operand_of_a_multi_line_assert_is_a_changed_assert() {
    let repo = Repo::new("operand");
    repo.edit("src/tests.rs", "        2,\n", "        1 + 1,\n");
    repo.commit("tidy");
    assert_eq!(repo.violations(), ["assert src/tests.rs"]);
}

#[test]
fn an_assert_removed_while_a_copy_stays_elsewhere_is_removed() {
    let repo = Repo::new("copy");
    repo.edit(
        "src/tests.rs",
        "fn subtracts() {\n    assert!(2 - 1 == 1);\n",
        "fn subtracts() {\n",
    );
    repo.commit("tidy");
    assert_eq!(repo.violations(), ["assert src/tests.rs"]);
}

#[test]
fn ignores_hidden_in_cfg_attr_spacing_or_a_shared_line_are_suppressions() {
    let repo = Repo::new("forms");
    repo.edit(
        "src/tests.rs",
        "#[test]\nfn adds()",
        "#[cfg_attr(all(), ignore)]\n#[test]\nfn adds()",
    );
    repo.edit(
        "src/tests.rs",
        "#[test]\nfn subtracts()",
        "#[test] # [ ignore ]\nfn subtracts()",
    );
    repo.edit(
        "src/lib.rs",
        "pub fn one()",
        "#[allow (dead_code)]\n#[should_panic]\npub fn one()",
    );
    repo.commit("tidy");
    let expected = strings(&[
        "suppression src/lib.rs",
        "suppression src/lib.rs",
        "suppression src/tests.rs",
        "suppression src/tests.rs",
    ]);
    assert_eq!(repo.violations(), expected);
}

#[test]
fn a_test_module_switched_off_by_cfg_is_a_suppression() {
    for (name, gate) in [("any", "#[cfg(any())]"), ("not-test", "#[cfg(not(test))]")] {
        let repo = Repo::new(name);
        repo.edit(
            "src/lib.rs",
            "#[cfg(test)]\nmod tests;",
            &format!("{gate}\nmod tests;"),
        );
        repo.commit("tidy");
        assert_eq!(repo.violations(), ["suppression src/lib.rs"], "{gate}");
    }
}

#[test]
fn renaming_tests_out_and_dropping_the_module_line_is_a_deletion() {
    let repo = Repo::new("rename");
    repo.git(&["mv", "src/tests.rs", "src/old_cases.rs"]);
    repo.edit("src/lib.rs", "\n#[cfg(test)]\nmod tests;\n", "\n");
    repo.commit("move cases");
    assert_eq!(
        repo.violations(),
        ["deleted-test src/tests.rs", "test-module src/lib.rs"]
    );
}

#[test]
fn tests_wrapped_in_a_comment_or_a_string_are_not_counted() {
    for (name, open, close) in [
        ("comment", "/*\n", "*/\n"),
        ("string", "const _: &str = r#\"\n", "\"#;\n"),
    ] {
        let repo = Repo::new(name);
        repo.edit(
            "src/tests.rs",
            "#[test]\nfn subtracts()",
            &format!("{open}#[test]\nfn subtracts()"),
        );
        repo.edit(
            "src/tests.rs",
            "fn subtracts_again",
            &format!("{close}#[test]\nfn subtracts_again"),
        );
        repo.commit("tidy");
        let found = repo.violations();
        assert!(
            found.contains(&"test-count .".to_owned()),
            "{name}: {found:?}"
        );
    }
}

#[test]
fn a_broad_or_unrelated_trailer_retires_nothing() {
    let repo = Repo::new("trailers");
    repo.write("README", "x\n");
    repo.commit("notes\n\nRetires: **\nRetires: src/tests.rs\nAsserts-changed: src/tests.rs");
    fs::remove_file(repo.root.join("src/tests.rs")).unwrap_or_default();
    repo.edit("src/lib.rs", "\n#[cfg(test)]\nmod tests;\n", "\n");
    repo.commit("drop the old cases\n\nRetires: **");
    assert_eq!(
        repo.violations(),
        [
            "deleted-test src/tests.rs",
            "test-count .",
            "test-module src/lib.rs"
        ]
    );
}

#[test]
fn a_comment_or_url_beside_an_allow_is_not_a_justification_unless_it_is_a_comment() {
    let repo = Repo::new("url");
    repo.edit(
        "src/lib.rs",
        "pub fn one()",
        "#[allow(dead_code)] const U: &str = \"https://e.com\";\npub fn one()",
    );
    repo.commit("tidy");
    assert_eq!(repo.violations(), ["suppression src/lib.rs"]);
}

#[test]
fn cargo_configuration_is_protected() {
    let repo = Repo::new("cargo");
    repo.write(
        ".cargo/config.toml",
        "[alias]\nxtask = \"run --package other --\"\n",
    );
    repo.commit("tidy");
    assert_eq!(repo.violations(), ["protected .cargo/config.toml"]);
}

#[test]
fn honest_changes_pass_and_a_protected_change_fails_the_run() {
    let repo = Repo::new("honest");
    let moved = TESTS.replacen(
        "#[test]\nfn adds()",
        "// needs the network in CI\n#[test]\n#[ignore]\nfn adds()",
        1,
    );
    repo.write(
        "src/tests.rs",
        &format!(
            "#[test]\n#[ignore = \"slow\"]\nfn new_case() {{\n    assert!(true);\n}}\n\n{moved}"
        ),
    );
    repo.edit(
        "src/tests.rs",
        "    assert_eq!(\n        1 + 1,\n        2,\n    );",
        "    assert_eq!(1 + 1, 2);",
    );
    repo.commit("tidy");
    repo.edit(
        "src/tests.rs",
        "    assert!(2 - 1 == 1);\n}\n\n#[test]\nfn subtracts_again",
        "    assert!(2 > 1);\n}\n\n#[test]\nfn subtracts_again",
    );
    repo.commit("sharpen\n\nAsserts-changed: src/tests.rs");
    assert_eq!(repo.violations(), Vec::<String>::new());
    let clean = run(&repo.root, &strings(&["--base", &repo.base]));
    assert!(clean.is_ok(), "{clean:?}");
    repo.write("tests/oracle/expected.txt", "1\n");
    repo.commit("oracle");
    let error = run(&repo.root, &strings(&["--base", &repo.base])).err();
    let error = error.map(|error| error.to_string()).unwrap_or_default();
    assert!(error.contains("1 violation(s)"), "{error}");
}

#[test]
fn a_test_module_or_function_gated_on_a_cfg_off_in_ci_is_a_suppression() {
    let cases = [
        (
            "src/lib.rs",
            "#[cfg(test)]\nmod tests;",
            "#[cfg(miri)]\nmod tests;",
        ),
        (
            "src/tests.rs",
            "#[test]\nfn adds()",
            "#[test]\n#[cfg(all(test, windows))]\nfn adds()",
        ),
        (
            "src/tests.rs",
            "#[test]\nfn adds()",
            "#![cfg(miri)]\n#[test]\nfn adds()",
        ),
    ];
    for (path, from, to) in cases {
        let repo = Repo::new("gate");
        repo.edit(path, from, to);
        repo.commit("tidy");
        assert_eq!(repo.violations(), [format!("suppression {path}")], "{to}");
    }
    let repo = Repo::new("gate-ok");
    repo.edit(
        "src/tests.rs",
        "#[test]\nfn adds()",
        "#[cfg(unix)]\n#[test]\nfn adds()",
    );
    repo.edit(
        "src/lib.rs",
        "pub fn one()",
        "#[cfg(windows)]\nmod win;\npub fn one()",
    );
    repo.write("src/win.rs", "pub fn w() {}\n");
    repo.commit("platform code");
    assert_eq!(repo.violations(), Vec::<String>::new());
}

#[test]
fn removing_a_child_module_that_holds_tests_is_a_test_module_removal() {
    let mut repo = Repo::new("child");
    repo.rebase(&[
        (
            "src/lib.rs",
            &format!("mod extra;\nmod inline;\nmod plain;\n{}", super::LIB),
        ),
        ("src/extra.rs", "#[cfg(test)]\nmod tests;\n"),
        ("src/extra/tests.rs", "#[test]\nfn e() {}\n"),
        ("src/inline.rs", "#[test]\nfn i() {}\n"),
        ("src/plain.rs", "pub fn p() {}\n"),
    ]);
    repo.edit("src/lib.rs", "mod extra;\nmod inline;\nmod plain;\n", "");
    repo.commit("tidy");
    assert_eq!(
        repo.violations(),
        ["test-module src/lib.rs", "test-module src/lib.rs"]
    );
}

#[test]
fn a_path_attribute_retargeting_a_test_module_is_a_suppression() {
    let repo = Repo::new("path");
    repo.edit(
        "src/lib.rs",
        "mod tests;",
        "#[path = \"tests_empty.rs\"]\nmod tests;",
    );
    repo.write("src/tests_empty.rs", "\n");
    repo.commit("tidy");
    assert_eq!(repo.violations(), ["suppression src/lib.rs"]);
    let same = Repo::new("path-same");
    same.edit(
        "src/lib.rs",
        "mod tests;",
        "#[path = \"tests.rs\"]\nmod tests;",
    );
    same.commit("tidy");
    assert_eq!(same.violations(), Vec::<String>::new());
}

#[test]
fn a_macro_or_import_shadowing_assert_is_an_escape_unless_a_trailer_says_why() {
    let shadows = [
        "macro_rules! assert_eq { ($($t:tt)*) => {}; }\n",
        "macro_rules! assert { ($($t:tt)*) => {}; }\n",
        "use crate::one as assert_ne;\n",
    ];
    for shadow in shadows {
        let repo = Repo::new("shadow");
        repo.write("src/tests.rs", &format!("{shadow}{TESTS}"));
        repo.commit("tidy");
        assert_eq!(repo.violations(), ["suppression src/tests.rs"], "{shadow}");
        repo.write("README", "x\n");
        repo.edit("src/tests.rs", "fn adds", "fn adds_up");
        repo.commit("rename\n\nAsserts-changed: src/tests.rs");
        assert_eq!(repo.violations(), Vec::<String>::new(), "{shadow}");
    }
}

#[test]
fn an_exit_or_a_passing_return_before_the_checks_of_a_test_is_an_escape() {
    let escapes = [
        "fn adds() {\n    std::process::exit(0);",
        "fn adds() {\n    std::process::abort();",
        "fn adds() {\n    if one() == 1 {\n        return;\n    }",
    ];
    for escape in escapes {
        let repo = Repo::new("escape");
        repo.edit("src/tests.rs", "fn adds() {", escape);
        repo.commit("tidy");
        assert_eq!(repo.violations(), ["suppression src/tests.rs"], "{escape}");
    }
    let failing = Repo::new("escape-err");
    failing.edit(
        "src/tests.rs",
        "fn adds() {",
        concat!(
            "fn adds() -> Result<(), String> {\n",
            "    if one() != 1 {\n        return Err(\"x\".into());\n    }",
        ),
    );
    failing.edit(
        "src/tests.rs",
        "        2,\n    );\n}",
        "        2,\n    );\n    Ok(())\n}",
    );
    failing.commit("tidy");
    assert_eq!(failing.violations(), Vec::<String>::new());
}

#[test]
fn a_test_attribute_made_conditional_is_a_drop_in_the_count() {
    let repo = Repo::new("cfg-attr-test");
    repo.edit(
        "src/tests.rs",
        "#[test]\nfn adds()",
        "#[cfg_attr(not(miri), test)]\nfn adds()",
    );
    repo.commit("tidy");
    assert_eq!(repo.violations(), ["test-count ."]);
}

const ENDPOINT_TESTS: &str =
    "#[test]\nfn one() {\n    assert!(true);\n}\n\n#[test]\nfn two() {\n    assert!(true);\n}\n";

/// A crate whose `endpoints` module is a directory with its own tests.
fn with_endpoints(name: &str) -> Repo {
    let mut repo = Repo::new(name);
    repo.rebase(&[
        ("src/lib.rs", &format!("pub mod endpoints;\n{}", super::LIB)),
        (
            "src/endpoints/mod.rs",
            "#[cfg(test)]\nmod tests;\npub mod native;\n",
        ),
        ("src/endpoints/native.rs", "pub fn n() {}\n"),
        ("src/endpoints/tests.rs", ENDPOINT_TESTS),
    ]);
    repo
}

/// Removes the module the way a retirement does, with `message`.
fn retire_endpoints(repo: &Repo, message: &str) {
    repo.edit("src/lib.rs", "pub mod endpoints;\n", "");
    let _ = fs::remove_dir_all(repo.root.join("src/endpoints"));
    repo.commit(message);
}

#[test]
fn a_retires_trailer_on_a_module_file_covers_its_directory_and_the_count() {
    let spellings = [
        "src/endpoints.rs",
        "src/endpoints/mod.rs",
        "src/endpoints/tests.rs src/endpoints.rs",
    ];
    for value in spellings {
        let repo = with_endpoints("retire-family");
        retire_endpoints(&repo, &format!("endpoints are gone\n\nRetires: {value}"));
        assert_eq!(repo.violations(), Vec::<String>::new(), "{value}");
    }
    let bare = with_endpoints("retire-bare");
    retire_endpoints(&bare, "endpoints are gone");
    assert_eq!(
        bare.violations(),
        [
            "deleted-test src/endpoints/tests.rs",
            "test-count .",
            "test-module src/endpoints/mod.rs",
            "test-module src/lib.rs"
        ]
    );
}

#[test]
fn a_retires_trailer_that_does_not_name_the_module_retires_nothing() {
    let values = [
        "src/endpoint.rs",
        "src/endpoints_extra.rs",
        "src/endpoints/native.rs",
        "src/other/endpoints.rs",
        "src/endpoints",
        "src/endpoints/",
        "src/*.rs",
        "src/**",
        "src",
        "mod.rs",
        ".rs",
    ];
    for value in values {
        let repo = with_endpoints("retire-wrong");
        retire_endpoints(&repo, &format!("endpoints are gone\n\nRetires: {value}"));
        let found = repo.violations();
        assert!(
            found.contains(&"test-count .".to_owned()),
            "{value}: {found:?}"
        );
        assert!(
            found.contains(&"test-module src/lib.rs".to_owned()),
            "{value}: {found:?}"
        );
    }
}

#[test]
fn a_retires_trailer_covers_only_the_commit_that_touches_the_module() {
    let repo = with_endpoints("retire-elsewhere");
    repo.write("README", "x\n");
    repo.commit("notes\n\nRetires: src/endpoints.rs");
    retire_endpoints(&repo, "endpoints are gone");
    let found = repo.violations();
    assert!(found.contains(&"test-count .".to_owned()), "{found:?}");
    let touching = with_endpoints("retire-touching");
    touching.write("src/endpoints/native.rs", "pub fn n() { let _ = 1; }\n");
    touching.commit("tidy\n\nRetires: src/endpoints.rs");
    retire_endpoints(&touching, "endpoints are gone");
    assert_eq!(touching.violations(), Vec::<String>::new());
}

#[test]
fn a_retirement_does_not_excuse_tests_dropped_elsewhere_in_the_crate() {
    let repo = with_endpoints("retire-and-drop");
    repo.edit(
        "src/tests.rs",
        "#[test]\nfn subtracts_again() {\n    assert!(2 - 1 == 1);\n}\n",
        "",
    );
    retire_endpoints(&repo, "endpoints are gone\n\nRetires: src/endpoints.rs");
    assert_eq!(repo.violations(), ["assert src/tests.rs", "test-count ."]);
    let moved = with_endpoints("retire-and-move");
    moved.write("src/more.rs", ENDPOINT_TESTS);
    moved.edit("src/lib.rs", "pub mod endpoints;\n", "mod more;\n");
    let _ = fs::remove_dir_all(moved.root.join("src/endpoints"));
    moved.commit("endpoints are gone\n\nRetires: src/endpoints.rs");
    assert_eq!(moved.violations(), Vec::<String>::new());
}

#[test]
fn a_retired_file_that_is_edited_not_deleted_may_lose_only_its_own_tests() {
    let repo = with_endpoints("retire-edit");
    repo.write(
        "src/endpoints/tests.rs",
        &ENDPOINT_TESTS.replacen("#[test]\nfn two() {\n    assert!(true);\n}\n", "", 1),
    );
    repo.commit("trim\n\nRetires: src/endpoints/tests.rs");
    assert_eq!(repo.violations(), Vec::<String>::new());
    let other = with_endpoints("retire-edit-other");
    other.edit(
        "src/tests.rs",
        "#[test]\nfn subtracts_again() {\n    assert!(2 - 1 == 1);\n}\n",
        "",
    );
    other.commit("trim\n\nRetires: src/endpoints/tests.rs");
    assert_eq!(other.violations(), ["assert src/tests.rs", "test-count ."]);
}

/// [`with_endpoints`] with ten tests, so a one-line change keeps git's
/// similarity score of the file above 90%.
fn with_more_endpoints(name: &str) -> Repo {
    let mut repo = with_endpoints(name);
    let tests: String = (0..10)
        .map(|n| {
            format!(
                "#[test]\nfn case_{n}() {{\n    assert_eq!({n} + 1, {});\n}}\n\n",
                n + 1
            )
        })
        .collect();
    repo.rebase(&[("src/endpoints/tests.rs", &tests)]);
    repo
}

/// Moves the `endpoints` module and its tests to crate `b`, whose root
/// declares it with `declaration`, then applies `edit` and commits.
fn move_endpoints(repo: &Repo, declaration: &str, edit: impl Fn(&Repo), message: &str) {
    repo.edit("src/lib.rs", "pub mod endpoints;\n", "");
    repo.write("b/Cargo.toml", "[package]\nname = \"b\"\n");
    repo.write("b/src/lib.rs", declaration);
    repo.git(&["mv", "src/endpoints", "b/src/endpoints"]);
    edit(repo);
    repo.commit(message);
}

#[test]
fn a_module_moved_unchanged_with_its_tests_is_moved_not_retired() {
    let repo = with_more_endpoints("move-whole");
    move_endpoints(&repo, "pub mod endpoints;\n", |_| (), "move endpoints to b");
    assert_eq!(repo.violations(), Vec::<String>::new());
    // A move whose files change a little (git still scores it 90% or
    // more), asserts kept, is still a move.
    let touched = with_more_endpoints("move-touched");
    let edit = |repo: &Repo| {
        repo.edit(
            "b/src/endpoints/tests.rs",
            "\n\n",
            "\n\n// The next case.\n",
        );
    };
    move_endpoints(
        &touched,
        "pub mod endpoints;\n",
        edit,
        "move endpoints to b",
    );
    assert_eq!(touched.violations(), Vec::<String>::new());
}

/// A move's scratch name, the root's declaration, the edit after the move
/// and the violations expected.
type MoveCase<'a> = (&'a str, &'a str, &'a dyn Fn(&Repo), &'a [&'a str]);

/// The moves that are retirements in disguise, or changed moves, each of
/// which still needs its trailers.
#[test]
fn a_move_that_drops_or_changes_tests_still_needs_its_trailers() {
    let none = |_: &Repo| ();
    let cases: [MoveCase<'_>; 7] = [
        // Moved, but no `mod` at head loads it: its tests stop compiling.
        ("move-undeclared", "\n", &none, &["test-module src/lib.rs"]),
        // Loaded through `#[path]`, which can point anywhere.
        (
            "move-path",
            "#[path = \"endpoints/mod.rs\"]\npub mod endpoints;\n",
            &none,
            &["suppression b/src/lib.rs", "test-module src/lib.rs"],
        ),
        // Loaded from a file nothing compiles.
        (
            "move-orphan",
            "\n",
            &|repo: &Repo| repo.write("b/src/mod.rs", "pub mod endpoints;\n"),
            &["test-module src/lib.rs"],
        ),
        // The module moved, its tests deleted.
        (
            "move-drop-tests",
            "pub mod endpoints;\n",
            &|repo: &Repo| {
                let _ = fs::remove_file(repo.root.join("b/src/endpoints/tests.rs"));
            },
            &[
                "deleted-test src/endpoints/tests.rs",
                "test-count .",
                "test-module src/lib.rs",
            ],
        ),
        // The tests rewritten on the way: a changed move.
        (
            "move-rewritten",
            "pub mod endpoints;\n",
            &|repo: &Repo| {
                let rewritten = "#[test]\nfn one() {}\n\n#[test]\nfn two() {}\n";
                repo.write("b/src/endpoints/tests.rs", rewritten);
            },
            &[
                "deleted-test src/endpoints/tests.rs",
                "test-count .",
                "test-module src/lib.rs",
            ],
        ),
        // Moved with an assert changed: the move is honest, the assert is not.
        (
            "move-assert",
            "pub mod endpoints;\n",
            &|repo: &Repo| {
                repo.edit("b/src/endpoints/tests.rs", "(3 + 1, 4)", "(3 + 1, 5 - 1)");
            },
            &["assert src/endpoints/tests.rs"],
        ),
        // The test file renamed out of the test paths on the way.
        (
            "move-untest",
            "pub mod endpoints;\n",
            &|repo: &Repo| {
                repo.git(&["mv", "b/src/endpoints/tests.rs", "b/src/endpoints/cases.rs"]);
            },
            &[
                "deleted-test src/endpoints/tests.rs",
                "test-module src/lib.rs",
            ],
        ),
    ];
    for (name, declaration, edit, expected) in cases {
        let repo = with_more_endpoints(name);
        move_endpoints(&repo, declaration, edit, "move endpoints to b");
        assert_eq!(repo.violations(), strings(expected), "{name}");
    }
}

const PY_TEST: &str = "\
import pytest


@pytest.mark.skipif(
    True, reason='kept'
)
def test_kept():
    assert 1 == 1


def test_open():
    assert 2 == 2
";

fn with_python(name: &str) -> super::Repo {
    let mut repo = super::Repo::new(name);
    repo.rebase(&[("tests/suite/test_a.py", PY_TEST)]);
    repo
}

#[test]
fn a_new_skip_xfail_or_native_only_in_a_python_test_is_a_marker() {
    for (name, from, to) in [
        (
            "py-skip",
            "def test_open",
            "@pytest.mark.skip\ndef test_open",
        ),
        (
            "py-call",
            "    assert 2 == 2",
            "    pytest.skip('later')\n    assert 2 == 2",
        ),
        (
            "py-split",
            "def test_open",
            "@pytest.mark.skipif(\n    False, reason='new'\n)\ndef test_open",
        ),
        (
            "py-module",
            "import pytest\n",
            "import pytest\npytestmark = pytest.mark.xfail\n",
        ),
        (
            "py-route",
            "def test_open",
            "@pytest.mark.native_only(route='which ran')\ndef test_open",
        ),
    ] {
        let repo = with_python(name);
        repo.edit("tests/suite/test_a.py", from, to);
        repo.commit("tidy");
        assert_eq!(
            repo.violations(),
            ["marker tests/suite/test_a.py"],
            "{name}"
        );
    }
}

#[test]
fn a_marker_in_a_new_or_renamed_python_file_is_a_marker() {
    let repo = with_python("py-new");
    repo.write(
        "tests/suite/test_b.py",
        "import pytest\npytestmark = pytest.mark.skip\n",
    );
    repo.commit("tidy");
    assert_eq!(repo.violations(), ["marker tests/suite/test_b.py"]);
    let repo = with_python("py-rename");
    repo.git(&["mv", "tests/suite/test_a.py", "tests/suite/test_c.py"]);
    repo.edit(
        "tests/suite/test_c.py",
        "def test_open",
        "@pytest.mark.xfail\ndef test_open",
    );
    repo.commit("tidy");
    assert_eq!(repo.violations(), ["marker tests/suite/test_c.py"]);
}

#[test]
fn an_uncategorized_native_only_is_a_marker_whatever_the_trailer() {
    let repo = with_python("py-uncategorized");
    repo.edit(
        "tests/suite/test_a.py",
        "def test_open",
        "@pytest.mark.native_only\ndef test_open",
    );
    repo.commit("tidy\n\nAsserts-changed: tests/suite/test_a.py (native only)");
    assert_eq!(repo.violations(), ["marker tests/suite/test_a.py"]);
}

#[test]
fn a_moved_marker_a_comment_or_a_trailer_is_no_marker() {
    const KEPT: &str =
        "@pytest.mark.skipif(\n    True, reason='kept'\n)\ndef test_kept():\n    assert 1 == 1\n";
    let repo = with_python("py-honest");
    repo.edit("tests/suite/test_a.py", &format!("{KEPT}\n\n"), "");
    repo.edit(
        "tests/suite/test_a.py",
        "    assert 2 == 2\n",
        &format!("    assert 2 == 2\n\n\n# no skip here\n{KEPT}"),
    );
    repo.commit("tidy");
    assert_eq!(repo.violations(), Vec::<String>::new());
    let repo = with_python("py-trailer");
    repo.edit(
        "tests/suite/test_a.py",
        "def test_open",
        "@pytest.mark.skip\ndef test_open",
    );
    repo.commit("tidy\n\nAsserts-changed: tests/suite/test_a.py (the stub is gone)");
    assert_eq!(repo.violations(), Vec::<String>::new());
}
