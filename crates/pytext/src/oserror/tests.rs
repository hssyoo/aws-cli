use super::{errno_text, message, strerror};
use crate::testing::{Result, python};

/// The errnos the CLI prints: a file it cannot open, read, write or remove,
/// a pager it cannot start, a stdout it cannot write, plus the rest of the
/// C library's table and a number past it.
#[cfg(unix)]
#[test]
fn strerror_is_os_strerror() -> Result<()> {
    let script =
        "import os\nfor n in [*range(0, 134), 99999]: print(f'[Errno {n}] {os.strerror(n)}')";
    let expected = String::from_utf8(python(script, b"")?)?;
    let got: String = (0..134)
        .chain([99_999])
        .map(|errno| {
            format!(
                "{}\n",
                errno_text(errno, &strerror(errno).unwrap_or_default())
            )
        })
        .collect();
    assert_eq!(expected, got);
    Ok(())
}

#[test]
fn message_drops_only_the_os_code() {
    let custom = std::io::Error::other("a (os error 2)");
    assert_eq!(message(&custom), "a (os error 2)");
    let raw = std::io::Error::from_raw_os_error(2);
    assert!(!message(&raw).contains("os error"), "{raw}");
}
