//! botocore's waiter (`botocore/waiter.py`) over [`Client::send`]: one
//! operation polled until an acceptor of the waiter's configuration
//! ([`model::waiters`]) moves it to success or failure, or its attempts
//! run out, as `Waiter.wait` polls it.
//!
//! Each call is the client's (`NormalizedOperationMethod`): retried as
//! the client retries, its `ClientError` the parsed error response the
//! acceptors read, any other failure the wait's. Every call names the
//! `WAITER` feature id. Between attempts the waiter sleeps the delay
//! through the client's runtime, which a Ctrl-C ends.
use crate::call::{Client, Prepared};
use crate::error::CallError;
use botocore_runtime::user_agent::{Feature, Features};
use model::pyjmespath::Python;
use model::pyrepr::py_str;
use model::value::{Map, Value};
use model::waiters::{Acceptor, Matcher, State, Waiter};
use std::time::Duration;

/// How a wait ended other than in success.
#[derive(Debug)]
pub enum WaitError {
    /// `WaiterError`: its `str()`, `Waiter <name> failed: <reason>`.
    Failed(String),
    /// What an acceptor's expression raised, its `str()`.
    Raised(String),
    /// A call's failure other than a `ClientError`, or the interrupt.
    Call(CallError),
}

/// One poll's response, as the acceptors read it.
#[derive(Debug)]
struct Response {
    /// The parsed response: the output, or `Error` and the error's
    /// members. `ResponseMetadata` is left out; the `path` matchers read
    /// none of it ([`model::waiters`]).
    parsed: Value,
    /// `ResponseMetadata.HTTPStatusCode`.
    status: u16,
}

impl Response {
    /// `is_valid_waiter_error`: `Error` is a dict holding `Code`.
    fn error(&self) -> Option<&Map> {
        self.parsed
            .get("Error")
            .and_then(Value::as_map)
            .filter(|error| error.get("Code").is_some())
    }
}

/// The `WAITER` feature id every poll's call names.
fn features() -> Features {
    [Feature::Waiter].into_iter().collect()
}

/// Prepare one poll of `waiter`: [`Client::prepare`], its `User-Agent`
/// naming `WAITER`.
///
/// # Errors
/// What `prepare` raises.
pub fn prepare(client: &Client, waiter: &Waiter, input: Value) -> Result<Prepared, CallError> {
    client.prepare_with_features(&waiter.operation, input, features())
}

/// `Waiter.wait(**input)` for the waiter `name`, its first poll already
/// prepared.
///
/// # Errors
/// See [`WaitError`].
pub fn wait(
    client: &Client,
    name: &str,
    waiter: &Waiter,
    input: &Value,
    first: Prepared,
) -> Result<(), WaitError> {
    let mut prepared = Some(first);
    let mut state = State::Retry;
    let mut last_matched = false;
    let mut attempts = 0;
    loop {
        let call = match prepared.take() {
            Some(call) => call,
            None => prepare(client, waiter, input.clone()).map_err(WaitError::Call)?,
        };
        let response = poll(client, call)?;
        attempts += 1;
        let matched = match first_match(waiter, &response)? {
            Some(found) => {
                last_matched = true;
                state = found.state;
                Some(found)
            }
            None => None,
        };
        // The acceptor Python's loop variable is left at: the one that
        // matched, or else the last, an unmatched error failing first.
        if matched.is_none()
            && let Some(error) = response.error()
        {
            return Err(failed(name, &error_reason(error)));
        }
        let acceptor = matched.or(waiter.acceptors.last());
        match state {
            State::Success => return Ok(()),
            State::Failure => {
                let explanation = acceptor.map(explanation).unwrap_or_default();
                return Err(failed(
                    name,
                    &format!("Waiter encountered a terminal failure state: {explanation}"),
                ));
            }
            State::Retry => {}
        }
        if attempts >= waiter.max_attempts {
            let reason = match acceptor.filter(|_| last_matched) {
                None => "Max attempts exceeded".to_owned(),
                Some(acceptor) => format!(
                    "Max attempts exceeded. Previously accepted state: {}",
                    explanation(acceptor)
                ),
            };
            return Err(failed(name, &reason));
        }
        (client.components.runtime)
            .sleep(Duration::from_secs(waiter.delay))
            .map_err(|_| WaitError::Call(CallError::Interrupted))?;
    }
}

