//! What a registry command needs, and the bound command it produces.
use awscli_config::ParsedFiles;
use cli_core::EnvMap;
use cli_core::cli_error::{CommandFailure, PythonReason};
use cli_core::client_config::{self, ClientSettings};
use cli_core::command::Globals;
use std::borrow::Cow;
use std::io::Write;
use std::path::Path;

/// What the router must resolve before a command may run: a client for
/// its service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Needs {
    /// The identity botocore's configured-endpoint lookup keys on
    /// (`ConfiguredEndpointProvider`): the model's `serviceId`, hyphenated
    /// and lowercased, which names the `AWS_ENDPOINT_URL_<SERVICE>`
    /// variable and the `services` section's entry.
    pub service: Cow<'static, str>,
}

/// A bound command, and what it needs before it runs.
#[derive(Debug)]
pub struct Bound {
    pub invocation: Box<dyn Invocation>,
    pub needs: Needs,
}

/// How the command's standard streams are buffered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamPolicy {
    /// The response goes through the `--output` formatter
    /// (`CLIOperationCaller._display_response`), as every model operation's
    /// does.
    Formatted,
    /// A listing writing its own lines, as `s3 ls` does (`ListCommand`).
    Listing,
    /// A transfer writing its own progress and results, as `s3 cp`, `mv`,
    /// `rm` and `sync` do (`S3TransferCommand`).
    Transfer,
}

/// A global option whose native support depends on the command: the
/// router runs a command natively with one of these supplied only when the
/// command's [`Spec::honours`] lists it. Every other global is honored by
/// every command, or judged by its value alone, or is Python's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Global {
    /// `--output`: a formatting command's format, which the settings stage
    /// judges; a listing ignores it.
    Output,
    /// `--no-paginate`: a model operation's binding reads it; a listing
    /// ignores it.
    Pagination,
    /// `--color` and `--no-cli-pager`: the command writes no colored text
    /// and starts no pager they would change, or starts one it honors.
    Presentation,
    /// `--cli-read-timeout`: the command's client honors it as its
    /// transport's read timeout.
    ReadTimeout,
    /// `--query`: the command's binding compiles it.
    Query,
}

/// What the command does with its response.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Output {
    /// It prints through the `--output` formatter, whose settings the
    /// router resolves and refuses before the command runs
    /// ([`crate::OutputSettings`]).
    Formatted,
    /// It writes its own output, which no output setting reaches.
    Raw,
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
    /// settings; its binder refuses one whose rule set's built-ins do,
    /// so the S3 rows here can be Ignored.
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
/// its streams are buffered, the globals it honors, what it does with its
/// response, and the settings scope of the client it builds. The router's
/// stages read these, and nothing else of what the command is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spec {
    pub streams: StreamPolicy,
    /// The command-dependent globals it runs natively with ([`Global`]).
    pub honours: &'static [Global],
    pub output: Output,
    pub scope: Scope,
}
impl Spec {
    /// A model operation's: formatted, with a model client, honoring every
    /// command-dependent global.
    pub const OPERATION: Self = Self {
        streams: StreamPolicy::Formatted,
        honours: &[
            Global::Output,
            Global::Pagination,
            Global::Presentation,
            Global::ReadTimeout,
            Global::Query,
        ],
        output: Output::Formatted,
        scope: Scope::Service,
    };
    /// Whether the command runs natively with `global` supplied.
    pub fn honours(&self, global: Global) -> bool {
        self.honours.contains(&global)
    }
}

/// Why a parsed command does not run natively.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Admission {
    /// Python runs the untouched argv, for this reason.
    Python(PythonReason),
}

/// A bound, admitted command: everything argv decided, ready to run. The
/// router calls its stages in one order for every command: [`client`],
/// then, once the session started, [`session_started`]; the entrypoint
/// then calls [`preflight`] and [`run`].
///
/// [`client`]: Invocation::client
/// [`session_started`]: Invocation::session_started
/// [`preflight`]: Invocation::preflight
/// [`run`]: Invocation::run
pub trait Invocation: std::fmt::Debug + std::any::Any {
    /// The settings the command's client runs with, resolved once, after
    /// the endpoint checks; a reason the invocation is Python's otherwise.
    /// A model client's are every client's ([`client_config::resolve_settings`]);
    /// a command whose client resolves more resolves it here, keeping what
    /// it needs to run.
    fn client(&mut self, cx: &ClientStage<'_>) -> Result<ClientSettings, PythonReason> {
        client_config::resolve_settings(&client_config::SettingsInputs {
            env: &cx.env,
            files: cx.files,
            globals: cx.globals,
            directory: cx.directory,
            embedded_trust: cx.embedded_trust,
            service: cx.service,
            command: cx.command,
        })
    }
    /// What the command takes once the session started and before it is
    /// admitted, such as a process-wide lock its client needs; a reason
    /// the invocation is Python's otherwise.
    fn session_started(&mut self) -> Result<(), PythonReason> {
        Ok(())
    }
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

/// What the client stage reads ([`Invocation::client`]).
pub struct ClientStage<'a> {
    pub env: &'a dyn EnvMap,
    pub files: &'a ParsedFiles,
    pub globals: &'a Globals,
    pub directory: &'a Path,
    /// Whether the payload embeds botocore's CA bundle, which a client
    /// trusts when nothing configures another.
    pub embedded_trust: bool,
    /// The client's service ([`Needs::service`]).
    pub service: &'a str,
    /// The command's lineage, dot-joined, as the User-Agent names it.
    pub command: &'a str,
}
impl std::fmt::Debug for ClientStage<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClientStage")
            .field("globals", self.globals)
            .field("service", &self.service)
            .field("command", &self.command)
            .finish_non_exhaustive()
    }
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
    pub settings: &'a ClientSettings,
    /// How the response prints, which the router resolved for a command
    /// whose [`Spec::output`] is formatted.
    pub output: Option<&'a crate::OutputSettings>,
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
    pub env: &'a cli_core::SnapshotEnv,
    pub shared_files: &'a ParsedFiles,
    pub globals: &'a Globals,
    pub directory: &'a Path,
    pub stdout: &'a mut (dyn Write + Send),
    pub stderr: &'a mut (dyn Write + Send),
}
impl std::fmt::Debug for Context<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Context")
            .field("globals", self.globals)
            .field("directory", &self.directory)
            .finish_non_exhaustive()
    }
}
