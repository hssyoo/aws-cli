//! `aws <service> wait <waiter>`, the first hand-written command on the
//! registry's slot ([`command::Entry`]): the `wait` command `add_waiters`
//! adds to a service with waiters (awscli/customizations/waiters.py), one
//! subcommand per waiter, each a `WaiterStateCommand` whose table is its
//! operation's and whose `WaiterCaller` polls the operation through a
//! client until the waiter is done (`client::waiter`), printing nothing.
//!
//! The tables are the waiters' operations', which the model source
//! derives under each waiter's lineage ([`ServiceSource::wait_node`],
//! [`ServiceSource::waiter_node`]); admission is the operation's, under the
//! waiter's events ([`crate::admit::admit_waiter`]); the invocation is the
//! operation's ([`crate::invoke::ServiceInvocation`]), its call a wait.
//! A bare `wait`, help and every parse failure stay Python's.
use crate::ServiceSource;
use crate::admit::Outcome;
use awscli_argparse::ParseResult;
use awscli_argparse::tables::{CommandKind, Node};
use cli_core::cli_error::PythonReason;
use command::models::{ModelSource, Origin, Table, WAIT};
use command::patterns::{Match, basic_command_events};
use command::{Admission, Binder, Bound, Entry, Spec};
use std::borrow::Cow;
use std::cell::OnceCell;

/// A service's `wait` command: the waiters file, and its subcommands,
/// `xform_name(name, '-')` of each waiter's name, in `waiter_names` order
/// (`build_all_waiter_state_cmds`), each with the waiter it runs.
#[derive(Debug)]
pub struct ServiceWaiters {
    pub model: model::waiters::Waiters,
    /// Each subcommand's name and its waiter's, in table order.
    pub names: Vec<(String, String)>,
    /// A handler of the `wait` command's own events the derivation does
    /// not reproduce edits its tables.
    pub customized: bool,
    tables: Vec<OnceCell<Table>>,
}

impl ServiceWaiters {
    /// The subcommands' names, in table order.
    pub fn choices(&self) -> impl Iterator<Item = &str> {
        self.names.iter().map(|(cli, _)| cli.as_str())
    }
    /// The waiter the subcommand `cli` runs, by the name the file gives it.
    pub fn name(&self, cli: &str) -> Option<&str> {
        let found = self.names.iter().find(|(held, _)| held == cli);
        found.map(|(_, name)| name.as_str())
    }
    /// The waiter the subcommand `cli` runs, when the runner runs it.
    pub fn waiter(&self, cli: &str) -> Option<&std::sync::Arc<model::waiters::Waiter>> {
        self.model.get(self.name(cli)?)?.as_ref().ok()
    }
}

impl ServiceSource<'_> {
    /// The `wait` command of the root `command`, when its table holds the
    /// one `add_waiters` adds: the service's waiters, by CLI name.
    pub fn waiters(&self, command: &str) -> Option<&ServiceWaiters> {
        let (_, waiters) = self.waiters.find_or_insert(
            |(name, _)| name == command,
            || (command.to_owned(), load_waiters(self.models(), command)),
        );
        waiters.as_ref()
    }

    /// The argument table of `command wait waiter`: its operation's,
    /// built under the waiter's own table events (`WaiterStateCommand`).
    pub fn waiter_table(&self, command: &str, waiter: &str) -> Option<&Table> {
        let waiters = self.waiters(command)?;
        let index = waiters.names.iter().position(|(cli, _)| cli == waiter)?;
        let operation = waiters.waiter(waiter)?.operation.as_str();
        let cell = waiters.tables.get(index)?;
        if let Some(table) = cell.get() {
            return Some(table);
        }
        let table = (self.models()).subcommand_table(&[command, WAIT, waiter], operation)?;
        Some(cell.get_or_init(|| table))
    }

    /// The node of `command`'s `wait`: a `BasicCommand` with no arguments
    /// of its own, whose subcommands are the waiters. `None` for a service
    /// without one, or whose `wait` a handler the derivation does not
    /// reproduce edits.
    pub fn wait_node(&self, command: &str) -> Option<Node<'_>> {
        let waiters = self.waiters(command)?;
        if waiters.customized || self.models().service(command)?.customized {
            return None;
        }
        Some(Node {
            name: Cow::Borrowed(WAIT),
            kind: CommandKind::Basic,
            arguments: Cow::Borrowed(&[]),
            subcommands: Some(Cow::Owned(waiters.choices().collect())),
            overrides: Cow::Borrowed(&[]),
        })
    }

    /// The node of `command wait waiter`: a `ServiceOperation` over the
    /// waiter's table. `None` for a table the derivation does not
    /// reproduce.
    pub fn waiter_node(&self, command: &str, waiter: &str) -> Option<Node<'_>> {
        self.wait_node(command)?;
        command::models::operation_node(waiter, self.waiter_table(command, waiter)?)
    }

    /// Every pattern that matches the events of `command wait waiter`,
    /// the CLI's for the waiter command and the client's for its
    /// operation, with what it names.
    pub fn waiter_matches(&self, command: &str, waiter: &str) -> Option<Vec<Match>> {
        let operation = self.waiters(command)?.waiter(waiter)?.operation.as_str();
        let table = self.waiter_table(command, waiter)?;
        (self.models()).lineage_matches(&[command, WAIT, waiter], operation, table)
    }
}