/// One poll: the client's call, its `ClientError` the parsed error
/// response (`NormalizedOperationMethod`).
fn poll(client: &Client, call: Prepared) -> Result<Response, WaitError> {
    match client.send(call) {
        Ok(output) => Ok(Response {
            parsed: output.value,
            status: output.status,
        }),
        Err(CallError::Service(error)) => {
            let mut parsed = Map::new();
            parsed.insert("Error".into(), Value::Map(error.error.clone()));
            for (key, value) in error.members.iter() {
                parsed.insert_key(key.clone(), value.clone());
            }
            Ok(Response {
                parsed: Value::Map(parsed),
                status: error.status,
            })
        }
        Err(error) => Err(WaitError::Call(error)),
    }
}

/// The first acceptor that matches `response`, in the waiter's order.
fn first_match<'w>(
    waiter: &'w Waiter,
    response: &Response,
) -> Result<Option<&'w Acceptor>, WaitError> {
    for acceptor in &waiter.acceptors {
        if matches(acceptor, response)? {
            return Ok(Some(acceptor));
        }
    }
    Ok(None)
}

/// The reason of an error response no acceptor matched.
fn error_reason(error: &Map) -> String {
    let text = |key: &str| error.get(key).map_or_else(|| "Unknown".to_owned(), py_str);
    format!("An error occurred ({}): {}", text("Code"), text("Message"))
}

fn failed(name: &str, reason: &str) -> WaitError {
    WaitError::Failed(format!("Waiter {name} failed: {reason}"))
}

/// `acceptor.matcher_func(response)`, as truth.
fn matches(acceptor: &Acceptor, response: &Response) -> Result<bool, WaitError> {
    let expected = &acceptor.expected;
    let equal = |value: &Value| jmespath::py_eq(&Python, value, expected);
    let search = |expression: &model::waiters::Expression| {
        expression
            .search(&Python, &response.parsed)
            .map(std::borrow::Cow::into_owned)
            .map_err(|error| WaitError::Raised(error.message().to_owned()))
    };
    let path = matches!(
        acceptor.matcher,
        Matcher::Path(_) | Matcher::PathAll(_) | Matcher::PathAny(_)
    );
    if path && response.error().is_some() {
        return Ok(false);
    }
    Ok(match &acceptor.matcher {
        Matcher::Path(expression) => equal(&search(expression)?),
        Matcher::PathAll(expression) => match search(expression)? {
            Value::List(items) => !items.is_empty() && items.iter().all(equal),
            _ => false,
        },
        Matcher::PathAny(expression) => match search(expression)? {
            Value::List(items) => items.iter().any(equal),
            _ => false,
        },
        Matcher::Status => equal(&Value::Integer(i64::from(response.status))),
        Matcher::Error => {
            let error = response.parsed.get("Error");
            match expected {
                Value::Bool(true) => response.error().is_some(),
                Value::Bool(false) => error.is_none(),
                _ => {
                    let code = error.and_then(|error| error.get("Code"));
                    equal(code.unwrap_or(&Value::String(String::new())))
                }
            }
        }
    })
}

/// `AcceptorConfig.explanation`.
fn explanation(acceptor: &Acceptor) -> String {
    let argument = acceptor.argument.as_deref().unwrap_or("None");
    let expected = py_str(&acceptor.expected);
    match acceptor.matcher {
        Matcher::Path(_) => {
            format!(r#"For expression "{argument}" we matched expected path: "{expected}""#)
        }
        Matcher::PathAll(_) => format!(
            r#"For expression "{argument}" all members matched excepted path: "{expected}""#
        ),
        Matcher::PathAny(_) => format!(
            r#"For expression "{argument}" we matched expected path: "{expected}" at least once"#
        ),
        Matcher::Status => format!("Matched expected HTTP status code: {expected}"),
        Matcher::Error => format!("Matched expected service error code: {expected}"),
    }
}

#[cfg(test)]
mod tests;
