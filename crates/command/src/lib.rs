//! The command registry: what the router resolves a parsed lineage to, and
//! the shape of a bound, admitted command. Model-derived commands come from
//! an [`OperationSource`], which supplies their tables, and a [`Binder`],
//! which binds a completed parse; hand-written commands come from an
//! [`Entry`], which supplies its tables, its [`Spec`] and its binder, and
//! overlays the model's commands below a root (a root itself is never an
//! entry's). No service, operation or member is named here except in
//! awscli's own tables copied into [`models`] (argument renames, hidden
//! aliases, the old list cases, the `toplevelbool` event), each recorded
//! with its reason in `xtask/lint/service-exemptions.tsv`.
//! The `s3` commands keep the router's own enum path and are registered
//! only as a pinned grammar ([`Registry::new`]).
#![forbid(unsafe_code)]
pub mod models;
pub mod output;
pub mod patterns;
mod registry;
mod spec;
#[doc(inline)]
pub use output::{OutputFormat, OutputGlobals, OutputSettings, PagerProfile, PagerSettings};
#[doc(inline)]
pub use registry::{Binder, Command, Entry, OperationSource, Registry, Resolution};
pub use spec::{
    Admission, Bound, Context, Invocation, Needs, Preflight, Scope, Spec, StreamPolicy, Target,
};
#[cfg(test)]
mod tests;
