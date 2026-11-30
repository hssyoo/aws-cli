//! The commands the service models supply, derived for the invocation from
//! botocore's search path, with no list of anything in source: the root
//! table is the model directories with the main table's renames and
//! additions applied (`CLIDriver._build_builtin_commands`,
//! `LazyInitEmitter._apply_main_command_table_ops`), a service's table is
//! its operations through `xform_name` (`ServiceCommand._create_command_table`),
//! and an operation's argument table is its input members and the
//! cross-cutting arguments (`table`). A service's table then takes the
//! edits the pack recorded its table editors making
//! (`Patterns::table_edits`), and `wait`.
use crate::patterns::{
    self, Match, Patterns, Subject, TableEdit, TableOp, pattern_matches, root_table_event,
};
use crate::registry::OperationSource;
use awscli_argparse::tables::{CommandKind, Node, RequiredOverride};
use awscli_argparse::{Argument, CliType, DefaultValue, OsBytes};
use model::paginators::Entry;
use model::schema::OperationSchema;
use model::search::SearchSource;
use model::shapes::Model;
use model::source::{Kind, LoadError, Source};
use model::xform::{SpecialCases, xform_name};
use std::borrow::Cow;
use std::cell::OnceCell;
use std::collections::BTreeMap;

pub mod argedits;
mod table;
pub mod unpack;
#[doc(inline)]
pub use table::{
    ArgDefault, DerivedArgument, Origin, Paging, PagingToken, Table, Unpack, ValueType,
};

/// The tests' parsed paginator entries.
#[cfg(test)]
type Json = serde_json::Value;

/// A loaded service: its model, its command table and its operations'
/// tables, derived once each.
#[derive(Debug)]
pub struct Service {
    pub command: String,
    pub name: String,
    /// Shared: each invocation's client holds it without a copy.
    pub model: std::sync::Arc<Model>,
    /// The CLI names of the model operations the command table holds, in
    /// table order: those its table editors neither delete nor set, and
    /// those they set to a model operation, by its new name.
    pub operations: Vec<String>,
    /// The command table's names: the model operations' names after the
    /// table editors' edits, then `wait` when the service has waiters
    /// (`add_waiters`). A name an editor sets is no model operation.
    pub choices: Vec<String>,
    /// A `building-command-table` handler the derivation does not reproduce
    /// edits the table.
    pub customized: bool,
    /// The model is the payload's alone (`SearchSource::packed`), the one
    /// whose client the pack observed.
    pub packed: bool,
    /// Each of `operations`' index in the model's operations.
    indices: Vec<usize>,
    tables: Vec<OnceCell<Table>>,
    waiters: OnceCell<Option<ServiceWaiters>>,
}

/// The name `add_waiters` gives the command it adds.
pub const WAIT: &str = "wait";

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

/// The events of `command`'s `wait` command as it builds its table and
/// parses (`BasicCommand.__call__`, `WaitCommand._build_subcommand_table`).
fn wait_events(command: &str) -> [String; 3] {
    [
        format!("building-command-table.{command}_{WAIT}"),
        format!("building-arg-table.{command}_{WAIT}"),
        format!("before-building-argument-table-parser.{command}.{WAIT}"),
    ]
}

impl Service {
    /// The model operation the CLI name `operation` stands for, with its
    /// place in `operations`.
    fn position(&self, operation: &str) -> Option<(usize, OperationSchema<'_>)> {
        let index = self.operations.iter().position(|name| name == operation)?;
        let model_index = *self.indices.get(index)?;
        let mut operations = self.model.schema().service().operations();
        Some((index, operations.nth(model_index)?))
    }
    /// The model operation the CLI name `operation` stands for.
    pub fn operation(&self, operation: &str) -> Option<OperationSchema<'_>> {
        self.position(operation).map(|(_, found)| found)
    }
    /// The paginators file's entry for the model operation `operation`
    /// (`PaginatorModel.get_paginator`), parsed once as the service loaded.
    pub fn paginator(&self, operation: &str) -> Option<&Entry> {
        self.model.overlay().paginators.get(operation)
    }
}

