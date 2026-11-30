//! The request a completed parse binds, as `ServiceOperation.
//! _build_call_parameters` builds it: one argument at a time in the table's
//! order, each supplied value under its member's name, as `add_to_params`
//! stores it (`CLIArgument`, `BooleanArgument`). An unset value adds
//! nothing. The client keeps this order on the wire.
//!
//! A paginated operation's paging handlers run around it, as
//! `unify_paging_params` registers them: `check_should_enable_pagination`
//! before it, which turns paging off for a manual token and then raises
//! for a page option or puts back the arguments the page options shadowed;
//! `PageArgument.add_to_params` within it, which keeps the page options
//! under `PaginationConfig`; and `check_should_enable_pagination_call_
//! parameters` after it, which turns paging off for a token in the request.
//!
//! The unpack loop already ran (`awscli_argparse::complete`): every value
//! here is a string, an integer or a boolean member's, a streaming blob
//! member's path, `outfile`'s, or a structured member's text after its
//! parameter file was read, as the derived table says
//! (`command::models::Unpack`), because any other supplied argument
//! stopped it at its destination. A structured member's value is unpacked
//! here, in the table's order, as `CLIArgument.add_to_params` unpacks it
//! (`command::models::unpack`); a `ParamError` or other exception it
//! raises is the binding's.
use awscli_argparse::ParseResult;
use awscli_argparse::namespace::{Namespace, Value as Parsed};
use cli_core::cli_error::{Category, CommandFailure, PythonReason};
use client::paginate::PaginationConfig;
use command::models::unpack::{self, Failed};
use command::models::{DerivedArgument, Origin, Paging, Table, Unpack};
use model::schema::SchemaSet;
use model::value::{Map, Value};

/// What a structured member's unpacking reads beyond the table: the
/// schemas its members' ids index, and the names `process-cli-arg` is
/// emitted with (botocore's service name and the operation as the CLI
/// names it).
#[derive(Debug, Clone, Copy)]
pub struct Shapes<'s> {
    pub schemas: &'s SchemaSet,
    pub service: &'s str,
    pub operation: &'s str,
}

/// What binding decided: the call, or what a paging handler raised first.
#[derive(Debug, Clone, PartialEq)]
pub enum Binding {
    /// The call to make.
    Call(Call),
    /// `ensure_paging_params_not_set` raised on `operation-args-parsed`,
    /// before the request was built.
    Raised(CommandFailure),
}

/// The request, and how `_make_client_call` sends it.
#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    pub input: Value,
    /// `PaginationConfig`, which `Paginator.paginate` takes from the
    /// request, when the operation has a paginator and paging stayed on;
    /// `None` for one call, whose request keeps any `PaginationConfig`.
    pub pagination: Option<PaginationConfig>,
    /// `PageArgument.add_to_params` warned that `--max-items` is not
    /// positive.
    pub warned: bool,
    /// The streaming blob members given, whose files the invocation reads
    /// into `input` in place of the empty blob held there.
    pub files: Vec<InputFile>,
    /// `outfile`, when the output streams.
    pub outfile: Option<Outfile>,
    /// `json.loads` built a dict of `input`, an `OrderedDict` Python's
    /// validation report would print as such.
    pub ordered: bool,
}

/// A streaming blob member's value: the path `unpack_scalar_cli_arg`
/// expands and opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputFile {
    pub member: Box<str>,
    /// As the unpack loop left it, `load-cli-arg` applied.
    pub path: String,
}

/// `StreamingOutputArgument`'s value: where `save_file` writes the
/// response's streamed member.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outfile {
    /// As the unpack loop left it, `load-cli-arg` applied.
    pub path: String,
    /// The output's payload member, which `save_file` writes and removes.
    pub response_key: Box<str>,
}

/// `PageArgument._emit_non_positive_max_items_warning`'s text.
pub const MAX_ITEMS_WARNING: &str =
    "warning: Non-positive values for --max-items may result in undefined behavior.\n";

