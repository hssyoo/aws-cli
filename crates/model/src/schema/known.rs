//! Trait storage: Smithy trait ids, the typed slots code reads, and the
//! views over the raw texts.
//!
//! The slots are botocore's reading of a description, addressed by Smithy
//! ids: what a slot holds is what botocore reads from `service-2.json`
//! (one `locationName`, a raw `location`, truthy C2J flags), and a codec
//! reads that, never a Smithy trait's own semantics. A Smithy front-end
//! lowers its traits into these slots (`jsonName` or `xmlName` by the
//! protocol, `httpHeader` into `location` and `locationName`), and so
//! cannot represent a model whose `jsonName` and `xmlName` differ or that
//! serves two protocols with different names. The alternative, kept open:
//! store Smithy's own traits and derive one botocore view per protocol in
//! this crate, which the codecs would read instead of these slots.
//!
//! Every C2J key or Smithy trait lands in exactly one place: a slot, if any
//! code reads it, else the cold map. [`KNOWN`] says which for each known id;
//! an id it does not list is unknown, kept in the cold map and recorded as
//! uninterpreted (see [`super::ColdTraits::insert_unknown`]).
use super::strings::StrId;
use super::types::ShapeType;
use crate::pyrepr::float_repr;
use std::sync::Arc;

/// A known trait's Smithy shape id: an index into [`KNOWN`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TraitId(u16);

/// Where a known trait is stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Storage {
    /// A typed slot: of [`KnownTraits`], or of an operation or the service.
    Slot,
    /// The cold map: kept, read by nothing.
    Cold,
    /// Accepted and stored nowhere: read by nothing, or translated into
    /// other slots; a front-end may drop it or keep it cold.
    Ignored,
}

/// Whether the native client does what botocore does with a trait.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Support {
    /// It does, for every value: the trait is implemented, or it has no
    /// effect the native route could miss.
    Implemented,
    /// It leaves an operation that reaches the trait, for the values the
    /// reason names, to Python: the client's admission refuses it, before
    /// any credential, with one check per refused trait (its tests hold the
    /// two in step).
    Refused(&'static str),
}

/// One known trait: its id, storage, the C2J keys a C2J front-end reads it
/// from (also its name in the projection), its flag bit, and its support.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Known {
    pub id: &'static str,
    pub storage: Storage,
    /// The `service-2.json` keys of a shape, reference, operation or
    /// `metadata` that the C2J front-end translates into this trait.
    pub c2j: &'static [&'static str],
    pub flag: Option<Flag>,
    pub support: Support,
}

/// The single declaration of every known trait. It generates [`KNOWN`],
/// the [`traits`] constants and [`FLAGS`], so adding a trait cannot shift
/// a hand-written index; the C2J key `match`es and the projection's tables
/// are tested against it. Entries are only appended. Each row:
/// `NAME = "id" => Storage [c2j keys] (flag Variant)?: Support`.
macro_rules! known_traits {
    ($($name:ident = $id:literal => $storage:ident [$($c2j:literal),*] $(flag $flag:ident)?:
        $support:ident $(($reason:literal))?,)*) => {
        /// Every known trait, in [`TraitId`] order.
        pub const KNOWN: &[Known] = &[$(Known {
            id: $id,
            storage: Storage::$storage,
            c2j: &[$($c2j),*],
            flag: known_traits!(@flag $($flag)?),
            support: Support::$support $(($reason))?,
        },)*];
        /// One constant per [`KNOWN`] entry.
        pub mod traits {
            use super::TraitId;
            known_traits!(@ids 0; $($name)*);
        }
    };
    (@flag $flag:ident) => { Some(Flag::$flag) };
    (@flag) => { None };
    (@ids $index:expr; $name:ident $($rest:ident)*) => {
        pub const $name: TraitId = TraitId($index);
        known_traits!(@ids $index + 1; $($rest)*);
    };
    (@ids $index:expr;) => {};
}

