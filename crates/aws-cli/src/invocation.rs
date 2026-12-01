use awscli_argparse::{Options, unpack};
use cli_core::output::{BufferedStream, TextStream};
use cli_core::startup::{CommandStdout, Descriptor};
use cli_core::{EnvMap, SnapshotEnv, cli_error, command, shared_config};
use cli_router::{Configuration, Verdict};
#[cfg(unix)]
use std::os::fd::AsFd;
use std::{
    collections::HashMap,
    ffi::OsString,
    io::{self, IsTerminal, Write},
};

const LISTING_STDOUT_BYTES: usize = 1024;
const REPORT_STDERR_BYTES: usize = 4096;

/// The User-Agent metadata that names why the router handed the invocation
/// to Python, `md/fallback#<reason>`, with the reason's name as forced native
/// routing's refusal prints it.
const FALLBACK_METADATA: &str = "fallback";

enum Outcome {
    Status(crate::HostExitStatus),
    Python(cli_error::PythonReason),
}

pub fn run() -> io::Result<crate::HostExitStatus> {
    let env = SnapshotEnv::capture();
    crate::bootstrap::prepare(&env)?;
    let arguments: Vec<OsString> = std::env::args_os().collect();
    let outcome = match cli_router::forced_route(env.var(cli_router::ROUTING_ENV_VAR)) {
        Some(reason) => Outcome::Python(reason),
        None => route_and_dispatch(&env, &arguments)?,
    };
    match outcome {
        Outcome::Status(status) => Ok(status),
        Outcome::Python(reason) => run_python(&env, &arguments, reason),
    }
}
fn route_and_dispatch(env: &SnapshotEnv, arguments: &[OsString]) -> io::Result<Outcome> {
    let argv = command::command_argv(arguments);
    let stdout_is_tty = io::stdout().is_terminal();
    let columns = terminal_columns(stdout_is_tty);
    let options = Options {
        prog: arguments.first().cloned().unwrap_or_else(|| "aws".into()),
        formatter_width: command::formatter_width(env, columns),
    };
    // One factory builds both command stacks' credential services.
    let services = crate::services::factory();
    let source = crate::registry::source(env, services.clone());
    let wait = source.as_ref().map(service_command::WaitCommands::new);
    let s3_commands = crate::registry::s3_commands(payload(), env, services);
    // The hand-written commands: the `s3` commands, and each service's
    // `wait` when there is a model source.
    let mut entries: Vec<&dyn ::command::Entry> = vec![&s3_commands];
    entries.extend(wait.as_ref().map(|wait| wait as &dyn ::command::Entry));
    let registry = crate::registry::registry(source.as_ref(), &entries);
    let mut parsed = awscli_argparse::parse_os(argv, &options, &registry.tables());
    let files = shared_config::load(&awscli_config::StdFs, env).map_err(io::Error::other)?;
    let boto_config_credentials =
        shared_config::boto_config_supplies_credentials(&awscli_config::StdFs, env)
            .map_err(io::Error::other)?;
    // Relative filesystem operations still work after the shell's cwd has been unlinked.
    let directory = std::env::current_dir().unwrap_or_else(|_| ".".into());
    let variables: HashMap<String, OsString> = env
        .names()
        .into_iter()
        .filter_map(|name| Some((name.to_owned(), env.var_os(name)?.to_owned())))
        .collect();
    let verdict = cli_router::route(
        &mut parsed,
        &unpack::Environment {
            directory: &directory,
            variables: &variables,
            files: &unpack::FsParamfiles,
            preferred_encoding: unpack::host_preferred_encoding(),
        },
        &Configuration {
            env,
            shared_files: &files,
            boto_config_credentials,
            embedded_trust: payload_embeds_trust(),
            registry: &registry,
        },
    );
    let environment = cli_error::Environment {
        argv,
        env,
        stdout_is_tty,
        shared_files: &files,
    };
    dispatch(verdict, &parsed, &environment, &directory, &variables)
}
fn terminal_columns(is_terminal: bool) -> Option<usize> {
    #[cfg(unix)]
    {
        is_terminal
            .then(|| command::terminal_columns(io::stdout().as_fd()))
            .flatten()
    }
    #[cfg(windows)]
    {
        let _ = is_terminal;
        command::terminal_columns()
    }
}
fn dispatch(
    verdict: Verdict,
    parsed: &awscli_argparse::ParseResult<'_>,
    environment: &cli_error::Environment<'_, SnapshotEnv>,
    directory: &std::path::Path,
    variables: &HashMap<String, OsString>,
) -> io::Result<Outcome> {
    match verdict {
        Verdict::Python(reason) => Ok(Outcome::Python(reason)),
        Verdict::Failure(failure) => {
            match cli_error::dispose_failure(environment, parsed, &failure) {
                cli_error::Disposition::Python(reason) => Ok(Outcome::Python(reason)),
                cli_error::Disposition::Render(rendering) => {
                    cli_error::render(
                        &mut TextStream::new(io::stderr().lock()),
                        &failure,
                        rendering,
                    )?;
                    Ok(Outcome::Status(
                        cli_error::exit_status(cli_error::Category::from_class(failure.class))
                            as crate::HostExitStatus,
                    ))
                }
            }
        }
        Verdict::Run(run) => {
            if let Some(reason) = cli_error::dispose_native(environment) {
                return Ok(Outcome::Python(reason));
            }
            // Before any native runtime starts, so a Python fallback finds
            // the process as routing left it.
            let preflight = ::command::Preflight {
                env: environment.env,
                variables,
                shared_files: environment.shared_files,
                globals: &run.globals,
                directory,
                settings: &run.settings,
                output: run.output.as_ref(),
                stdout_is_tty: environment.stdout_is_tty,
            };
            if let Err(reason) = run.invocation.preflight(&preflight) {
                return Ok(Outcome::Python(reason));
            }
            let status = crate::bootstrap::run_after_preparation(
                || crate::bootstrap::prepare_native(environment.env),
                || Ok(run_registered(&run, environment, parsed, directory)),
            )?;
            Ok(Outcome::Status(status as crate::HostExitStatus))
        }
    }
}