/// The operation's call from the completed `parsed`, or why Python binds
/// it.
pub fn bind(
    table: &Table,
    parsed: &ParseResult<'_>,
    shapes: &Shapes<'_>,
) -> Result<Binding, PythonReason> {
    let paging = table.paging.as_ref();
    let raw = &parsed.args.namespace;
    if let Some(failure) = bool_conflict(table, raw) {
        return Ok(Binding::Raised(failure));
    }
    let mut paginate = paging.is_some() && paginate_global(parsed);
    if let Some(paging) = paging {
        paginate &= !manual_token(paging, raw);
        if !paginate && let Some(failure) = paging_params_set(paging, raw) {
            return Ok(Binding::Raised(failure));
        }
    }
    let shadowed = paging
        .filter(|_| !paginate)
        .map_or(&[][..], |paging| &paging.shadowed[..]);
    let mut call = Building::default();
    for argument in table
        .arguments
        .iter()
        .map(|argument| restored(argument, shadowed))
    {
        if let Some(failure) = call.argument(argument, parsed, shapes)? {
            return Ok(Binding::Raised(failure));
        }
    }
    let Building {
        mut input,
        warned,
        files,
        outfile,
        ordered,
    } = call;
    paginate &= !paging.is_some_and(|paging| {
        input
            .keys()
            .any(|key| paging.tokens.iter().any(|token| *key == *token.model))
    });
    let pagination = paginate.then(|| pagination_config(input.remove(PAGINATION_CONFIG)));
    Ok(Binding::Call(Call {
        input: Value::Map(input),
        pagination,
        warned,
        files,
        outfile,
        ordered,
    }))
}

/// The call as `_build_call_parameters` builds it, one argument at a time.
#[derive(Default)]
struct Building {
    input: Map,
    warned: bool,
    files: Vec<InputFile>,
    outfile: Option<Outfile>,
    ordered: bool,
}

impl Building {
    /// `add_to_params` of one argument: what it raised, if anything.
    fn argument(
        &mut self,
        argument: &DerivedArgument,
        parsed: &ParseResult<'_>,
        shapes: &Shapes<'_>,
    ) -> Result<Option<CommandFailure>, PythonReason> {
        let input = &mut self.input;
        let dest = dest_of(argument);
        if let Origin::BoolValue { member, value, .. } = &argument.origin {
            if let Some(flag) = bool_value(*value, &parsed.values, &dest)? {
                let value = Map::from_iter([("Value".to_owned(), Value::Bool(flag))]);
                input.insert(member.to_string(), Value::Map(value));
            }
            return Ok(None);
        }
        let Some(value) = parsed.values.value(&dest).filter(|value| !value.is_null()) else {
            return Ok(None);
        };
        match (&argument.origin, argument.unpack) {
            (Origin::Member { member, .. }, Unpack::File) => {
                input.insert(member.to_string(), Value::Blob(Vec::new()));
                let (member, path) = (member.clone(), text(value)?);
                self.files.push(InputFile { member, path });
            }
            (Origin::Outfile { response_key }, _) => {
                let (path, response_key) = (text(value)?, response_key.clone());
                self.outfile = Some(Outfile { path, response_key });
            }
            (Origin::Member { member, shape }, Unpack::Shaped) => {
                match unpack_member(argument, *shape, value, shapes) {
                    Ok(unpacked) => {
                        self.ordered |= unpacked.ordered;
                        input.insert(member.to_string(), unpacked.value);
                    }
                    // A streaming blob's file check or `--max-items`'
                    // warning came first, which only Python reports
                    // together with what failed.
                    Err(Some(failure)) if !self.warned && self.files.is_empty() => {
                        return Ok(Some(failure));
                    }
                    Err(_) => return Err(PythonReason::UnsupportedValue),
                }
            }
            (Origin::Member { member, .. }, unpack) if unpack != Unpack::Deferred => {
                input.insert(member.to_string(), scalar(value)?);
            }
            (Origin::StartingToken | Origin::PageSize | Origin::MaxItems, _) => {
                self.warned |= page_option(input, &argument.origin, value)?;
            }
            _ => return Err(PythonReason::UnsupportedOption),
        }
        Ok(None)
    }
}

