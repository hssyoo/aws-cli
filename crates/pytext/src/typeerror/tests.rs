use super::not_a_container;
use crate::testing::{Result, python};

/// `in` over an int and None reads as the toolchain CPython raises it.
#[test]
fn not_a_container_matches_cpython() -> Result<()> {
    let script = r#"
for value in [1, None]:
    try:
        ':' in value
    except TypeError as error:
        print(error)
"#;
    let expected = String::from_utf8(python(script, b"")?)?;
    let got = format!(
        "{}\n{}\n",
        not_a_container("int"),
        not_a_container("NoneType")
    );
    assert_eq!(got, expected);
    Ok(())
}
