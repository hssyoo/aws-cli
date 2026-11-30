//! Resolving a lineage to what binds it, and supplying the parse's
//! command tables.
use crate::spec::{Admission, Bound, Spec, StreamPolicy};
use awscli_argparse::CliType;
use awscli_argparse::tables::{self, CommandKind, Node, RequiredOverride, Roots, Tables};
use awscli_argparse::{Argument, ParseResult};
use cli_core::cli_error::PythonReason;
use std::borrow::Cow;

/// The commands a model supplies: `aws <service> <operation>`, derived for
/// the invocation. Tables and names borrow from the source, which holds
/// whatever it loaded for as long as the parse needs them.
pub trait OperationSource: std::fmt::Debug {
    /// Whether `name` is a root this source derives, cheaply: no model is
    /// loaded for the answer.
    fn is_root(&self, name: &str) -> bool;
    /// The operation names of `root` in command-table order, or `None` when
    /// the source derives no such root. They are the choices of its
    /// `operation` argument and the candidates of its close matches.
    fn operations(&self, root: &str) -> Option<Cow<'_, [&str]>>;
    /// The argument table of `[root, operation]`, or `None` for a pair the
    /// source does not derive.
    fn arguments(&self, root: &str, operation: &str) -> Option<Cow<'_, [Argument<'_>]>>;
    /// The options that lift `[root, operation]`'s required arguments.
    fn overrides(&self, root: &str, operation: &str) -> Cow<'_, [RequiredOverride<'_>]>;
    /// Whether the parse failures of `root` (no operation) or of
    /// `[root, operation]` are ones the derived tables reproduce byte for
    /// byte, so they render natively.
    fn reproduces_failures(&self, root: &str, operation: Option<&str>) -> bool;
}

/// What binds the completed parse of a source's operation to an
/// invocation, and says what it needs, or names why Python runs it.
pub trait Binder: std::fmt::Debug {
    fn bind(&self, parsed: &ParseResult<'_>) -> Result<Bound, Admission>;
    /// Whether, for a parse the unpack loop failed, a handler of the
    /// operation raises or writes first: one on `operation-args-parsed`, or
    /// an argument's `add_to_params` ahead of the failing one in
    /// `_build_call_parameters`. Python then reports what comes first.
    fn precedes_unpack_failure(&self, parsed: &ParseResult<'_>) -> bool;
    /// Whether the command leaves its option `dest` to Python whatever its
    /// value, so a parse whose values stopped there names the option, not
    /// the value: by default, an option whose every value only Python binds
    /// ([`CliType::Deferred`]).
    fn defers_option(&self, parsed: &ParseResult<'_>, dest: &str) -> bool {
        table_defers(parsed, dest)
    }
}

/// Whether the parsed command's table marks its option `dest` as one only
/// Python binds ([`CliType::Deferred`]).
fn table_defers(parsed: &ParseResult<'_>, dest: &str) -> bool {
    parsed.lineage.last().is_some_and(|command| {
        command.arguments.iter().any(|argument| {
            argument.cli_type == Some(CliType::Deferred) && argument.matches_dest(dest)
        })
    })
}

/// A hand-written command, overlaid on the roots as Python's command
/// table is: keyed by lineage at any depth, the root table's included, it
/// supplies the node of a child its parent's table holds, adding one a
/// table editor added (a model root keeps its operations) or replacing
/// one, and binds the commands it declares. The registry resolves an entry's command as it
/// resolves a model operation, and the router routes both through the
/// same stages, reading only the [`Spec`].
pub trait Entry: std::fmt::Debug {
    /// The node of the child `name` of the command `lineage` names,
    /// outermost first, when this entry supplies it: a root when
    /// `lineage` is empty.
    fn subcommand(&self, lineage: &[&str], name: &str) -> Option<Node<'_>>;
    /// What the command `lineage` names declares, when this entry binds it.
    fn spec(&self, lineage: &[&str]) -> Option<Spec>;
    /// Whether a parse failure at `lineage`, below a root, is one this
    /// entry's tables reproduce byte for byte, so it renders natively.
    fn reproduces_failures(&self, _lineage: &[&str]) -> bool {
        false
    }
    /// What binds the completed parse of a command [`Entry::spec`]
    /// declares.
    fn binder(&self) -> &dyn Binder;
}

/// A static command tree as an entry: it supplies its root's node and every
/// node below it, from the tree, and declares and binds none of them. A
/// hand-written command's entry serves its grammar through one; a tool that
/// only parses registers the grammar alone.
#[derive(Debug, Clone, Copy)]
pub struct Grammar(pub &'static tables::Command<'static>);
impl Entry for Grammar {
    fn subcommand(&self, lineage: &[&str], name: &str) -> Option<Node<'_>> {
        let tree = tables::Pinned(std::slice::from_ref(&self.0));
        if lineage.is_empty() {
            tree.root(name)
        } else {
            tree.subcommand(lineage, name)
        }
    }
    fn spec(&self, _lineage: &[&str]) -> Option<Spec> {
        None
    }
    fn binder(&self) -> &dyn Binder {
        self
    }
}
impl Binder for Grammar {
    fn bind(&self, _parsed: &ParseResult<'_>) -> Result<Bound, Admission> {
        Err(Admission::Python(PythonReason::UnsupportedSubcommand))
    }
    fn precedes_unpack_failure(&self, _parsed: &ParseResult<'_>) -> bool {
        false
    }
}

/// The root table: the entries, then a model source, in that precedence,
/// so an entry claims its lineage, a root included, before the model does.
#[derive(Debug, Clone, Copy)]
pub struct Registry<'s> {
    source: Option<&'s dyn OperationSource>,
    binder: Option<&'s dyn Binder>,
    entries: &'s [&'s dyn Entry],
    models_unavailable: bool,
}

