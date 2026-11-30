//! The derived tables in the form `cargo xtask check-argparse --derived`
//! compares with the AWS CLI's own (`tests/argparse/argtables.py`).
use awscli_argparse::chain::Outcome;
use awscli_argparse::{Action, Nargs, Options, ValueType};
use command::models::{ArgDefault, DerivedArgument, Table};
use command::{Entry, Registry};
use serde_json::{Map, Value as Json, json};
use service_command::{ServiceSource, WaitCommands};

fn action(action: Action) -> &'static str {
    match action {
        Action::Store => "store",
        Action::StoreTrue => "store_true",
        Action::StoreFalse => "store_false",
        Action::Append => "append",
        Action::AppendNamed => "append_named",
        Action::Command => "command",
        Action::Version => "version",
    }
}

fn nargs(nargs: Option<Nargs>) -> Json {
    match nargs {
        None => Json::Null,
        Some(Nargs::Optional) => "?".into(),
        Some(Nargs::ZeroOrMore) => "*".into(),
        Some(Nargs::OneOrMore) => "+".into(),
        Some(Nargs::Count(count)) => count.into(),
    }
}

/// One argument as argparse holds it, with the table object's facts.
pub fn argument(argument: &DerivedArgument) -> Json {
    let dest = argument
        .dest
        .as_deref()
        .map_or_else(|| argument.name.replace('-', "_"), str::to_owned);
    json!({
        "name": &*argument.name,
        "positional": argument.positional,
        "action": action(argument.action),
        "nargs": nargs(argument.nargs),
        "const": argument.constant,
        // `plain_json` of `toplevelbool`'s sentinel is its type's name.
        "default": match argument.default {
            ArgDefault::Unset | ArgDefault::Null => Json::Null,
            ArgDefault::NotSpecified => "<object>".into(),
        },
        "choices": argument.choices,
        "dest": dest,
        "required": argument.required || (argument.positional && argument.nargs.is_none()),
        "type": argument.value_type.map(|value_type| match value_type {
            ValueType::Int => "int",
            ValueType::Float => "float",
        }),
        "hidden": argument.hidden,
        "cli_type_name": &*argument.cli_type_name,
    })
}

/// An operation's table, with what decides whether it renders natively.
fn table(table: &Table) -> Json {
    let arguments: Vec<Json> = table.arguments.iter().map(argument).collect();
    json!({"customized": table.customized, "typed": table.typed(), "arguments": arguments})
}

/// Why the router runs `[command, name]` on Python, for a name the parse
/// over `registry` leaves unresolved at `command`'s table (a choice that is
/// no operation: a command an editor sets, `wait`, `wizard`); `None` for
/// one it parses or fails natively.
fn routed(registry: &Registry<'_>, command: &str, name: &str) -> Option<&'static str> {
    let argv = [command.to_owned(), name.to_owned()];
    let parsed = awscli_argparse::parse(&argv, &Options::default(), &registry.tables());
    match parsed.outcome {
        Outcome::Unresolved {
            command: unresolved,
            ..
        } if unresolved == name => Some(registry.unknown_command_reason().name()),
        _ => None,
    }
}

/// The model roots, and for each of `commands` that is one, its table and
/// its operations' tables with what decides whether they render natively,
/// why the router leaves each of its other choices to Python (over the
/// CLI's registry: the source and its `wait` entries), and its `wait`
/// command's waiters and their tables, or null for none.
pub fn tables(service_source: &ServiceSource<'_>, commands: &[String]) -> Json {
    let source = service_source.models();
    let wait = WaitCommands::new(service_source);
    let s3 = command::Grammar(&awscli_argparse::tables::S3);
    let entries: [&dyn Entry; 2] = [&s3, &wait];
    let registry = Registry::new(Some(source))
        .with_binder(service_source)
        .with_entries(&entries);
    let roots: Vec<&str> = source
        .roots()
        .map(|roots| roots.keys().map(String::as_str).collect())
        .unwrap_or_default();
    let mut services = Map::new();
    for command in commands {
        let Some(service) = source.service(command) else {
            services.insert(command.clone(), Json::Null);
            continue;
        };
        let operations: Map<String, Json> = (service.operations.iter())
            .filter_map(|name| Some((name.clone(), table(source.table(command, name)?))))
            .collect();
        let waiters = service_source.waiters(command).map(|waiters| {
            let operations: Map<String, Json> = (waiters.choices())
                .filter_map(|name| {
                    let waiter = service_source.waiter_table(command, name)?;
                    Some((name.to_owned(), table(waiter)))
                })
                .collect();
            json!({"customized": waiters.customized,
                   "choices": waiters.choices().collect::<Vec<_>>(),
                   "operations": operations})
        });
        let routed: Map<String, Json> = (service.choices.iter())
            .filter(|name| !service.operations.contains(name))
            .filter_map(|name| Some((name.clone(), routed(&registry, command, name)?.into())))
            .collect();
        services.insert(
            command.clone(),
            json!({"customized": service.customized, "choices": &service.choices,
                   "operations": operations, "routed": routed, "waiters": waiters}),
        );
    }
    json!({"roots": roots, "services": services})
}

#[cfg(test)]
mod tests;
