//! `aws <service> wait <waiter>`, the first hand-written command on the
//! registry's slot ([`command::Entry`]): the `wait` command `add_waiters`
//! adds to a service with waiters (awscli/customizations/waiters.py), one
//! subcommand per waiter, each a `WaiterStateCommand` whose table is its
//! operation's and whose `WaiterCaller` polls the operation through a
//! client until the waiter is done (`client::waiter`), printing nothing.
//!
//! The tables are the model source's ([`ModelSource::wait_node`],
//! [`ModelSource::waiter_node`]); admission is the operation's, under the
//! waiter's events ([`crate::admit::admit_waiter`]); the invocation is the
//! operation's ([`crate::invoke::ServiceInvocation`]), its call a wait.
//! A bare `wait`, help and every parse failure stay Python's.
use crate::ServiceSource;
use crate::admit::Outcome;
use awscli_argparse::ParseResult;
use awscli_argparse::tables::Node;
use cli_core::cli_error::PythonReason;
use command::models::{ModelSource, Origin, WAIT};
use command::{Admission, Binder, Bound, Entry, Spec};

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
            [root] if name == WAIT => self.models().wait_node(root),
            [root, wait] if *wait == WAIT => self.models().waiter_node(root, name),
            _ => None,
        }
    }

    /// A waiter's client is its operation's, and its binding compiles
    /// `--query`, which nothing searches.
    fn spec(&self, lineage: &[&str]) -> Option<Spec> {
        let [root, wait, waiter] = lineage else {
            return None;
        };
        (*wait == WAIT && self.models().waiter_node(root, waiter).is_some())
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
        let waiters = models.waiters(&root.name).ok_or_else(unsupported)?;
        let name = waiters.name(&waiter.name).ok_or_else(unsupported)?;
        let config = waiters.waiter(&waiter.name).ok_or_else(unsupported)?;
        let table = models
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
        let outcome = crate::admit::admit_waiter(models, self.source.customizations(), parsed)
            .map_err(python)?;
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
