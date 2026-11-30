//! A structured member's value as the CLI unpacks it, keyed by its shape:
//! `CLIArgument._unpack_argument` emits `process-cli-arg`, whose
//! `ParamShorthandParser` reads shorthand for a structure, a map or a list
//! of them, and otherwise falls back to `unpack_cli_arg`, which reads JSON
//! and converts a list's scalars (`argprocess.py`). The unpack loop already
//! applied `load-cli-arg` (`awscli_argparse::unpack`), so a value here is
//! the text, or the texts of a list, after its parameter file was read.
//!
//! The grammar and its diagnostics are `awscli_argparse::shorthand`'s, and
//! `json.loads` is `model::pyjson::loads`; this module holds what depends
//! on the shape: which reader runs, `BackCompatVisitor`'s conversions, the
//! special cases and the errors Python raises on the way. Anything native
//! does not reproduce byte for byte is [`Failed::Python`]: an exception
//! that is no `ParamError` and that native does not render (`IndexError`
//! on an empty value, `TypeError` on a list where a scalar goes), a
//! `key@=` parameter file in shorthand, input past the readers' limits,
//! and any value that reaches a blob, which `cli_binary_format` decodes
//! after unpacking.
use awscli_argparse::namespace::Value as Parsed;
use awscli_argparse::shorthand::{self, lstrip, rstrip};
use model::pyrepr::{float_from_text, int_from_text, py_repr};
use model::schema::{Flag, Schema};
use model::validate::is_document_type;
use model::value::{Map, Value};
use std::borrow::Cow;

/// Why a value does not unpack natively.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failed {
    /// `ParamError(cli_name, message)`: the message, which the caller
    /// prefixes with `Error parsing parameter '<cli_name>': `.
    Param(String),
    /// Another exception, which `GeneralExceptionHandler` prints as
    /// `str(exception)`: `int()` or `float()` of a shorthand value.
    General(String),
    /// Python's to unpack.
    Python,
}

/// An unpacked value.
#[derive(Debug, Clone, PartialEq)]
pub struct Unpacked {
    pub value: Value,
    /// `json.loads(..., object_pairs_hook=OrderedDict)` built at least one
    /// of its dicts, which Python prints as an `OrderedDict` where
    /// botocore's validator reports the value.
    pub ordered: bool,
}

/// `ParamShorthand._OLD_LIST_CASES`: the arguments, as
/// `service.operation.argument` (botocore's service name, the operation
/// and the argument as the CLI names them), whose list of structures takes
/// bare values for the member named here.
const OLD_LIST_CASES: [(&str, &str); 8] = [
    ("firehose.put-record-batch.records", "Data"),
    (
        "workspaces.reboot-workspaces.reboot-workspace-requests",
        "WorkspaceId",
    ),
    (
        "workspaces.rebuild-workspaces.rebuild-workspace-requests",
        "WorkspaceId",
    ),
    (
        "workspaces.terminate-workspaces.terminate-workspace-requests",
        "WorkspaceId",
    ),
    ("elb.remove-tags.tags", "Key"),
    ("elb.describe-instance-health.instances", "InstanceId"),
    (
        "elb.deregister-instances-from-load-balancer.instances",
        "InstanceId",
    ),
    (
        "elb.register-instances-with-load-balancer.instances",
        "InstanceId",
    ),
];

/// The member `_get_old_list_cases` pins for the argument, if any.
pub fn old_list_case(service: &str, operation: &str, argument: &str) -> Option<&'static str> {
    let key = format!("{service}.{operation}.{argument}");
    OLD_LIST_CASES
        .iter()
        .find(|(case, _)| *case == key)
        .map(|(_, member)| *member)
}

/// The value as Python holds it after `load-cli-arg`: a `str`, or the
/// `list` of them argparse built for `nargs='*'`.
#[derive(Debug, Clone)]
enum Py<'v> {
    Str(Cow<'v, str>),
    List(Vec<Cow<'v, str>>),
}

impl<'v> Py<'v> {
    /// `for v in value`: a list's items, or a string's characters.
    fn items(&self) -> Vec<Cow<'v, str>> {
        match self {
            Self::Str(text) => text.chars().map(|c| Cow::Owned(c.to_string())).collect(),
            Self::List(items) => items.clone(),
        }
    }
}

