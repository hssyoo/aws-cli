//! Which Python customizations the native route stands in for, and on
//! what basis: the one CLI-side table.
//!
//! The matcher (`command::patterns`) lists every registry pattern, builtin
//! row and client-creation row that an invocation's events meet. Each must
//! be covered, or the invocation is Python's (`UnportedCustomization`):
//!
//! - a botocore builtin or client-creation row by a `replaces` list of a
//!   client [`Customization`] in scope, which the `client` and
//!   `customizations` crates own;
//! - an awscli registry initializer by a [`Row`] of [`CLI`], which this
//!   crate owns, reached by one pattern or, for a table editor, by any root
//!   command's table event ([`Reached`]).
//!
//! A row says two things. [`TableEdit`]: whether the derived tables
//! reproduce what the initializer does to them, which the derivation reads
//! ([`table_edits`], handed to `command::models::ModelSource`); an edit
//! they do not reproduce marks the table customized, so its parse failures
//! are Python's. [`Basis`]: why the invocation needs no Python for it when
//! it runs, which tests check: an `Implemented` path names an item that
//! exists, and an `Inert` row's refusal is the verdict of a case that would
//! make the initializer act (`coverage::tests`'s
//! `every_inert_refusal_refuses_where_the_initializer_acts`, and
//! `every_core_router_refusal_refuses_where_the_customization_acts` for the
//! client customizations' router refusals).
//!
//! An initializer is keyed by the pattern it was reached through because
//! the lazy emitter imports it the first time any of its patterns matches
//! (`LazyInitEmitter._ensure_initialized`), and what it then registers acts
//! on its own events: `cloudfront`'s, reached through `top-level-args-parsed`
//! alone, registers handlers for that service's operations and one
//! `context.update` on the shared event.
use cli_core::cli_error::PythonReason;
use client::hooks::{Basis, Refusal, RouterReason};
use client::runtime_plugin::Customization;
use command::patterns::{Match, MatchKind, root_table_event};

/// Whether the derived tables reproduce what an initializer does to them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableEdit {
    /// It edits no table an operation's parse reads.
    None,
    /// It edits one, as the derivation reproduces: `how`.
    Reproduced { how: &'static str },
}

/// The registry patterns through which a row covers its initializer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reached {
    /// This one pattern.
    Pattern(&'static str),
    /// Any root command's table event (`building-command-table.<command>`),
    /// whichever command it is: a table editor's.
    ///
    /// Keying such an initializer by each pattern it is listed under would
    /// add nothing but a row per service upstream lists it for: the lazy
    /// emitter calls an initializer once, with the emitter alone
    /// (`fn(self)`, lazy_emitter.py:125-137), so what it registers does not
    /// depend on the pattern that reached it. A table editor registers
    /// nothing but handlers on root command tables, which the pack records
    /// by running it from the source the fallback runs
    /// (`command::patterns::TableEditor`), and the derived table applies
    /// each where the lazy emitter would run it
    /// (`command::patterns::Patterns::table_edits`). The pack refuses an
    /// editor listed under any other pattern or registering on any other
    /// event, and the shape is checked here too: a pattern of this shape is
    /// met only by a root's own table event, and an editor met through any
    /// other pattern is still uncovered.
    RootTable,
    /// `building-argument-table.<portion>` for each event portion of
    /// argrename's two maps (`command::models::argedits::ARGUMENT_RENAMES`
    /// and `HIDDEN_ALIASES`, ported whole): the services and operations it
    /// renames arguments of, and no other pattern.
    Renames,
}

impl Reached {
    /// Whether a match through `pattern` is one of these.
    pub fn by(self, pattern: &str) -> bool {
        match self {
            Self::Pattern(own) => own == pattern,
            Self::RootTable => root_table_event(pattern),
            Self::Renames => pattern
                .strip_prefix("building-argument-table.")
                .is_some_and(|portion| {
                    command::models::argedits::rename_portions().any(|own| own == portion)
                }),
        }
    }
}

