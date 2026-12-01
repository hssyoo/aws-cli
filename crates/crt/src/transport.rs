//! `http-wire`'s transport over [`crate::http`]: botocore's `URLLib3Session`
//! as a client builds it, on an HTTP-only CRT runtime. The model client
//! sends through it; [`metadata`] is the metadata fetchers' session.
//!
//! - **Trust**: the runtime's, the CLI's CA bundle settings (`--ca-bundle`,
//!   `AWS_CA_BUNDLE`, the profile's, or the payload's bundle), which the
//!   caller resolves.
//! - **Proxies**: the environment's, for each request's URL
//!   (`get_environ_proxies`): a cleartext request goes to the proxy with an
//!   absolute target, and an `https` one through its CONNECT tunnel. A
//!   proxy the native transport does not speak to fails the request; the
//!   router sends such settings to Python first.
//! - **On the wire**: `http.client`'s Host header and
//!   `Accept-Encoding: identity` first (`putrequest`), each unless the
//!   request has its own, then the request's headers in order. The Host is
//!   the one the request was signed with: both come from
//!   [`http_wire::Location`], so a signature always covers the Host that
//!   goes out.
//! - **The response body** comes back as it arrived, a `Content-Encoding`
//!   not undone, as botocore reads it (`URLLib3Session.send` passes
//!   `decode_content=False`).
//! - **Keep-alive**: `tcp_keepalive` sets SO_KEEPALIVE at the system's
//!   timings, as botocore adds it to urllib3's socket options
//!   (`_compute_socket_options`).
//! - **Connection reuse**: a connection is kept for the next request to the
//!   same server, the pages of a paginated call among them, in pools of
//!   [`MAX_POOL_CONNECTIONS`]: urllib3's pools as botocore sizes them (see
//!   `crt::http`'s notes on pooling for what is kept, and when a kept
//!   connection is dropped).
use botocore_runtime::proxy::{Forward, ForwardProxy};
use http_wire::{
    BodySink, Headers, HttpRequest, HttpResponse, Location, Timeouts, Transport, TransportError,
};
use std::sync::Arc;

pub mod metadata;

/// How many connections each server's pool keeps: botocore's
/// `max_pool_connections` at its default, which the Python route always runs
/// with (see [`crate::http::POOL_CONNECTIONS`], beside urllib3's pool count).
pub const MAX_POOL_CONNECTIONS: std::num::NonZeroU32 = crate::http::POOL_CONNECTIONS;

/// Sends over a CRT runtime of its own.
/// Where each request goes by its URL: directly or through a proxy, as the
/// caller's proxy settings (`HTTP_PROXY`, `HTTPS_PROXY`, `NO_PROXY`)
/// decide.
#[derive(Clone)]
pub struct Proxies(Arc<dyn Fn(&str) -> Forward + Send + Sync>);

impl Proxies {
    pub fn new(route: impl Fn(&str) -> Forward + Send + Sync + 'static) -> Self {
        Self(Arc::new(route))
    }
    fn forward(&self, url: &str) -> Forward {
        (self.0)(url)
    }
}

impl std::fmt::Debug for Proxies {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Proxies")
    }
}

#[derive(Debug)]
pub struct CrtTransport {
    /// Held so the client's runtime outlives every request.
    runtime: crate::HttpRuntime,
    client: crate::http::Client,
    proxies: Proxies,
    keep_alive: bool,
}

impl CrtTransport {
    /// A transport whose TLS trusts `trust`, whose connections set
    /// SO_KEEPALIVE when `keep_alive` (`tcp_keepalive`), and whose requests
    /// take the routes `proxies` gives.
    ///
    /// # Errors
    /// [`TransportError::Client`] for a runtime the CRT could not build, a
    /// CA bundle it cannot load among the causes.
    pub fn new(
        trust: crate::runtime::Trust,
        keep_alive: bool,
        proxies: Proxies,
        logger: Arc<crate::debug::Logger>,
    ) -> Result<Self, TransportError> {
        let options = crate::RuntimeOptions {
            trust,
            verify_peer: true,
            event_loop_count: 1,
            ..crate::RuntimeOptions::default()
        };
        let runtime = crate::HttpRuntime::new_with_logger(options, logger).map_err(|failure| {
            TransportError::Client {
                reason: failure.to_string(),
            }
        })?;
        let client = runtime.http_client();
        Ok(Self {
            runtime,
            client,
            proxies,
            keep_alive,
        })
    }
    /// The runtime the transport sends on.
    pub const fn runtime(&self) -> &crate::HttpRuntime {
        &self.runtime
    }
}

/// Where a request to a URL goes, as urllib3 routes it.
struct Route<'a> {
    location: Location,
    /// The proxy a cleartext request is sent to, with an absolute target.
    forward: Option<&'a ForwardProxy>,
    /// The proxy that tunnels a TLS request.
    tunnel: Option<&'a ForwardProxy>,
}

