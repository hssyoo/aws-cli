//! The decoded rule set. Names resolve to scope slots and functions to
//! [`FnId`] at decode time, so evaluation does no hashing and no lookup
//! by name.
use std::sync::Arc;

/// A value during evaluation. Records keep their keys in document order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EvalValue {
    Str(Arc<str>),
    Bool(bool),
    Int(i64),
    Array(Arc<[EvalValue]>),
    Record(Arc<[(Box<str>, EvalValue)]>),
}

impl EvalValue {
    /// A string value.
    pub fn str(value: &str) -> Self {
        Self::Str(value.into())
    }
    /// Python's truthiness (`not` reads it): `False`, zero and an empty
    /// string, list or dict are false (an unset value, `None`, is false
    /// too, outside this type).
    pub(crate) fn truthy(&self) -> bool {
        match self {
            Self::Bool(value) => *value,
            Self::Int(value) => *value != 0,
            Self::Str(text) => !text.is_empty(),
            Self::Array(items) => !items.is_empty(),
            Self::Record(fields) => !fields.is_empty(),
        }
    }
    /// The Python type botocore's messages name; `None` for an array, a
    /// tuple or a list depending on where it came from.
    pub(crate) fn type_name(&self) -> Option<&'static str> {
        match self {
            Self::Str(_) => Some("str"),
            Self::Bool(_) => Some("bool"),
            Self::Int(_) => Some("int"),
            Self::Record(_) => Some("dict"),
            Self::Array(_) => None,
        }
    }
    /// The value of the first `key` of a record.
    pub(crate) fn field(&self, key: &str) -> Option<&Self> {
        match self {
            Self::Record(fields) => fields
                .iter()
                .find(|(name, _)| &**name == key)
                .map(|(_, v)| v),
            _ => None,
        }
    }
}

/// A scope slot: parameters take the first slots, in document order, and
/// each assignment the next free slot of its rule's scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Slot(pub(crate) u16);

impl Slot {
    pub(crate) fn index(self) -> usize {
        usize::from(self.0)
    }
}

/// A parameter's declared type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParamType {
    String,
    Boolean,
    StringArray,
}

/// A rule set parameter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParameterDef {
    pub(crate) name: Box<str>,
    pub(crate) ty: ParamType,
    pub(crate) builtin: Option<Box<str>>,
    pub(crate) required: bool,
    pub(crate) default: Option<EvalValue>,
    pub(crate) slot: Slot,
}

impl ParameterDef {
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn ty(&self) -> ParamType {
        self.ty
    }
    /// The built-in that supplies it (`AWS::Region`, …), if any.
    pub fn builtin(&self) -> Option<&str> {
        self.builtin.as_deref()
    }
    pub fn required(&self) -> bool {
        self.required
    }
    /// The default, which an unset parameter takes.
    pub fn default(&self) -> Option<&EvalValue> {
        self.default.as_ref()
    }
    pub fn slot(&self) -> Slot {
        self.slot
    }
}

/// A decoded `endpoint-rule-set-1.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleSet {
    pub(crate) version: Box<str>,
    pub(crate) params: Box<[ParameterDef]>,
    pub(crate) rules: Box<[Rule]>,
    pub(crate) scope_len: u16,
}

impl RuleSet {
    pub fn version(&self) -> &str {
        &self.version
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Rule {
    Endpoint {
        when: Box<[Condition]>,
        url: Expr,
        properties: Option<Prop>,
        headers: Box<[Header]>,
    },
    Error {
        when: Box<[Condition]>,
        message: Expr,
    },
    Tree {
        when: Box<[Condition]>,
        rules: Box<[Rule]>,
    },
}

impl Rule {
    pub(crate) fn when(&self) -> &[Condition] {
        match self {
            Self::Endpoint { when, .. } | Self::Error { when, .. } | Self::Tree { when, .. } => {
                when
            }
        }
    }
}

/// An endpoint's `properties`, walked as botocore's `resolve_properties`
/// walks it: a template string resolves, anything else stays as written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Prop {
    Value(serde_json::Value),
    Template(Box<[TemplatePart]>),
    Array(Box<[Prop]>),
    Object(Box<[(Box<str>, Prop)]>),
}

/// A header's name and the expressions of its values.
pub(crate) type Header = (Box<str>, Box<[Expr]>);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Condition {
    /// An [`Expr::Fn`] or [`Expr::GetAttr`].
    pub(crate) call: Expr,
    pub(crate) assign: Option<Slot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Expr {
    Lit(EvalValue),
    /// A reference to a name the rule set never binds, which is `None`.
    Unset,
    Template(Box<[TemplatePart]>),
    Ref(Slot),
    Fn(FnId, Box<[Expr]>),
    GetAttr(Box<Expr>, Path),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TemplatePart {
    Lit(Box<str>),
    /// `{name}`: a value in scope.
    Var(Slot),
    /// `{name#key#…}`: the value at those keys of a record in scope.
    Path(Slot, Box<[Box<str>]>),
}

/// A `getAttr` path: its keys, then what the first `name[index]` segment
/// names, where botocore's walk ends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Path {
    pub(crate) keys: Box<[Box<str>]>,
    pub(crate) index: Option<(Option<Box<str>>, usize)>,
}

/// The functions of the rules language.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FnId {
    BooleanEquals,
    StringEquals,
    IsSet,
    Not,
    IsValidHostLabel,
    ParseUrl,
    Substring,
    UriEncode,
    AwsPartition,
    AwsParseArn,
    AwsIsVirtualHostableS3Bucket,
}

impl FnId {
    /// The function a rule set names, and how many arguments it takes.
    pub(crate) fn lookup(name: &str) -> Option<(Self, usize)> {
        Some(match name {
            "booleanEquals" => (Self::BooleanEquals, 2),
            "stringEquals" => (Self::StringEquals, 2),
            "isSet" => (Self::IsSet, 1),
            "not" => (Self::Not, 1),
            "isValidHostLabel" => (Self::IsValidHostLabel, 2),
            "parseURL" => (Self::ParseUrl, 1),
            "substring" => (Self::Substring, 4),
            "uriEncode" => (Self::UriEncode, 1),
            "aws.partition" => (Self::AwsPartition, 1),
            "aws.parseArn" => (Self::AwsParseArn, 1),
            "aws.isVirtualHostableS3Bucket" => (Self::AwsIsVirtualHostableS3Bucket, 2),
            _ => return None,
        })
    }
}
