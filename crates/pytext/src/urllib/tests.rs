use super::{normalize_url_path, quote, quote_bytes, quote_plus};
use crate::testing::{Result, python};

/// Every byte, with each `safe` the CLI passes, reads as `urllib.parse`'s
/// `quote` and `quote_plus` do in the toolchain CPython.
#[test]
fn quoting_matches_urllib() -> Result<()> {
    let bytes: Vec<u8> = (0..=255).collect();
    let script = r#"
import sys, urllib.parse as u
b = sys.stdin.buffer.read()
for s in ['', '/', '/~', "-_.!~*'()"]:
    print(u.quote(b, safe=s))
    print(u.quote_plus(b, safe=s))
"#;
    let expected = String::from_utf8(python(script, &bytes)?)?;
    let mut got = String::new();
    for safe in ["", "/", "/~", "-_.!~*'()"] {
        got.push_str(&format!(
            "{}\n{}\n",
            quote_bytes(&bytes, safe),
            quote_plus(&bytes, safe)
        ));
    }
    assert_eq!(expected, got);
    assert_eq!(quote("a b/é", "/"), "a%20b/%C3%A9");
    Ok(())
}

/// `botocore.utils.normalize_url_path` of paths with empty, `.` and `..`
/// segments, as the vendored botocore gives them.
#[test]
fn normalize_url_path_removes_dot_and_empty_segments() {
    for (path, expected) in [
        ("", "/"),
        ("/", "/"),
        ("//", "/"),
        ("a", "a"),
        ("/a/./b/../c/", "/a/c/"),
        ("/../a", "/a"),
        ("/a//b", "/a/b"),
        ("/a/..", "/"),
        ("/a/../", "/"),
    ] {
        assert_eq!(normalize_url_path(path), expected, "{path:?}");
    }
}