/// One awscli initializer and the registry patterns it is reached by: what
/// it does to the tables, and the basis for running without it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Row {
    pub reached: Reached,
    pub entry: &'static str,
    pub table: TableEdit,
    pub basis: Basis,
}

/// The lazy emitter applies `MAIN_COMMAND_TABLE_OPS` in place of every
/// `building-command-table.main` initializer and marks them initialized, so
/// none is imported (lazy_emitter.py:73-113); the root table applies the
/// same list.
const fn main_table(entry: &'static str) -> Row {
    Row {
        reached: Reached::Pattern("building-command-table.main"),
        entry,
        table: TableEdit::None,
        basis: Basis::Implemented {
            at: "command::models::ModelSource::roots",
        },
    }
}

/// A table editor that sets hand-written commands on one service's table
/// (`command_table[name] = ...`), as the pack recorded it: `how` names
/// each. The derivation sets each where the handler does, so a name it
/// adds is no operation of the source and a model operation it replaces
/// is one no longer; invoking either is Python's (the parse resolves it to
/// no operation: `UnsupportedCommand`, as for `wizard`), and the service's
/// other operations are untouched. What else the
/// initializer registers is on the other patterns it is listed under,
/// which this row does not reach.
const fn sets_commands(entry: &'static str, how: &'static str) -> Row {
    Row {
        reached: Reached::RootTable,
        entry,
        table: TableEdit::Reproduced { how },
        basis: Basis::Implemented {
            at: "command::models::edit_table",
        },
    }
}

const SESSION: &str = "session-initialized";
const ARGUMENT_TABLE: &str = "building-argument-table";
const COMMAND_TABLE: &str = "building-command-table";
/// The router's verdict for a [`RouterReason`] a refusal names.
pub const fn python_reason(reason: RouterReason) -> PythonReason {
    match reason {
        RouterReason::ClientSetting => PythonReason::ClientSetting,
        RouterReason::CommandAlias => PythonReason::CommandAlias,
        RouterReason::CredentialForm => PythonReason::CredentialForm,
        RouterReason::HistoryEnabled => PythonReason::HistoryEnabled,
        RouterReason::UnsupportedCommand => PythonReason::UnsupportedCommand,
        RouterReason::UnsupportedOption => PythonReason::UnsupportedOption,
        RouterReason::UnsupportedSubcommand => PythonReason::UnsupportedSubcommand,
    }
}

const OPTION: Refusal = Refusal::Router(RouterReason::UnsupportedOption);

