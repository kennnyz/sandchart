//! The one way out to the network (ADR 0012).
//!
//! [`HostGate`] holds the endpoints the modules that are on may contact. [`Net`] holds the
//! only HTTP client and the only WebSocket connect of this crate and asks the gate before
//! every request, every redirect and every connect. Nothing else in the workspace may open
//! a connection: `clippy.toml` disallows the types and functions that would.

use std::collections::HashSet;
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use sandchart_core::module::{Host, Scheme};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream, tungstenite::Error as WsError};
use url::Url;

use crate::ProviderError;

/// Longest a whole REST request may take unless the request sets its own.
const TIMEOUT: Duration = Duration::from_secs(10);
/// Redirects followed for one request, all of them to allowed endpoints.
const MAX_REDIRECTS: usize = 5;

/// Where a connection goes: scheme, host name and port.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Endpoint {
    pub scheme: Scheme,
    /// Lower case. A name that starts with `*.` stands for every host under the rest.
    pub host: Box<str>,
    pub port: u16,
}

impl Endpoint {
    /// The endpoint `url` points at; `None` for a scheme no module may use or a URL
    /// without a host. The port is the URL's or the scheme's default.
    pub fn of(url: &Url) -> Option<Endpoint> {
        Some(Endpoint {
            scheme: Scheme::parse(url.scheme())?,
            host: url.host_str()?.to_ascii_lowercase().into(),
            port: url.port_or_known_default()?,
        })
    }

    /// Whether a connection to `other` is one to this endpoint.
    fn covers(&self, other: &Endpoint) -> bool {
        self.scheme == other.scheme
            && self.port == other.port
            && match self.host.strip_prefix('*') {
                // "*.example.com" covers "a.example.com", not "example.com".
                Some(suffix) => other.host.len() > suffix.len() && other.host.ends_with(suffix),
                None => self.host == other.host,
            }
    }
}

impl From<&Host> for Endpoint {
    fn from(host: &Host) -> Endpoint {
        Endpoint {
            scheme: host.scheme,
            host: host.name.to_ascii_lowercase().into(),
            port: host.port,
        }
    }
}

/// The endpoints that may be contacted right now. One per process, shared by every
/// [`Net`] and by the updater's client.
#[derive(Debug, Default)]
pub struct HostGate {
    allowed: RwLock<Arc<HashSet<Endpoint>>>,
}

impl HostGate {
    pub fn new(allowed: impl IntoIterator<Item = Endpoint>) -> HostGate {
        let gate = HostGate::default();
        gate.set(allowed);
        gate
    }

    /// Replaces the allowed endpoints. A connection that is already open stays open; its
    /// owner closes it.
    pub fn set(&self, allowed: impl IntoIterator<Item = Endpoint>) {
        let set = Arc::new(allowed.into_iter().collect());
        *self.allowed.write().unwrap_or_else(PoisonError::into_inner) = set;
    }

    /// The allowed endpoints, in no order.
    pub fn allowed(&self) -> Vec<Endpoint> {
        self.snapshot().iter().cloned().collect()
    }

    fn snapshot(&self) -> Arc<HashSet<Endpoint>> {
        Arc::clone(&self.allowed.read().unwrap_or_else(PoisonError::into_inner))
    }

    /// `Ok` when `url` points at an allowed endpoint.
    pub fn check(&self, url: &Url) -> Result<(), ProviderError> {
        let refused = || ProviderError::HostNotAllowed {
            host: match (url.host_str(), url.port()) {
                (Some(host), Some(port)) => format!("{host}:{port}"),
                (Some(host), None) => host.to_owned(),
                (None, _) => url.to_string(),
            },
        };
        let endpoint = Endpoint::of(url).ok_or_else(refused)?;
        let allowed = self.snapshot();
        if allowed.contains(&endpoint) || allowed.iter().any(|a| a.covers(&endpoint)) {
            Ok(())
        } else {
            Err(refused())
        }
    }
}

/// A connected WebSocket.
// The one place that names the socket type: `Net::ws` is the only way to get one.
#[allow(clippy::disallowed_types)]
pub type Socket = WebSocketStream<MaybeTlsStream<tokio::net::TcpStream>>;

/// Why [`Net::ws`] gave no socket.
#[derive(Debug)]
pub enum ConnectError {
    /// The gate refused the endpoint; nothing was sent.
    NotAllowed(ProviderError),
    /// The connect or the handshake failed.
    Failed(WsError),
}

/// The HTTP client and the WebSocket connect behind a [`HostGate`].
#[derive(Debug, Clone)]
pub struct Net {
    gate: Arc<HostGate>,
    // The one HTTP client of the data path; see the module docs.
    #[allow(clippy::disallowed_types)]
    client: reqwest::Client,
}

