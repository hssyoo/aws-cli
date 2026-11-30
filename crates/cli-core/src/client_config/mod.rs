//! Resolve one invocation's client settings and preserve their configuration
//! sources. The `s3` commands' own record, which builds on these, is
//! `s3::client_config`'s.
use crate::command::{CredentialSource, Globals};
pub use crate::endpoint_config::AddressingStyle;
use crate::{EnvMap, aws_profile, cli_error::PythonReason, shared_config};
use awscli_config::ParsedFiles;
use botocore_runtime::retry::RetryMode;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
mod ca_bundle;
pub mod coerce;
mod settings;
pub mod user_agent;
/// The CA bundle fixtures and bounds the settings' tests use, for the tests
/// of the records built on these settings.
#[cfg(any(test, feature = "testing"))]
pub mod testing {
    pub use super::ca_bundle::{LINE_BUFFER_BYTES, TEST_CERTIFICATE_PEM, TEST_KEY_PEM};
}
#[doc(inline)]
pub use settings::{
    ClientSettings, SettingsInputs, holds_only_certificates, is_blank_path, reject_blank,
    resolve_client_arguments, resolve_globals, resolve_settings, s3_addressing_style, start,
    trust_reason,
};

const TIMEOUT_SECONDS_MAX: i64 = i64::MAX / 1_000_000_000;
/// The connect and read timeouts when `--cli-connect-timeout` and
/// `--cli-read-timeout` are unset: botocore's `DEFAULT_TIMEOUT` of 60 s,
/// which globalargs.py `_resolve_timeout` applies.
const TIMEOUT_MS_DEFAULT: u32 = botocore_runtime::config::DEFAULT_TIMEOUT_MS;
const MEMORY_LIMIT_MIB: u64 = 1 << 20;
const MEMORY_LIMIT_GIB: u64 = 1 << 30;
const TRUST_PATH_BYTES_MAX: usize = if cfg!(target_vendor = "apple") {
    1024
} else {
    4096
};
/// The payload entry that holds botocore's CA bundle, as `_zippy_finder.get_data`
/// names it in crates/python-fallback/python/runtime.py. A native client
/// borrows it from the payload ([`embedded_ca_bundle`]), and the trust
/// record names it.
pub const CACERT_ENTRY_NAME: &str = "awscli/botocore/cacert.pem";