/// How a nested conversion raises: `ParamError` or another exception
/// already settled, or a `ValueError` a list's conversion catches.
enum Raise {
    Failed(Failed),
    Value,
}

impl From<Failed> for Raise {
    fn from(failed: Failed) -> Self {
        Self::Failed(failed)
    }
}

/// `CLIArgument._unpack_argument` of `raw`, a member of `shape`, after
/// `load-cli-arg`. `old_list` is [`old_list_case`]'s member for the
/// argument.
pub fn unpack(shape: Schema<'_>, raw: &Parsed, old_list: Option<&str>) -> Result<Unpacked, Failed> {
    let mut ordered = false;
    let value = if matches!(shape.type_name(), "float" | "double") {
        // argparse's `float` already converted it; `float()` keeps it.
        float_number(raw)?
    } else {
        let value = py_value(raw)?;
        match shorthand_value(shape, &value, old_list)? {
            Some(parsed) => parsed,
            None => match cli_arg(shape, &value, &mut ordered) {
                Ok(value) => value,
                Err(Raise::Failed(failed)) => return Err(failed),
                Err(Raise::Value) => return Err(Failed::Python),
            },
        }
    };
    if reaches_blob(shape, &value) {
        return Err(Failed::Python);
    }
    Ok(Unpacked { value, ordered })
}

fn py_value(raw: &Parsed) -> Result<Py<'_>, Failed> {
    match raw {
        Parsed::String(text) => Ok(Py::Str(Cow::Borrowed(text))),
        Parsed::Array(items) => items
            .iter()
            .map(|item| item.as_str().map(Cow::Borrowed).ok_or(Failed::Python))
            .collect::<Result<_, _>>()
            .map(Py::List),
        _ => Err(Failed::Python),
    }
}

/// A float argparse converted, as `awscli_argparse::convert` spells it.
fn float_number(raw: &Parsed) -> Result<Value, Failed> {
    let Parsed::Number(text) = raw else {
        return Err(Failed::Python);
    };
    let number = match text.as_str() {
        "Infinity" => f64::INFINITY,
        "-Infinity" => f64::NEG_INFINITY,
        "NaN" => f64::NAN,
        text => text.parse().map_err(|_| Failed::Python)?,
    };
    Ok(Value::Float(number))
}

/// `str.strip()`.
fn strip(text: &str) -> &str {
    rstrip(lstrip(text))
}

/// `is_json_value_header`.
fn json_value_header(shape: Schema<'_>) -> bool {
    shape.flag(Flag::JsonValue)
        && shape.location() == Some("header")
        && shape.type_name() == "string"
}

/// `is_document_type_container`: lists and maps down to a document, which
/// `ShapeWalker` visits last (a document with members visits them after
/// it; a shape already on the walk's stack is not visited again).
fn document_container(shape: Schema<'_>) -> bool {
    let mut stack = Vec::new();
    let mut shape = shape;
    loop {
        let next = match shape.type_name() {
            "list" => shape.list_member(),
            "map" => shape.map_value(),
            _ => return is_document_type(shape) && shape.members().len() == 0,
        };
        stack.push(shape.target().index());
        match next {
            Some(next) if !stack.contains(&next.target().index()) => shape = next,
            _ => return false,
        }
    }
}

/// `_supports_shorthand_syntax`.
fn supports_shorthand(shape: Schema<'_>) -> bool {
    if document_container(shape) {
        return false;
    }
    match shape.type_name() {
        "structure" | "map" => true,
        "list" => shape
            .list_member()
            .is_some_and(|member| matches!(member.type_name(), "structure" | "list" | "map")),
        _ => false,
    }
}