/// What a parsed lineage resolves to.
#[derive(Debug, Clone, Copy)]
pub enum Resolution<'r> {
    /// A command the registry binds: an operation of a model source, or
    /// an entry's command.
    Command(Command<'r>),
    /// Nothing the registry binds: a group alone, or an unknown lineage.
    Unknown,
}

/// A resolved command, whichever provider supplies it.
#[derive(Debug, Clone, Copy)]
pub struct Command<'r> {
    /// Its names, outermost first.
    pub lineage: &'r [&'r str],
    pub spec: Spec,
    binder: Option<&'r dyn Binder>,
}
impl Command<'_> {
    /// How the command's streams are buffered.
    pub const fn streams(&self) -> StreamPolicy {
        self.spec.streams
    }
    /// Bind the completed parse through the provider's binder. A registry
    /// without one (the derivation tool's) parses its source's commands and
    /// binds none.
    pub fn bind(&self, parsed: &ParseResult<'_>) -> Result<Bound, Admission> {
        match self.binder {
            Some(binder) => binder.bind(parsed),
            None => Err(Admission::Python(PythonReason::UnsupportedSubcommand)),
        }
    }
    /// See [`Binder::precedes_unpack_failure`]; a registry without a
    /// binder binds nothing, so nothing of its precedes a failure.
    pub fn precedes_unpack_failure(&self, parsed: &ParseResult<'_>) -> bool {
        self.binder
            .is_some_and(|binder| binder.precedes_unpack_failure(parsed))
    }
    /// See [`Binder::defers_option`]; without a binder, the table says.
    pub fn defers_option(&self, parsed: &ParseResult<'_>, dest: &str) -> bool {
        match self.binder {
            Some(binder) => binder.defers_option(parsed, dest),
            None => table_defers(parsed, dest),
        }
    }
}