/// botocore's CA bundle as `payload` embeds it ([`CACERT_ENTRY_NAME`]),
/// which a native client trusts when nothing configures another; `None`
/// for a payload without one. The entrypoint holds the payload.
pub fn embedded_ca_bundle(payload: &[u8]) -> Option<&[u8]> {
    let view = pyload::View::new(payload).ok()?;
    let entry = view.find(CACERT_ENTRY_NAME.as_bytes()).ok()??.entry;
    debug_assert!(
        !entry.is_compressed(),
        "the packer stores the CA bundle uncompressed"
    );
    let pem = view.stored_bytes(entry).ok()?;
    debug_assert_eq!(
        pem.len() as u64,
        entry.uncompressed_len,
        "a raw entry stores its whole length"
    );
    Some(pem)
}
const _: () = {
    assert!(TRUST_PATH_BYTES_MAX > 1);
    assert!(TIMEOUT_SECONDS_MAX <= i64::MAX / 1000);
    assert!(TIMEOUT_SECONDS_MAX * 1000 > u32::MAX as i64);
};
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Source {
    #[default]
    Default,
    Persona,
    Flag(&'static str),
    Env(&'static str),
    Profile(&'static str),
    S3(&'static str),
}
impl Source {
    pub fn setting_name(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Persona => "persona",
            Self::Flag(v) | Self::Env(v) | Self::Profile(v) | Self::S3(v) => v,
        }
    }
}
impl std::fmt::Display for Source {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Default => f.write_str("default"),
            Self::Persona => f.write_str("persona"),
            Self::Flag(v) => write!(f, "flag {v}"),
            Self::Env(v) => write!(f, "environment variable {v}"),
            Self::Profile(v) => write!(f, "profile key {v}"),
            Self::S3(v) => write!(f, "profile key s3.{v}"),
        }
    }
}
/// The record inputs the decision table's honored rows feed. Every honored row
/// of cli-router's table that this record consumes names one of them. This
/// crate sits below the router and cannot see the table, so each reader
/// consults the names [`Field::settings`] lists, and cli-router's tests hold
/// the two in step: every field has an honored row, and the rows naming a field
/// are exactly its settings, in its precedence order. [`resolve`] reads the
/// fields in declaration order and stops at the first value only Python can
/// report, which follows upstream's phases: the botocore client's arguments and
/// its `Config` (`ClientArgsCreator.get_client_args`), then its endpoint and CA
/// bundle, then the transfer configuration, then the CRT client, whose buffer
/// pool checks the part size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    /// The `s3` block's endpoint rule inputs: `addressing_style`,
    /// `use_accelerate_endpoint`, and `use_dualstack_endpoint`.
    S3Endpoint,
    /// The `s3` block's `payload_signing_enabled`, which S3's signer reads
    /// (`S3SigV4Auth._should_sha256_sign_payload`) and `ensure_boolean`
    /// converts, never rejecting a value.
    PayloadSigning,
    /// `AWS_MAX_ATTEMPTS`, then the profile's `max_attempts`.
    MaxAttempts,
    /// `AWS_REQUEST_CHECKSUM_CALCULATION`, then the profile's
    /// `request_checksum_calculation`.
    RequestChecksumCalculation,
    /// `AWS_RESPONSE_CHECKSUM_VALIDATION`, then the profile's
    /// `response_checksum_validation`.
    ResponseChecksumValidation,
    /// `AWS_RETRY_MODE`, then the profile's `retry_mode`.
    RetryMode,
    /// The profile's `tcp_keepalive`.
    TcpKeepalive,
    /// The CA bundle path: `AWS_CA_BUNDLE`, then the profile's `ca_bundle`,
    /// then `REQUESTS_CA_BUNDLE`.
    CaBundle,
    /// The proxy variables of both destination schemes and the bypass list,
    /// which `proxy::Environment::from_map` reads.
    Proxy,
    /// The `s3` block's transfer keys, coerced in upstream's pipeline order.
    Transfer,
    /// The CRT's memory-limit variables, which size the buffer pool a
    /// configured part size must fit when upstream's CRT client is built.
    MemoryLimit,
    /// `AWS_SDK_UA_APP_ID`, then the profile's `sdk_ua_app_id`, which
    /// botocore reads when it builds each request's user agent and never
    /// rejects.
    AppId,
    /// `AWS_EXECUTION_ENV`, which the user agent reports.
    ExecutionEnv,
}
pub const S3_ENDPOINT_KEYS: [&str; 3] = [
    "addressing_style",
    "use_accelerate_endpoint",
    "use_dualstack_endpoint",
];
const PAYLOAD_SIGNING_KEY: &str = "payload_signing_enabled";
pub const MEMORY_LIMIT_VARIABLES: [(&str, u64); 2] = [
    ("AWS_CRT_S3_MEMORY_LIMIT_IN_MB", MEMORY_LIMIT_MIB),
    ("AWS_CRT_S3_MEMORY_LIMIT_IN_GIB", MEMORY_LIMIT_GIB),
];
const S3_ENDPOINT_SETTINGS: [Source; 3] = s3_sources(S3_ENDPOINT_KEYS);
const TRANSFER_SETTINGS: [Source; 11] = s3_sources(coerce::TRANSFER_KEYS);
const PROXY_SETTINGS: [Source; 6] = env_sources(crate::proxy::VARIABLES);
const MEMORY_LIMIT_SETTINGS: [Source; 2] =
    env_sources([MEMORY_LIMIT_VARIABLES[0].0, MEMORY_LIMIT_VARIABLES[1].0]);
