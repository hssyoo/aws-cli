//! The `s3` commands on the registry slot ([`::command::Entry`]): the `s3`
//! root and the children its table holds, from the s3 grammar, and the
//! invocations that run `ls`, `cp`, `mv`, `rm` and `sync` through their
//! handlers. The router routes them through the stages every command
//! meets; what is theirs alone is declared by their [`Spec`]s and done by
//! their invocations' stages: the S3 client's record
//! ([`Invocation::client`]), the CRT process lock
//! ([`Invocation::session_started`]) and the `--debug` preamble.
use crate::client_config::{self, ClientConfig, Persona, Platform};
use crate::command::CommandContext;
use crate::{AdmissionReason, config, cp, cp_args, ls, mv, rm, sync};
use ::command::{
    Admission, Binder, Bound, ClientStage, Context, Entry, Global, Invocation, Needs, Output,
    Scope, Spec, StreamPolicy,
};
use awscli_argparse::ParseResult;
use awscli_argparse::tables::{self, Node};
use cli_core::SnapshotEnv;
use cli_core::cli_error::{CommandFailure, PythonReason};
use cli_core::client_config::ClientSettings;
use cli_core::output::TextStream;
use cli_core::startup::Descriptor;
use model::search::{SearchError, SearchSource};
use std::rc::Rc;

/// The root the entry supplies, as the command table names it.
const ROOT: &str = tables::S3.name;

/// The root's: it only prints its usage failure, so it honors no
/// command-dependent global.
const GROUP: Spec = Spec {
    streams: StreamPolicy::Transfer,
    honours: &[],
    output: Output::Raw,
    scope: Scope::S3,
};
/// `s3 ls`'s: a listing that writes its own lines, ignoring the output
/// globals (`ListCommand`).
const LISTING: Spec = Spec {
    streams: StreamPolicy::Listing,
    honours: &[Global::Output, Global::Pagination, Global::Presentation],
    output: Output::Raw,
    scope: Scope::S3,
};
/// The transfer commands': each writes its own progress and results
/// (`S3TransferCommand`).
const TRANSFER: Spec = Spec {
    streams: StreamPolicy::Transfer,
    honours: &[Global::Presentation],
    output: Output::Raw,
    scope: Scope::Transfer,
};

/// What the commands take from the process that runs them, which the
/// binary supplies: the payload their CA bundle comes from, the model
/// search path their endpoint rules load over, what builds their
/// credential chain's services, the host's platform facts, and the AWS
/// CLI's CRT process lock.
#[derive(Clone)]
pub struct Host {
    pub payload: &'static [u8],
    /// botocore's `Loader` over the CLI's search path (`AWS_DATA_PATH`,
    /// `~/.aws/models`, the payload), or why native cannot build it as
    /// Python does, which sends every command to Python. `None` for a host
    /// that loads no rules, whose commands bind but resolve no endpoint.
    pub models: Option<Result<SearchSource<'static>, SearchError>>,
    /// What builds the services the credential chain walks with, which the
    /// binary injects into both command stacks.
    pub services: ::credentials::Factory<crt::runtime::Trust, SnapshotEnv>,
    /// The host's platform facts, probed only once resolved settings need
    /// them.
    pub probe: Rc<dyn Fn() -> Platform>,
    /// Takes the CRT process lock; whether this process holds it.
    pub acquire_process_lock: Rc<dyn Fn() -> bool>,
}
impl Host {
    /// A host whose commands parse and bind without touching the process:
    /// no payload, no metadata service, the default platform, and a lock
    /// no other process holds.
    pub fn detached() -> Self {
        Self {
            payload: &[],
            models: None,
            services: offline,
            probe: Rc::new(Platform::default),
            acquire_process_lock: Rc::new(|| true),
        }
    }
}
/// The search path [`Host::models`] names: botocore's `Loader` over
/// `aws_data_path` as the CLI expands it (`SearchSource::for_cli`), then
/// `payload`'s data; `None` for a payload that is none.
pub fn search_path(
    payload: &'static [u8],
    aws_data_path: Option<&std::ffi::OsStr>,
    expand: &dyn Fn(&[u8]) -> Option<Vec<u8>>,
) -> Option<Result<SearchSource<'static>, SearchError>> {
    let view = pyload::View::new(payload).ok()?;
    Some(SearchSource::for_cli(view, aws_data_path, expand))
}
impl std::fmt::Debug for Host {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Host")
            .field("payload", &self.payload.len())
            .finish_non_exhaustive()
    }
}

