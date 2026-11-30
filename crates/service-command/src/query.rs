//! `--query`, as `globalargs._resolve_query` compiles it
//! (`jmespath.compile`) and the formatter searches with it, on the
//! `jmespath` engine over the response's [`Value`]s.
//!
//! An expression the engine could evaluate other than Python does is
//! refused up front, before any request, so that Python runs the command
//! and prints what it prints:
//! - one that does not compile: Python reports its `ParamValidationError`;
//! - one nested deeper than [`NESTING_LIMIT`]: Python's parser and
//!   interpreter recurse, and raise `RecursionError` long before the
//!   engine's stack runs out;
//! - an expression reference anywhere but the argument that `sort_by`,
//!   `min_by`, `max_by` and `map` evaluate it as ([`EXPREF_ARGUMENTS`]):
//!   elsewhere Python holds the reference as a value, whose text names its
//!   address;
//! - `merge()`, which Python lets read a list of pairs the engine refuses;
//! - an unknown function name, which Python raises for only once it calls
//!   the function, after what it evaluated before.
//!
//! What the engine still differs in is documented with it, and reaches no
//! response a model parses: NaN identity, and NaN in a sort of 64 or more
//! items. A lone surrogate in the expression is not Unicode, which the
//! parse hands to Python.
use cli_core::cli_error::PythonReason;
use format::PythonError;
use jmespath::{Expression, Feature, Subset};
use model::pyjmespath::Python;
use model::value::Value;

/// A compiled `--query`.
#[derive(Debug)]
pub struct Query(Expression<Value>);

/// The deepest nesting admitted: the count of the characters that open a
/// level (`(`, `[`, `{`, `!`, `&`), literals included. Python's default
/// recursion limit of 1000 frames, with about four frames a level, stays
/// out of reach.
pub const NESTING_LIMIT: usize = 100;

/// Every construct of the language but expression references.
const WITHOUT_EXPREF: &[Feature] = &[
    Feature::Identifier,
    Feature::Subexpression,
    Feature::Index,
    Feature::Slice,
    Feature::ListWildcard,
    Feature::ObjectWildcard,
    Feature::Filter,
    Feature::Flatten,
    Feature::Current,
    Feature::Literal,
    Feature::MultiSelectList,
    Feature::MultiSelectHash,
    Feature::Logic,
    Feature::Pipe,
    Feature::Comparator,
    Feature::Function,
];

/// jmespath 1.0.1's functions but `merge`.
const FUNCTIONS: &[&str] = &[
    "abs",
    "avg",
    "ceil",
    "contains",
    "ends_with",
    "floor",
    "join",
    "keys",
    "length",
    "map",
    "max",
    "max_by",
    "min",
    "min_by",
    "not_null",
    "reverse",
    "sort",
    "sort_by",
    "starts_with",
    "sum",
    "to_array",
    "to_number",
    "to_string",
    "type",
    "values",
];

/// The functions that evaluate an expression reference, and the argument
/// it is. An expression reference takes everything up to the argument's
/// end (its binding power is 0), so one so placed is the argument.
const EXPREF_ARGUMENTS: &[(&str, usize)] =
    &[("sort_by", 1), ("min_by", 1), ("max_by", 1), ("map", 0)];

/// The language as the native route evaluates `--query`: expression
/// references only as [`EXPREF_ARGUMENTS`].
const QUERY: Subset = Subset {
    features: WITHOUT_EXPREF,
    functions: FUNCTIONS,
    expref_arguments: EXPREF_ARGUMENTS,
};

impl Query {
    /// `jmespath.compile(text)`, within what the native route evaluates.
    ///
    /// # Errors
    /// The command is Python's: the expression does not compile, or is
    /// outside what the native route evaluates as Python does.
    pub fn compile(text: &str) -> Result<Self, PythonReason> {
        let refused = PythonReason::PythonOnlyGlobal;
        if nesting(text) > NESTING_LIMIT {
            return Err(refused);
        }
        let expression = Expression::parse(&Python, text).map_err(|_| refused)?;
        expression.check(&QUERY).map_err(|_| refused)?;
        Ok(Self(expression))
    }
}

impl format::Query for Query {
    fn search(&self, value: &Value) -> Result<Value, PythonError> {
        match self.0.search(&Python, value) {
            Ok(found) => Ok(found.into_owned()),
            Err(error) => Err(PythonError {
                message: error.message().to_owned(),
            }),
        }
    }
}

/// The count of characters in `text` that open a level of nesting.
fn nesting(text: &str) -> usize {
    text.bytes().filter(|byte| b"([{!&".contains(byte)).count()
}

#[cfg(test)]
mod tests;
