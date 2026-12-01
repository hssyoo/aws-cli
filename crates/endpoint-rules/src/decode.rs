//! `endpoint-rule-set-1.json` → [`RuleSet`], read as botocore's `RuleSet`
//! reads it. Besides what botocore refuses when it builds the provider (an
//! unknown rule type or key), the decoder refuses what botocore raises on
//! only when an evaluation reaches it: a template reference to a name not
//! in scope, an assignment that shadows a name, a call with the wrong
//! number of arguments, an unknown function, a `getAttr` path that is not
//! a literal, a number that is not an integer. A refused rule set is left
//! to the Python route.
use crate::error::DecodeError;
use crate::ir::{
    Condition, EvalValue, Expr, FnId, ParamType, ParameterDef, Path, Prop, Rule, RuleSet, Slot,
    TemplatePart,
};
use crate::template;
use serde_json::{Map, Value};

type Result<T> = std::result::Result<T, DecodeError>;

fn fail<T>(detail: impl Into<String>) -> Result<T> {
    Err(DecodeError::rule_set(detail.into()))
}

/// Decodes a rule set document.
pub fn decode_rule_set(json: &[u8]) -> Result<RuleSet> {
    let root: Value =
        serde_json::from_slice(json).or_else(|error| fail(format!("not JSON: {error}")))?;
    let root = object(&root, "the rule set")?;
    known_keys(
        root,
        &[
            "version",
            "parameters",
            "rules",
            "documentation",
            "serviceId",
        ],
    )?;
    let version = text(root.get("version"), "version")?;
    optional_text(root.get("serviceId"), "serviceId")?;
    let params = parameters(root.get("parameters"))?;
    let mut decoder = Decoder {
        names: params.iter().map(|p| p.name.clone()).collect(),
        scope_len: params.len(),
    };
    let rules = decoder.rules(root.get("rules"))?;
    Ok(RuleSet {
        version: version.into(),
        params: params.into(),
        rules,
        scope_len: slot_index(decoder.scope_len)?,
    })
}

fn object<'v>(value: &'v Value, what: &str) -> Result<&'v Map<String, Value>> {
    value
        .as_object()
        .map_or_else(|| fail(format!("{what} is not an object")), Ok)
}

/// botocore builds each part with its keys as keyword arguments: any other
/// key is a `TypeError`.
fn known_keys(value: &Map<String, Value>, keys: &[&str]) -> Result<()> {
    match value.keys().find(|key| !keys.contains(&key.as_str())) {
        Some(key) => fail(format!("unknown key {key:?}")),
        None => Ok(()),
    }
}

fn text<'v>(value: Option<&'v Value>, what: &str) -> Result<&'v str> {
    value
        .and_then(Value::as_str)
        .map_or_else(|| fail(format!("{what} is not a string")), Ok)
}

fn optional_text<'v>(value: Option<&'v Value>, what: &str) -> Result<Option<&'v str>> {
    value.map(|value| text(Some(value), what)).transpose()
}

fn array<'v>(value: Option<&'v Value>, what: &str) -> Result<&'v [Value]> {
    value.and_then(Value::as_array).map_or_else(
        || fail(format!("{what} is not an array")),
        |a| Ok(a.as_slice()),
    )
}

fn slot_index(index: usize) -> Result<u16> {
    u16::try_from(index).or_else(|_| fail("more than 65535 names in scope"))
}

fn parameters(value: Option<&Value>) -> Result<Vec<ParameterDef>> {
    let defs = object(value.unwrap_or(&Value::Null), "parameters")?;
    let mut params = Vec::with_capacity(defs.len());
    for (index, (name, def)) in defs.iter().enumerate() {
        params.push(parameter(name, def, Slot(slot_index(index)?))?);
    }
    Ok(params)
}

fn parameter(name: &str, def: &Value, slot: Slot) -> Result<ParameterDef> {
    let at = |key: &str| format!("parameter {name}: {key}");
    let def = object(def, &at("definition"))?;
    let ty = match text(def.get("type"), &at("type"))?
        .to_ascii_lowercase()
        .as_str()
    {
        "string" => ParamType::String,
        "boolean" => ParamType::Boolean,
        "stringarray" => ParamType::StringArray,
        other => return fail(at(&format!("unknown type {other:?}"))),
    };
    optional_text(def.get("documentation"), &at("documentation"))?;
    let builtin = optional_text(def.get("builtIn"), &at("builtIn"))?;
    let required = match def.get("required") {
        None => false,
        Some(value) => value.as_bool().map_or_else(|| fail(at("required")), Ok)?,
    };
    let default = match def.get("default") {
        None => None,
        Some(value) => Some(default_value(ty, value).map_or_else(|| fail(at("default")), Ok)?),
    };
    if let Some(deprecated) = def.get("deprecated") {
        optional_text(deprecated.get("message"), &at("deprecated message"))?;
        optional_text(deprecated.get("since"), &at("deprecated since"))?;
    }
    Ok(ParameterDef {
        name: name.into(),
        ty,
        builtin: builtin.map(Into::into),
        required,
        default,
        slot,
    })
}