/// `ParamShorthandParser.__call__`: `None` when it returns None, which
/// leaves the value to `unpack_cli_arg`.
fn shorthand_value(
    shape: Schema<'_>,
    value: &Py<'_>,
    old_list: Option<&str>,
) -> Result<Option<Value>, Failed> {
    let check = match value {
        Py::Str(text) => Some(&**text),
        Py::List(items) => items.first().map(|item| &**item),
    };
    if check.is_some_and(|text| strip(text).starts_with(['[', '{'])) || !supports_shorthand(shape) {
        return Ok(None);
    }
    if let Some(key) = old_list_key(shape, old_list) {
        return old_list_value(shape, value, key).map(Some);
    }
    if let Py::Str(text) = value
        && single_value_structure(shape)
        && !text.contains('=')
    {
        let pairs = Map::from_iter([("Value".to_owned(), Value::String(text.to_string()))]);
        return Ok(Some(Value::Map(pairs)));
    }
    let mut parsed = match value {
        Py::Str(text) => parse(text)?,
        Py::List(items) => Value::List(
            items
                .iter()
                .map(|item| parse(item))
                .collect::<Result<_, _>>()?,
        ),
    };
    visit_top(&mut parsed, shape)?;
    Ok(Some(parsed))
}

/// A structure whose one member is the string `Value`.
fn single_value_structure(shape: Schema<'_>) -> bool {
    shape.type_name() == "structure"
        && shape.members().len() == 1
        && shape
            .member("Value")
            .is_some_and(|member| member.type_name() == "string")
}

/// `_get_old_list_case_key`.
fn old_list_key<'s>(shape: Schema<'s>, pinned: Option<&str>) -> Option<String> {
    let pinned = pinned?;
    let member = shape
        .list_member()
        .filter(|_| shape.type_name() == "list")?;
    if member.type_name() != "structure" {
        return None;
    }
    let mut names = member.members().filter_map(|member| member.member_name());
    if member.members().len() == 1 {
        return names.next().map(str::to_owned);
    }
    names.find(|name| *name == pinned).map(str::to_owned)
}

/// `_parse_old_list_case`: each value bare for `key`, unless the
/// structure has more members and the value starts `member=`.
fn old_list_value(shape: Schema<'_>, value: &Py<'_>, key: String) -> Result<Value, Failed> {
    let bare = |item: &str| Value::Map(Map::from_iter([(key.clone(), Value::String(item.into()))]));
    let items = value.items();
    let members: Vec<&str> = shape
        .list_member()
        .map(|member| member.members().filter_map(|m| m.member_name()).collect())
        .unwrap_or_default();
    if members.len() == 1 {
        return Ok(Value::List(items.iter().map(|item| bare(item)).collect()));
    }
    // `\s*(?:member|...)\s*=`, matched at the start.
    let keyed = |item: &str| {
        let rest = lstrip(item);
        members.iter().any(|member| {
            rest.strip_prefix(member)
                .is_some_and(|after| lstrip(after).starts_with('='))
        })
    };
    let mut parsed = Value::List(
        items
            .iter()
            .map(|item| {
                if keyed(item) {
                    parse(item)
                } else {
                    Ok(bare(item))
                }
            })
            .collect::<Result<_, _>>()?,
    );
    visit_top(&mut parsed, shape)?;
    Ok(parsed)
}

/// `ShorthandParser.parse`; its error is the `ParamError`'s message.
fn parse(text: &str) -> Result<Value, Failed> {
    match shorthand::parse(text.as_bytes()) {
        Ok(parsed) => parsed_value(parsed).ok_or(Failed::Python),
        Err(shorthand::ParseError::Syntax(message)) => Err(Failed::Param(message)),
        Err(_) => Err(Failed::Python),
    }
}

/// The grammar's words, lists and dicts as request values.
fn parsed_value(parsed: Parsed) -> Option<Value> {
    Some(match parsed {
        Parsed::String(text) => Value::String(text),
        Parsed::Array(items) => {
            Value::List(items.into_iter().map(parsed_value).collect::<Option<_>>()?)
        }
        Parsed::Object(pairs) => Value::Map(
            pairs
                .into_iter()
                .map(|(key, value)| Some((key, parsed_value(value)?)))
                .collect::<Option<Map>>()?,
        ),
        _ => return None,
    })
}