known_traits! {
    SENSITIVE = "smithy.api#sensitive" => Slot ["sensitive"] flag Sensitive: Implemented,
    XML_ATTRIBUTE = "smithy.api#xmlAttribute" => Slot ["xmlAttribute"] flag XmlAttribute:
        Implemented,
    XML_FLATTENED = "smithy.api#xmlFlattened" => Slot ["flattened"] flag XmlFlattened: Implemented,
    STREAMING = "smithy.api#streaming" => Slot ["streaming"] flag Streaming:
        Refused("a streaming member that is not its end's blob payload, or one S3 would sign"),
    EVENT_STREAM = "c2j#eventstream" => Slot ["eventstream"] flag EventStream:
        Refused("an event stream at either end"),
    // Read only inside an event stream, which is refused.
    EVENT_HEADER = "smithy.api#eventHeader" => Slot ["eventheader"] flag EventHeader: Implemented,
    EVENT_PAYLOAD = "smithy.api#eventPayload" => Slot ["eventpayload"] flag EventPayload:
        Implemented,
    HOST_LABEL = "smithy.api#hostLabel" => Slot ["hostLabel"] flag HostLabel: Implemented,
    IDEMPOTENCY_TOKEN = "smithy.api#idempotencyToken" => Slot ["idempotencyToken"]
        flag IdempotencyToken: Implemented,
    ERROR = "smithy.api#error" => Slot ["exception"] flag Error: Implemented,
    REQUIRES_LENGTH = "smithy.api#requiresLength" => Slot ["requiresLength"] flag RequiresLength:
        Implemented,
    DEPRECATED = "smithy.api#deprecated" => Slot ["deprecated"] flag Deprecated: Implemented,
    // Read only by endpoint discovery, which runs only where it is required.
    ENDPOINT_DISCOVERY_ID = "aws.api#clientEndpointDiscoveryId" => Slot ["endpointdiscoveryid"]
        flag EndpointDiscoveryId: Implemented,
    JSON_VALUE = "c2j#jsonvalue" => Slot ["jsonvalue"] flag JsonValue: Implemented,
    LOCATION = "c2j#location" => Slot ["location"]: Implemented,
    LOCATION_NAME = "c2j#locationName" => Slot ["locationName"]: Implemented,
    // The body names: botocore has one `locationName` per member, so a
    // Smithy front-end translates the protocol's family into the
    // `c2j#locationName` slot, as it does the HTTP bindings below.
    JSON_NAME = "smithy.api#jsonName" => Ignored []: Implemented,
    XML_NAME = "smithy.api#xmlName" => Ignored []: Implemented,
    EC2_QUERY_NAME = "aws.protocols#ec2QueryName" => Slot ["queryName"]: Implemented,
    HTTP_PAYLOAD = "smithy.api#httpPayload" => Slot ["payload"]: Implemented,
    TIMESTAMP_FORMAT = "smithy.api#timestampFormat" => Slot ["timestampFormat"]: Implemented,
    XML_NAMESPACE = "smithy.api#xmlNamespace" => Slot ["xmlNamespace"]: Implemented,
    REQUIRED = "smithy.api#required" => Slot ["required"]: Implemented,
    ENUM = "smithy.api#enum" => Slot ["enum"]: Implemented,
    LENGTH = "smithy.api#length" => Slot ["min", "max"]: Implemented,
    RANGE = "smithy.api#range" => Slot ["min", "max"]: Implemented,
    PATTERN = "smithy.api#pattern" => Slot ["pattern"]: Implemented,
    HTTP_ERROR = "smithy.api#httpError" => Slot ["error"]: Implemented,
    AWS_QUERY_ERROR = "aws.protocols#awsQueryError" => Slot ["error"]: Implemented,
    RETRYABLE = "smithy.api#retryable" => Slot ["retryable"]: Implemented,
    CONTEXT_PARAM = "smithy.rules#contextParam" => Slot ["contextParam"]: Implemented,
    RESULT_WRAPPER = "c2j#resultWrapper" => Slot ["resultWrapper"]: Implemented,
    HTTP = "smithy.api#http" => Slot ["http"]: Implemented,
    ENDPOINT = "smithy.api#endpoint" => Slot ["endpoint"]: Implemented,
    AUTH = "smithy.api#auth" => Slot ["auth"]:
        Refused("an auth type the client cannot sign with"),
    AUTH_TYPE = "c2j#authtype" => Slot ["authtype"]:
        Refused("an auth type the client cannot sign with"),
    UNSIGNED_PAYLOAD = "aws.auth#unsignedPayload" => Slot ["unsignedPayload"]:
        Refused("an unsigned payload under SigV4"),
    // `crate::checksum` in the client refuses, in prepare, what it leaves
    // to Python: a decision that needs the configuration.
    HTTP_CHECKSUM_REQUIRED = "smithy.api#httpChecksumRequired" => Slot ["httpChecksumRequired"]:
        Implemented,
    HTTP_CHECKSUM = "aws.protocols#httpChecksum" => Slot ["httpChecksum"]: Implemented,
    REQUEST_COMPRESSION = "smithy.api#requestCompression" => Slot ["requestcompression"]:
        Refused("request compression"),
    CLIENT_DISCOVERED_ENDPOINT = "aws.api#clientDiscoveredEndpoint" => Slot ["endpointdiscovery"]:
        Refused("required endpoint discovery (botocore's default mode discovers only then)"),
    ENDPOINT_OPERATION = "c2j#endpointoperation" => Slot ["endpointoperation"]:
        Refused("the discovery operation, which botocore sends with x-amz-api-version"),
    STATIC_CONTEXT_PARAMS = "smithy.rules#staticContextParams" => Slot ["staticContextParams"]:
        Implemented,
    OPERATION_CONTEXT_PARAMS = "smithy.rules#operationContextParams" => Slot
        ["operationContextParams"]:
        Refused("operation context parameters, which botocore evaluates with JMESPath"),
    AWS_SERVICE = "aws.api#service" => Slot ["apiVersion", "endpointPrefix", "serviceId"]:
        Implemented,
    SIGV4 = "aws.auth#sigv4" => Slot ["signingName"]: Implemented,
    AWS_QUERY_COMPATIBLE = "aws.protocols#awsQueryCompatible" => Slot ["awsQueryCompatible"]:
        Implemented,
    CLIENT_CONTEXT_PARAMS = "smithy.rules#clientContextParams" => Slot ["clientContextParams"]:
        Implemented,
    // A protocol the client does not implement is refused by its protocol
    // registry, before any trait.
    AWS_JSON_1_0 = "aws.protocols#awsJson1_0" => Slot ["protocol", "protocols", "jsonVersion"]:
        Implemented,
    AWS_JSON_1_1 = "aws.protocols#awsJson1_1" => Slot ["protocol", "protocols", "jsonVersion"]:
        Implemented,
    REST_JSON_1 = "aws.protocols#restJson1" => Slot ["protocol", "protocols"]: Implemented,
    REST_XML = "aws.protocols#restXml" => Slot ["protocol", "protocols"]: Implemented,
    AWS_QUERY = "aws.protocols#awsQuery" => Slot ["protocol", "protocols"]: Implemented,
    EC2_QUERY = "aws.protocols#ec2Query" => Slot ["protocol", "protocols"]: Implemented,
    RPC_V2_CBOR = "smithy.protocols#rpcv2Cbor" => Slot ["protocol", "protocols"]: Implemented,
    // Read only inside an event stream, which is refused.
    EVENT = "c2j#event" => Cold ["event"]: Implemented,
    DOCUMENT = "c2j#document" => Cold ["document"]: Implemented,
    UNION = "c2j#union" => Cold ["union"]: Implemented,
    MEDIA_TYPE = "smithy.api#mediaType" => Cold []: Implemented,
    DOCUMENTATION = "smithy.api#documentation" => Ignored []: Implemented,
    EXAMPLES = "smithy.api#examples" => Ignored []: Implemented,
    TITLE = "smithy.api#title" => Ignored []: Implemented,
    IDEMPOTENT = "smithy.api#idempotent" => Ignored []: Implemented,
    READONLY = "smithy.api#readonly" => Ignored []: Implemented,
    SPARSE = "smithy.api#sparse" => Ignored []: Implemented,
    TAGS = "smithy.api#tags" => Ignored []: Implemented,
    // Structure markers and defaults botocore never reads: it applies no
    // default (a non-goal here too).
    INPUT = "smithy.api#input" => Ignored []: Implemented,
    OUTPUT = "smithy.api#output" => Ignored []: Implemented,
    DEFAULT = "smithy.api#default" => Ignored []: Implemented,
    // The HTTP bindings: a Smithy front-end translates each into the raw
    // `c2j#location` and `c2j#locationName` slots and stores the id itself
    // nowhere, so no model refuses on them and `has_trait` answers false
    // for them (translated, not queryable: `Schema::http_binding` is the
    // read).
    HTTP_HEADER = "smithy.api#httpHeader" => Ignored []: Implemented,
    HTTP_LABEL = "smithy.api#httpLabel" => Ignored []: Implemented,
    HTTP_QUERY = "smithy.api#httpQuery" => Ignored []: Implemented,
    HTTP_QUERY_PARAMS = "smithy.api#httpQueryParams" => Ignored []: Implemented,
    HTTP_PREFIX_HEADERS = "smithy.api#httpPrefixHeaders" => Ignored []: Implemented,
    HTTP_RESPONSE_CODE = "smithy.api#httpResponseCode" => Ignored []: Implemented,
}

