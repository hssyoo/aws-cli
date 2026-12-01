//! The tree evaluator, as botocore's `RuleSet.evaluate` walks a rule set
//! (`endpoint_provider.py`): every parameter takes its default when unset
//! and is checked against its type; rules run in order, each rule's
//! conditions in order until one is `False` or `None`; a tree whose rules
//! all fail falls through to its next sibling, its assignments undone;
//! and when no rule matches the error lists the parameters given.
use crate::error::EvalError;
use crate::ir::{
    Condition, EvalValue, Expr, Header, ParamType, Path, Prop, Rule, RuleSet, Slot, TemplatePart,
};
use crate::{Endpoint, Library, Outcome, Params, stdlib};

type Result<T> = std::result::Result<T, EvalError>;

pub(crate) fn evaluate(rules: &RuleSet, args: &Params, lib: &Library<'_>) -> Result<Outcome> {
    let mut scope = vec![None; usize::from(rules.scope_len)];
    for param in &rules.params {
        let value = args.get(param.slot).cloned();
        let value = match (value, &param.default) {
            (None, Some(default)) => Some(default.clone()),
            // botocore raises `EndpointResolutionError` without `msg=`, so
            // the call itself is a `TypeError`.
            (None, None) if param.required => {
                return Err(EvalError::unsupported(format!(
                    "required parameter {} is unset",
                    param.name
                )));
            }
            (Some(value), _) if !of_type(&value, param.ty) => {
                let ty = match param.ty {
                    ParamType::String => "str",
                    ParamType::Boolean => "bool",
                    ParamType::StringArray => "tuple",
                };
                return Err(EvalError::resolution(format!(
                    "Value ({}) is the wrong type. Must be <class '{ty}'>.",
                    param.name
                )));
            }
            (value, _) => value,
        };
        scope[param.slot.index()] = value;
    }
    let mut eval = Eval { scope, lib };
    match eval.rules(&rules.rules)? {
        Some(outcome) => Ok(outcome),
        None => Err(no_endpoint(rules, args)?),
    }
}

/// `validate_input`'s `isinstance`; a tuple's items are not checked.
fn of_type(value: &EvalValue, ty: ParamType) -> bool {
    matches!(
        (value, ty),
        (EvalValue::Str(_), ParamType::String)
            | (EvalValue::Bool(_), ParamType::Boolean)
            | (EvalValue::Array(_), ParamType::StringArray)
    )
}

/// `No endpoint found for parameters:`, then `name: value` for each
/// parameter given, in the rule set's order (botocore's resolver passes
/// them so), each value as `str` makes it.
fn no_endpoint(rules: &RuleSet, args: &Params) -> Result<EvalError> {
    let mut text = String::from("No endpoint found for parameters:\n");
    let given = rules
        .params
        .iter()
        .filter_map(|param| Some((param, args.get(param.slot)?)));
    for (index, (param, value)) in given.enumerate() {
        if index > 0 {
            text.push('\n');
        }
        text.push_str(&param.name);
        text.push_str(": ");
        match value {
            EvalValue::Array(items) => text.push_str(&tuple_text(items)?),
            value => text.push_str(&py_str(value)?),
        }
    }
    Ok(EvalError::resolution(text))
}

/// `str` of a tuple of strings, `('a', 'b')`, each item as `repr` quotes
/// printable ASCII: in `"` when it holds `'` and no `"`, else in `'` with
/// `'` escaped, and `\` doubled. Any other item is left to Python.
fn tuple_text(items: &[EvalValue]) -> Result<String> {
    let repr = |item: &EvalValue| {
        let EvalValue::Str(text) = item else {
            return Err(EvalError::unsupported("the repr of a tuple item"));
        };
        if !text.bytes().all(|b| (b' '..=b'~').contains(&b)) {
            return Err(EvalError::unsupported("the repr of a tuple item"));
        }
        let quote = if text.contains('\'') && !text.contains('"') {
            '"'
        } else {
            '\''
        };
        let mut out = String::from(quote);
        for c in text.chars() {
            if c == '\\' || c == quote {
                out.push('\\');
            }
            out.push(c);
        }
        out.push(quote);
        Ok(out)
    };
    let items = items.iter().map(repr).collect::<Result<Vec<_>>>()?;
    Ok(match &items[..] {
        [one] => format!("({one},)"),
        items => format!("({})", items.join(", ")),
    })
}

/// Python's `str` of a scalar.
pub(crate) fn py_str(value: &EvalValue) -> Result<std::borrow::Cow<'_, str>> {
    Ok(match value {
        EvalValue::Str(text) => (**text).into(),
        EvalValue::Bool(true) => "True".into(),
        EvalValue::Bool(false) => "False".into(),
        EvalValue::Int(number) => number.to_string().into(),
        EvalValue::Array(_) | EvalValue::Record(_) => {
            return Err(EvalError::unsupported("the str of a list or dict"));
        }
    })
}

struct Eval<'a> {
    scope: Vec<Option<EvalValue>>,
    lib: &'a Library<'a>,
}

