//! The route of every command the registry resolves: an operation of a
//! model source or an entry's command, judged by what its
//! [`::command::Spec`] declares and nothing else of what it is, through
//! one list of stages: globals, completion, binding, settings admission,
//! the output format, the endpoint checks, the client's settings
//! ([`::command::Invocation::client`]), the session's start, and what the
//! command takes once it started ([`::command::Invocation::session_started`]).
//! The prologue (session fallback, alias rule) ran in the caller.
use super::*;
use ::command::Resolution;

/// [`route_parsed`], past the alias rule.
pub(super) fn route<E: EnvMap>(
    result: &mut ParseResult<'_>,
    unpack: &unpack::Environment<'_>,
    config: &Configuration<'_, E>,
) -> Verdict {
    let owned: Vec<String> = result
        .lineage
        .iter()
        .map(|node| node.name.to_string())
        .collect();
    let names: Vec<&str> = owned.iter().map(String::as_str).collect();
    let Resolution::Command(command) = config.registry.resolve(&names) else {
        return Verdict::Python(PythonReason::UnsupportedSubcommand);
    };
    if let Some(reason) = globals::route_parsed_unsupported_global(result, &command.spec) {
        return Verdict::Python(reason);
    }
    // Which of a command's options bind natively is its binder's to say:
    // a supplied option it defers is named as an option, any other
    // deferred value as a value.
    if awscli_argparse::complete(result, unpack) {
        return Verdict::Python(deferred_reason(result, &command));
    }
    if let Outcome::Failure(failure) = &result.outcome {
        if let Some(reason) = globals::query_precedes_failure(result) {
            return Verdict::Python(reason);
        }
        // The leftover check and the unpack loop are the parse's last
        // stages; a table the derivation does not reproduce leaves their
        // failures to Python too.
        if !config.registry.reproduces_failures(&names) {
            return Verdict::Python(PythonReason::UnsupportedSubcommand);
        }
        if result.stage == awscli_argparse::chain::Stage::Unpack
            && command.precedes_unpack_failure(result)
        {
            return Verdict::Python(PythonReason::PagingHandler);
        }
        return session_start(result, config).unwrap_or(Verdict::Failure(failure.clone()));
    }
    let mut verdict = admit(result, config, command, unpack.directory);
    if let Verdict::Run(run) = &mut verdict {
        if let Some(started) = session_start(result, config) {
            return started;
        }
        if let Err(reason) = run.invocation.session_started() {
            return Verdict::Python(reason);
        }
    }
    verdict
}

/// Why the unpack loop stopped: at an option the command's binder leaves to
/// Python whatever its value ([`::command::Binder::defers_option`]), or at
/// a value native cannot read.
fn deferred_reason(result: &ParseResult<'_>, command: &::command::Command<'_>) -> PythonReason {
    let deferred =
        (result.stopped_dest.as_deref()).is_some_and(|dest| command.defers_option(result, dest));
    if deferred {
        PythonReason::UnsupportedOption
    } else {
        PythonReason::UnsupportedValue
    }
}

/// Bind the completed parse, then judge what the bound command needs.
fn admit<E: EnvMap>(
    result: &ParseResult<'_>,
    config: &Configuration<'_, E>,
    command: ::command::Command<'_>,
    directory: &std::path::Path,
) -> Verdict {
    let ::command::Bound {
        mut invocation,
        needs,
    } = match command.bind(result) {
        Ok(bound) => bound,
        Err(::command::Admission::Python(reason)) => return Verdict::Python(reason),
    };
    let streams = command.streams();
    let ns = &result.globals.namespace;
    let globals = bind_globals(ns);
    let output = match settings(config, &globals, ns, &command.spec) {
        Ok(output) => output,
        Err(reason) => return Verdict::Python(reason),
    };
    let service = &needs.service;
    if let Some(reason) = endpoint_refusal(config, &globals, ns, service) {
        return Verdict::Python(reason);
    }
    let lineage = lineage_names(result).join(".");
    let resolved = invocation.client(&::command::ClientStage {
        env: config.env,
        files: config.shared_files,
        globals: &globals,
        directory,
        embedded_trust: config.embedded_trust,
        service,
        command: &lineage,
    });
    match resolved {
        Ok(settings) => Verdict::Run(Box::new(Run {
            globals,
            invocation,
            needs,
            streams,
            settings,
            output,
        })),
        Err(reason) => Verdict::Python(reason),
    }
}

/// The settings stage: the decision table's rows for the command's
/// scope, then, for a formatted response, how it prints, resolved once
/// ([`::command::OutputSettings`]). The client's own settings resolve after
/// the endpoint checks ([`::command::Invocation::client`]).
fn settings<E: EnvMap>(
    config: &Configuration<'_, E>,
    globals: &Globals,
    ns: &Namespace,
    spec: &::command::Spec,
) -> Result<Option<::command::OutputSettings>, PythonReason> {
    let refused = effective_config::admit(&effective_config::Inputs {
        env: config.env,
        shared_files: config.shared_files,
        cli_profile: globals.profile.as_deref(),
        cli_error_format: ns.string("cli_error_format"),
        scope: spec.scope,
        boto_config_credentials: config.boto_config_credentials,
    });
    if let Some(reason) = refused {
        return Err(reason);
    }
    if spec.output == ::command::Output::Raw {
        return Ok(None);
    }
    let output = ns
        .value("output")
        .filter(|value| !value.is_null())
        .map(|value| value.as_str());
    let local_offset =
        cli_core::local_zone::LocalZone::system().and_then(|zone| zone.fixed_offset());
    ::command::OutputSettings::resolve(
        config.env,
        config.shared_files,
        &::command::OutputGlobals {
            output,
            no_cli_pager: ns.boolean("no_cli_pager"),
            profile: globals.profile.as_deref(),
        },
        local_offset,
    )
    .map(Some)
}