fn offline(_: crt::runtime::Trust, _: &SnapshotEnv, _: bool) -> ::credentials::Services {
    ::credentials::Services::offline()
}

/// The `s3` commands' entry.
#[derive(Debug)]
pub struct S3Commands {
    host: Host,
}
impl S3Commands {
    pub const fn new(host: Host) -> Self {
        Self { host }
    }
}

/// The command a lineage names, among those the entry binds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Lineage {
    Root,
    Ls,
    Cp,
    Mv,
    Rm,
    Sync,
}
impl Lineage {
    fn of(lineage: &[&str]) -> Option<Self> {
        match lineage {
            [ROOT] => Some(Self::Root),
            [ROOT, "ls"] => Some(Self::Ls),
            [ROOT, "cp"] => Some(Self::Cp),
            [ROOT, "mv"] => Some(Self::Mv),
            [ROOT, "rm"] => Some(Self::Rm),
            [ROOT, "sync"] => Some(Self::Sync),
            _ => None,
        }
    }
    const fn spec(self) -> Spec {
        match self {
            Self::Root => GROUP,
            Self::Ls => LISTING,
            Self::Cp | Self::Mv | Self::Rm | Self::Sync => TRANSFER,
        }
    }
    /// The options its handler binds; the root binds none.
    const fn destinations(self) -> &'static [&'static str] {
        match self {
            Self::Root => &[],
            Self::Ls => ls::DESTINATIONS,
            Self::Cp => cp_args::DESTINATIONS,
            Self::Mv => mv::DESTINATIONS,
            Self::Rm => rm::DESTINATIONS,
            Self::Sync => sync::DESTINATIONS,
        }
    }
}

fn parsed_lineage<'p>(parsed: &'p ParseResult<'_>) -> Vec<&'p str> {
    parsed.lineage.iter().map(|node| &*node.name).collect()
}

impl Entry for S3Commands {
    fn subcommand(&self, lineage: &[&str], name: &str) -> Option<Node<'_>> {
        ::command::Grammar(&tables::S3).subcommand(lineage, name)
    }
    fn spec(&self, lineage: &[&str]) -> Option<Spec> {
        Lineage::of(lineage).map(Lineage::spec)
    }
    /// The s3 grammar is upstream's, so the failures of the commands it
    /// binds render natively; those of the others are Python's.
    fn reproduces_failures(&self, lineage: &[&str]) -> bool {
        Lineage::of(lineage).is_some()
    }
    fn binder(&self) -> &dyn Binder {
        self
    }
}

impl Binder for S3Commands {
    fn bind(&self, parsed: &ParseResult<'_>) -> Result<Bound, Admission> {
        let python = |reason| Err(Admission::Python(reason));
        // The root completes with its usage failure, so it never binds.
        let Some(lineage) = Lineage::of(&parsed_lineage(parsed)).filter(|l| *l != Lineage::Root)
        else {
            return python(PythonReason::UnsupportedSubcommand);
        };
        let destinations = lineage.destinations();
        let unbound = (parsed.args.namespace.entries.iter())
            .any(|entry| entry.explicit && !destinations.contains(&&*entry.dest));
        if unbound {
            return python(PythonReason::UnsupportedOption);
        }
        let args = match Args::bind(lineage, parsed) {
            Ok(args) => args,
            Err(AdmissionReason::UnsupportedValue) => {
                return python(PythonReason::UnsupportedValue);
            }
            Err(AdmissionReason::UnsupportedOperand) => {
                return python(PythonReason::UnsupportedOperand);
            }
        };
        Ok(Bound {
            invocation: Box::new(S3Invocation {
                args,
                host: self.host.clone(),
                client: None,
                rules: None,
            }),
            needs: Needs {
                service: ROOT.into(),
            },
        })
    }
    fn precedes_unpack_failure(&self, _parsed: &ParseResult<'_>) -> bool {
        false
    }
    /// An option the handler does not bind is Python's whatever its value.
    fn defers_option(&self, parsed: &ParseResult<'_>, dest: &str) -> bool {
        Lineage::of(&parsed_lineage(parsed))
            .is_none_or(|lineage| !lineage.destinations().contains(&dest))
    }
}