/// An append-only list whose values never move, so a borrow of one lives
/// as long as the list.
#[derive(Debug)]
struct Cache<T> {
    value: OnceCell<T>,
    next: OnceCell<Box<Cache<T>>>,
}
impl<T> Default for Cache<T> {
    fn default() -> Self {
        Self {
            value: OnceCell::new(),
            next: OnceCell::new(),
        }
    }
}
impl<T> Cache<T> {
    fn find_or_insert(&self, wanted: impl Fn(&T) -> bool, make: impl FnOnce() -> T) -> &T {
        let mut node = self;
        loop {
            match node.value.get() {
                Some(value) if wanted(value) => return value,
                Some(_) => node = node.next.get_or_init(Box::default),
                None => return node.value.get_or_init(make),
            }
        }
    }
}

/// The commands of the models botocore would load for this invocation.
#[derive(Debug)]
pub struct ModelSource<'a> {
    models: SearchSource<'a>,
    patterns: Patterns,
    special: SpecialCases,
    /// The registry initializers whose edits to a table the derivation
    /// reproduces; any other that a table's events meet customizes it.
    reproduced: Vec<&'static str>,
    roots: OnceCell<Result<BTreeMap<String, String>, LoadError>>,
    services: Cache<(String, Option<Service>)>,
}

/// Why a payload's models cannot be read natively.
#[derive(Debug)]
pub enum SourceError {
    /// The payload has no pattern entry, as a payload packed without the
    /// generator has none, or the entry cannot be read.
    Patterns(String),
    /// The search path cannot be built as Python builds it.
    Search(model::search::SearchError),
    /// botocore's `xform_name` cases cannot be read.
    Xform(model::xform::XformError),
}
impl std::fmt::Display for SourceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Patterns(error) => f.write_str(error),
            Self::Search(error) => error.fmt(f),
            Self::Xform(error) => error.fmt(f),
        }
    }
}
impl std::error::Error for SourceError {}

