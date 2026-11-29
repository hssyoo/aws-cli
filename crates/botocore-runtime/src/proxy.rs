//! Where botocore sends a request when a proxy is configured: the routes
//! the CLI's proxy environment (`cli_core::proxy`) resolves a URL to.

/// Where a request leaves for, as botocore's `URLLib3Session` decides
/// when it is built with `get_environ_proxies(url)`, the way its instance
/// metadata fetcher's is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Forward {
    /// The destination itself: no proxy is set for it, or the bypass list
    /// names it.
    Direct,
    /// A proxy reached in cleartext: it takes a cleartext request with an
    /// absolute target, and would tunnel one for an `https` URL.
    Proxy(ForwardProxy),
    /// A proxy botocore uses and the native transport does not: one that is
    /// spoken to over TLS or that takes credentials, and any URL
    /// [`ForwardProxy::parse`] does not read. It keeps nothing of the
    /// proxy's URL, which may hold a password.
    Unsupported,
}
/// A forwarding proxy reached in cleartext, without credentials.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForwardProxy {
    pub host: String,
    pub port: u16,
    /// The proxy's URL as botocore's ProxyConnectionError names it: with
    /// the scheme `_fix_proxy_url` gives one that has none. It holds no
    /// credentials to mask.
    pub url: String,
}
impl ForwardProxy {
    /// Reads `proxy`, the environment's value, when it is `host` or
    /// `host:port`, of a name's or an IPv4 address's characters, after an
    /// optional `http://` or `//` and before an optional `/`. urllib3 gives
    /// a proxy without a port its scheme's, 80.
    pub fn parse(proxy: &str) -> Option<Self> {
        let url = if proxy.starts_with("http:") || proxy.starts_with("https:") {
            proxy.to_owned()
        } else if proxy.starts_with("//") {
            format!("http:{proxy}")
        } else {
            format!("http://{proxy}")
        };
        let authority = url.strip_prefix("http://")?;
        let authority = authority.strip_suffix('/').unwrap_or(authority);
        let (host, port) = match authority.split_once(':') {
            Some((host, port)) => {
                let digits = !port.is_empty() && port.bytes().all(|c| c.is_ascii_digit());
                (host, port.parse().ok().filter(|port| digits && *port != 0)?)
            }
            None => (authority, 80),
        };
        let named = !host.is_empty()
            && host
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-'));
        let host = named.then(|| host.to_owned())?;
        Some(Self { host, port, url })
    }
}