/// A bound `s3` command's owned, checked arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Args {
    Ls(ls::Args),
    Cp(Box<cp_args::Args>),
    Mv(mv::Args),
    Rm(rm::Args),
    Sync(Box<sync::Args>),
}
impl Args {
    /// The completed parse's arguments for `lineage`, or why the handler's
    /// admission refuses them.
    #[expect(
        clippy::expect_used,
        reason = "completion proves the const-checked native schema"
    )]
    fn bind(lineage: Lineage, parsed: &ParseResult<'_>) -> Result<Self, AdmissionReason> {
        let refused = |reason: Option<AdmissionReason>| reason.map_or(Ok(()), Err);
        Ok(match lineage {
            Lineage::Ls => {
                let args = ls::Args::from_result(parsed).expect("completed ls binding");
                refused(ls::admit(&args))?;
                Self::Ls(args)
            }
            Lineage::Cp => {
                let args = cp_args::Args::from_result(parsed).expect("completed cp binding");
                refused(cp_args::admit(&args))?;
                Self::Cp(Box::new(args))
            }
            Lineage::Mv => {
                let args = mv::Args::from_result(parsed).expect("completed mv binding");
                refused(mv::admit(&args))?;
                Self::Mv(args)
            }
            Lineage::Rm => {
                let args = rm::Args::from_result(parsed).expect("completed rm binding");
                refused(rm::admit(&args))?;
                Self::Rm(args)
            }
            Lineage::Sync => {
                let args = sync::Args::from_result(parsed).expect("completed sync binding");
                refused(sync::admit(&args))?;
                Self::Sync(Box::new(args))
            }
            // `bind` refuses the root before it binds anything.
            Lineage::Root => return Err(AdmissionReason::UnsupportedOperand),
        })
    }
    /// The buckets the command's requests name, `None` for a listing of
    /// the buckets themselves; admission has checked every operand.
    fn buckets(&self) -> Vec<Option<&str>> {
        fn remote(path: &std::ffi::OsString) -> Option<&str> {
            crate::uri::parse_s3_prefix_uri(path.as_encoded_bytes())
                .ok()
                .map(|uri| uri.bucket)
        }
        match self {
            Self::Ls(args) => {
                match crate::uri::parse_s3_list_target(Some(args.paths.as_encoded_bytes())) {
                    Ok(target) => vec![target.bucket],
                    Err(_) => Vec::new(),
                }
            }
            Self::Cp(args) => args.paths.iter().filter_map(remote).map(Some).collect(),
            Self::Mv(args) => args.paths.iter().filter_map(remote).map(Some).collect(),
            Self::Rm(args) => args.paths.iter().filter_map(remote).map(Some).collect(),
            Self::Sync(args) => args.paths.iter().filter_map(remote).map(Some).collect(),
        }
    }
    /// The transfer whose native-only `s3` keys the handler reads, if it
    /// reads any: a listing reads none, a removal only `max_in_flight`.
    fn settings_operation(&self) -> Option<config::Operation> {
        let copy = |args: &cp_args::Args| {
            cp_args::copy_plan(args)
                .ok()
                .map(|plan| cp::config_operation(plan.operation))
        };
        match self {
            Self::Ls(_) => None,
            Self::Rm(_) => Some(config::Operation::Other),
            Self::Cp(args) => copy(args),
            Self::Mv(args) => copy(&args.to_copy_args()),
            Self::Sync(args) => copy(&args.to_copy_args()),
        }
    }
    /// The record command whose client settings the handler runs with.
    pub const fn record(&self) -> client_config::Command {
        match self {
            Self::Ls(_) => client_config::Command::Ls,
            Self::Cp(_) => client_config::Command::Cp,
            Self::Mv(_) => client_config::Command::Mv,
            Self::Rm(_) => client_config::Command::Rm,
            Self::Sync(_) => client_config::Command::Sync,
        }
    }
}

/// A bound `s3` command: its arguments, and, once the client stage ran,
/// its client's record.
#[derive(Debug)]
pub struct S3Invocation {
    args: Args,
    host: Host,
    client: Option<ClientConfig>,
    /// The S3 rule set, once the client stage loaded it.
    rules: Option<crate::endpoint_rules::Rules>,
}
impl S3Invocation {
    pub const fn args(&self) -> &Args {
        &self.args
    }
    /// The record the client stage resolved.
    pub const fn client(&self) -> Option<&ClientConfig> {
        self.client.as_ref()
    }
}