impl<'s> Registry<'s> {
    /// A registry over an optional model `source`.
    pub const fn new(source: Option<&'s dyn OperationSource>) -> Self {
        Self {
            source,
            binder: None,
            entries: &[],
            models_unavailable: false,
        }
    }
    /// This registry, overlaid with `entries`.
    pub const fn with_entries(self, entries: &'s [&'s dyn Entry]) -> Self {
        Self { entries, ..self }
    }
    /// This registry, recording that its model source could not be built:
    /// a word no entry claims may then be a model command.
    pub const fn without_models(self) -> Self {
        Self {
            models_unavailable: true,
            ..self
        }
    }
    /// Why Python runs a command word no root claims: an unknown command,
    /// or one the unavailable model source might have derived.
    pub const fn unknown_command_reason(&self) -> PythonReason {
        if self.models_unavailable {
            PythonReason::ModelSourceUnavailable
        } else {
            PythonReason::UnsupportedCommand
        }
    }
    /// This registry, binding its source's operations through `binder`.
    pub const fn with_binder(self, binder: &'s dyn Binder) -> Self {
        Self {
            binder: Some(binder),
            ..self
        }
    }
    /// The parse's tables: the globals and this registry's roots.
    pub fn tables(&self) -> Tables<'_> {
        Tables {
            globals: tables::GLOBALS,
            roots: self,
        }
    }
    /// Whether `name` is a root of any kind.
    pub fn is_root(&self, name: &str) -> bool {
        self.entry(&[name]).is_some() || self.source.is_some_and(|source| source.is_root(name))
    }
    /// What `lineage`, outermost first, resolves to.
    pub fn resolve<'r>(&'r self, lineage: &'r [&'r str]) -> Resolution<'r> {
        // The entry that supplies the command's node is the one that says
        // what it is, a group it declares nothing for included.
        if let Some(entry) = self.entry(lineage) {
            return entry.spec(lineage).map_or(Resolution::Unknown, |spec| {
                Resolution::Command(Command {
                    lineage,
                    spec,
                    binder: Some(entry.binder()),
                })
            });
        }
        let Some((root, rest)) = lineage.split_first() else {
            return Resolution::Unknown;
        };
        // Below a root an entry supplies, the model derives nothing.
        if self.entry(&[root]).is_some() {
            return Resolution::Unknown;
        }
        match (self.source, rest) {
            (Some(source), [name]) if source.arguments(root, name).is_some() => {
                Resolution::Command(Command {
                    lineage,
                    spec: Spec::OPERATION,
                    binder: self.binder,
                })
            }
            _ => Resolution::Unknown,
        }
    }
    /// The entry that supplies the command `lineage` names, if any.
    fn entry(&self, lineage: &[&str]) -> Option<&'s dyn Entry> {
        let (name, parent) = lineage.split_last()?;
        let mut entries = self.entries.iter().copied();
        entries.find(|entry| entry.subcommand(parent, name).is_some())
    }
    /// Whether a parse failure at `lineage` is one the registry's own
    /// tables reproduce, and so renders natively: at a source's root, whose
    /// ServiceArgParser takes only the operation, at one of its
    /// operations, or where an entry says its tables reproduce it.
    pub fn reproduces_failures(&self, lineage: &[&str]) -> bool {
        if let Some(entry) = self.entry(lineage) {
            return entry.reproduces_failures(lineage);
        }
        // Below a root an entry supplies, the model derives nothing.
        if lineage
            .first()
            .is_some_and(|root| self.entry(&[root]).is_some())
        {
            return false;
        }
        match (self.source, lineage) {
            (Some(source), [root]) => {
                source.is_root(root) && source.reproduces_failures(root, None)
            }
            (Some(source), [root, name]) => {
                source.arguments(root, name).is_some()
                    && source.reproduces_failures(root, Some(name))
            }
            _ => false,
        }
    }
}

impl<'a, 's: 'a> Roots<'a> for Registry<'s> {
    fn root(&self, name: &str) -> Option<Node<'a>> {
        let mut entries = self.entries.iter();
        if let Some(node) = entries.find_map(|entry| entry.subcommand(&[], name)) {
            return Some(node);
        }
        let source = self.source?;
        Some(Node {
            name: Cow::Owned(name.to_owned()),
            kind: CommandKind::Service,
            arguments: Cow::Borrowed(&[]),
            subcommands: Some(source.operations(name)?),
            overrides: Cow::Borrowed(&[]),
        })
    }
    fn subcommand(&self, lineage: &[&str], name: &str) -> Option<Node<'a>> {
        let (root, rest) = lineage.split_first()?;
        let mut entries = self.entries.iter();
        if let Some(node) = entries.find_map(|entry| entry.subcommand(lineage, name)) {
            return Some(node);
        }
        // Below a root an entry supplies, only entries supply children.
        let source = self.source?;
        if !rest.is_empty() || self.entry(&[root]).is_some() {
            return None;
        }
        Some(Node {
            name: Cow::Owned(name.to_owned()),
            kind: CommandKind::Operation,
            arguments: source.arguments(root, name)?,
            subcommands: None,
            overrides: source.overrides(root, name),
        })
    }
}
