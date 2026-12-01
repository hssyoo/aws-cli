//! The engine's two errors: a document it refuses, which displays which
//! document with [`DecodeError::detail`] saying why, and an evaluation
//! that fails.
use std::fmt;

/// Which document failed to decode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Document {
    /// An `endpoint-rule-set-1.json`.
    RuleSet,
    /// A `partitions.json`.
    Partitions,
}

/// A rule set or partitions document the engine refuses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodeError {
    document: Document,
    detail: Box<str>,
}

impl DecodeError {
    pub(crate) fn rule_set(detail: impl Into<Box<str>>) -> Self {
        Self {
            document: Document::RuleSet,
            detail: detail.into(),
        }
    }
    pub(crate) fn partitions(detail: impl Into<Box<str>>) -> Self {
        Self {
            document: Document::Partitions,
            detail: detail.into(),
        }
    }
    /// The document that failed.
    pub fn document(&self) -> Document {
        self.document
    }
    /// What the decoder refused, for diagnostics.
    pub fn detail(&self) -> &str {
        &self.detail
    }
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self.document {
            Document::RuleSet => "invalid endpoint ruleset",
            Document::Partitions => "invalid endpoint partitions",
        })
    }
}

impl std::error::Error for DecodeError {}

/// An evaluation that ends without an endpoint or a rule's error. Either
/// botocore's provider raises `EndpointResolutionError` here, and the error
/// displays its text (a parameter of the wrong type, no matching rule, a
/// function's argument check), or it raises another exception (a
/// `KeyError`, a `TypeError`), which the engine does not reproduce and
/// leaves to the Python route ([`EvalError::is_unsupported`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvalError {
    unsupported: bool,
    text: Box<str>,
}

impl EvalError {
    /// `EndpointResolutionError(msg=text)`.
    pub(crate) fn resolution(text: impl Into<Box<str>>) -> Self {
        Self {
            unsupported: false,
            text: text.into(),
        }
    }
    /// What botocore raises another exception for, said in `detail`.
    pub(crate) fn unsupported(detail: impl Into<Box<str>>) -> Self {
        Self {
            unsupported: true,
            text: detail.into(),
        }
    }
    /// botocore's message, or what the engine leaves to Python.
    pub fn detail(&self) -> &str {
        &self.text
    }
    /// Whether botocore's provider raises something other than
    /// `EndpointResolutionError` here, which the engine leaves to Python.
    pub fn is_unsupported(&self) -> bool {
        self.unsupported
    }
}

impl fmt::Display for EvalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

impl std::error::Error for EvalError {}
