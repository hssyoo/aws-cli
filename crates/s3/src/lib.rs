//! Native S3 commands and bounded transfer scheduling.

pub mod client_config;
pub mod command;
pub mod config;
pub mod constants;
pub mod cp;
pub mod cp_args;
pub mod credentials;
pub mod download;
pub mod endpoint;
pub mod endpoint_rules;
pub mod entry;
pub mod filter;
pub mod list_stats;
pub mod local_error;
pub mod local_path;
pub mod ls;
pub mod mime;
pub mod mv;
pub mod object_settings;
pub mod request_failure;
pub mod rm;
pub mod sync;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
pub mod text;
pub mod transfer;
pub mod uri;
pub mod write_pool;

/// An otherwise parsed invocation requires the Python implementation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AdmissionReason {
    UnsupportedValue,
    UnsupportedOperand,
}

impl AdmissionReason {
    /// What a native command reports when it is run on arguments its own
    /// admission refuses: a defect in its caller, which fails the command
    /// rather than the process.
    pub(crate) fn not_admitted(self) -> cli_core::cli_error::CommandFailure {
        command::failure(format!(
            "internal error: an s3 command ran on arguments its admission refuses ({self:?})"
        ))
    }
}

/// The `--page-size` a listing request carries: none leaves the service
/// default (zero), and one outside the request's range stays with Python.
pub(crate) fn page_size(value: Option<i64>) -> Result<u32, AdmissionReason> {
    match value {
        None => Ok(0),
        Some(n) if n >= 1 => u32::try_from(n).map_err(|_| AdmissionReason::UnsupportedValue),
        Some(_) => Err(AdmissionReason::UnsupportedValue),
    }
}

pub mod scheduler;

pub mod results;
