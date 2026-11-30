use super::GuessError;
use std::{io, path::Path};

pub(super) fn errno(error: &io::Error) -> i32 {
    #[cfg(windows)]
    return windows_errno(error.kind());
    #[cfg(not(windows))]
    error.raw_os_error().unwrap_or(libc::EIO)
}

#[cfg(any(windows, test))]
fn windows_errno(kind: io::ErrorKind) -> i32 {
    match kind {
        io::ErrorKind::NotFound => libc::ENOENT,
        io::ErrorKind::PermissionDenied => libc::EACCES,
        io::ErrorKind::NotADirectory => libc::ENOTDIR,
        io::ErrorKind::IsADirectory => libc::EISDIR,
        io::ErrorKind::OutOfMemory => libc::ENOMEM,
        io::ErrorKind::FileTooLarge => libc::EFBIG,
        _ => libc::EIO,
    }
}

pub(super) fn from_errno(number: i32, source: Option<&Path>) -> GuessError {
    let message = message(number);
    super::error_text(number, &message, source)
}

/// `os.strerror(number)`, or the C runtime's text for a number past its
/// table.
fn message(number: i32) -> String {
    pytext::oserror::strerror(number).unwrap_or_else(|| "Unknown error".into())
}

#[cfg(test)]
mod tests;
