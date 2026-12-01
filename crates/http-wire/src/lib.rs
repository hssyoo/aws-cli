//! HTTP as botocore's session puts it on the wire, with no network of its
//! own: the request and response a call passes around ([`HttpRequest`],
//! [`HttpResponse`]), where a URL connects and what it sends
//! ([`Location`]), what its TLS connections trust ([`Trust`]), and the one
//! [`Transport`] every sender implements.
//!
//! The model client, the credential providers that ask a metadata
//! service, and the s3 commands all send through a [`Transport`]; the CRT
//! implements it (`crt::transport`), and tests implement it in memory.
#![forbid(unsafe_code)]

mod location;
mod message;

pub use location::Location;
pub use message::{Headers, HttpRequest, HttpResponse, Method, Url};
use std::time::Duration;

/// botocore's `connect_timeout` and `read_timeout`: how long the
/// connection, and a TLS handshake, may take, and how long the response
/// may stay silent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timeouts {
    pub connect: Duration,
    pub read: Duration,
}

impl Timeouts {
    /// One timeout for the connect and for each read, as botocore's
    /// metadata fetchers set it.
    pub const fn both(timeout: Duration) -> Self {
        Self {
            connect: timeout,
            read: timeout,
        }
    }
}

/// The trust store every TLS connection a transport opens verifies peers
/// against (botocore's `verify`): one source at a time.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Trust {
    /// The platform's default trust store.
    #[default]
    Platform,
    /// PEM certificates held in memory, such as the payload's bundle.
    Pem(Vec<u8>),
    /// A CA file, which the CRT reads as `ca_file`.
    File {
        path: std::path::PathBuf,
        /// The setting that named `path`, as the user spelled it, which the
        /// diagnostic for a file the CRT cannot load names.
        setting: &'static str,
    },
}

/// Why a request has no response: what botocore's `URLLib3Session.send`
/// raises, each the exception named, and two outcomes of a transport that
/// sent nothing.
///
/// Exhaustive, so a new outcome makes every sender's mapping say what it
/// means.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransportError {
    /// `EndpointConnectionError`: refused, or no address for the host.
    Connect,
    /// `ConnectTimeoutError`.
    ConnectTimeout,
    /// `ReadTimeoutError`.
    ReadTimeout,
    /// `ConnectionClosedError`: the connection ended before a response did.
    ConnectionClosed,
    /// `SSLError`, with the TLS library's reason.
    Tls { reason: String },
    /// `ProxyConnectionError`: the proxy at `url`, as botocore prints it,
    /// with a scheme and with its credentials masked.
    Proxy { url: String },
    /// `HTTPClientError`, for anything else the client raises.
    Client { reason: String },
    /// The user interrupted the request (botocore lets `CancelledError`
    /// through).
    Interrupted,
    /// urllib3's `LocationParseError`: the URL cannot be read.
    InvalidUrl,
    /// Nothing botocore raises: the transport has no way to the service,
    /// so no attempt at any request can get a response.
    NoRoute,
}

impl TransportError {
    /// Whether a model client's standard retries try again
    /// (`TransientRetryableChecker`): every failure botocore's session
    /// raises is a `ConnectionError` or an `HTTPClientError`, which it
    /// retries; an interrupt is not.
    pub fn is_retryable(&self) -> bool {
        match self {
            Self::Connect
            | Self::ConnectTimeout
            | Self::ReadTimeout
            | Self::ConnectionClosed
            | Self::Tls { .. }
            | Self::Proxy { .. }
            | Self::Client { .. }
            | Self::InvalidUrl
            | Self::NoRoute => true,
            Self::Interrupted => false,
        }
    }
}

/// Names the failure; a caller gives botocore's text, which names the
/// endpoint.
impl std::fmt::Display for TransportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Connect => f.write_str("could not connect"),
            Self::ConnectTimeout => f.write_str("the connect timed out"),
            Self::ReadTimeout => f.write_str("the read timed out"),
            Self::ConnectionClosed => f.write_str("the connection closed before a response"),
            Self::Tls { reason } => write!(f, "TLS failed: {reason}"),
            Self::Proxy { url } => write!(f, "could not connect to the proxy {url}"),
            Self::Client { reason } => write!(f, "the HTTP client failed: {reason}"),
            Self::Interrupted => f.write_str("interrupted"),
            Self::InvalidUrl => f.write_str("the URL cannot be read"),
            Self::NoRoute => f.write_str("no way to the service"),
        }
    }
}

impl std::error::Error for TransportError {}

/// Sends one request and reads its response whole.
pub trait Transport: Send + Sync + std::fmt::Debug {
    /// # Errors
    /// A request that got no response.
    fn send(
        &self,
        request: &HttpRequest,
        timeouts: Timeouts,
    ) -> Result<HttpResponse, TransportError>;
    /// Sends one request as [`Self::send`] does, giving its response's body
    /// to `sink` as it arrives when the sink takes it
    /// ([`BodySink::begin`]); the response then holds none. A sink that
    /// stops ends the request, and the response holds what arrived before
    /// the body. This one reads the body whole first, then gives it over.
    ///
    /// # Errors
    /// As [`Self::send`]: a body the sink took that ended early fails too,
    /// after the sink was given each part that arrived.
    fn send_into(
        &self,
        request: &HttpRequest,
        timeouts: Timeouts,
        sink: &mut dyn BodySink,
    ) -> Result<HttpResponse, TransportError> {
        Ok(give_over(self.send(request, timeouts)?, sink))
    }
}

/// `response`, read whole, with its body given to `sink` when the sink
/// takes it, as [`Transport::send_into`] gives one over.
pub fn give_over(mut response: HttpResponse, sink: &mut dyn BodySink) -> HttpResponse {
    if let Ok(true) = sink.begin(response.status, &response.headers) {
        let body = std::mem::take(&mut response.body);
        if !body.is_empty() {
            // A sink that stops keeps its own reason.
            let _ = sink.write(&body);
        }
    }
    response
}

/// Where a response's body goes as it arrives, in place of the response
/// holding it whole.
pub trait BodySink: Send {
    /// Whether the body of the response with `status` and `headers`, which
    /// arrived before it, comes here; a body declined is read whole.
    ///
    /// # Errors
    /// [`Stopped`], which ends the request before its body.
    fn begin(&mut self, status: u16, headers: &Headers) -> Result<bool, Stopped>;
    /// The next part of a body taken, in order.
    ///
    /// # Errors
    /// [`Stopped`], which ends the request.
    fn write(&mut self, part: &[u8]) -> Result<(), Stopped>;
}

/// A [`BodySink`] that can take no more: it keeps its own reason.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stopped;

/// Opens botocore's HTTP session for one service at `base_url`, as a
/// metadata fetcher builds its own (`IMDSFetcher`,
/// `ContainerMetadataFetcher`): through the proxy the environment names for
/// that URL when `proxies`, else direct.
pub trait Connector: Send + Sync + std::fmt::Debug {
    fn session(&self, base_url: &str, proxies: bool) -> std::sync::Arc<dyn Transport>;
}

#[cfg(test)]
mod tests;
