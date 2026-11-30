//! What a registry command needs, and the bound command it produces.
use awscli_config::ParsedFiles;
use cli_core::EnvMap;
use cli_core::cli_error::{CommandFailure, PythonReason};
use cli_core::command::Globals;
use std::borrow::Cow;
use std::io::Write;
use std::path::Path;

/// What the router must resolve before a model operation may run: a
/// client for its service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Needs {
    /// The identity botocore's configured-endpoint lookup keys on
    /// (`ConfiguredEndpointProvider`): the model's `serviceId`, hyphenated
    /// and lowercased, which names the `AWS_ENDPOINT_URL_<SERVICE>`
    /// variable and the `services` section's entry.
    pub service: Cow<'static, str>,
    /// The client reads the `s3` block's settings: its endpoint rule set
    /// declares an `AWS::S3::` or `AWS::S3Control::` built-in, which
    /// botocore fills from them (`compute_endpoint_resolver_builtin_defaults`).
    pub reads_s3_settings: bool,
}

/// A bound command, and what it needs before it runs.
#[derive(Debug)]
pub struct Bound {
    pub invocation: Box<dyn Invocation>,
    pub needs: Needs,
}

/// How the command's standard streams are buffered: the only thing this
/// says. Which globals a command honors is the router's to judge from what
/// the command is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamPolicy {
    /// The response goes through the `--output` formatter
    /// (`CLIOperationCaller._display_response`), as every model operation's
    /// does.
    Formatted,
    /// A listing writing its own lines, which ignores the output globals,
    /// as `s3 ls` does (`ListCommand`).
    Listing,
    /// A transfer writing its own progress and results, as `s3 cp`, `mv`,
    /// `rm` and `sync` do (`S3TransferCommand`).
    Transfer,
}

/// What the command a parse reached is, as far as the globals it honors
/// go: the router judges each supplied global against it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// A root with subcommands and no handler of its own.
    Group,
    /// A listing writing its own lines, as `s3 ls` does.
    Listing,
    /// A transfer writing its own progress, as `s3 cp` does.
    Transfer,
    /// A command whose client is a model client and whose binding compiles
    /// `--query`: a model operation, whose response the `--output`
    /// formatter prints, or a waiter, which prints nothing.
    Operation,
}

/// The native commands a setting reaches upstream, by the client they build.
/// A command's own scope is the most specific one: `S3` for `s3 ls`,
/// `Transfer` for the s3 transfer commands, `Service` for a model
/// operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// Every native command.
    All,
    /// The `s3` commands, whose clients are S3 clients
    /// (`ClientArgsCreator._is_s3_service`).
    S3,
    /// The commands that build a transfer manager, `s3 cp`, `s3 mv`, `s3 rm`,
    /// and `s3 sync`: `s3 ls` builds a client and no transfer manager
    /// (`ListCommand` against `S3TransferCommand`).
    Transfer,
    /// A model operation whose client reads none of the `s3` block's
    /// settings ([`Needs::reads_s3_settings`], from its rule set's
    /// built-ins); the generic route refuses one that does before this
    /// stage, so the S3 rows here can be Ignored.
    Service,
}
impl Scope {
    /// Whether a row of this scope reaches a command whose own scope is
    /// `command`.
    pub const fn covers(self, command: Self) -> bool {
        matches!(
            (self, command),
            (Self::All, _)
                | (Self::S3, Self::S3 | Self::Transfer)
                | (Self::Transfer, Self::Transfer)
                | (Self::Service, Self::Service)
        )
    }
}

/// What a command the registry resolves declares before it binds: how
/// its streams are buffered, the globals it honors, and the settings
/// scope of the client it builds. The router's stages read these, and
/// nothing else of what the command is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spec {
    pub streams: StreamPolicy,
    pub target: Target,
    pub scope: Scope,
}
impl Spec {
    /// A model operation's: formatted, with a model client.
    pub const OPERATION: Self = Self {
        streams: StreamPolicy::Formatted,
        target: Target::Operation,
        scope: Scope::Service,
    };
}

/// Why a parsed command does not run natively.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Admission {
    /// Python runs the untouched argv, for this reason.
    Python(PythonReason),
}

/// A bound, admitted command: everything argv decided, ready to run.
pub trait Invocation: std::fmt::Debug {
    /// What the command decides from the process's settings before any
    /// native runtime starts, any request is sent or anything is written:
    /// a reason the invocation is Python's after all. It runs once, before
    /// [`Invocation::run`].
    fn preflight(&self, _cx: &Preflight<'_>) -> Result<(), PythonReason> {
        Ok(())
    }
    /// Run the command; the status it exits with, or the failure the
    /// error-handler chain renders.
    fn run(&self, cx: &mut Context<'_>) -> Result<u8, CommandFailure>;
}

/// What an invocation's preflight reads.
pub struct Preflight<'a> {
    pub env: &'a cli_core::SnapshotEnv,
    /// The process's environment, as the unpack loop and the pager read it.
    pub variables: &'a std::collections::HashMap<String, std::ffi::OsString>,
    pub shared_files: &'a ParsedFiles,
    pub globals: &'a Globals,
    pub directory: &'a Path,
    /// The settings the router resolved for the command's client.
    pub settings: &'a cli_core::client_config::ClientSettings,
    /// How the response prints, which the router resolved.
    pub output: &'a crate::OutputSettings,
    pub stdout_is_tty: bool,
}
impl std::fmt::Debug for Preflight<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Preflight")
            .field("globals", self.globals)
            .field("stdout_is_tty", &self.stdout_is_tty)
            .finish_non_exhaustive()
    }
}

/// What an invocation may read and write as it runs.
pub struct Context<'a> {
    pub env: &'a dyn EnvMap,
    pub shared_files: &'a ParsedFiles,
    pub globals: &'a Globals,
    pub directory: &'a Path,
    pub stdout: &'a mut dyn Write,
    pub stderr: &'a mut dyn Write,
}
impl std::fmt::Debug for Context<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Context")
            .field("globals", self.globals)
            .field("directory", &self.directory)
            .finish_non_exhaustive()
    }
}
