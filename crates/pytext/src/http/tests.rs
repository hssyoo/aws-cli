use super::reason_phrase;
use crate::testing::{Result, python};

/// Every status from 0 to 999 reads as `http.client.responses.get` does in
/// the toolchain CPython.
#[test]
fn reason_phrases_are_http_client_responses() -> Result<()> {
    let script = "import http.client as h\nfor n in range(1000): print(h.responses.get(n, ''))";
    let expected = String::from_utf8(python(script, b"")?)?;
    let got: String = (0..1000)
        .map(|status| format!("{}\n", reason_phrase(status)))
        .collect();
    assert_eq!(expected, got);
    Ok(())
}