/// `BackCompatVisitor._visit_structure` raising
/// `DocumentTypesNotSupportedError`, which the enclosing structure names.
enum Visit {
    Document,
    Failed(Failed),
}

/// `BackCompatVisitor().visit(parsed, model)`: the top-level value sits in
/// a throwaway parent, so a list's `[value]` wrap does not reach it.
fn visit_top(value: &mut Value, shape: Schema<'_>) -> Result<(), Failed> {
    visit(value, shape, true).map_err(|error| match error {
        Visit::Failed(failed) => failed,
        Visit::Document => Failed::Python,
    })
}

fn visit(value: &mut Value, shape: Schema<'_>, top: bool) -> Result<(), Visit> {
    match shape.type_name() {
        "structure" => {
            if is_document_type(shape) {
                return Err(Visit::Document);
            }
            let Value::Map(map) = value else {
                return Ok(());
            };
            for member in shape.members() {
                let name = member.member_name().unwrap_or_default();
                if let Some(held) = map.get_mut(name) {
                    visit(held, member, false).map_err(|error| match error {
                        Visit::Document => Visit::Failed(Failed::Param(format!(
                            "Shorthand syntax does not support document types. Use JSON input \
                             for top-level argument to specify nested parameter: {name}"
                        ))),
                        other => other,
                    })?;
                }
            }
            Ok(())
        }
        "list" => {
            let member = shape.list_member().ok_or(Visit::Failed(Failed::Python))?;
            match value {
                Value::List(items) => items
                    .iter_mut()
                    .try_for_each(|item| visit(item, member, false)),
                _ if top => Ok(()),
                _ => {
                    *value = Value::List(vec![std::mem::replace(value, Value::Null)]);
                    Ok(())
                }
            }
        }
        "map" => {
            let Value::Map(map) = value else {
                return Ok(());
            };
            let member = shape.map_value().ok_or(Visit::Failed(Failed::Python))?;
            let keys: Vec<_> = map.keys().cloned().collect();
            for key in keys {
                if let Some(held) = map.get_mut_key(&key) {
                    visit(held, member, false)?;
                }
            }
            Ok(())
        }
        name => visit_scalar(value, name).map_err(Visit::Failed),
    }
}

/// `BackCompatVisitor._visit_scalar`: `int()`, `float()`, or a boolean
/// only for `true` and `false`. A value that is no string raises a
/// `TypeError` or `AttributeError`, which is Python's.
fn visit_scalar(value: &mut Value, type_name: &str) -> Result<(), Failed> {
    let converts = matches!(
        type_name,
        "integer" | "long" | "float" | "double" | "boolean"
    );
    let Value::String(text) = value else {
        return if converts {
            Err(Failed::Python)
        } else {
            Ok(())
        };
    };
    match type_name {
        "integer" | "long" => *value = int_from_text(text).map_err(Failed::General)?,
        "float" | "double" => *value = Value::Float(float(text).map_err(Failed::General)?),
        "boolean" if text.eq_ignore_ascii_case("true") => *value = Value::Bool(true),
        "boolean" if text.eq_ignore_ascii_case("false") => *value = Value::Bool(false),
        _ => {}
    }
    Ok(())
}

/// `float(text)`, or its ValueError's text.
fn float(text: &str) -> Result<f64, String> {
    float_from_text(text).ok_or_else(|| {
        format!(
            "could not convert string to float: {}",
            py_repr(&Value::String(text.to_owned()))
        )
    })
}

/// `_unpack_cli_arg`.
fn cli_arg(shape: Schema<'_>, value: &Py<'_>, ordered: &mut bool) -> Result<Value, Raise> {
    if json_value_header(shape) || is_document_type(shape) {
        return json(value, ordered);
    }
    match shape.type_name() {
        "string" | "float" | "integer" | "long" | "boolean" | "double" | "blob" | "timestamp" => {
            scalar(shape, value)
        }
        "structure" | "map" | "list" => complex(shape, value, ordered),
        _ => Err(Failed::Python.into()),
    }
}

