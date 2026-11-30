//! A service's waiters file (`waiters-2.json`), as botocore's
//! `WaiterModel` holds it: the waiter names sorted (`waiter_names`), and
//! each waiter's operation, delay, attempts and acceptors
//! (`SingleWaiterConfig`, `AcceptorConfig`), read once.
//!
//! A waiter the native runner cannot run as botocore runs it is kept with
//! why ([`Refused`]), so its command stays Python's: an entry botocore
//! itself cannot read, a matcher or a state the runner does not know, a
//! `path` expression that does not compile or that may read the parsed
//! response other than through the members it names
//! ([`jmespath::Expression::root_fields`]): botocore's response holds a
//! `ResponseMetadata` the native value does not.
use crate::pyjmespath::Python;
use crate::source::{Kind, LoadError, Source, load_service_model};
use crate::value::{Map, Value};
use std::sync::Arc;

/// A compiled acceptor expression.
pub type Expression = jmespath::Expression<Value>;

/// Every waiter, by name, sorted as `waiter_names` sorts them.
#[derive(Debug, Default)]
pub struct Waiters {
    waiters: Vec<(String, Result<Arc<Waiter>, Refused>)>,
}

/// One waiter: `SingleWaiterConfig`.
#[derive(Debug)]
pub struct Waiter {
    /// The model name of the operation it polls.
    pub operation: String,
    /// Seconds between attempts.
    pub delay: u64,
    pub max_attempts: u64,
    pub acceptors: Vec<Acceptor>,
}

/// One acceptor: `AcceptorConfig`.
#[derive(Debug)]
pub struct Acceptor {
    pub state: State,
    pub matcher: Matcher,
    /// `expected`, as `json.loads` read it.
    pub expected: Value,
    /// `argument`, as the file gives it: the `path` matchers' expression.
    pub argument: Option<String>,
}

/// The state an acceptor moves the waiter to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Success,
    Failure,
    Retry,
}

/// How an acceptor reads the response.
#[derive(Debug)]
pub enum Matcher {
    Path(Expression),
    PathAll(Expression),
    PathAny(Expression),
    Status,
    Error,
}

/// Why the native runner does not run a waiter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused(pub String);

impl Waiters {
    /// `Loader.load_service_model(service, 'waiters-2')`: none for a
    /// service without the file.
    ///
    /// # Errors
    /// The file could not be read, or is not version 2, which
    /// `WaiterModel` refuses as it is built.
    pub fn load(source: &impl Source, service: &str) -> Result<Self, LoadError> {
        let document = match load_service_model(source, service, Kind::Waiters) {
            Ok(document) => document,
            Err(LoadError::DataNotFound(_) | LoadError::UnknownService(_)) => {
                return Ok(Self::default());
            }
            Err(error) => return Err(error),
        };
        Self::from_value(&Value::from_serde(&document.json))
            .ok_or_else(|| LoadError::DataNotFound(format!("{service} waiters")))
    }

    /// The waiters of a version 2 document, or `None` for one `WaiterModel`
    /// refuses.
    pub fn from_value(document: &Value) -> Option<Self> {
        let document = document.as_map()?;
        if !matches!(document.get("version"), Some(Value::Integer(2))) {
            return None;
        }
        let entries = document.get("waiters")?.as_map()?;
        let mut waiters: Vec<(String, Result<Arc<Waiter>, Refused>)> = entries
            .iter()
            .map(|(name, entry)| {
                let waiter = Waiter::from_value(entry).map(Arc::new);
                Some((name.as_str()?.to_owned(), waiter))
            })
            .collect::<Option<_>>()?;
        waiters.sort_by(|(a, _), (b, _)| a.cmp(b));
        Some(Self { waiters })
    }

    /// `waiter_names`, sorted.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.waiters.iter().map(|(name, _)| name.as_str())
    }

    /// The waiter `name`, as the file names it.
    pub fn get(&self, name: &str) -> Option<&Result<Arc<Waiter>, Refused>> {
        let found = self.waiters.iter().find(|(held, _)| held == name);
        found.map(|(_, waiter)| waiter)
    }
}

impl Waiter {
    fn from_value(entry: &Value) -> Result<Self, Refused> {
        let entry = entry.as_map().ok_or_else(|| refused("not an object"))?;
        let operation = match entry.get("operation") {
            Some(Value::String(name)) => name.clone(),
            _ => return Err(refused("operation is not a string")),
        };
        let acceptors = match entry.get("acceptors") {
            Some(Value::List(acceptors)) => acceptors.iter().map(Acceptor::from_value),
            _ => return Err(refused("acceptors is not a list")),
        };
        Ok(Self {
            operation,
            delay: count(entry, "delay")?,
            max_attempts: count(entry, "maxAttempts")?,
            acceptors: acceptors.collect::<Result<_, _>>()?,
        })
    }
}

impl Acceptor {
    fn from_value(acceptor: &Value) -> Result<Self, Refused> {
        let acceptor = acceptor.as_map().ok_or_else(|| refused("acceptor"))?;
        let text = |key: &str| match acceptor.get(key) {
            Some(Value::String(text)) => Ok(text.as_str()),
            _ => Err(refused(key)),
        };
        let state = match text("state")? {
            "success" => State::Success,
            "failure" => State::Failure,
            "retry" => State::Retry,
            other => return Err(refused(other)),
        };
        let argument = match acceptor.get("argument") {
            None => None,
            Some(Value::String(text)) => Some(text.clone()),
            Some(_) => return Err(refused("argument")),
        };
        let path = || compile(argument.as_deref());
        let matcher = match text("matcher")? {
            "path" => Matcher::Path(path()?),
            "pathAll" => Matcher::PathAll(path()?),
            "pathAny" => Matcher::PathAny(path()?),
            "status" => Matcher::Status,
            "error" => Matcher::Error,
            other => return Err(refused(other)),
        };
        let expected = acceptor
            .get("expected")
            .cloned()
            .ok_or_else(|| refused("expected"))?;
        Ok(Self {
            state,
            matcher,
            expected,
            argument,
        })
    }
}

/// A `path` matcher's expression, compiled, when it reads the response
/// only through the members it names, none of them `ResponseMetadata`.
fn compile(argument: Option<&str>) -> Result<Expression, Refused> {
    let text = argument.ok_or_else(|| refused("argument"))?;
    let expression = Expression::parse(&Python, text).map_err(|_| refused(text))?;
    let fields = expression.root_fields().ok_or_else(|| refused(text))?;
    if fields.iter().any(|field| *field == b"ResponseMetadata") {
        return Err(refused(text));
    }
    Ok(expression)
}

/// `delay` or `maxAttempts`: botocore takes any number; the runner, a
/// non-negative integer.
fn count(entry: &Map, key: &str) -> Result<u64, Refused> {
    match entry.get(key) {
        Some(Value::Integer(count)) => u64::try_from(*count).map_err(|_| refused(key)),
        _ => Err(refused(key)),
    }
}

fn refused(why: &str) -> Refused {
    Refused(why.to_owned())
}

#[cfg(test)]
mod tests;
