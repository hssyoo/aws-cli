//! botocore's HTTP session for the instance metadata service
//! (`IMDSFetcher`) or the container's (`ContainerMetadataFetcher`), on an
//! HTTP-only runtime of its own that is built when the first request is
//! sent: a walk that never asks either service starts nothing, and one that
//! does can ask before any client exists, so the credential chain is
//! walked once, for real, by every command.
//!
//! An `https` endpoint is verified with the trust the connector is given,
//! the CA bundle the command's client has. botocore's session for either
//! service has its own bundle whatever the CLI's settings name; that
//! difference is deliberate.
//!
//! So is the proxy: a proxy in front of the service is not an AWS product.
//! One botocore would use and this transport does not is sent nothing, and
//! the fetch ends at once as it does for a service that cannot be reached.
use crate::debug::Logger;
use crate::http::{Client, Error as HttpError};
use crate::runtime::Trust;
use cli_core::proxy::{Environment, Forward, ForwardProxy};
use cli_core::{EnvMap, SnapshotEnv};
use http_wire::{
    Headers, HttpRequest, HttpResponse, Location, Timeouts, Transport, TransportError,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

/// The `--debug` record of a fetch that sends nothing, for a proxy botocore
/// would use and this transport does not ([`Forward::Unsupported`]). It
/// names no part of the proxy's URL, which may hold a password.
pub const PROXY_UNSUPPORTED: &str = "The proxy for the instance metadata service is not \
    supported (only an http:// proxy given as host:port, without a username or password, is), \
    so the service is not asked for credentials";

/// The variables a session's proxies are read from
/// ([`Environment::from_map`]).
const PROXY_VARIABLES: [&str; 7] = [
    cli_core::proxy::VARIABLES[0],
    cli_core::proxy::VARIABLES[1],
    cli_core::proxy::VARIABLES[2],
    cli_core::proxy::VARIABLES[3],
    cli_core::proxy::VARIABLES[4],
    cli_core::proxy::VARIABLES[5],
    "REQUEST_METHOD",
];

/// Opens the metadata services' sessions, which share one runtime.
#[derive(Clone, Debug)]
pub struct MetadataConnector(Arc<Shared>);

#[derive(Debug)]
struct Shared {
    trust: Trust,
    proxies: SnapshotEnv,
    /// Whether `--debug` is on. The logger is made when something is sent,
    /// as the runtime is: making one installs the CRT's, which a command
    /// handed to Python must find as the router left it.
    debug: bool,
    logger: OnceLock<Arc<Logger>>,
    runtime: OnceLock<Result<(crate::HttpRuntime, Client), TransportError>>,
}

impl MetadataConnector {
    /// Sessions that verify TLS with `trust`, read their proxies from
    /// `env`, and record under `--debug` (`debug`).
    pub fn new(trust: Trust, env: &impl EnvMap, debug: bool) -> Self {
        let proxies = SnapshotEnv::from_pairs(
            PROXY_VARIABLES
                .iter()
                .filter_map(|name| Some((*name, env.var_os(name)?.to_owned()))),
        );
        Self(Arc::new(Shared {
            trust,
            proxies,
            debug,
            logger: OnceLock::new(),
            runtime: OnceLock::new(),
        }))
    }
}

impl http_wire::Connector for MetadataConnector {
    fn session(&self, base_url: &str, proxies: bool) -> Arc<dyn Transport> {
        let forward = if proxies {
            Environment::from_map(&self.0.proxies).forward(base_url)
        } else {
            Forward::Direct
        };
        Arc::new(Session {
            forward,
            shared: Arc::clone(&self.0),
            told: AtomicBool::new(false),
        })
    }
}

impl Shared {
    fn logger(&self) -> &Arc<Logger> {
        self.logger.get_or_init(|| Logger::new(self.debug))
    }
    /// The runtime's client, the runtime built on the first call.
    fn client(&self) -> Result<&Client, TransportError> {
        let built = self.runtime.get_or_init(|| {
            let options = crate::RuntimeOptions {
                trust: self.trust.clone(),
                verify_peer: true,
                event_loop_count: 1,
                ..crate::RuntimeOptions::default()
            };
            let runtime = crate::HttpRuntime::new_with_logger(options, Arc::clone(self.logger()))
                .map_err(|failure| TransportError::Client {
                reason: failure.to_string(),
            })?;
            let client = runtime.http_client();
            Ok((runtime, client))
        });
        match built {
            Ok((_, client)) => Ok(client),
            Err(error) => Err(error.clone()),
        }
    }
}

/// One fetcher's session: where its requests leave for, the service, the
/// environment's proxy for the service's URL, or nowhere.
#[derive(Debug)]
struct Session {
    forward: Forward,
    shared: Arc<Shared>,
    /// Whether the `--debug` record of an unsupported proxy was made.
    told: AtomicBool,
}

impl Transport for Session {
    /// The requests carry what `http.client` adds to botocore's own: the
    /// Host header and `Accept-Encoding: identity` first, and the body's
    /// framing last, a zero `Content-Length` on a PUT, which has no body
    /// ([`crate::http::Request::body`]).
    fn send(
        &self,
        request: &HttpRequest,
        timeouts: Timeouts,
    ) -> Result<HttpResponse, TransportError> {
        let proxy = match &self.forward {
            Forward::Direct => None,
            Forward::Proxy(proxy) => Some(proxy),
            Forward::Unsupported => {
                if !self.told.swap(true, Ordering::Relaxed) {
                    self.shared
                        .logger()
                        .record("awscli.native.credentials", PROXY_UNSUPPORTED);
                }
                return Err(TransportError::NoRoute);
            }
        };
        let url = request.url.to_string();
        let location = Location::parse(&url, proxy.is_some()).ok_or(TransportError::InvalidUrl)?;
        if location.tls && proxy.is_some() {
            return Err(tunnel_unsupported());
        }
        let (host, port) = match proxy {
            Some(proxy) => (proxy.host.as_str(), proxy.port),
            None => (location.host.as_str(), location.port),
        };
        let mut headers = vec![
            ("Host", location.host_header.as_str()),
            ("Accept-Encoding", "identity"),
        ];
        headers.extend(request.headers.iter());
        let sent = crate::http::Request {
            host,
            port,
            tls: location.tls,
            method: request.method.as_str(),
            target: &location.target,
            headers: &headers,
            body: &[],
            tunnel: None,
            signing: None,
            // botocore's metadata fetchers build their session with
            // urllib3's default socket options, whatever `tcp_keepalive` says.
            keep_alive: false,
            connect_timeout: timeouts.connect,
            read_timeout: timeouts.read,
        };
        match self.shared.client()?.send(&sent) {
            Ok(response) => Ok(HttpResponse {
                status: response.status,
                headers: Headers::new(),
                body: response.body,
            }),
            Err(error) => Err(transport_error(error, proxy)),
        }
    }
}

/// Why no request for an `https` endpoint goes to a proxy: that is a
/// tunnel, which this session, for the metadata services only, does not
/// make, though [`crate::http`] can ([`crate::http::Request::tunnel`]).
/// The endpoint is one the user named, so the fetch fails and says why,
/// with the HTTPClientError that botocore's fetcher does not try again.
fn tunnel_unsupported() -> TransportError {
    TransportError::Client {
        reason: "cannot ask the instance metadata service for credentials: an https endpoint is \
            not supported through a proxy"
            .to_owned(),
    }
}

/// The error botocore's session raises for a request that failed as
/// `error` says (`URLLib3Session.send`).
fn transport_error(error: HttpError, proxy: Option<&ForwardProxy>) -> TransportError {
    match error {
        HttpError::ReadTimeout => TransportError::ReadTimeout,
        // A connection that closed or broke before the response was whole
        // is urllib3's ProtocolError.
        HttpError::Response(_) => TransportError::ConnectionClosed,
        // http.client sends what aws-c-http refuses to, so this has no
        // error of botocore's; it names the CRT's.
        HttpError::Connect(code) if crate::http::is_refusal(code) => TransportError::Client {
            reason: String::from_utf8_lossy(&crate::s3::error_message(code)).into_owned(),
        },
        // urllib3 raises every failure to reach a proxy, a timeout among
        // them, as its ProxyError.
        HttpError::Connect(_) if proxy.is_some() => TransportError::Proxy {
            url: proxy.map(|proxy| proxy.url.clone()).unwrap_or_default(),
        },
        HttpError::Connect(
            crate::http::SOCKET_TIMEOUT_ERROR_CODE | crate::http::TLS_TIMEOUT_ERROR_CODE,
        ) => TransportError::ConnectTimeout,
        // Every other failure to connect, a certificate the runtime's
        // trust does not verify among them, is a service that cannot be
        // reached.
        _ => TransportError::Connect,
    }
}