impl TraitId {
    /// The known id with this text; `None` for an unknown trait.
    pub fn parse(text: &str) -> Option<Self> {
        let index = KNOWN.iter().position(|known| known.id == text)?;
        u16::try_from(index).ok().map(Self)
    }

    pub fn as_str(self) -> &'static str {
        self.known().id
    }

    pub fn storage(self) -> Storage {
        self.known().storage
    }

    pub fn support(self) -> Support {
        self.known().support
    }

    /// Its declaration.
    pub fn known(self) -> &'static Known {
        &KNOWN[usize::from(self.0)]
    }

    /// Every known id, in [`KNOWN`] order.
    pub fn all() -> impl ExactSizeIterator<Item = Self> {
        (0..KNOWN.len()).map(|index| Self(u16::try_from(index).unwrap_or(u16::MAX)))
    }
}

/// A boolean trait, as a bit of [`TraitFlags`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Flag {
    Sensitive = 1 << 0,
    XmlAttribute = 1 << 1,
    XmlFlattened = 1 << 2,
    Streaming = 1 << 3,
    EventStream = 1 << 4,
    EventHeader = 1 << 5,
    EventPayload = 1 << 6,
    HostLabel = 1 << 7,
    IdempotencyToken = 1 << 8,
    Error = 1 << 9,
    RequiresLength = 1 << 10,
    Deprecated = 1 << 11,
    EndpointDiscoveryId = 1 << 12,
    JsonValue = 1 << 13,
}

