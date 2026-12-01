//! `partitions.json` → [`Partitions`], and `aws.partition`'s lookup, as
//! botocore's `aws_partition` reads them: the first partition that lists
//! the region or whose `regionRegex` matches it (Python's `re.match`),
//! else the first partition; its `outputs`, with `name` set to its id.
use crate::error::{DecodeError, EvalError};
use crate::ir::EvalValue;
use serde_json::Value;

/// The partitions `aws.partition` matches a region against.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Partitions(Vec<Partition>);

#[derive(Debug, Clone, PartialEq, Eq)]
struct Partition {
    regions: Vec<Box<str>>,
    regex: Regex,
    outputs: EvalValue,
}

type Result<T> = std::result::Result<T, DecodeError>;

fn fail<T>(detail: impl Into<String>) -> Result<T> {
    Err(DecodeError::partitions(detail.into()))
}

impl Partitions {
    /// No partitions: `aws.partition` then raises.
    pub fn empty() -> Self {
        Self::default()
    }

    /// Decodes a `partitions.json`.
    pub fn decode(json: &[u8]) -> Result<Self> {
        let root: Value =
            serde_json::from_slice(json).or_else(|error| fail(format!("not JSON: {error}")))?;
        let Some(list) = root.get("partitions").and_then(Value::as_array) else {
            return fail("partitions is not an array");
        };
        list.iter().map(partition).collect::<Result<_>>().map(Self)
    }

    /// `aws.partition(region)`; an unset region takes the first partition.
    pub(crate) fn lookup(&self, region: Option<&str>) -> std::result::Result<EvalValue, EvalError> {
        let matched = region.and_then(|region| {
            self.0.iter().find(|p| {
                p.regex.matches(region) || p.regions.iter().any(|known| **known == *region)
            })
        });
        matched
            .or_else(|| self.0.first())
            .map(|p| p.outputs.clone())
            .ok_or_else(|| EvalError::unsupported("aws.partition: no partitions"))
    }
}

fn partition(partition: &Value) -> Result<Partition> {
    let Some(id) = partition.get("id").and_then(Value::as_str) else {
        return fail("a partition's id is not a string");
    };
    let Some(outputs) = partition.get("outputs").and_then(Value::as_object) else {
        return fail(format!("partition {id}: outputs is not an object"));
    };
    let Some(pattern) = partition.get("regionRegex").and_then(Value::as_str) else {
        return fail(format!("partition {id}: regionRegex is not a string"));
    };
    let regex = Regex::new(pattern)
        .ok_or(())
        .or_else(|()| fail(format!("partition {id}: unsupported regex {pattern:?}")))?;
    let Some(regions) = partition.get("regions").and_then(Value::as_object) else {
        return fail(format!("partition {id}: regions is not an object"));
    };
    let mut fields = outputs
        .iter()
        .filter(|(key, _)| *key != "name")
        .map(|(k, v)| Ok((k.as_str().into(), value(v)?)))
        .collect::<Result<Vec<(Box<str>, EvalValue)>>>()?;
    // `format_partition_output` sets `name`, in place if it is there.
    let at = outputs
        .keys()
        .position(|key| key == "name")
        .unwrap_or(fields.len());
    fields.insert(at, ("name".into(), EvalValue::str(id)));
    Ok(Partition {
        regions: regions.keys().map(|r| r.as_str().into()).collect(),
        regex,
        outputs: EvalValue::Record(fields.into()),
    })
}

/// A partition output as a value: strings, booleans, integers, arrays and
/// objects.
fn value(json: &Value) -> Result<EvalValue> {
    Ok(match json {
        Value::String(text) => EvalValue::str(text),
        Value::Bool(flag) => EvalValue::Bool(*flag),
        Value::Number(n) => EvalValue::Int(
            n.as_i64()
                .map_or_else(|| fail(format!("{n} is not an integer")), Ok)?,
        ),
        Value::Array(items) => {
            EvalValue::Array(items.iter().map(value).collect::<Result<Vec<_>>>()?.into())
        }
        Value::Object(fields) => EvalValue::Record(
            fields
                .iter()
                .map(|(k, v)| Ok((k.as_str().into(), value(v)?)))
                .collect::<Result<Vec<_>>>()?
                .into(),
        ),
        Value::Null => return fail("null is not an output"),
    })
}