/// The awscli initializers every model operation reaches, with their
/// bases. One reached by any other pattern is uncovered.
pub static CLI: &[Row] = &[
    main_table("awscli.customizations.s3.s3.register_s3_main"),
    main_table("awscli.customizations.dynamodb.ddb.register_ddb"),
    main_table("awscli.customizations.configure.configure.register_configure_cmd"),
    main_table("awscli.customizations.codedeploy.codedeploy.register_rename_codedeploy"),
    main_table("awscli.customizations.configservice.rename_cmd.register_rename_config"),
    main_table("awscli.customizations.history.register_history_commands"),
    main_table("awscli.customizations.devcommands.register_dev_commands"),
    main_table("awscli.customizations.login.register_login_cmds"),
    main_table("awscli.customizations.update.register_update_command"),
    Row {
        reached: Reached::Pattern(ARGUMENT_TABLE),
        entry: "awscli.customizations.cliinput.register_cli_input_args",
        table: TableEdit::Reproduced {
            how: "the cross-cutting --cli-input-json and --cli-input-yaml",
        },
        // CliInputArgument merges a value into the call only when one is
        // given (cliinput.py:59); both options unpack as Unpack::Deferred.
        basis: Basis::Inert {
            acts_when: "--cli-input-json or --cli-input-yaml is supplied",
            refused_as: OPTION,
        },
    },
    Row {
        reached: Reached::Pattern(ARGUMENT_TABLE),
        entry: "awscli.customizations.paginate.register_pagination",
        table: TableEdit::Reproduced {
            how: "the paging options of a paginated operation",
        },
        // unify_paging_params returns for an operation without a paginator
        // (paginate.py:133-145). For one with, bind runs the handlers it
        // registers (check_should_enable_pagination,
        // ensure_paging_params_not_set,
        // check_should_enable_pagination_call_parameters) and
        // PageArgument.add_to_params, and the invocation pages through
        // client::paginate::PageIterator as _make_client_call does
        // (paginate.py:133-432, clidriver.py:1140); admission refuses a
        // paginator entry the native paginator does not run. Its
        // doc-description handler writes help, which is Python's.
        basis: Basis::Implemented {
            at: "service_command::invoke::paged::run",
        },
    },
    Row {
        reached: Reached::Pattern(ARGUMENT_TABLE),
        entry: "awscli.customizations.generatecliskeleton.register_generate_cli_skeleton",
        table: TableEdit::Reproduced {
            how: "--generate-cli-skeleton and its required-argument override",
        },
        // generate_skeleton returns without a value
        // (generatecliskeleton.py:94-97); the option unpacks as Deferred.
        basis: Basis::Inert {
            acts_when: "--generate-cli-skeleton is supplied",
            refused_as: OPTION,
        },
    },
    Row {
        reached: Reached::Pattern("building-argument-table.*"),
        entry: "awscli.customizations.streamingoutputarg.register_streaming_output_arg",
        table: TableEdit::Reproduced {
            how: "outfile for a streaming output",
        },
        // add_streaming_output_arg adds `outfile` for a streaming output
        // (streamingoutputarg.py:25-36), whose save_file writes the
        // streamed member and removes it from the response (:105-120).
        basis: Basis::Implemented {
            at: "service_command::invoke::ServiceInvocation::save_file",
        },
    },
    Row {
        reached: Reached::Pattern(COMMAND_TABLE),
        entry: "awscli.customizations.waiters.register_add_waiters",
        table: TableEdit::Reproduced {
            how: "`wait` for a service with waiters",
        },
        // add_waiters adds `wait` to the service's table and returns for an
        // operation's own, whose command object has no service_model
        // (waiters.py:28-45), and for `wait`'s, whose has none either; the
        // derived table adds the same `wait`, whose waiters run on the
        // registry's slot (`service_command::wait`).
        basis: Basis::Implemented {
            at: "model::overlay::BotocoreOverlay::has_waiters",
        },
    },
    Row {
        reached: Reached::Pattern(COMMAND_TABLE),
        entry: "awscli.alias.register_alias_commands",
        table: TableEdit::Reproduced {
            how: "nothing without an alias under the command",
        },
        // AliasSubCommandInjector.on_building_command_table (alias.py:166).
        basis: Basis::Inert {
            acts_when: "the alias file defines aliases under the command's tree",
            refused_as: Refusal::Router(RouterReason::CommandAlias),
        },
    },
    Row {
        reached: Reached::Pattern(SESSION),
        entry: "awscli.paramfile.register_init_uri_param_handler",
        table: TableEdit::None,
        // file:// and fileb:// read as get_paramfile reads them
        // (LOCAL_PREFIX_MAP, paramfile.py:34,103); a read native cannot
        // match is deferred (UnsupportedValue).
        basis: Basis::Implemented {
            at: "awscli_argparse::unpack::unpack",
        },
    },
    Row {
        reached: Reached::Pattern(SESSION),
        entry: "awscli.customizations.binaryformat.register_init_binary_formatter",
        table: TableEdit::None,
        // Its input decoder acts on a supplied blob member
        // (base64_decode_input_blobs, binaryformat.py:38), which unpacks as
        // Deferred, or on a blob inside a structured value, which the
        // unpacker defers (UnsupportedValue); its output parser is the client's identity blob hook
        // (invoke::cli_parse_hooks); an unknown cli_binary_format is a
        // ClientSetting refusal.
        basis: Basis::Inert {
            acts_when: "a blob member is supplied",
            refused_as: OPTION,
        },
    },
    Row {
        reached: Reached::Pattern(SESSION),
        entry: "awscli.clidriver.register_no_pager_handler",
        table: TableEdit::None,
        // no_pager_handler clears the pager setting (clidriver.py:233).
        basis: Basis::Implemented {
            at: "format::pager::destination",
        },
    },
    Row {
        reached: Reached::Pattern(SESSION),
        entry: "awscli.customizations.assumerole.register_assume_role_provider",
        table: TableEdit::None,
        // It sets the assume-role provider's cache (assumerole.py:19).
        basis: Basis::Inert {
            acts_when: "the credential chain reaches the assume-role provider",
            refused_as: Refusal::Router(RouterReason::CredentialForm),
        },
    },
    Row {
        reached: Reached::Pattern(SESSION),
        entry: "awscli.customizations.timestampformat.register_timestamp_format",
        table: TableEdit::None,
        // add_timestamp_parser (timestampformat.py:49).
        basis: Basis::Implemented {
            at: "format::timestamps::TimestampParser",
        },
    },
    Row {
        reached: Reached::Pattern(SESSION),
        entry: "awscli.customizations.history.register_history_mode",
        table: TableEdit::None,
        // attach_history_handler (history/__init__.py:49).
        basis: Basis::Inert {
            acts_when: "cli_history is enabled",
            refused_as: Refusal::Router(RouterReason::HistoryEnabled),
        },
    },
    Row {
        reached: Reached::Pattern(SESSION),
        entry: "awscli.customizations.sso.register_sso_commands",
        table: TableEdit::None,
        // inject_json_file_cache sets the SSO provider's cache
        // (sso/__init__.py:38); its other handler sets `sso`'s login and
        // logout, which no row covers: sso's operations are unsigned, and
        // the native User-Agent lacks the feature id botocore records for
        // them (`g`), so they stay Python's.
        basis: Basis::Inert {
            acts_when: "the credential chain reaches the SSO provider",
            refused_as: Refusal::Router(RouterReason::CredentialForm),
        },
    },
    Row {
        reached: Reached::Pattern("top-level-args-parsed"),
        entry: "awscli.customizations.globalargs.register_parse_global_args",
        table: TableEdit::None,
        // resolve_types, no_sign_request, resolve_verify_ssl and the timeout
        // handlers (globalargs.py:25).
        basis: Basis::Implemented {
            at: "cli_core::client_config::resolve_settings",
        },
    },
    Row {
        reached: Reached::Pattern("top-level-args-parsed"),
        entry: "awscli.customizations.cloudfront.register",
        table: TableEdit::None,
        // Its only handler on this event is `context.update`, recording the
        // parsed globals, which only update-distribution's
        // --default-root-object reads (cloudfront/__init__.py:61-78,
        // arguments.py:135-153). The argument is the initializer's own, set
        // through update-distribution's argument-table pattern, which no row
        // covers: the derived table lacks it and is customized, so giving it
        // is a parse failure Python reproduces.
        basis: Basis::Inert {
            acts_when: "cloudfront update-distribution is given --default-root-object",
            refused_as: Refusal::Router(RouterReason::UnsupportedSubcommand),
        },
    },
    Row {
        reached: Reached::Pattern("process-cli-arg"),
        entry: "awscli.argprocess.register_param_shorthand_parser",
        table: TableEdit::None,
        // ParamShorthandParser and its BackCompatVisitor, and the
        // unpack_cli_arg it falls back to (argprocess.py:282-450): a
        // structured member's value is unpacked natively, by shape; what
        // the unpacker does not reproduce is deferred (UnsupportedValue).
        basis: Basis::Implemented {
            at: "command::models::unpack::unpack",
        },
    },
    Row {
        reached: Reached::Renames,
        entry: "awscli.customizations.argrename.register_arg_renames",
        table: TableEdit::Reproduced {
            how: "each rename and hidden alias of the operation's table event, in order",
        },
        // rename_arg and hidden_alias act on the table alone
        // (argrename.py); a renamed argument keeps its member and binds
        // under it, a boolean through the dest it was built with.
        basis: Basis::Implemented {
            at: "command::models::argedits::apply",
        },
    },
    Row {
        reached: Reached::Pattern("building-argument-table.ec2.*"),
        entry: "awscli.customizations.toplevelbool.register_bool_params",
        table: TableEdit::Reproduced {
            how: "--flag and --no-flag for each structure(Value: boolean) member",
        },
        // pull_up_bool edits the table; the pairs bind {"Value": true} and
        // {"Value": false}, and validate_boolean_mutex_groups' error on
        // operation-args-parsed.ec2.* is raised first (toplevelbool.py).
        basis: Basis::Implemented {
            at: "service_command::bind::bind",
        },
    },
    // The table editors. Their handlers act on the building of a table,
    // never on an invocation's arguments or calls, and the derived table
    // holds what they leave in it.
    Row {
        reached: Reached::RootTable,
        entry: "awscli.customizations.removals.register_removals",
        table: TableEdit::Reproduced {
            how: "the operations each `_remove_commands` handler deletes",
        },
        // The derivation deletes the operations each `_remove_commands`
        // handler deletes from its service's table, so they parse as invalid
        // choices and are no operation of the source; CommandRemover
        // registers nothing else (removals.py:28-154).
        basis: Basis::Implemented {
            at: "command::models::edit_table",
        },
    },
    Row {
        reached: Reached::RootTable,
        entry: "awscli.customizations.wizard.commands.register_wizard_commands",
        table: TableEdit::Reproduced {
            how: "`wizard`, after the operations and before `wait`",
        },
        // The derivation sets `wizard` where `_add_wizard_command` does, and
        // `wizard-dev` on cli-dev, a hand-written table; neither is an
        // operation of the source, so invoking one is Python's
        // (wizard/commands.py:18-40, wizard/devcommands.py:18-21).
        basis: Basis::Implemented {
            at: "command::models::edit_table",
        },
    },
    // The command adders: each sets one service's hand-written commands,
    // and nothing else on a root table. Those also listed under other
    // patterns (cloudfront, codedeploy, datapipeline, emr, rds's split)
    // register handlers there that act on the operations those patterns
    // name, which stay uncovered (emr's parser hook names every emr
    // operation).
    sets_commands(
        "awscli.customizations.cloudformation.initialize",
        "cloudformation's package and deploy",
    ),
    sets_commands(
        "awscli.customizations.cloudfront.register",
        "cloudfront's sign and sign-cookies",
    ),
    sets_commands(
        "awscli.customizations.cloudtrail.initialize",
        "cloudtrail's validate-logs and verify-query-results",
    ),
    sets_commands(
        "awscli.customizations.codeartifact.register_codeartifact_commands",
        "codeartifact's login",
    ),
    sets_commands(
        "awscli.customizations.codecommit.initialize",
        "codecommit's credential-helper",
    ),
    sets_commands(
        "awscli.customizations.codedeploy.codedeploy.register_codedeploy",
        "deploy's push, register, deregister, install and uninstall",
    ),
    sets_commands(
        "awscli.customizations.configservice.getstatus.register_get_status",
        "configservice's get-status",
    ),
    sets_commands(
        "awscli.customizations.configservice.subscribe.register_subscribe",
        "configservice's subscribe",
    ),
    sets_commands(
        "awscli.customizations.datapipeline.register_customizations",
        "datapipeline's list-runs and create-default-roles",
    ),
    sets_commands(
        "awscli.customizations.dlm.dlm.dlm_initialize",
        "dlm's create-default-role",
    ),
    sets_commands(
        "awscli.customizations.dsql.register_dsql_customizations",
        "dsql's generate-db-connect-auth-token and generate-db-connect-admin-auth-token",
    ),
    sets_commands(
        "awscli.customizations.ec2instanceconnect.register_ec2_instance_connect_commands",
        "ec2-instance-connect's open-tunnel and ssh",
    ),
    sets_commands(
        "awscli.customizations.ecr.register_ecr_commands",
        "ecr's get-login-password",
    ),
    sets_commands(
        "awscli.customizations.ecr_public.register_ecr_public_commands",
        "ecr-public's get-login-password",
    ),
    sets_commands(
        "awscli.customizations.ecs.initialize",
        "ecs's deploy and monitor-express-gateway-service, and execute-command in place of \
         the operation",
    ),
    sets_commands(
        "awscli.customizations.eks.initialize",
        "eks's update-kubeconfig and get-token",
    ),
    sets_commands(
        "awscli.customizations.emr.emr.emr_initialize",
        "emr's sixteen high-level commands, describe-cluster and add-instance-groups in \
         place of the operations",
    ),
    sets_commands(
        "awscli.customizations.emrcontainers.initialize",
        "emr-containers' update-role-trust-policy, create-role-associations and \
         delete-role-associations",
    ),
    sets_commands(
        "awscli.customizations.gamelift.register_gamelift_commands",
        "gamelift's upload-build and get-game-session-log",
    ),
    sets_commands(
        "awscli.customizations.lambdaweb.register_lambda_web_commands",
        "lambda-web's deploy",
    ),
    sets_commands(
        "awscli.customizations.lightsail.initialize",
        "lightsail's push-container-image",
    ),
    sets_commands(
        "awscli.customizations.logs.register_logs_commands",
        "logs' tail, and start-live-tail in place of the operation",
    ),
    sets_commands(
        "awscli.customizations.rds.register_add_generate_db_auth_token",
        "rds's generate-db-auth-token",
    ),
    sets_commands(
        "awscli.customizations.rds.register_rds_modify_split",
        "rds's modify-option-group deleted, and add-option-to-option-group and \
         remove-option-from-option-group",
    ),
    sets_commands(
        "awscli.customizations.servicecatalog.register_servicecatalog_commands",
        "servicecatalog's generate",
    ),
    sets_commands(
        "awscli.customizations.sessionmanager.register_ssm_session",
        "ssm's start-session in place of the operation",
    ),
    // The renamers: each reads its own table, which then holds only its
    // model's operations, and gives some of them new names (the pack
    // records each as the operation it runs).
    sets_commands(
        "awscli.customizations.agenttoolkit.register_agent_toolkit_commands",
        "agent-toolkit's three kept operations, two renamed, and its six hand-written commands",
    ),
    sets_commands(
        "awscli.customizations.cloudwatch.register_rename_otel_commands",
        "cloudwatch's otel names for the o-tel operations, which stay as hidden aliases",
    ),
    sets_commands(
        "awscli.customizations.signin.register_rename_signin_commands",
        "signin's oauth2 names for the o-auth2 operations; create-o-auth2-token stays as a \
         hidden alias",
    ),
];

/// The initializers whose table edits the derived tables reproduce, which
/// the derivation does not count as customizing a table.
pub fn table_edits() -> Vec<&'static str> {
    CLI.iter()
        .filter(|row| matches!(row.table, TableEdit::Reproduced { .. }))
        .map(|row| row.entry)
        .collect()
}

/// The first match nothing covers: no [`CLI`] row for a registry
/// initializer reached through its pattern, and no `replaces` of a
/// customization in scope for `service` and `operation` (model names) for a
/// botocore row.
pub fn uncovered<'m>(
    matches: &'m [Match],
    customizations: &[&Customization],
    service: &str,
    operation: &str,
) -> Option<&'m Match> {
    matches.iter().find(|found| match found.kind {
        MatchKind::Registry => !CLI
            .iter()
            .any(|row| row.entry == found.name && row.reached.by(&found.pattern)),
        MatchKind::Builtin | MatchKind::Client => !customizations.iter().any(|customization| {
            customization.scope.matches(service, operation)
                && customization
                    .replaces
                    .iter()
                    .any(|(name, _)| *name == found.name.as_str())
        }),
    })
}

#[cfg(test)]
mod tests;