/// Each flag with its trait id, from the [`KNOWN`] rows that name one.
pub const FLAGS: [(Flag, TraitId); 14] = {
    let mut flags = [(Flag::Sensitive, TraitId(0)); 14];
    let (mut index, mut count): (u16, usize) = (0, 0);
    while (index as usize) < KNOWN.len() {
        if let Some(flag) = KNOWN[index as usize].flag {
            flags[count] = (flag, TraitId(index));
            count += 1;
        }
        index += 1;
    }
    assert!(count == flags.len(), "one FLAGS entry per flag row");
    flags
};

/// The boolean traits a schema carries.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct TraitFlags(u32);

impl TraitFlags {
    pub const fn is(self, flag: Flag) -> bool {
        self.0 & flag as u32 != 0
    }

    pub fn set(&mut self, flag: Flag, on: bool) {
        if on {
            self.0 |= flag as u32;
        } else {
            self.0 &= !(flag as u32);
        }
    }
}

/// A `min` or `max` as the number the model wrote: `str()` prints an
/// integer bound without a fraction and a float one with Python's `repr`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Bound {
    Integer(i64),
    Float(f64),
}

impl std::fmt::Display for Bound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Integer(value) => value.fmt(f),
            Self::Float(value) => f.write_str(&float_repr(*value)),
        }
    }
}

