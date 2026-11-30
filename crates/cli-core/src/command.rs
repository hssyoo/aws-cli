//! Owned global overrides and immutable command inputs.
use crate::EnvMap;
mod platform;
pub use platform::terminal_columns;

/// Borrow process arguments after the optional program name.
pub fn command_argv<T>(arguments: &[T]) -> &[T] {
    &arguments[usize::from(!arguments.is_empty())..]
}

const TERMINAL_COLUMNS_FALLBACK: usize = 80;
const FORMATTER_MARGIN: usize = 2;

/// Python's positive COLUMNS value, terminal columns, or
/// `TERMINAL_COLUMNS_FALLBACK`, minus argparse's `FORMATTER_MARGIN`.
pub fn formatter_width(env: &impl EnvMap, terminal: Option<usize>) -> usize {
    columns_from_environment(env)
        .or(terminal)
        .unwrap_or(TERMINAL_COLUMNS_FALLBACK)
        .saturating_sub(FORMATTER_MARGIN)
}
/// COLUMNS as `shutil.get_terminal_size` reads it: `int()` of the value, with
/// any ValueError, a literal over CPython's digit limit included, read as
/// unset, as is a value that is not positive.
pub fn columns_from_environment(env: &impl EnvMap) -> Option<usize> {
    let value = awscli_argparse::unpack::parse_int(env.var("COLUMNS")?).ok()?;
    (value > 0).then(|| usize::try_from(value).unwrap_or(usize::MAX))
}

#[doc(inline)]
pub use credentials::CredentialSource;

/// The global option values the native handlers receive, including explicit
/// empty strings. The main parser keeps the last occurrence at any command
/// position, as the AWS CLI does.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Globals {
    /// Enable native diagnostics and the CRT debug logger on stderr.
    pub debug: bool,
    /// Explicit region override; None leaves resolution to the handler.
    pub region: Option<String>,
    /// Explicit profile selection; None preserves environment and default
    /// selection.
    pub profile: Option<String>,
    /// Explicit endpoint override; None uses the resolved AWS endpoint.
    pub endpoint_url: Option<String>,
    /// `--ca-bundle`, which outranks the environment and the profile; None
    /// when absent.
    pub ca_bundle: Option<String>,
    /// True under `--no-sign-request`.
    pub no_sign_request: bool,
    /// `--cli-connect-timeout` as global resolution leaves it
    /// (customizations/globalargs.py `_resolve_timeout`): None when the
    /// command line did not set it, so botocore's 60-second default applies;
    /// `Some(0)` for an explicit 0, which disables the timeout; and any other
    /// count of seconds as given, negative values included.
    pub connect_timeout: Option<i64>,
    /// `--cli-read-timeout`, as global resolution leaves it: `None` when the
    /// command line did not set it (botocore's 60 s), `Some(0)` for an
    /// explicit 0, which disables the timeout, and any other count of seconds
    /// as given.
    pub read_timeout: Option<i64>,
}

#[cfg(test)]
mod tests;