/// A structured member's value unpacked, or what it raises: a failure
/// native reports, or `None` for Python's.
fn unpack_member(
    argument: &DerivedArgument,
    shape: model::schema::SchemaId,
    value: &Parsed,
    shapes: &Shapes<'_>,
) -> Result<unpack::Unpacked, Option<CommandFailure>> {
    let old_list = unpack::old_list_case(shapes.service, shapes.operation, &argument.name);
    let schema = shapes.schemas.schema(shape);
    unpack::unpack(schema, value, old_list).map_err(|failed| match failed {
        Failed::Param(message) => Some(CommandFailure {
            message: format!("Error parsing parameter '--{}': {message}", argument.name)
                .into_bytes(),
            ..CommandFailure::new(Category::ParamValidation)
        }),
        Failed::General(message) => Some(CommandFailure {
            message: message.into_bytes(),
            ..CommandFailure::new(Category::General)
        }),
        Failed::Python => None,
    })
}

/// The text of a streaming blob member's path or of `outfile`.
fn text(value: &Parsed) -> Result<String, PythonReason> {
    match value {
        Parsed::String(text) => Ok(text.clone()),
        _ => Err(PythonReason::UnsupportedValue),
    }
}

const PAGINATION_CONFIG: &str = "PaginationConfig";

/// What a `toplevelbool` argument's `add_to_params` stores under
/// `Value`: `PositiveBooleanArgument` given without a value, true (with
/// one, the unpack loop already deferred it); `NegativeBooleanParameter`
/// given, false; one left out (`_NOT_SPECIFIED`), nothing.
fn bool_value(
    positive: bool,
    values: &Namespace,
    dest: &str,
) -> Result<Option<bool>, PythonReason> {
    if !values.is_explicit(dest) {
        return Ok(None);
    }
    match (positive, values.value(dest)) {
        (true, Some(Parsed::Null)) => Ok(Some(true)),
        (false, Some(Parsed::Bool(true))) => Ok(Some(false)),
        _ => Err(PythonReason::UnsupportedValue),
    }
}

/// `validate_boolean_mutex_groups` on `operation-args-parsed.ec2.*`, whose
/// handlers run before the operation's own (the paging check's): the first
/// pair both of whose arguments were given raises.
fn bool_conflict(table: &Table, raw: &Namespace) -> Option<CommandFailure> {
    let given = |name: &str| {
        table
            .arguments
            .iter()
            .find(|argument| &*argument.name == name)
            .is_some_and(|argument| raw.is_explicit(&dest_of(argument)))
    };
    let (positive, negative) = table
        .bool_pairs
        .iter()
        .find(|(positive, negative)| given(positive) && given(negative))?;
    Some(CommandFailure {
        message: format!(
            "Cannot specify both the \"--{positive}\" option and the \"--{negative}\" option."
        )
        .into_bytes(),
        ..CommandFailure::new(Category::ParamValidation)
    })
}

/// `argument`, or the argument it shadowed, which `check_should_enable_
/// pagination` put back in the table when it turned paging off.
fn restored<'t>(
    argument: &'t DerivedArgument,
    shadowed: &'t [DerivedArgument],
) -> &'t DerivedArgument {
    shadowed
        .iter()
        .find(|held| held.name == argument.name)
        .unwrap_or(argument)
}

/// `parsed_globals.paginate`: false under `--no-paginate`.
fn paginate_global(parsed: &ParseResult<'_>) -> bool {
    parsed.globals.namespace.value("paginate") != Some(&Parsed::Bool(false))
}

/// `check_should_enable_pagination`'s test: an input token or the limit key
/// supplied by its own argument, unless its name is one of the
/// `normalized_paging_args`, `start_token` and `max_items`.
fn manual_token(paging: &Paging, raw: &Namespace) -> bool {
    paging.tokens.iter().any(|token| {
        let py_name = token.cli.replace('-', "_");
        !["start_token", "max_items"].contains(&py_name.as_str())
            && raw.value(&py_name).is_some_and(|value| !value.is_null())
    })
}