/// An `xmlNamespace`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct XmlNamespace {
    pub uri: Option<StrId>,
    pub prefix: Option<StrId>,
}

/// An error shape's `error` object.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ErrorInfo {
    pub code: Option<StrId>,
    pub http_status: Option<u16>,
    pub sender_fault: bool,
}

/// An error shape's `retryable` object.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Retryable {
    pub throttling: bool,
}

/// The typed slots, filled by a front-end with botocore's meaning. Texts
/// are raw: no defaults are applied, each consumer applies botocore's own.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct KnownTraits {
    pub flags: TraitFlags,
    /// Raw C2J `location`.
    pub location: Option<StrId>,
    /// Raw C2J `locationName` (botocore's `serialization['name']`).
    pub location_name: Option<StrId>,
    pub ec2_query_name: Option<StrId>,
    /// A structure's payload member name; it may name no member.
    pub payload: Option<StrId>,
    /// Raw text; [`TimestampFormat`] is the view.
    pub timestamp_format: Option<StrId>,
    pub xml_namespace: Option<XmlNamespace>,
    /// A structure's required names in botocore's list order; they may name
    /// non-members.
    pub required: Option<Arc<[StrId]>>,
    pub enum_values: Option<Arc<[StrId]>>,
    pub min: Option<Bound>,
    pub max: Option<Bound>,
    pub pattern: Option<StrId>,
    pub error: Option<ErrorInfo>,
    pub retryable: Option<Retryable>,
    pub context_param: Option<StrId>,
    /// An operation output root's awsQuery `resultWrapper`.
    pub result_wrapper: Option<StrId>,
}

impl KnownTraits {
    /// Smithy's member-over-target merge, by trait id: `self` is the
    /// target's set, `over` the member's; the member wins and flags only add.
    /// The C2J front-end merges keys before translating instead (it can
    /// clear a flag), so it passes resolved sets.
    #[must_use]
    pub fn overlaid(&self, over: &Self) -> Self {
        fn pick<T: Clone>(over: &Option<T>, under: &Option<T>) -> Option<T> {
            over.as_ref().or(under.as_ref()).cloned()
        }
        Self {
            flags: TraitFlags(self.flags.0 | over.flags.0),
            location: pick(&over.location, &self.location),
            location_name: pick(&over.location_name, &self.location_name),
            ec2_query_name: pick(&over.ec2_query_name, &self.ec2_query_name),
            payload: pick(&over.payload, &self.payload),
            timestamp_format: pick(&over.timestamp_format, &self.timestamp_format),
            xml_namespace: pick(&over.xml_namespace, &self.xml_namespace),
            required: pick(&over.required, &self.required),
            enum_values: pick(&over.enum_values, &self.enum_values),
            min: pick(&over.min, &self.min),
            max: pick(&over.max, &self.max),
            pattern: pick(&over.pattern, &self.pattern),
            error: pick(&over.error, &self.error),
            retryable: pick(&over.retryable, &self.retryable),
            context_param: pick(&over.context_param, &self.context_param),
            result_wrapper: pick(&over.result_wrapper, &self.result_wrapper),
        }
    }