impl Field {
    /// Every field, in declaration order, which is the order [`resolve`]
    /// reads them.
    pub const ALL: [Self; 13] = [
        Self::S3Endpoint,
        Self::PayloadSigning,
        Self::MaxAttempts,
        Self::RequestChecksumCalculation,
        Self::ResponseChecksumValidation,
        Self::RetryMode,
        Self::TcpKeepalive,
        Self::CaBundle,
        Self::Proxy,
        Self::Transfer,
        Self::MemoryLimit,
        Self::AppId,
        Self::ExecutionEnv,
    ];
    /// The names the field's reader consults, in its precedence order: a
    /// variable, a key of the selected profile, or a key of its `s3` block,
    /// with botocore's chain as its variable then its key. The transfer keys,
    /// which do not override each other, are read in [`coerce::TRANSFER_KEYS`]
    /// order, and the proxy variables are [`crate::proxy::VARIABLES`].
    pub const fn settings(self) -> &'static [Source] {
        match self {
            Self::S3Endpoint => &S3_ENDPOINT_SETTINGS,
            Self::PayloadSigning => &[Source::S3(PAYLOAD_SIGNING_KEY)],
            Self::MaxAttempts => &[
                Source::Env("AWS_MAX_ATTEMPTS"),
                Source::Profile("max_attempts"),
            ],
            Self::RequestChecksumCalculation => &[
                Source::Env("AWS_REQUEST_CHECKSUM_CALCULATION"),
                Source::Profile("request_checksum_calculation"),
            ],
            Self::ResponseChecksumValidation => &[
                Source::Env("AWS_RESPONSE_CHECKSUM_VALIDATION"),
                Source::Profile("response_checksum_validation"),
            ],
            Self::RetryMode => &[Source::Env("AWS_RETRY_MODE"), Source::Profile("retry_mode")],
            Self::TcpKeepalive => &[Source::Profile("tcp_keepalive")],
            Self::CaBundle => &[
                Source::Env("AWS_CA_BUNDLE"),
                Source::Profile("ca_bundle"),
                Source::Env("REQUESTS_CA_BUNDLE"),
            ],
            Self::Proxy => &PROXY_SETTINGS,
            Self::Transfer => &TRANSFER_SETTINGS,
            Self::MemoryLimit => &MEMORY_LIMIT_SETTINGS,
            Self::AppId => &[
                Source::Env("AWS_SDK_UA_APP_ID"),
                Source::Profile("sdk_ua_app_id"),
            ],
            Self::ExecutionEnv => &[Source::Env("AWS_EXECUTION_ENV")],
        }
    }
    /// The reason a value of the field upstream rejects routes to Python
    /// with: the group the field's settings belong to.
    pub const fn reason(self) -> PythonReason {
        match self {
            Self::S3Endpoint => PythonReason::EndpointSetting,
            Self::MaxAttempts | Self::RetryMode => PythonReason::RetrySetting,
            Self::TcpKeepalive | Self::CaBundle | Self::Proxy => PythonReason::NetworkSetting,
            Self::PayloadSigning
            | Self::Transfer
            | Self::MemoryLimit
            | Self::RequestChecksumCalculation
            | Self::ResponseChecksumValidation => PythonReason::TransferSetting,
            Self::AppId | Self::ExecutionEnv => PythonReason::UserAgentSetting,
        }
    }
}
const fn env_sources<const N: usize>(names: [&'static str; N]) -> [Source; N] {
    let mut sources = [Source::Default; N];
    let mut index = 0;
    while index < N {
        sources[index] = Source::Env(names[index]);
        index += 1;
    }
    sources
}
const fn s3_sources<const N: usize>(keys: [&'static str; N]) -> [Source; N] {
    let mut sources = [Source::Default; N];
    let mut index = 0;
    while index < N {
        sources[index] = Source::S3(keys[index]);
        index += 1;
    }
    sources
}
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Resolved<T> {
    pub value: T,
    pub source: Source,
}
impl<T> Resolved<T> {
    pub const fn new(value: T, source: Source) -> Self {
        Self { value, source }
    }
}
#[doc(no_inline)]
pub use botocore_runtime::config::ChecksumMode;
/// The trust store TLS verifies peers against. The default is the bundle a
/// default build's payload embeds; resolution picks `Platform` when
/// [`SettingsInputs::embedded_trust`] says the payload has none.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Trust {
    /// The CRT's default trust store: the payload embeds no bundle.
    Platform,
    /// botocore's `cacert.pem` from the embedded payload
    /// ([`CACERT_ENTRY_NAME`]), the default of every Python route in the
    /// binary.
    #[default]
    Embedded,
    /// The PEM file at the path, as the user wrote it.
    File(PathBuf),
}
/// `--cli-connect-timeout` or `--cli-read-timeout` in milliseconds, or
/// `None` for a value botocore rejects: negative seconds (urllib3's
/// "Attempted to set connect timeout to ...", and its read counterpart)
/// and seconds past `TIMEOUT_SECONDS_MAX`. Unset is botocore's 60 s, which
/// upstream gives its CRT client as well (factory.py
/// `_to_crt_connect_timeout_ms`); an explicit 0, botocore's "no timeout"
/// (globalargs.py `_resolve_timeout`), is the longest wait the CRT can
/// express, which longer timeouts saturate at.
pub fn timeout_milliseconds(seconds: Option<i64>) -> Option<u32> {
    match seconds {
        None => Some(TIMEOUT_MS_DEFAULT),
        Some(0) => Some(u32::MAX),
        Some(seconds) if (1..=TIMEOUT_SECONDS_MAX).contains(&seconds) => {
            Some(u32::try_from(seconds * 1000).unwrap_or(u32::MAX))
        }
        _ => None,
    }
}
#[cfg(test)]
mod tests;