impl<'a> ModelSource<'a> {
    /// The source of the payload `view`'s models and patterns, over the
    /// search path the CLI builds from `aws_data_path`; `expand` is
    /// `os.path.expanduser(os.path.expandvars(path))` (`SearchSource::for_cli`).
    /// `reproduced` names the registry initializers whose table edits the
    /// derivation reproduces (the CLI's coverage table says which).
    pub fn from_payload(
        view: pyload::View<'a>,
        aws_data_path: Option<&std::ffi::OsStr>,
        expand: &dyn Fn(&[u8]) -> Option<Vec<u8>>,
        reproduced: &[&'static str],
    ) -> Result<Self, SourceError> {
        let entry = model::payload::load_resource(view, crate::patterns::ENTRY)
            .map_err(|error| SourceError::Patterns(error.to_string()))?;
        let patterns =
            Patterns::parse(&entry).map_err(|error| SourceError::Patterns(error.to_string()))?;
        let models =
            SearchSource::for_cli(view, aws_data_path, expand).map_err(SourceError::Search)?;
        let special = SpecialCases::botocore().map_err(SourceError::Xform)?;
        Ok(Self::new(models, patterns, special, reproduced))
    }

    pub fn new(
        models: SearchSource<'a>,
        patterns: Patterns,
        special: SpecialCases,
        reproduced: &[&'static str],
    ) -> Self {
        Self {
            models,
            patterns,
            special,
            reproduced: reproduced.to_vec(),
            roots: OnceCell::new(),
            services: Cache::default(),
        }
    }

    /// `xform_name(name, '-')`: the CLI name of the model name `name`.
    pub fn cli_name(&self, name: &str) -> String {
        xform_name(name, "-", &self.special)
    }

    /// The search path the models come from.
    pub const fn search(&self) -> &SearchSource<'a> {
        &self.models
    }

    pub const fn patterns(&self) -> &Patterns {
        &self.patterns
    }

    /// The model roots by CLI name, each naming its model directory: the
    /// services the search lists, renamed by the main table's renames, less
    /// the names it adds as hand-written commands. Nothing is loaded.
    pub fn roots(&self) -> Result<&BTreeMap<String, String>, &LoadError> {
        self.roots
            .get_or_init(|| {
                let services = self.models.services(Kind::Service)?;
                let mut roots: BTreeMap<String, String> = services
                    .into_iter()
                    .map(|name| (name.clone(), name))
                    .collect();
                for op in &self.patterns.table_ops {
                    match op {
                        TableOp::Rename { from, to } => {
                            if let Some(service) = roots.remove(&**from) {
                                roots.insert(to.to_string(), service);
                            }
                        }
                        TableOp::Add { name, .. } => {
                            roots.remove(&**name);
                        }
                    }
                }
                Ok(roots)
            })
            .as_ref()
    }

    /// The loaded service of the root `command`, once.
    pub fn service(&self, command: &str) -> Option<&Service> {
        let service = self.roots().ok()?.get(command)?;
        let (_, loaded) = self.services.find_or_insert(
            |(name, _)| name == command,
            || (command.to_owned(), self.load(command, service)),
        );
        loaded.as_ref()
    }

    fn load(&self, command: &str, service: &str) -> Option<Service> {
        // A paginators file that cannot be read fails the load, which
        // leaves the service to Python, which fails as it reads it.
        let model = Model::load(&self.models, service).ok()?;
        let packed = self.models.packed(service).ok()?;
        let modeled: Vec<String> = (model.schema().service())
            .operations()
            .map(|operation| xform_name(operation.name(), "-", &self.special))
            .collect();
        let mut table: Vec<(String, Option<usize>)> = modeled
            .iter()
            .enumerate()
            .map(|(index, name)| (name.clone(), Some(index)))
            .collect();
        // An edit naming an operation this model lacks was recorded over
        // another model, so the table is not the one Python builds.
        let mut reproduced = true;
        for edit in self.patterns.table_edits(command) {
            reproduced &= edit_table(&mut table, &modeled, edit);
        }
        if model.overlay().has_waiters(&self.models) {
            edit_table(&mut table, &modeled, &TableEdit::Set(WAIT.into()));
        }
        let choices = table.iter().map(|(name, _)| name.clone()).collect();
        let (operations, indices): (Vec<String>, Vec<usize>) = table
            .into_iter()
            .filter_map(|(name, index)| Some((name, index?)))
            .unzip();
        let tables = operations.iter().map(|_| OnceCell::new()).collect();
        Some(Service {
            customized: !reproduced || self.edits(&[format!("building-command-table.{command}")]),
            packed,
            command: command.to_owned(),
            name: service.to_owned(),
            model: std::sync::Arc::new(model),
            operations,
            choices,
            indices,
            tables,
            waiters: OnceCell::new(),
        })
    }

    /// Whether a registry entry the derivation does not reproduce matches
    /// one of `events` through some pattern. A table editor's are only its
    /// edits of root tables, so one met through any other pattern (an
    /// argument table's, say, where it also registers) is not reproduced
    /// there.
    fn edits(&self, events: &[String]) -> bool {
        self.patterns
            .registry
            .iter()
            .filter(|(pattern, _)| events.iter().any(|event| pattern_matches(pattern, event)))
            .any(|(pattern, entries)| entries.iter().any(|entry| !self.reproduces(entry, pattern)))
    }

    /// Whether the derivation reproduces what `entry`, met through
    /// `pattern`, does to the tables.
    fn reproduces(&self, entry: &patterns::Entry, pattern: &str) -> bool {
        let editor = self
            .patterns
            .table_editors
            .iter()
            .any(|editor| editor.entry == *entry);
        self.reproduced.contains(&entry.name().as_str()) && (!editor || root_table_event(pattern))
    }

    /// The table of `[command, operation]`, derived once.
    pub fn table(&self, command: &str, operation: &str) -> Option<&Table> {
        let service = self.service(command)?;
        let (index, model_operation) = service.position(operation)?;
        Some(
            service
                .tables
                .get(index)?
                .get_or_init(|| self.derive(service, model_operation, &[command, operation])),
        )
    }

    /// The argument table of the `ServiceOperation` `lineage` names, built
    /// on `operation`: its members and the cross-cutting arguments, with
    /// the reproduced edits its table events meet, customized when an
    /// edit there is not reproduced.
    fn derive(&self, service: &Service, operation: OperationSchema<'_>, lineage: &[&str]) -> Table {
        let entry = service.paginator(operation.name());
        let events = argedits::table_events(lineage);
        let mut table = table::derive_edited(operation, entry, &self.special, |table| {
            argedits::apply(table, operation, &self.patterns, &events);
        });
        table.customized |= self.edits(&events);
        table
    }

    /// The `wait` command of the root `command`, when its table holds the
    /// one `add_waiters` adds: the service's waiters, by CLI name.
    pub fn waiters(&self, command: &str) -> Option<&ServiceWaiters> {
        let service = self.service(command)?;
        let wait = || {
            let added = service.choices.iter().any(|name| name == WAIT);
            if !added || service.operations.iter().any(|name| name == WAIT) {
                return None;
            }
            let model = service.model.overlay().load_waiters(&self.models).ok()?;
            // Python builds every waiter's command, and its description
            // from its acceptors, as it builds the table: a waiter it cannot
            // build fails them all, and one the runner refuses keeps them
            // all Python's.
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
                let cli = xform_name(name, "-", &self.special);
                match names.iter_mut().find(|(held, _)| *held == cli) {
                    Some(entry) => entry.1 = name.to_owned(),
                    None => names.push((cli, name.to_owned())),
                }
            }
            let tables = names.iter().map(|_| OnceCell::new()).collect();
            Some(ServiceWaiters {
                model,
                names,
                tables,
                customized: self.edits(&wait_events(command)),
            })
        };
        service.waiters.get_or_init(wait).as_ref()
    }