/// The waiters of `command`'s service, when its table has the `wait`
/// `add_waiters` adds and every waiter runs.
fn load_waiters(models: &ModelSource<'_>, command: &str) -> Option<ServiceWaiters> {
    let service = models.service(command)?;
    let added = service.choices.iter().any(|name| name == WAIT);
    if !added || service.operations.iter().any(|name| name == WAIT) {
        return None;
    }
    let model = service.model.overlay().load_waiters(models.search()).ok()?;
    // Python builds every waiter's command, and its description from its
    // acceptors, as it builds the table: a waiter it cannot build fails
    // them all, and one the runner refuses keeps them all Python's.
    let operations: Vec<&str> = (service.model.schema().service())
        .operations()
        .map(|operation| operation.name())
        .collect();
    let runs = model.names().all(|name| {
        matches!(model.get(name), Some(Ok(waiter))
            if operations.contains(&waiter.operation.as_str()))
    });
    if !runs {
        return None;
    }
    let mut names: Vec<(String, String)> = Vec::new();
    for name in model.names() {
        let cli = models.cli_name(name);
        match names.iter_mut().find(|(held, _)| *held == cli) {
            Some(entry) => entry.1 = name.to_owned(),
            None => names.push((cli, name.to_owned())),
        }
    }
    let tables = names.iter().map(|_| OnceCell::new()).collect();
    // `BasicCommand.__call__` and `WaitCommand._build_subcommand_table`.
    let customized = models.customizes(&basic_command_events(&[command, WAIT]));
    Some(ServiceWaiters {
        model,
        names,
        tables,
        customized,
    })
}

/// The `wait` commands of a [`ServiceSource`]'s services.
#[derive(Debug, Clone, Copy)]
pub struct WaitCommands<'s, 'a> {
    source: &'s ServiceSource<'a>,
}

impl<'s, 'a> WaitCommands<'s, 'a> {
    pub const fn new(source: &'s ServiceSource<'a>) -> Self {
        Self { source }
    }

    fn models(&self) -> &'s ModelSource<'a> {
        self.source.models()
    }
}

impl Entry for WaitCommands<'_, '_> {
    fn subcommand(&self, lineage: &[&str], name: &str) -> Option<Node<'_>> {
        match lineage {
            [root] if name == WAIT => self.source.wait_node(root),
            [root, wait] if *wait == WAIT => self.source.waiter_node(root, name),
            _ => None,
        }
    }

    /// A waiter's client is its operation's, and its binding compiles
    /// `--query`, which nothing searches.
    fn spec(&self, lineage: &[&str]) -> Option<Spec> {
        let [root, wait, waiter] = lineage else {
            return None;
        };
        (*wait == WAIT && self.source.waiter_node(root, waiter).is_some())
            .then_some(Spec::OPERATION)
    }

    fn binder(&self) -> &dyn Binder {
        self
    }
}

impl Binder for WaitCommands<'_, '_> {
    fn bind(&self, parsed: &ParseResult<'_>) -> Result<Bound, Admission> {
        let python = |reason| Admission::Python(reason);
        // `resolve_types` compiles `--query` before the command parses; a
        // waiter prints nothing for it to search.
        if let Some(text) = parsed.globals.namespace.string("query") {
            crate::query::Query::compile(text).map_err(python)?;
        }
        let [root, _, waiter] = parsed.lineage.as_slice() else {
            return Err(python(PythonReason::UnsupportedSubcommand));
        };
        let models = self.models();
        let unsupported = || python(PythonReason::UnsupportedSubcommand);
        let waiters = self.source.waiters(&root.name).ok_or_else(unsupported)?;
        let name = waiters.name(&waiter.name).ok_or_else(unsupported)?;
        let config = waiters.waiter(&waiter.name).ok_or_else(unsupported)?;
        let table = (self.source)
            .waiter_table(&root.name, &waiter.name)
            .ok_or_else(unsupported)?;
        // A page option puts `PaginationConfig` in the waiter's call, which
        // botocore refuses as an unknown parameter.
        let paged = table.arguments.iter().any(|argument| {
            matches!(
                argument.origin,
                Origin::StartingToken | Origin::PageSize | Origin::MaxItems
            ) && parsed.args.namespace.is_explicit(&dest(argument))
        });
        if paged {
            return Err(python(PythonReason::Paginator));
        }
        let service = models.service(&root.name).ok_or_else(unsupported)?;
        // The acceptors read the response's `Error` as the error's; an
        // output member of that name is one only Python tells apart.
        let output = (service.model.schema().service())
            .operation(&config.operation)
            .and_then(|operation| operation.output());
        if output.is_some_and(|shape| shape.member("Error").is_some()) {
            return Err(python(PythonReason::UnsupportedSubcommand));
        }
        let outcome = crate::admit::admit_waiter(self.source, parsed).map_err(python)?;
        let admitted = match outcome {
            Outcome::Call(admitted) if admitted.outfile.is_none() => *admitted,
            Outcome::Call(_) => return Err(python(PythonReason::UnsupportedOption)),
            Outcome::Raised { failure, .. } => {
                return Ok(self.source.raised(&root.name, failure));
            }
        };
        let (invocation, needs) = self.source.invocation(admitted, None)?;
        let invocation = invocation.waiting(name.to_owned(), std::sync::Arc::clone(config));
        Ok(Bound {
            invocation: Box::new(invocation),
            needs,
        })
    }

    fn precedes_unpack_failure(&self, _parsed: &ParseResult<'_>) -> bool {
        false
    }
}

/// The dest argparse gives `argument`.
fn dest(argument: &command::models::DerivedArgument) -> String {
    argument
        .dest
        .as_deref()
        .map_or_else(|| argument.name.replace('-', "_"), str::to_owned)
}

#[cfg(test)]
mod tests;
