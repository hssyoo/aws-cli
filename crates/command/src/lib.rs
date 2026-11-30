//! The command registry: what the router resolves a parsed lineage to, and
//! the shape of a bound, admitted command. Model-derived commands come from
//! an [`OperationSource`], which supplies their tables, and a [`Binder`],
//! which binds a completed parse; hand-written commands come from an
//! [`Entry`], which supplies its tables, its [`Spec`] and its binder, and
//! overlays the model's roots and the commands below them, a root of its
//! own included. No service, operation or member is named here except in
//! awscli's own tables copied into [`models`] (argument renames, hidden
//! aliases, the old list cases, the `toplevelbool` event), each recorded
//! with its reason in `xtask/lint/service-exemptions.tsv`.
#![forbid(unsafe_code)]
pub mod models;
pub mod output;
pub mod patterns;
mod registry;
mod spec;
#[doc(inline)]
pub use output::{OutputFormat, OutputGlobals, OutputSettings, PagerProfile, PagerSettings};
#[doc(inline)]
pub use registry::{Binder, Command, Entry, Grammar, OperationSource, Registry, Resolution};
pub use spec::{
    Admission, Bound, ClientStage, Context, Global, Invocation, Needs, Output, Preflight, Scope,
    Spec, StreamPolicy,
};
#[cfg(test)]
mod tests;