impl Eval<'_> {
    fn rules(&mut self, rules: &[Rule]) -> Result<Option<Outcome>> {
        for rule in rules {
            if let Some(outcome) = self.rule(rule)? {
                return Ok(Some(outcome));
            }
        }
        Ok(None)
    }

    fn rule(&mut self, rule: &Rule) -> Result<Option<Outcome>> {
        if !self.conditions(rule.when())? {
            return Ok(None);
        }
        Ok(match rule {
            Rule::Endpoint {
                url,
                properties,
                headers,
                ..
            } => Some(Outcome::Endpoint(self.endpoint(
                url,
                properties.as_ref(),
                headers,
            )?)),
            Rule::Error { message, .. } => Some(Outcome::Error(self.string(message)?.to_string())),
            Rule::Tree { when, rules } => {
                let outcome = self.rules(rules)?;
                if outcome.is_none() {
                    self.undo(when);
                }
                outcome
            }
        })
    }

    /// Whether every condition holds: none is `False` or `None`. When one
    /// does not, the rule's assignments are undone.
    fn conditions(&mut self, when: &[Condition]) -> Result<bool> {
        for (done, condition) in when.iter().enumerate() {
            let value = self.expr(&condition.call)?;
            if matches!(value, None | Some(EvalValue::Bool(false))) {
                self.undo(&when[..done]);
                return Ok(false);
            }
            if let Some(slot) = condition.assign {
                self.scope[slot.index()] = value;
            }
        }
        Ok(true)
    }

    fn undo(&mut self, when: &[Condition]) {
        for slot in when.iter().filter_map(|c| c.assign) {
            self.scope[slot.index()] = None;
        }
    }

    fn endpoint(
        &self,
        url: &Expr,
        properties: Option<&Prop>,
        headers: &[Header],
    ) -> Result<Endpoint> {
        let url = self.string(url)?.to_string();
        let properties = match properties {
            None => serde_json::Value::Object(serde_json::Map::new()),
            Some(prop) => self.prop(prop)?,
        };
        let headers = headers
            .iter()
            .map(|(name, values)| {
                let values = values
                    .iter()
                    .map(|value| Ok(self.string(value)?.to_string()));
                Ok((name.to_string(), values.collect::<Result<_>>()?))
            })
            .collect::<Result<_>>()?;
        Ok(Endpoint {
            url,
            properties,
            headers,
        })
    }

    fn prop(&self, prop: &Prop) -> Result<serde_json::Value> {
        Ok(match prop {
            Prop::Value(value) => value.clone(),
            Prop::Template(parts) => serde_json::Value::String(self.render(parts)?),
            Prop::Array(items) => items
                .iter()
                .map(|item| self.prop(item))
                .collect::<Result<_>>()?,
            Prop::Object(fields) => fields
                .iter()
                .map(|(key, item)| Ok((key.to_string(), self.prop(item)?)))
                .collect::<Result<_>>()?,
        })
    }

    /// A url, error or header value; botocore takes any other value and
    /// fails later, which is left to Python.
    fn string(&self, expr: &Expr) -> Result<std::sync::Arc<str>> {
        match self.expr(expr)? {
            Some(EvalValue::Str(text)) => Ok(text),
            _ => Err(EvalError::unsupported(
                "a url, error or header is not a string",
            )),
        }
    }

    fn expr(&self, expr: &Expr) -> Result<Option<EvalValue>> {
        match expr {
            Expr::Lit(value) => Ok(Some(value.clone())),
            Expr::Unset => Ok(None),
            Expr::Template(parts) => Ok(Some(EvalValue::Str(self.render(parts)?.into()))),
            Expr::Ref(slot) => Ok(self.scope[slot.index()].clone()),
            Expr::Fn(id, args) => {
                let args = args
                    .iter()
                    .map(|arg| self.expr(arg))
                    .collect::<Result<Vec<_>>>()?;
                stdlib::call(*id, &args, self.lib.partitions)
            }
            Expr::GetAttr(target, path) => get_attr(self.expr(target)?.as_ref(), path),
        }
    }

    /// `resolve_template_string`: each reference's value, through its
    /// keys, as `str` makes it. An unset name is a `KeyError`.
    fn render(&self, parts: &[TemplatePart]) -> Result<String> {
        let mut out = String::new();
        for part in parts {
            let (slot, keys): (Slot, &[Box<str>]) = match part {
                TemplatePart::Lit(text) => {
                    out.push_str(text);
                    continue;
                }
                TemplatePart::Var(slot) => (*slot, &[]),
                TemplatePart::Path(slot, keys) => (*slot, keys),
            };
            let mut value = self.scope[slot.index()].as_ref();
            for key in keys {
                value = value.and_then(|value| value.field(key));
            }
            let value = value
                .ok_or_else(|| EvalError::unsupported("a template's name or key is missing"))?;
            out.push_str(&py_str(value)?);
        }
        Ok(out)
    }
}

/// `get_attr`: each key indexes a dict (a missing key is a `KeyError`);
/// a `name[index]` segment takes the name with `dict.get`, then the item
/// at the index, unset past the end, and ends the walk.
fn get_attr(target: Option<&EvalValue>, path: &Path) -> Result<Option<EvalValue>> {
    let crash = || EvalError::unsupported("getAttr raises");
    let mut value = target;
    for key in &path.keys {
        value = Some(value.and_then(|value| value.field(key)).ok_or_else(crash)?);
    }
    let Some((name, index)) = &path.index else {
        return Ok(value.cloned());
    };
    if let Some(name) = name {
        value = match value {
            Some(record @ EvalValue::Record(_)) => record.field(name),
            _ => return Err(crash()),
        };
    }
    match value {
        None => Ok(None),
        Some(EvalValue::Array(items)) => Ok(items.get(*index).cloned()),
        Some(EvalValue::Str(text)) => Ok(text
            .chars()
            .nth(*index)
            .map(|c| EvalValue::str(c.encode_utf8(&mut [0; 4])))),
        Some(_) => Err(crash()),
    }
}