    /// The argument table of `command wait waiter`: its operation's,
    /// built under the waiter's own table events (`WaiterStateCommand`).
    pub fn waiter_table(&self, command: &str, waiter: &str) -> Option<&Table> {
        let service = self.service(command)?;
        let waiters = self.waiters(command)?;
        let index = waiters.names.iter().position(|(cli, _)| cli == waiter)?;
        let operation = waiters.waiter(waiter)?.operation.as_str();
        let model_operation = (service.model.schema().service())
            .operations()
            .find(|found| found.name() == operation)?;
        let cell = waiters.tables.get(index)?;
        Some(cell.get_or_init(|| self.derive(service, model_operation, &[command, WAIT, waiter])))
    }

    /// The node of `command`'s `wait`: a `BasicCommand` with no arguments
    /// of its own, whose subcommands are the waiters. `None` for a service
    /// without one, or whose `wait` a handler the derivation does not
    /// reproduce edits.
    pub fn wait_node(&self, command: &str) -> Option<Node<'_>> {
        let waiters = self.waiters(command)?;
        if waiters.customized || self.service(command)?.customized {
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
        let table = self.waiter_table(command, waiter)?;
        if table.customized {
            return None;
        }
        let lifts = table
            .overrides
            .iter()
            .map(|&(option, unless_next)| RequiredOverride {
                option,
                unless_next,
            });
        Some(Node {
            name: Cow::Owned(waiter.to_owned()),
            kind: CommandKind::Operation,
            arguments: Cow::Owned(table.arguments.iter().map(argparse).collect()),
            subcommands: None,
            overrides: Cow::Owned(lifts.collect()),
        })
    }

    /// Every pattern that matches the events of `command wait waiter`,
    /// the CLI's for the waiter command and the client's for its
    /// operation, with what it names ([`Patterns::matches`]).
    pub fn waiter_matches(&self, command: &str, waiter: &str) -> Option<Vec<Match>> {
        let service = self.service(command)?;
        let operation = self.waiters(command)?.waiter(waiter)?.operation.clone();
        let cli_operation = self.cli_name(&operation);
        let table = self.waiter_table(command, waiter)?;
        let arguments: Vec<&str> = table
            .arguments
            .iter()
            .map(|argument| &*argument.name)
            .collect();
        let facts = service.model.facts();
        let service_id = facts.hyphenized_service_id().unwrap_or_default();
        let subject = Subject {
            service: &service.name,
            endpoint_prefix: facts.endpoint_prefix().unwrap_or_default(),
            service_id: &service_id,
            command,
            operation: &operation,
            cli_operation: &cli_operation,
            arguments: &arguments,
            packed: service.packed,
        };
        Some(
            self.patterns
                .matches_events(&subject, subject.waiter_events(waiter)),
        )
    }

    /// Every pattern that matches `[command, operation]`'s events, with
    /// what it names ([`Patterns::matches`]).
    pub fn matches(&self, command: &str, operation: &str) -> Option<Vec<Match>> {
        self.with_subject(command, operation, |subject| self.patterns.matches(subject))
    }

    /// The rows `[command, operation]`'s client registers as it is created
    /// that its events meet ([`Patterns::client_handlers`]), by handler.
    pub fn client_handlers(&self, command: &str, operation: &str) -> Option<Vec<String>> {
        self.with_subject(command, operation, |subject| {
            let events = subject.client_events();
            self.patterns
                .client_handlers(subject, &events)
                .into_iter()
                .collect()
        })
    }