/// The subset of Python's `re` a `regionRegex` is written in, matched
/// as `re.match` matches, backtracking: an optional `^`; literal
/// characters, `.`, `\d`, `\w` (ASCII, as a region the lookup reads is)
/// and escaped punctuation, each optionally followed by `*`, `+` or `?`;
/// groups of literal alternatives `(a|b)`; an optional `$`, which also
/// matches before a final newline.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Regex {
    items: Vec<(Atom, Repeat)>,
    end: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Atom {
    Char(u8),
    Any,
    Digit,
    Word,
    Group(Vec<Box<[u8]>>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Repeat {
    One,
    Optional,
    Star,
    Plus,
}

impl Regex {
    fn new(pattern: &str) -> Option<Self> {
        let body = pattern.strip_prefix('^').unwrap_or(pattern);
        let (body, end) = match body.strip_suffix('$') {
            Some(body) if !body.ends_with('\\') => (body, true),
            _ => (body, false),
        };
        let body = body.as_bytes();
        let mut items = Vec::new();
        let mut at = 0;
        while let Some(&byte) = body.get(at) {
            at += 1;
            let atom = match byte {
                b'.' => Atom::Any,
                b'\\' => {
                    at += 1;
                    match *body.get(at - 1)? {
                        b'd' => Atom::Digit,
                        b'w' => Atom::Word,
                        other if other.is_ascii_punctuation() => Atom::Char(other),
                        _ => return None,
                    }
                }
                b'(' => {
                    let len = body[at..].iter().position(|&b| b == b')')?;
                    let group = &body[at..at + len];
                    at += len + 1;
                    let literal =
                        |v: &[u8]| v.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'-');
                    let variants: Vec<Box<[u8]>> =
                        group.split(|&b| b == b'|').map(Into::into).collect();
                    if !variants.iter().all(|v| literal(v)) {
                        return None;
                    }
                    Atom::Group(variants)
                }
                b'^' | b'$' | b'*' | b'+' | b'?' | b'{' | b'}' | b'[' | b']' | b'|' | b')' => {
                    return None;
                }
                other if other.is_ascii_graphic() => Atom::Char(other),
                _ => return None,
            };
            let repeat = match body.get(at) {
                Some(b'?') => Repeat::Optional,
                Some(b'*') => Repeat::Star,
                Some(b'+') => Repeat::Plus,
                _ => Repeat::One,
            };
            if repeat != Repeat::One {
                at += 1;
                if matches!(atom, Atom::Group(_))
                    || matches!(body.get(at), Some(b'?' | b'*' | b'+'))
                {
                    return None;
                }
            }
            items.push((atom, repeat));
        }
        Some(Self { items, end })
    }

    fn matches(&self, region: &str) -> bool {
        self.at(0, region.as_bytes())
    }

    fn at(&self, item: usize, text: &[u8]) -> bool {
        let Some((atom, repeat)) = self.items.get(item) else {
            return !self.end || text.is_empty() || text == b"\n";
        };
        if let Atom::Group(variants) = atom {
            return variants
                .iter()
                .any(|v| text.starts_with(v) && self.at(item + 1, &text[v.len()..]));
        }
        let run = text.iter().take_while(|&&b| one(atom, b)).count();
        let (least, most) = match repeat {
            Repeat::One => (1, 1),
            Repeat::Optional => (0, 1),
            Repeat::Star => (0, run),
            Repeat::Plus => (1, run),
        };
        (least..=most.min(run))
            .rev()
            .any(|n| self.at(item + 1, &text[n..]))
    }
}

fn one(atom: &Atom, byte: u8) -> bool {
    match atom {
        Atom::Char(c) => byte == *c,
        Atom::Any => byte != b'\n',
        Atom::Digit => byte.is_ascii_digit(),
        Atom::Word => byte.is_ascii_alphanumeric() || byte == b'_',
        Atom::Group(_) => false,
    }
}