impl Net {
    /// `stall`: how long a response may send nothing before the request fails.
    ///
    /// A kept connection that sat unused for half of `stall` is not used again: its link
    /// may have died meanwhile (a VPN that went away), and a request on it would wait out
    /// the whole stall timeout. Requests in a row, as when paging, still share one
    /// connection. Redirects are followed only to endpoints the gate allows.
    #[allow(clippy::disallowed_types)]
    pub fn new(gate: Arc<HostGate>, stall: Duration) -> Net {
        let redirects = Arc::clone(&gate);
        let policy = reqwest::redirect::Policy::custom(move |attempt| {
            if attempt.previous().len() > MAX_REDIRECTS {
                return attempt.error("too many redirects");
            }
            match redirects.check(attempt.url()) {
                Ok(()) => attempt.follow(),
                Err(e) => attempt.error(e),
            }
        });
        let client = reqwest::Client::builder()
            .timeout(TIMEOUT)
            .read_timeout(stall)
            .pool_idle_timeout(stall / 2)
            .redirect(policy)
            .user_agent(concat!("sandchart/", env!("CARGO_PKG_VERSION")))
            .build()
            .expect("HTTP client with static configuration must build");
        Net { gate, client }
    }

    pub fn gate(&self) -> &Arc<HostGate> {
        &self.gate
    }

    /// A GET request to `url`, or the gate's refusal.
    pub fn get(&self, url: Url) -> Result<reqwest::RequestBuilder, ProviderError> {
        self.gate.check(&url)?;
        Ok(self.client.get(url))
    }

    /// Connects a WebSocket to `url`. The caller sets the timeout.
    pub async fn ws(&self, url: &Url) -> Result<Socket, ConnectError> {
        self.gate.check(url).map_err(ConnectError::NotAllowed)?;
        // tokio-tungstenite follows no redirect: any answer but 101 is an error.
        #[allow(clippy::disallowed_methods)]
        let connected = tokio_tungstenite::connect_async(url.as_str()).await;
        connected
            .map(|(socket, _)| socket)
            .map_err(ConnectError::Failed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gate(urls: &[&str]) -> HostGate {
        HostGate::new(
            urls.iter()
                .map(|u| Endpoint::of(&Url::parse(u).unwrap()).unwrap()),
        )
    }

    fn check(gate: &HostGate, url: &str) -> Result<(), ProviderError> {
        gate.check(&Url::parse(url).unwrap())
    }

    #[test]
    fn scheme_host_and_port_must_all_match() {
        let gate = gate(&["https://api.example.com", "wss://stream.example.com:9443"]);
        assert_eq!(
            check(&gate, "https://api.example.com/v3/klines?x=1"),
            Ok(())
        );
        assert_eq!(check(&gate, "https://API.Example.com:443/"), Ok(()));
        assert_eq!(check(&gate, "wss://stream.example.com:9443/ws/a"), Ok(()));
        for refused in [
            "http://api.example.com/",
            "https://api.example.com:8443/",
            "wss://stream.example.com/",
            "wss://api.example.com/",
            "https://example.com/",
            "https://evil.com/api.example.com",
            "https://api.example.com.evil.com/",
            "ftp://api.example.com/",
        ] {
            assert!(
                matches!(
                    check(&gate, refused),
                    Err(ProviderError::HostNotAllowed { .. })
                ),
                "{refused}"
            );
        }
        assert_eq!(
            check(&gate, "https://api.example.com:8443/x"),
            Err(ProviderError::HostNotAllowed {
                host: "api.example.com:8443".into()
            })
        );
    }

    #[test]
    fn a_star_covers_the_hosts_under_a_name_only() {
        let gate = gate(&["https://*.example.com"]);
        assert_eq!(check(&gate, "https://files.example.com/a"), Ok(()));
        assert_eq!(check(&gate, "https://a.b.example.com/a"), Ok(()));
        for refused in [
            "https://example.com/",
            "https://badexample.com/",
            "https://files.example.com:8443/",
            "http://files.example.com/",
            "https://files.example.com.evil.com/",
        ] {
            assert!(check(&gate, refused).is_err(), "{refused}");
        }
    }

    #[test]
    fn setting_the_gate_replaces_what_was_allowed() {
        let gate = gate(&["https://a.example.com"]);
        gate.set([Endpoint::of(&Url::parse("https://b.example.com").unwrap()).unwrap()]);
        assert!(check(&gate, "https://a.example.com/").is_err());
        assert_eq!(check(&gate, "https://b.example.com/"), Ok(()));
        gate.set([]);
        assert!(check(&gate, "https://b.example.com/").is_err());
        assert!(gate.allowed().is_empty());
    }
}