/// A default of the parameter's type, or `None`.
fn default_value(ty: ParamType, value: &Value) -> Option<EvalValue> {
    match (ty, value) {
        (ParamType::String, Value::String(text)) => Some(EvalValue::str(text)),
        (ParamType::Boolean, Value::Bool(flag)) => Some(EvalValue::Bool(*flag)),
        (ParamType::StringArray, Value::Array(items)) => items
            .iter()
            .map(|item| item.as_str().map(EvalValue::str))
            .collect::<Option<Vec<_>>>()
            .map(|items| EvalValue::Array(items.into())),
        _ => None,
    }
}

/// The names in scope, innermost last: the parameters, then each enclosing
/// rule's assignments.
struct Decoder {
    names: Vec<Box<str>>,
    scope_len: usize,
}

impl Decoder {
    /// The slot of `name` in scope; slots fit `u16`, as `bind` checks.
    fn slot(&self, name: &str) -> Option<Slot> {
        let index = self.names.iter().rposition(|known| &**known == name)?;
        u16::try_from(index).ok().map(Slot)
    }

    fn bind(&mut self, name: &str) -> Result<Slot> {
        if self.names.iter().any(|known| &**known == name) {
            return fail(format!("assignment to {name:?} shadows a name in scope"));
        }
        let slot = Slot(slot_index(self.names.len())?);
        self.names.push(name.into());
        self.scope_len = self.scope_len.max(self.names.len());
        Ok(slot)
    }

    fn rules(&mut self, value: Option<&Value>) -> Result<Box<[Rule]>> {
        array(value, "rules")?
            .iter()
            .map(|rule| self.rule(rule))
            .collect()
    }

    fn rule(&mut self, value: &Value) -> Result<Rule> {
        let rule = object(value, "a rule")?;
        let kind = text(rule.get("type"), "a rule's type")?;
        let body = match kind {
            "endpoint" | "error" => kind,
            "tree" => "rules",
            other => return fail(format!("unknown rule type {other:?}")),
        };
        known_keys(rule, &["type", "conditions", "documentation", body])?;
        let mark = self.names.len();
        let when = array(rule.get("conditions"), "a rule's conditions")?
            .iter()
            .map(|condition| self.condition(condition))
            .collect::<Result<Box<[_]>>>()?;
        let decoded = match kind {
            "endpoint" => self.endpoint(when, rule.get("endpoint"))?,
            "error" => Rule::Error {
                when,
                message: self.required(rule.get("error"), "an error rule's error")?,
            },
            _ => Rule::Tree {
                when,
                rules: self.rules(rule.get("rules"))?,
            },
        };
        optional_text(rule.get("documentation"), "a rule's documentation")?;
        self.names.truncate(mark);
        Ok(decoded)
    }

    fn condition(&mut self, value: &Value) -> Result<Condition> {
        let condition = object(value, "a condition")?;
        let call = self.call(condition)?;
        let assign = match optional_text(condition.get("assign"), "assign")? {
            None | Some("") => None,
            Some(name) => Some(self.bind(name)?),
        };
        Ok(Condition { call, assign })
    }

    fn endpoint(&self, when: Box<[Condition]>, value: Option<&Value>) -> Result<Rule> {
        let endpoint = object(value.unwrap_or(&Value::Null), "an endpoint rule's endpoint")?;
        let url = self.required(endpoint.get("url"), "an endpoint's url")?;
        let properties = endpoint
            .get("properties")
            .map(|value| self.prop(value))
            .transpose()?;
        let headers = match endpoint.get("headers") {
            None => Box::default(),
            Some(headers) => object(headers, "an endpoint's headers")?
                .iter()
                .map(|(name, values)| {
                    let values = array(Some(values), "a header's values")?;
                    let values = values.iter().map(|value| self.expr(value));
                    Ok((name.as_str().into(), values.collect::<Result<_>>()?))
                })
                .collect::<Result<_>>()?,
        };
        Ok(Rule::Endpoint {
            when,
            url,
            properties,
            headers,
        })
    }

    /// An endpoint's url or an error rule's error, which botocore indexes.
    fn required(&self, value: Option<&Value>, what: &str) -> Result<Expr> {
        self.expr(value.map_or_else(|| fail(format!("{what} is missing")), Ok)?)
    }

    /// `resolve_value`: a call, a reference, a template string, or any
    /// other value as written (a list's items are not resolved).
    fn expr(&self, value: &Value) -> Result<Expr> {
        match value {
            Value::Object(fields) if fields.contains_key("fn") => self.call(fields),
            Value::Object(fields) if fields.contains_key("ref") => {
                let name = text(fields.get("ref"), "a reference")?;
                Ok(self.slot(name).map_or(Expr::Unset, Expr::Ref))
            }
            Value::String(text) if template::is_template(text) => {
                Ok(Expr::Template(template::split(text, |inner| {
                    self.reference(inner)
                })?))
            }
            Value::Null => Ok(Expr::Unset),
            value => Ok(Expr::Lit(literal(value)?)),
        }
    }