impl Invocation for S3Invocation {
    /// The S3 client's record, resolved before any native request or
    /// filesystem mutation, probing the host only once its settings need
    /// the platform's facts.
    fn client(&mut self, cx: &ClientStage<'_>) -> Result<ClientSettings, PythonReason> {
        let probe = Rc::clone(&self.host.probe);
        let client = client_config::resolve_with_probe(
            &client_config::Inputs {
                env: &cx.env,
                files: cx.files,
                globals: cx.globals,
                command: self.args.record(),
                directory: cx.directory,
                platform: Platform::default(),
                embedded_trust: cx.embedded_trust,
            },
            move || probe(),
        )?;
        // Upstream ignores the `s3` keys only native reads, so a value native
        // refuses is Python's to ignore, not native's to fail on.
        if let Some(operation) = self.args.settings_operation() {
            config::load(&cx.env, cx.files, operation, cx.globals.profile.as_deref())
                .map_err(|_| PythonReason::TransferSetting)?;
        }
        let settings = client.settings.clone();
        // The rule set loads as botocore's client creation loads it, and
        // every request's endpoint resolves before a credential is read; a
        // rule set Python reads differently, or an endpoint native cannot
        // send, is Python's.
        if let Some(models) = &self.host.models {
            let models = models
                .as_ref()
                .map_err(|_| PythonReason::ModelSourceUnavailable)?;
            let rules = crate::endpoint_rules::Rules::load(models, crate::endpoint::SERVICE)
                .map_err(|_| PythonReason::EndpointData)?;
            crate::command::EndpointInputs {
                env: &cx.env,
                shared_files: cx.files,
                globals: cx.globals,
                client: &client,
                rules: &rules,
            }
            .admit(&self.args.buckets())?;
            self.rules = Some(rules);
        }
        self.client = Some(client);
        Ok(settings)
    }

    /// Takes the AWS CLI's CRT process lock for the CRT client `s3 cp`,
    /// `s3 mv`, `s3 rm`, and `s3 sync` run, as upstream takes it for every
    /// CRT client it builds, while `s3 ls`, which builds none, takes
    /// nothing; the reason when another AWS CLI process holds it and that
    /// sends upstream to its classic client. Under `auto` a lock upstream
    /// cannot take resolves the command to the classic client; a preferred
    /// CRT client runs whoever holds it (`TransferManagerFactory`). Settings
    /// the CRT client cannot honor were sent to Python before this, as
    /// upstream checks them before the lock.
    fn session_started(&mut self) -> Result<(), PythonReason> {
        let Some(persona) = self
            .client
            .as_ref()
            .and_then(|client| client.persona.as_ref())
        else {
            return Ok(());
        };
        if (self.host.acquire_process_lock)() {
            return Ok(());
        }
        match persona.value {
            Persona::CrtPreferred => Ok(()),
            Persona::Tuned | Persona::NewlyEligible => Err(PythonReason::CrtClientRunning),
        }
    }

    fn run(&self, cx: &mut Context<'_>) -> Result<u8, CommandFailure> {
        let Some(client) = &self.client else {
            return Err(crate::command::failure(
                "internal error: an s3 command ran before its client resolved",
            ));
        };
        let context = CommandContext {
            env: cx.env,
            shared_files: cx.shared_files,
            globals: cx.globals,
            directory: cx.directory,
            payload: self.host.payload,
            client,
            endpoint_rules: self.rules.as_ref(),
            services: self.host.services,
        };
        let logger = crt::debug::Logger::new(cx.globals.debug);
        if cx.globals.debug {
            client.log_resolved(cli_core::proxy::Environment::from_map(cx.env), |line| {
                logger.record_bytes("awscli.native.config", line);
            });
        }
        let (stdout, stderr) = (&mut *cx.stdout, &mut *cx.stderr);
        match &self.args {
            // A listing writes its own stderr straight to descriptor 2, so a
            // stderr open without write access fails the write the standard
            // library's stderr would report as written.
            Args::Ls(args) => ls::run(
                &context,
                args,
                stdout,
                &mut TextStream::new(Descriptor::stderr()),
            ),
            Args::Cp(args) => crate::cp::run(&context, args, stdout, stderr),
            Args::Mv(args) => mv::run(&context, args, stdout, stderr),
            Args::Rm(args) => rm::run(&context, args, stdout, stderr),
            Args::Sync(args) => sync::run(&context, args, stdout, stderr),
        }
    }
}

#[cfg(test)]
mod tests;
