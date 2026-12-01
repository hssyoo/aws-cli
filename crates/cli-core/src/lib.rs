//! Shared command-line settings and formatting, over the process facts
//! (`process`) it re-exports for the CLI's crates.

pub mod aws_profile;
pub mod cli_error;
pub mod client_config;
pub mod command;
pub mod endpoint_config;
#[cfg(unix)]
pub mod local_zone;
pub mod output;
#[cfg(unix)]
mod passwd;
pub mod region;
pub mod shared_config;
pub mod startup;

#[doc(inline)]
pub use awscli_config::Fs;

#[cfg(unix)]
#[doc(inline)]
pub use process::subprocess;
#[doc(inline)]
pub use process::{
    AWS_CLI_VERSION, EnvMap, InterruptHook, InterruptState, SnapshotEnv, interrupt, proxy, random,
    thread,
};

/// Injected output destinations and terminal capability.
pub trait Streams {
    fn stdout(&mut self) -> &mut dyn std::io::Write;
    fn stderr(&mut self) -> &mut dyn std::io::Write;
    fn stdout_is_tty(&self) -> bool;
}

#[cfg(test)]
mod tests;
