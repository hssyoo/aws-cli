use super::number;
use crate::testing::{Result, python};

const LITERALS: [&str; 15] = [
    "0",
    "-0",
    "1",
    "0.0",
    "-0.0",
    "0e5",
    "1e-400",
    "1e400",
    "-1e400",
    "0.5",
    "100000000000000000000000000000",
    "-0.000",
    "NaN",
    "Infinity",
    "-Infinity",
];

/// Each literal reads as `bool(json.loads(literal))` does, the toolchain
/// CPython's.
#[test]
fn numbers_are_true_as_json_loads_reads_them() -> Result<()> {
    let script =
        "import json,sys\nfor l in sys.stdin.read().split():\n print(int(bool(json.loads(l))))";
    let expected = python(script, LITERALS.join("\n").as_bytes())?;
    let got: String = LITERALS
        .iter()
        .map(|literal| format!("{}\n", u8::from(number(literal))))
        .collect();
    assert_eq!(String::from_utf8(expected)?, got);
    Ok(())
}

// `json` exists only with the feature, which the workspace build turns on
// (model and credentials ask for it), so `cargo xtask test` runs this.
#[cfg(feature = "serde_json")]
#[test]
fn json_values_are_true_as_python_reads_them() -> Result<()> {
    let documents =
        r#"[null, false, true, 0, 1, "", "x", [], [0], {}, {"a": 0}, 1e400, -0.0, 1e-400]"#;
    let script =
        "import json,sys\nprint(''.join(str(int(bool(v))) for v in json.loads(sys.stdin.read())))";
    let expected = python(script, documents.as_bytes())?;
    let values: Vec<serde_json::Value> = serde_json::from_str(documents)?;
    let got: String = values
        .iter()
        .map(|v| if super::json(v) { '1' } else { '0' })
        .collect();
    assert_eq!(String::from_utf8(expected)?.trim_end(), got);
    Ok(())
}