/// Hands the untouched argv to the embedded Python CLI, which reports the
/// native side's version and names `reason` in every request's User-Agent;
/// native-only mode rejects every fallback, including error rendering. A CRT
/// process lock routing took is released first: the embedded CLI takes it
/// itself, and would read this process holding it as another CLI running the
/// CRT client.
fn run_python(
    env: &SnapshotEnv,
    argv: &[OsString],
    reason: cli_error::PythonReason,
) -> io::Result<crate::HostExitStatus> {
    crt::process_lock::release();
    if cli_router::routing_mode(env.var(cli_router::ROUTING_ENV_VAR))
        == cli_router::RoutingMode::Native
    {
        let refusal = format!(
            "aws: AWS_CLI_NATIVE_ROUTER=native: native implementation unavailable ({}); \
             Python fallback disabled\n",
            reason.name(),
        );
        let _ = TextStream::new(io::stderr()).write_all(refusal.as_bytes());
        return Ok(255);
    }
    crate::python::run(
        python_fallback::Invocation::new(argv)
            .user_agent_version(cli_core::AWS_CLI_VERSION)
            .user_agent_metadata(FALLBACK_METADATA, reason.name()),
    )
}

/// A run of a registry command: its streams buffered as its policy says, and
/// a failure it returns rendered as the native handlers' are.
fn run_registered(
    run: &cli_router::Run,
    environment: &cli_error::Environment<'_, SnapshotEnv>,
    parsed: &awscli_argparse::ParseResult<'_>,
    directory: &std::path::Path,
) -> u8 {
    let format = cli_error::command_failure_format(environment, parsed);
    install_permanent_sigint_watcher();
    log_invocation(run.globals.debug, environment.argv);
    let mut streams = (command_stdout(run.streams), command_stderr(run.streams));
    let outcome = run.invocation.run(&mut ::command::Context {
        env: environment.env,
        shared_files: environment.shared_files,
        globals: &run.globals,
        directory,
        stdout: &mut TextStream::new(&mut streams.0),
        stderr: &mut TextStream::new(&mut streams.1),
    });
    cli_error::forget_unkept_stderr(&mut streams.1);
    let termination = match outcome {
        Ok(status) => cli_error::Termination::Exited(status),
        Err(failure) => report_command_failure(&mut streams.1, &failure, format),
    };
    cli_error::flush_streams_at_exit(&mut streams.0, &mut streams.1, termination)
}
/// A listing's stdout is unlocked and buffered in small pieces, as
/// `s3 ls` writes it; every other command's opens the descriptor with the
/// interpreter's buffer.
fn command_stdout(streams: ::command::StreamPolicy) -> BufferedStream<CommandStdout> {
    match streams {
        ::command::StreamPolicy::Listing => {
            BufferedStream::new(CommandStdout::unlocked(), LISTING_STDOUT_BYTES)
        }
        ::command::StreamPolicy::Transfer | ::command::StreamPolicy::Formatted => {
            BufferedStream::new(
                CommandStdout::open(),
                cli_error::stream_buffer_len(cli_error::StandardStream::Stdout),
            )
        }
    }
}
fn command_stderr(streams: ::command::StreamPolicy) -> BufferedStream<Descriptor> {
    let capacity = match streams {
        ::command::StreamPolicy::Listing => REPORT_STDERR_BYTES,
        ::command::StreamPolicy::Transfer | ::command::StreamPolicy::Formatted => {
            cli_error::stream_buffer_len(cli_error::StandardStream::Stderr)
        }
    };
    BufferedStream::new(Descriptor::stderr(), capacity)
}
fn report_command_failure(
    stderr: &mut BufferedStream<Descriptor>,
    failure: &cli_error::CommandFailure,
    format: cli_error::ErrorFormat,
) -> cli_error::Termination {
    let reported =
        cli_error::render_command_failure(&mut TextStream::new(&mut *stderr), failure, format)
            .and_then(|()| stderr.flush());
    match reported {
        Ok(()) => cli_error::Termination::Exited(cli_error::exit_status(failure.category)),
        Err(_) => cli_error::Termination::Unreported,
    }
}
fn payload() -> &'static [u8] {
    pyload::embedded()
}
fn payload_embeds_trust() -> bool {
    cli_core::client_config::embedded_ca_bundle(payload()).is_some()
}
fn install_permanent_sigint_watcher() {
    if let Ok(watcher) = cli_core::interrupt::install_process_watcher() {
        std::mem::forget(watcher);
    }
}
/// The `--debug` lines every native command starts with: the version, as
/// `CLIDriver.main` logs it, and the arguments.
fn log_invocation(debug: bool, argv: &[OsString]) -> std::sync::Arc<crt::debug::Logger> {
    let logger = crt::debug::Logger::new(debug);
    logger.record(
        "awscli.clidriver",
        &format!("CLI version: aws-cli/{} native", cli_core::AWS_CLI_VERSION),
    );
    logger.arguments(argv);
    logger
}