/// `ensure_paging_params_not_set`: the page options given a true value as
/// parsed, those a shadowed argument took back aside, raise.
fn paging_params_set(paging: &Paging, raw: &Namespace) -> Option<CommandFailure> {
    let shadowed: Vec<String> = paging
        .shadowed
        .iter()
        .map(|argument| argument.name.replace('-', "_"))
        .collect();
    let used: Vec<String> = ["starting_token", "page_size", "max_items"]
        .into_iter()
        .filter(|param| !shadowed.iter().any(|name| name == param))
        .filter(|param| raw.value(param).is_some_and(truthy))
        .map(|param| format!("--{}", param.replace('_', "-")))
        .collect();
    (!used.is_empty()).then(|| CommandFailure {
        message: format!(
            "Cannot specify --no-paginate along with pagination arguments: {}",
            used.join(", ")
        )
        .into_bytes(),
        ..CommandFailure::new(Category::ParamValidation)
    })
}

/// Python's truth value of a parsed value.
fn truthy(value: &Parsed) -> bool {
    match value {
        Parsed::Null => false,
        Parsed::Bool(flag) => *flag,
        Parsed::Number(digits) => digits != "0",
        Parsed::String(text) => !text.is_empty(),
        Parsed::OsString(text) => !text.is_empty(),
        Parsed::Bytes(bytes) => !bytes.is_empty(),
        Parsed::Array(items) => !items.is_empty(),
        Parsed::Object(pairs) => !pairs.is_empty(),
    }
}

/// `PageArgument.add_to_params`: the value under the option's key of the
/// request's `PaginationConfig`. True when the option is `--max-items` and
/// `int()` of its value is not positive, which warns; a value `int()`
/// rejects raises there, which only Python reports.
fn page_option(input: &mut Map, origin: &Origin, value: &Parsed) -> Result<bool, PythonReason> {
    let (key, value) = match (origin, value) {
        (Origin::StartingToken, Parsed::String(text)) => {
            ("StartingToken", Value::String(text.clone()))
        }
        (Origin::PageSize, _) => ("PageSize", scalar(value)?),
        (Origin::MaxItems, _) => ("MaxItems", scalar(value)?),
        _ => return Err(PythonReason::UnsupportedValue),
    };
    let warns = key == "MaxItems" && !positive(&value)?;
    match input.get_mut(PAGINATION_CONFIG) {
        Some(Value::Map(config)) => {
            config.insert(key.to_owned(), value);
        }
        _ => {
            let config = Map::from_iter([(key.to_owned(), value)]);
            input.insert(PAGINATION_CONFIG.to_owned(), Value::Map(config));
        }
    }
    Ok(warns)
}

/// Whether `int(value) > 0`: an integer as argparse's `int` gave it, or a
/// string-typed option's text as `int()` reads it.
fn positive(value: &Value) -> Result<bool, PythonReason> {
    match value {
        Value::Integer(number) => Ok(*number > 0),
        Value::BigInteger(digits) => Ok(!digits.starts_with('-')),
        Value::String(text) => {
            let converted = awscli_argparse::convert::convert(
                awscli_argparse::ValueType::Int,
                std::ffi::OsStr::new(text),
            );
            match converted {
                awscli_argparse::convert::Converted::Value(digits) => {
                    Ok(digits != "0" && !digits.starts_with('-'))
                }
                _ => Err(PythonReason::UnsupportedValue),
            }
        }
        _ => Err(PythonReason::UnsupportedValue),
    }
}

/// `Paginator._extract_paging_params`'s source: the page options as
/// `add_to_params` stored them.
fn pagination_config(config: Option<Value>) -> PaginationConfig {
    let Some(Value::Map(config)) = config else {
        return PaginationConfig::default();
    };
    PaginationConfig {
        max_items: config.get("MaxItems").cloned(),
        page_size: config.get("PageSize").cloned(),
        starting_token: match config.get("StartingToken") {
            Some(Value::String(token)) => Some(token.clone()),
            _ => None,
        },
    }
}

/// A string, an integer (any magnitude) or a boolean as the request holds
/// it.
fn scalar(value: &Parsed) -> Result<Value, PythonReason> {
    match value {
        Parsed::String(text) => Ok(Value::String(text.clone())),
        Parsed::Bool(flag) => Ok(Value::Bool(*flag)),
        Parsed::Number(digits) => Ok(digits.parse().map_or_else(
            |_| Value::BigInteger(digits.as_str().into()),
            Value::Integer,
        )),
        _ => Err(PythonReason::UnsupportedValue),
    }
}