    /// `judge` of the subject the pattern matcher reads for `[command,
    /// operation]`.
    fn with_subject<T>(
        &self,
        command: &str,
        operation: &str,
        judge: impl FnOnce(&Subject<'_>) -> T,
    ) -> Option<T> {
        let service = self.service(command)?;
        let table = self.table(command, operation)?;
        let model_operation = service.operation(operation)?;
        let facts = service.model.facts();
        let service_id = facts.hyphenized_service_id().unwrap_or_default();
        let arguments: Vec<&str> = table
            .arguments
            .iter()
            .map(|argument| &*argument.name)
            .collect();
        let subject = Subject {
            service: &service.name,
            endpoint_prefix: facts.endpoint_prefix().unwrap_or_default(),
            service_id: &service_id,
            command,
            operation: model_operation.name(),
            cli_operation: operation,
            arguments: &arguments,
            packed: service.packed,
        };
        Some(judge(&subject))
    }
}

/// One edit of a command table: a set name keeps its place, or is added
/// last, and is no model operation from then on; a deleted name leaves
/// (`OrderedDict.__setitem__`, `__delitem__`). Deleting a name the table
/// lacks only logs (`_remove_commands`).
/// `edit` applied to `table`, whose model operations' CLI names are
/// `modeled`, as a dict assignment or deletion: a name set again keeps its
/// place. False when it names an operation `modeled` lacks.
fn edit_table(
    table: &mut Vec<(String, Option<usize>)>,
    modeled: &[String],
    edit: &TableEdit,
) -> bool {
    let (name, value) = match edit {
        TableEdit::Delete(name) => {
            table.retain(|(held, _)| **held != **name);
            return true;
        }
        TableEdit::Set(name) => (name, None),
        TableEdit::Operation { name, operation } => {
            match modeled.iter().position(|held| **held == **operation) {
                Some(index) => (name, Some(index)),
                None => return false,
            }
        }
    };
    match table.iter_mut().find(|(held, _)| **held == **name) {
        Some((_, index)) => *index = value,
        None => table.push((name.to_string(), value)),
    }
    true
}

/// The argparse form of a derived argument.
fn argparse(argument: &DerivedArgument) -> Argument<'_> {
    Argument {
        name: &argument.name,
        dest: argument.dest.as_deref(),
        positional: argument.positional,
        action: argument.action,
        nargs: argument.nargs,
        constant: argument.constant.map(DefaultValue::String),
        default: match argument.default {
            ArgDefault::Unset => DefaultValue::None,
            // argparse holds the sentinel where a native namespace holds
            // null; binding tells them apart by explicitness.
            ArgDefault::Null | ArgDefault::NotSpecified => DefaultValue::Null,
        },
        choices: argument.choices,
        required: argument.required,
        hidden: argument.hidden,
        value_type: argument.value_type,
        cli_type: match argument.unpack {
            Unpack::AsIs | Unpack::File | Unpack::Shaped => None,
            Unpack::Integer => Some(CliType::UnboundedInteger),
            Unpack::Deferred => Some(CliType::Deferred),
        },
        // A model argument's value reaches botocore as text, so one that
        // is not valid UTF-8 is Python's.
        os_bytes: OsBytes::Refused,
    }
}

impl OperationSource for ModelSource<'_> {
    fn is_root(&self, name: &str) -> bool {
        self.roots().is_ok_and(|roots| roots.contains_key(name))
    }
    fn operations(&self, root: &str) -> Option<Cow<'_, [&str]>> {
        let service = self.service(root)?;
        Some(Cow::Owned(
            service.choices.iter().map(String::as_str).collect(),
        ))
    }
    fn arguments(&self, root: &str, operation: &str) -> Option<Cow<'_, [Argument<'_>]>> {
        let table = self.table(root, operation)?;
        Some(Cow::Owned(table.arguments.iter().map(argparse).collect()))
    }
    fn overrides(&self, root: &str, operation: &str) -> Cow<'_, [RequiredOverride<'_>]> {
        let lifts = self
            .table(root, operation)
            .map_or(&[][..], |table| &table.overrides);
        let lifts = lifts.iter().map(|&(option, unless_next)| RequiredOverride {
            option,
            unless_next,
        });
        Cow::Owned(lifts.collect())
    }
    fn reproduces_failures(&self, root: &str, operation: Option<&str>) -> bool {
        let Some(service) = self.service(root) else {
            return false;
        };
        let Some(operation) = operation else {
            return !service.customized;
        };
        let table = self.table(root, operation);
        !service.customized && table.is_some_and(|table| !table.customized)
    }
}

#[cfg(test)]
mod tests;