impl<'a> Route<'a> {
    fn of(forward: &'a Forward, url: &str) -> Result<Self, TransportError> {
        let proxy = match forward {
            Forward::Direct => None,
            Forward::Proxy(proxy) => Some(proxy),
            Forward::Unsupported => {
                return Err(TransportError::Client {
                    reason: "the proxy for this URL is not supported natively".to_owned(),
                });
            }
        };
        let proxied = proxy.is_some() && !url.starts_with("https:");
        let location = Location::parse(url, proxied).ok_or_else(|| TransportError::Client {
            reason: format!("invalid URL {url}"),
        })?;
        let (forward, tunnel) = match (proxy, location.tls) {
            (Some(proxy), true) => (None, Some(proxy)),
            (proxy, _) => (proxy, None),
        };
        Ok(Self {
            location,
            forward,
            tunnel,
        })
    }
}

impl Transport for CrtTransport {
    fn send(
        &self,
        request: &HttpRequest,
        timeouts: Timeouts,
    ) -> Result<HttpResponse, TransportError> {
        self.exchange(request, timeouts, None)
    }
    /// The body goes to `sink` as the connection reads it, the read window
    /// opened as the sink takes each part, so a body the sink takes is
    /// never held whole.
    fn send_into(
        &self,
        request: &HttpRequest,
        timeouts: Timeouts,
        sink: &mut dyn BodySink,
    ) -> Result<HttpResponse, TransportError> {
        self.exchange(request, timeouts, Some(sink))
    }
}

impl CrtTransport {
    fn exchange(
        &self,
        request: &HttpRequest,
        timeouts: Timeouts,
        sink: Option<&mut dyn BodySink>,
    ) -> Result<HttpResponse, TransportError> {
        let url = request.url.to_string();
        let forward = self.proxies.forward(&url);
        let route = Route::of(&forward, &url)?;
        let location = &route.location;
        let (host, port) = route
            .forward
            .map_or((location.host.as_str(), location.port), |proxy| {
                (proxy.host.as_str(), proxy.port)
            });
        let headers = wire_headers(&location.host_header, &request.headers);
        let sent = crate::http::Request {
            host,
            port,
            tls: location.tls,
            method: request.method.as_str(),
            target: &location.target,
            headers: &headers,
            body: &request.body,
            tunnel: route.tunnel.map(|proxy| crate::http::Tunnel {
                host: &proxy.host,
                port: proxy.port,
            }),
            signing: None,
            keep_alive: self.keep_alive,
            connect_timeout: timeouts.connect,
            read_timeout: timeouts.read,
        };
        let response = match sink {
            Some(sink) => self
                .client
                .send_pooled_into(&sent, MAX_POOL_CONNECTIONS, sink),
            None => self.client.send_pooled(&sent, MAX_POOL_CONNECTIONS),
        };
        let response =
            response.map_err(|error| transport_error(error, route.forward.or(route.tunnel)))?;
        Ok(HttpResponse {
            status: response.status,
            headers: Headers::from_pairs(
                response
                    .headers
                    .iter()
                    .map(|(name, value)| (name.as_str(), value.as_str())),
            ),
            body: response.body,
        })
    }
}

/// The headers as `http.client` sends them for urllib3's
/// `HTTPConnection.request`: `putrequest`'s Host and
/// `Accept-Encoding: identity`, each left out when the request has its own
/// of that name in any case (`skip_host`, `skip_accept_encoding`), then the
/// request's headers in order. A model header member such as neptunedata's
/// `Accept-Encoding` thus goes out once, as signed.
fn wire_headers<'a>(host: &'a str, own: &'a Headers) -> Vec<(&'a str, &'a str)> {
    let defaults = [("Host", host), ("Accept-Encoding", "identity")];
    defaults
        .into_iter()
        .filter(|(name, _)| !own.contains(name))
        .chain(own.iter())
        .collect()
}

/// The exception botocore's session raises for `error`
/// (`URLLib3Session.send`).
fn transport_error(error: crate::http::Error, proxy: Option<&ForwardProxy>) -> TransportError {
    use crate::http::Error;
    match error {
        Error::ReadTimeout => TransportError::ReadTimeout,
        // urllib3's ProtocolError: the connection ended before a response.
        Error::Response(_) => TransportError::ConnectionClosed,
        // A request aws-c-http refuses to send, which http.client sends: no
        // botocore error corresponds, so it names the CRT's.
        Error::Connect(code) if crate::http::is_refusal(code) => TransportError::Client {
            reason: crt_message(code),
        },
        // urllib3 raises every failure to reach a proxy as ProxyError.
        Error::Connect(_) if proxy.is_some() => TransportError::Proxy {
            url: proxy.map(|proxy| proxy.url.clone()).unwrap_or_default(),
        },
        Error::Connect(
            crate::http::SOCKET_TIMEOUT_ERROR_CODE | crate::http::TLS_TIMEOUT_ERROR_CODE,
        ) => TransportError::ConnectTimeout,
        Error::Connect(code) if code == crate::http::TLS_FAILURE_ERROR_CODE => {
            TransportError::Tls {
                reason: crt_message(code),
            }
        }
        _ => TransportError::Connect,
    }
}

fn crt_message(code: i32) -> String {
    String::from_utf8_lossy(&crate::error_message(code)).into_owned()
}

#[cfg(test)]
mod tests;
