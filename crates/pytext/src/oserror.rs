//! `OSError` as CPython prints it: `[Errno N] strerror`, which a failure
//! that names a file follows with `: ` and the file's repr.

/// The system's message for `error`, as `std::io::Error` spells it before
/// ` (os error N)`; the whole text of an error with no OS code.
pub fn message(error: &std::io::Error) -> String {
    let text = error.to_string();
    match error.raw_os_error() {
        Some(code) => text
            .strip_suffix(&format!(" (os error {code})"))
            .map_or_else(|| text.clone(), str::to_owned),
        None => text,
    }
}

/// `os.strerror(errno)`, the C library's message CPython's `OSError`
/// prints. On Unix that is `strerror_r`'s, which `std::io::Error` reads;
/// on Windows the C runtime's `_sys_errlist` entry, `None` past the table,
/// where `std` reads the number as a system error code instead.
#[cfg(not(windows))]
pub fn strerror(errno: i32) -> Option<String> {
    Some(message(&std::io::Error::from_raw_os_error(errno)))
}

/// `os.strerror(errno)`: the Microsoft C runtime's `_sys_errlist` entry,
/// which every errno its open and the CLI's mappings report stays within.
#[cfg(windows)]
pub fn strerror(errno: i32) -> Option<String> {
    usize::try_from(errno)
        .ok()
        .and_then(|index| CRT_MESSAGES.get(index))
        .map(|text| (*text).to_owned())
}

/// The Microsoft C runtime's `_sys_errlist`, indexed by errno.
#[cfg(windows)]
const CRT_MESSAGES: [&str; 43] = [
    "No error",
    "Operation not permitted",
    "No such file or directory",
    "No such process",
    "Interrupted function call",
    "Input/output error",
    "No such device or address",
    "Arg list too long",
    "Exec format error",
    "Bad file descriptor",
    "No child processes",
    "Resource temporarily unavailable",
    "Not enough space",
    "Permission denied",
    "Bad address",
    "Unknown error",
    "Resource device",
    "File exists",
    "Improper link",
    "No such device",
    "Not a directory",
    "Is a directory",
    "Invalid argument",
    "Too many open files in system",
    "Too many open files",
    "Inappropriate I/O control operation",
    "Unknown error",
    "File too large",
    "No space left on device",
    "Invalid seek",
    "Read-only file system",
    "Too many links",
    "Broken pipe",
    "Domain error",
    "Result too large",
    "Unknown error",
    "Resource deadlock avoided",
    "Unknown error",
    "Filename too long",
    "No locks available",
    "Function not implemented",
    "Directory not empty",
    "Illegal byte sequence",
];

/// `str()` of the `OSError` CPython raises for a call that failed with
/// `error`: `None` for an error with no errno, which off Unix is every
/// error, as `std`'s code there is the system's and not the C runtime's.
pub fn os_error_text(error: &std::io::Error) -> Option<String> {
    #[cfg(unix)]
    let errno = error.raw_os_error()?;
    #[cfg(not(unix))]
    let errno = {
        let _ = error;
        None?
    };
    Some(errno_text(errno, &strerror(errno)?))
}

/// `str(OSError(errno, strerror))`: `[Errno N] strerror`.
pub fn errno_text(errno: i32, strerror: &str) -> String {
    format!("[Errno {errno}] {strerror}")
}

#[cfg(test)]
mod tests;