    /// Every string the slots name, for the builder's range check.
    pub(super) fn strings(&self) -> impl Iterator<Item = StrId> + '_ {
        let single = [
            self.location,
            self.location_name,
            self.ec2_query_name,
            self.payload,
            self.timestamp_format,
            self.pattern,
            self.context_param,
            self.result_wrapper,
            self.xml_namespace.and_then(|ns| ns.uri),
            self.xml_namespace.and_then(|ns| ns.prefix),
            self.error.and_then(|error| error.code),
        ];
        let lists = self.required.iter().chain(&self.enum_values);
        single
            .into_iter()
            .flatten()
            .chain(lists.flat_map(|list| list.iter().copied()))
    }

    /// Whether the slot of a shape-level trait is filled; `None` for an id
    /// with no shape slot (operation, service, cold or ignored ids).
    pub(super) fn has_slot(&self, id: TraitId, shape_type: ShapeType) -> Option<bool> {
        if let Some((flag, _)) = FLAGS.iter().find(|(_, flag_id)| *flag_id == id) {
            return Some(self.flags.is(*flag));
        }
        let bounded = self.min.is_some() || self.max.is_some();
        let present = match id {
            traits::LOCATION => self.location.is_some(),
            traits::LOCATION_NAME => self.location_name.is_some(),
            traits::EC2_QUERY_NAME => self.ec2_query_name.is_some(),
            traits::HTTP_PAYLOAD => self.payload.is_some(),
            traits::TIMESTAMP_FORMAT => self.timestamp_format.is_some(),
            traits::XML_NAMESPACE => self.xml_namespace.is_some(),
            traits::REQUIRED => self.required.is_some(),
            traits::ENUM => self.enum_values.is_some(),
            traits::LENGTH => bounded && !shape_type.is_number(),
            traits::RANGE => bounded && shape_type.is_number(),
            traits::PATTERN => self.pattern.is_some(),
            traits::HTTP_ERROR => self.error.is_some_and(|e| e.http_status.is_some()),
            traits::AWS_QUERY_ERROR => self.error.is_some_and(|e| e.code.is_some()),
            traits::RETRYABLE => self.retryable.is_some(),
            traits::CONTEXT_PARAM => self.context_param.is_some(),
            traits::RESULT_WRAPPER => self.result_wrapper.is_some(),
            _ => return None,
        };
        Some(present)
    }
}

/// A member's HTTP binding, derived from raw `location` and
/// `locationName`, with no defaults: each consumer applies botocore's (the
/// headers prefix is the member name when serializing, `""` when parsing).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HttpBinding<'s> {
    Body,
    Header(Option<&'s str>),
    PrefixHeaders(Option<&'s str>),
    Query(Option<&'s str>),
    Label(Option<&'s str>),
    ResponseCode(Option<&'s str>),
    /// A `location` botocore has no serializer branch for.
    Other(&'s str),
}

impl<'s> HttpBinding<'s> {
    pub(super) fn of(location: Option<&'s str>, name: Option<&'s str>) -> Self {
        match location {
            None => Self::Body,
            Some("header") => Self::Header(name),
            Some("headers") => Self::PrefixHeaders(name),
            Some("querystring") => Self::Query(name),
            Some("uri") => Self::Label(name),
            Some("statusCode") => Self::ResponseCode(name),
            Some(other) => Self::Other(other),
        }
    }
}

/// A view over a raw `timestampFormat`. botocore lower-cases the text at
/// use, so the known names match regardless of ASCII case (no non-ASCII
/// text lower-cases to one of them); anything else is `Other`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimestampFormat<'s> {
    Iso8601,
    UnixTimestamp,
    Rfc822,
    Other(&'s str),
}

impl<'s> TimestampFormat<'s> {
    pub fn of(text: &'s str) -> Self {
        let named = [
            ("iso8601", Self::Iso8601),
            ("unixtimestamp", Self::UnixTimestamp),
            ("rfc822", Self::Rfc822),
        ];
        named
            .into_iter()
            .find(|(name, _)| text.eq_ignore_ascii_case(name))
            .map_or(Self::Other(text), |(_, format)| format)
    }
}

#[cfg(test)]
mod tests;