/// Whether `validate_boolean_mutex_groups` raises, or a paging handler
/// raises or writes, before `_build_call_parameters`
/// unpacks the value that failed (`parsed.stopped_dest`), which is then
/// Python's to report: `ensure_paging_params_not_set`'s error on
/// `operation-args-parsed`, before every argument; or, with paging on,
/// `--max-items`' `add_to_params`, which warns when `int()` of its value is
/// not positive and raises when `int()` does, only when it comes before
/// the failing argument in the table.
pub fn precedes_unpack_failure(
    table: &Table,
    parsed: &ParseResult<'_>,
    shapes: &Shapes<'_>,
) -> bool {
    let raw = &parsed.args.namespace;
    if bool_conflict(table, raw).is_some()
        || streamed_first(table, parsed)
        || shaped_first(table, parsed, shapes)
    {
        return true;
    }
    let Some(paging) = table.paging.as_ref() else {
        return false;
    };
    let paginate = paginate_global(parsed) && !manual_token(paging, raw);
    if !paginate {
        return paging_params_set(paging, raw).is_some();
    }
    let Some(max_items) = raw.value("max_items").filter(|value| !value.is_null()) else {
        return false;
    };
    let acts = !scalar(max_items)
        .and_then(|value| positive(&value))
        .is_ok_and(|positive| positive);
    acts && parsed
        .stopped_dest
        .as_deref()
        .is_some_and(|failed| before(table, "max-items", failed))
}

/// Whether the unpack loop stopped after a streaming blob member was
/// given, whose file `unpack_scalar_cli_arg` checks before the failing
/// argument: what fails first is then Python's to report.
fn streamed_first(table: &Table, parsed: &ParseResult<'_>) -> bool {
    let Some(failed) = parsed.stopped_dest.as_deref() else {
        return false;
    };
    let raw = &parsed.args.namespace;
    table.arguments.iter().any(|argument| {
        argument.unpack == Unpack::File
            && raw
                .value(&dest_of(argument))
                .is_some_and(|value| !value.is_null())
            && before(table, &argument.name, failed)
    })
}

/// Whether a structured member before the argument the unpack loop
/// stopped at fails to unpack, which `_build_call_parameters` reaches
/// first: what fails first is then Python's to report. The loop keeps no
/// values once it fails, so a member is judged by its raw value, and one
/// naming a parameter file counts as failing.
fn shaped_first(table: &Table, parsed: &ParseResult<'_>, shapes: &Shapes<'_>) -> bool {
    let Some(failed) = parsed.stopped_dest.as_deref() else {
        return false;
    };
    let raw = &parsed.args.namespace;
    table.arguments.iter().any(|argument| {
        let Origin::Member { shape, .. } = argument.origin else {
            return false;
        };
        let Some(value) = raw
            .value(&dest_of(argument))
            .filter(|value| !value.is_null())
        else {
            return false;
        };
        argument.unpack == Unpack::Shaped
            && before(table, &argument.name, failed)
            && (names_paramfile(value) || unpack_member(argument, shape, value, shapes).is_err())
    })
}

/// Whether `load-cli-arg` would read a parameter file for the value: a
/// text, or a list of one, starting `file://` or `fileb://`.
fn names_paramfile(value: &Parsed) -> bool {
    let text = match value {
        Parsed::Array(items) if items.len() == 1 => items[0].as_os_str(),
        other => other.as_os_str(),
    };
    text.is_some_and(|text| {
        let bytes = text.as_encoded_bytes();
        bytes.starts_with(b"file://") || bytes.starts_with(b"fileb://")
    })
}

/// Whether the argument named `name` comes before the one whose dest is
/// `dest` in the table, the order `_build_call_parameters` walks.
fn before(table: &Table, name: &str, dest: &str) -> bool {
    let position =
        |found: &dyn Fn(&DerivedArgument) -> bool| table.arguments.iter().position(found);
    let named = position(&|argument| &*argument.name == name);
    let failed = position(&|argument| dest_of(argument) == dest);
    matches!((named, failed), (Some(named), Some(failed)) if named < failed)
}

/// The argument's dest, as argparse names it.
fn dest_of(argument: &DerivedArgument) -> String {
    argument
        .dest
        .as_deref()
        .map_or_else(|| argument.name.replace('-', "_"), str::to_owned)
}

#[cfg(test)]
mod tests;