/// `_unpack_json_cli_arg`.
fn json(value: &Py<'_>, ordered: &mut bool) -> Result<Value, Raise> {
    let Py::Str(text) = value else {
        return Err(Failed::Python.into());
    };
    match model::pyjson::loads(text) {
        Ok(value) => {
            *ordered |= holds_map(&value);
            Ok(value)
        }
        Err(model::pyjson::LoadError::Invalid(message)) => {
            Err(Failed::Param(format!("Invalid JSON: {message}\nJSON received: {text}")).into())
        }
        Err(_) => Err(Failed::Python.into()),
    }
}

fn holds_map(value: &Value) -> bool {
    match value {
        Value::Map(_) => true,
        Value::List(items) => items.iter().any(holds_map),
        _ => false,
    }
}

/// `unpack_scalar_cli_arg` of a list's item.
fn scalar(shape: Schema<'_>, value: &Py<'_>) -> Result<Value, Raise> {
    let Py::Str(text) = value else {
        return Err(Failed::Python.into());
    };
    Ok(match shape.type_name() {
        "integer" | "long" => int_from_text(text).map_err(|_| Raise::Value)?,
        "float" | "double" => Value::Float(float(text).map_err(|_| Raise::Value)?),
        "blob" if shape.flag(Flag::Streaming) => return Err(Failed::Python.into()),
        "boolean" => Value::Bool(!text.eq_ignore_ascii_case("false") && !text.is_empty()),
        _ => Value::String(text.to_string()),
    })
}

/// `_unpack_complex_cli_arg`.
fn complex(shape: Schema<'_>, value: &Py<'_>, ordered: &mut bool) -> Result<Value, Raise> {
    if shape.type_name() != "list" {
        let Py::Str(text) = value else {
            return Err(Failed::Python.into());
        };
        return match lstrip(text).chars().next() {
            Some('{') => json(value, ordered),
            Some(_) => Err(Failed::Param(format!("Invalid JSON:\n{text}")).into()),
            None => Err(Failed::Python.into()),
        };
    }
    match value {
        Py::Str(text) => match lstrip(text).chars().next() {
            Some('[') => return json(value, ordered),
            Some(_) => {}
            None => return Err(Failed::Python.into()),
        },
        Py::List(items) if items.len() == 1 && strip(&items[0]).starts_with('[') => {
            return json(&Py::Str(items[0].clone()), ordered);
        }
        Py::List(_) => {}
    }
    let member = shape.list_member().ok_or(Failed::Python)?;
    let items = value.items();
    let mut values = Vec::with_capacity(items.len());
    for item in &items {
        match cli_arg(member, &Py::Str(item.clone()), ordered) {
            Ok(value) => values.push(value),
            // `ParamError(cli_name, value[0])`.
            Err(Raise::Value) => return Err(Failed::Param(items[0].to_string()).into()),
            Err(failed) => return Err(failed),
        }
    }
    Ok(Value::List(values))
}

/// Whether a value sits where a blob goes, which `cli_binary_format`'s
/// `base64_decode_input_blobs` decodes on `provide-client-params`.
fn reaches_blob(shape: Schema<'_>, value: &Value) -> bool {
    if is_document_type(shape) || json_value_header(shape) {
        return false;
    }
    match (shape.type_name(), value) {
        ("blob", value) => !matches!(value, Value::Null),
        ("structure", Value::Map(map)) => shape.members().any(|member| {
            let name = member.member_name().unwrap_or_default();
            map.get(name).is_some_and(|held| reaches_blob(member, held))
        }),
        ("list", Value::List(items)) => shape
            .list_member()
            .is_some_and(|member| items.iter().any(|item| reaches_blob(member, item))),
        ("map", Value::Map(map)) => shape
            .map_value()
            .is_some_and(|member| map.iter().any(|(_, held)| reaches_blob(member, held))),
        _ => false,
    }
}

#[cfg(test)]
mod tests;