    /// `resolve_properties`: template strings resolve, at any depth.
    fn prop(&self, value: &Value) -> Result<Prop> {
        Ok(match value {
            Value::String(text) if template::is_template(text) => {
                Prop::Template(template::split(text, |inner| self.reference(inner))?)
            }
            Value::Array(items) => Prop::Array(
                items
                    .iter()
                    .map(|item| self.prop(item))
                    .collect::<Result<_>>()?,
            ),
            Value::Object(fields) => Prop::Object(
                fields
                    .iter()
                    .map(|(key, item)| Ok((key.as_str().into(), self.prop(item)?)))
                    .collect::<Result<_>>()?,
            ),
            value => Prop::Value(value.clone()),
        })
    }

    /// A template's `name` or `name#key#…`, each `#` one more key.
    fn reference(&self, inner: &str) -> Result<TemplatePart> {
        let mut pieces = inner.split('#');
        let slot = self.slot(pieces.next().unwrap_or_default()).map_or_else(
            || fail(format!("template reference {inner:?} is not in scope")),
            Ok,
        )?;
        let keys: Box<[Box<str>]> = pieces.map(Into::into).collect();
        if keys.iter().any(|key| key.is_empty()) {
            return fail(format!("template reference {inner:?} has an empty key"));
        }
        Ok(if keys.is_empty() {
            TemplatePart::Var(slot)
        } else {
            TemplatePart::Path(slot, keys)
        })
    }

    fn call(&self, call: &Map<String, Value>) -> Result<Expr> {
        let name = text(call.get("fn"), "a call's fn")?;
        let argv = array(call.get("argv"), "a call's argv")?;
        let (id, arity) = match name {
            "getAttr" => return self.get_attr(argv),
            name => {
                FnId::lookup(name).map_or_else(|| fail(format!("unknown function {name:?}")), Ok)?
            }
        };
        if argv.len() != arity {
            return fail(format!(
                "{name} takes {arity} arguments, not {}",
                argv.len()
            ));
        }
        let args = argv
            .iter()
            .map(|arg| self.expr(arg))
            .collect::<Result<_>>()?;
        Ok(Expr::Fn(id, args))
    }

    fn get_attr(&self, argv: &[Value]) -> Result<Expr> {
        match argv {
            [target, Value::String(at)] if !template::is_template(at) => {
                Ok(Expr::GetAttr(Box::new(self.expr(target)?), path(at)?))
            }
            _ => fail("getAttr takes a value and a literal path"),
        }
    }
}

/// A value as written: what `resolve_value` returns for anything that is
/// not a call, a reference or a template.
fn literal(value: &Value) -> Result<EvalValue> {
    Ok(match value {
        Value::String(text) => EvalValue::str(text),
        Value::Bool(flag) => EvalValue::Bool(*flag),
        Value::Number(number) => EvalValue::Int(
            number
                .as_i64()
                .map_or_else(|| fail(format!("{number} is not an integer")), Ok)?,
        ),
        Value::Array(items) => EvalValue::Array(items.iter().map(literal).collect::<Result<_>>()?),
        Value::Object(fields) => EvalValue::Record(
            fields
                .iter()
                .map(|(key, item)| Ok((key.as_str().into(), literal(item)?)))
                .collect::<Result<_>>()?,
        ),
        Value::Null => return fail("null inside a literal"),
    })
}

/// A `getAttr` path as `get_attr` walks it: `.`-separated keys up to the
/// first segment where `(\w*)\[(\d+)\]` is found, which names a key (if
/// any) and an index and ends the walk.
fn path(text: &str) -> Result<Path> {
    if !text.is_ascii() {
        return fail(format!("path {text:?} is not ASCII"));
    }
    let mut keys = Vec::new();
    for segment in text.split('.') {
        if let Some((name, index)) = indexed(segment) {
            let name = (!name.is_empty()).then(|| name.into());
            return Ok(Path {
                keys: keys.into(),
                index: Some((name, index)),
            });
        }
        keys.push(segment.into());
    }
    Ok(Path {
        keys: keys.into(),
        index: None,
    })
}

/// The first `name[digits]` in `segment`, `name` the word characters just
/// before the `[`; an index past `usize` is past any array's end.
fn indexed(segment: &str) -> Option<(&str, usize)> {
    let bytes = segment.as_bytes();
    let word = |b: &u8| b.is_ascii_alphanumeric() || *b == b'_';
    (0..bytes.len()).find_map(|open| {
        let digits = bytes[open + 1..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count();
        if bytes[open] != b'[' || digits == 0 || bytes.get(open + 1 + digits) != Some(&b']') {
            return None;
        }
        let start = open - bytes[..open].iter().rev().take_while(|b| word(b)).count();
        let index = segment[open + 1..open + 1 + digits]
            .parse()
            .unwrap_or(usize::MAX);
        Some((&segment[start..open], index))
    })
}
