//! The WebSocket listener, for clients in a browser (`docs/server.md`,
//! "WebSocket"; `docs/specs/protocol/openm2/README.md`, "WebSocket").
//!
//! A browser cannot open a TCP connection or check a pinned key, so it
//! reaches the same two servers through one more port: TLS by the server's
//! certificate or one of the listener's own (or none, on a loopback
//! address), then a WebSocket upgrade to `/auth` or `/game` from a page the
//! operator allows, with the subprotocol `openm2.1`. From there it is the
//! same connection as on the two ports: the frames travel in binary
//! messages, read by the same [`Reader`] and written a batch to a message.
//! A device's key cannot sign in on it: a browser cannot see the TLS
//! channel binding the key would sign.
//!
//! Behind proxies that end TLS for it ([`proxy`]), only they may connect,
//! and the player's address is the one they forward.

mod proxy;

use std::collections::BTreeSet;
use std::fmt;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::Ordering;

use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt as _, StreamExt as _};
use m2_protocol::websocket::{AUTH_PATH, GAME_PATH, MAX_MESSAGE, PROTOCOL};
use m2_server_core::{ConnId, Listener};
use thiserror::Error;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio_rustls::TlsAcceptor;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::http::header::{ORIGIN, SEC_WEBSOCKET_PROTOCOL};
use tokio_tungstenite::tungstenite::http::{HeaderValue, StatusCode};
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig as Limits;

use super::{Edge, Link, Message, Pace, Reader, Slot, Stop};
use crate::tls::Identity;

/// What a WebSocket's reader takes in at a time, in bytes.
const READ_BUFFER: usize = 8 * 1024;
/// The header in which proxies forward the address that connected to them.
const X_FORWARDED_FOR: &str = "x-forwarded-for";

/// A WebSocket listener (`docs/server.md`, "WebSocket").
#[derive(Debug, Clone)]
pub struct WebSocketConfig {
    /// Its port (0 picks a free one).
    pub port: u16,
    /// The pages that may connect, by their origin as browsers send it
    /// (`https://play.example.org`); at least one.
    pub origins: Vec<String>,
    /// Its TLS.
    pub tls: WebSocketTls,
    /// The proxies in front of it that end TLS for it, each an address
    /// (`203.0.113.7`) or a range (`10.0.0.0/8`); none when clients
    /// connect to it themselves. When named, only they may connect, and
    /// the player's address is read from their `X-Forwarded-For`
    /// (`docs/server.md`, "Behind a proxy").
    pub proxies: Vec<String>,
}

/// The WebSocket listener's TLS.
#[derive(Debug, Clone)]
pub enum WebSocketTls {
    /// The server's own certificate, as on its two ports: browsers take it
    /// only from an authority.
    Server,
    /// A certificate of its own, from an authority, while the two ports
    /// keep the server's (a self-signed one that desktop clients pin).
    Own(Identity),
    /// None: on a loopback address, a page on the same machine while
    /// developing; or behind proxies that end TLS for it.
    Plain,
}

/// Why the WebSocket listener's settings do not hold.
#[derive(Debug, Error)]
pub enum WebSocketError {
    /// No page may connect.
    #[error("name the pages that may connect, by their origin (https://play.example.org)")]
    NoOrigins,
    /// An origin is not one.
    #[error(
        "{0:?} is not a page's origin: https:// or http://, a host, and a port if not the usual one"
    )]
    NotAnOrigin(String),
    /// An origin is written another way than browsers send it.
    #[error("browsers send the origin {given:?} as {should:?}: write it so")]
    OriginForm {
        /// As given.
        given: String,
        /// As browsers send it.
        should: String,
    },
    /// No TLS, off a loopback address and with no proxy to end it.
    #[error(
        "no TLS only on a loopback address or behind proxies that end it, not {0}: a browser on another machine needs TLS"
    )]
    PlainNotLoopback(IpAddr),
    /// A proxy is neither an address nor a range.
    #[error("{0:?} is not a proxy: an address (203.0.113.7) or a range (10.0.0.0/8)")]
    NotAProxy(String),
    /// A proxy is written another way than the server writes it.
    #[error("write the proxy {given:?} as {should:?}")]
    ProxyForm {
        /// As given.
        given: String,
        /// As the server writes it: the range's first address, lowercase
        /// and short, with no `/32` or `/128` for one address.
        should: String,
    },
}

impl WebSocketConfig {
    /// The origins, checked: each as browsers send it.
    fn origins(&self) -> Result<BTreeSet<String>, WebSocketError> {
        if self.origins.is_empty() {
            return Err(WebSocketError::NoOrigins);
        }
        self.origins.iter().map(|given| origin(given)).collect()
    }
}

/// `given` if it is an origin written as browsers send it.
fn origin(given: &str) -> Result<String, WebSocketError> {
    let not_one = || WebSocketError::NotAnOrigin(given.to_owned());
    let url = url::Url::parse(given).map_err(|_| not_one())?;
    let origin = url.origin();
    if !matches!(url.scheme(), "https" | "http") || !origin.is_tuple() {
        return Err(not_one());
    }
    let should = origin.ascii_serialization();
    if should != given {
        return Err(WebSocketError::OriginForm {
            given: given.to_owned(),
            should,
        });
    }
    Ok(should)
}

/// A connection under a WebSocket: TLS, or plain on a loopback address.
pub(super) trait Io: AsyncRead + AsyncWrite + Unpin + Send {}

impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}

/// A client's WebSocket once it is upgraded.
pub(super) type Socket = WebSocketStream<Box<dyn Io>>;

/// What the WebSocket listener checks a connection against.
pub(super) struct Upgrade {
    /// Its TLS; none on a loopback address.
    tls: Option<TlsAcceptor>,
    /// The pages that may connect.
    origins: BTreeSet<String>,
    /// The proxies in front of it; none when clients connect themselves.
    proxies: proxy::Proxies,
    /// How its TLS (and its proxies) are described in the log.
    described: String,
}

/// What an upgrade's request asked for, once checked.
struct Checked {
    /// The server it asked for.
    listener: Listener,
    /// The page it came from (its `Origin`).
    page: String,
    /// The player's address: the connection's own, or the one its proxy
    /// forwards.
    player: IpAddr,
}

/// Why a WebSocket connection never reached the core.
enum Refusal {
    /// Its TLS handshake failed.
    Tls(std::io::Error),
    /// Its upgrade asked for something the listener does not give.
    Refused(&'static str),
    /// Its upgrade failed.
    Failed(tungstenite::Error),
}

impl Refusal {
    /// Its result in `openm2.websocket.upgrades`.
    fn result(&self) -> &'static str {
        match self {
            Refusal::Tls(_) => "tls_failed",
            Refusal::Refused(_) => "refused",
            Refusal::Failed(_) => "failed",
        }
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::Tls(error) => write!(f, "TLS handshake failed: {error}"),
            Refusal::Refused(why) => write!(f, "refused: {why}"),
            Refusal::Failed(error) => write!(f, "upgrade failed: {error}"),
        }
    }
}

impl Upgrade {
    /// The listener's checks, from its settings; `listen` is the address
    /// it binds, `identity` the server's certificate.
    pub(super) fn new(
        config: &WebSocketConfig,
        listen: IpAddr,
        identity: &Identity,
    ) -> Result<Self, WebSocketError> {
        let origins = config.origins()?;
        let proxies = proxy::Proxies::new(&config.proxies)?;
        let (tls, mut described) = match &config.tls {
            WebSocketTls::Server => (
                Some(identity.websocket_config()),
                format!("TLS 1.3 with the server's key {}", identity.pin()),
            ),
            WebSocketTls::Own(own) => (
                Some(own.websocket_config()),
                format!("TLS 1.3 with its own key {}", own.pin()),
            ),
            WebSocketTls::Plain if listen.is_loopback() || !proxies.is_empty() => {
                (None, "no TLS".to_owned())
            }
            WebSocketTls::Plain => return Err(WebSocketError::PlainNotLoopback(listen)),
        };
        if !proxies.is_empty() {
            described.push_str(&format!(", behind the proxies {}", proxies.describe()));
        }
        Ok(Self {
            tls: tls.map(TlsAcceptor::from),
            origins,
            proxies,
            described,
        })
    }

    /// Its TLS and its proxies, for the log.
    pub(super) fn describe(&self) -> &str {
        &self.described
    }

    /// True when `peer` may connect: anyone, or only the proxies when
    /// there are some.
    pub(super) fn admits(&self, peer: IpAddr) -> bool {
        self.proxies.is_empty() || self.proxies.contains(peer)
    }

    /// True when `peer` is one of the proxies, which carries many players'
    /// connections.
    pub(super) fn is_proxy(&self, peer: IpAddr) -> bool {
        self.proxies.contains(peer)
    }

    /// Runs a connection's TLS handshake and its upgrade: the WebSocket,
    /// and what its request asked for.
    async fn accept(&self, stream: TcpStream, peer: IpAddr) -> Result<(Socket, Checked), Refusal> {
        let io: Box<dyn Io> = match &self.tls {
            Some(acceptor) => Box::new(acceptor.accept(stream).await.map_err(Refusal::Tls)?),
            None => Box::new(stream),
        };
        let mut answer = None;
        #[expect(
            clippy::result_large_err,
            reason = "tungstenite's callback answers with its ErrorResponse"
        )]
        let check = |request: &Request, mut response: Response| match self.check(request, peer) {
            Ok(checked) => {
                answer = Some(Ok(checked));
                response
                    .headers_mut()
                    .insert(SEC_WEBSOCKET_PROTOCOL, HeaderValue::from_static(PROTOCOL));
                Ok(response)
            }
            Err((status, why)) => {
                answer = Some(Err(why));
                let mut refusal = ErrorResponse::new(None);
                *refusal.status_mut() = status;
                Err(refusal)
            }
        };
        let limits = Limits::default()
            .read_buffer_size(READ_BUFFER)
            .write_buffer_size(0)
            .max_message_size(Some(MAX_MESSAGE))
            .max_frame_size(Some(MAX_MESSAGE));
        let upgraded =
            tokio_tungstenite::accept_hdr_async_with_config(io, check, Some(limits)).await;
        match (upgraded, answer) {
            (_, Some(Err(why))) => Err(Refusal::Refused(why)),
            (Err(error), _) => Err(Refusal::Failed(error)),
            (Ok(socket), Some(Ok(checked))) => Ok((socket, checked)),
            // An upgrade goes through the check.
            (Ok(_), None) => Err(Refusal::Refused("no request")),
        }
    }

    /// Checks an upgrade's request from `peer`: the path names the server,
    /// the page is one that may connect, the client speaks [`PROTOCOL`],
    /// and a proxy forwards the player's address. Refused with an HTTP
    /// status, and why.
    fn check(
        &self,
        request: &Request,
        peer: IpAddr,
    ) -> Result<Checked, (StatusCode, &'static str)> {
        let listener = match (request.uri().path(), request.uri().query()) {
            (AUTH_PATH, None) => Listener::Auth,
            (GAME_PATH, None) => Listener::Game,
            _ => {
                return Err((StatusCode::NOT_FOUND, "a path other than /auth and /game"));
            }
        };
        let origin = request.headers().get(ORIGIN).and_then(|o| o.to_str().ok());
        let Some(page) = origin.filter(|origin| self.origins.contains(*origin)) else {
            return Err((StatusCode::FORBIDDEN, "a page that may not connect"));
        };
        let speaks = request
            .headers()
            .get_all(SEC_WEBSOCKET_PROTOCOL)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .flat_map(|value| value.split(','))
            .any(|name| name.trim() == PROTOCOL);
        if !speaks {
            return Err((StatusCode::BAD_REQUEST, "it does not speak openm2.1"));
        }
        // Read only from a proxy: anyone else could write it.
        let forwarded: Vec<&str> = if self.proxies.contains(peer) {
            request
                .headers()
                .get_all(X_FORWARDED_FOR)
                .iter()
                .map(|line| line.to_str().unwrap_or("?"))
                .collect()
        } else {
            Vec::new()
        };
        let player = self
            .proxies
            .player(peer, &forwarded)
            .map_err(|why| (StatusCode::BAD_REQUEST, why))?;
        Ok(Checked {
            listener,
            page: page.to_owned(),
            player,
        })
    }
}

/// Runs a WebSocket connection's TLS handshake and upgrade within the
/// handshake's time, and hands it to the core. One that fails, is refused
/// or takes too long is closed before the core hears of it.
pub(super) async fn handshake(
    stream: TcpStream,
    peer: SocketAddr,
    upgrade: Arc<Upgrade>,
    edge: Edge,
    slot: Slot,
    inputs: mpsc::Sender<Message>,
) {
    let _ = stream.set_nodelay(true);
    let result =
        tokio::time::timeout(edge.handshake_timeout, upgrade.accept(stream, peer.ip())).await;
    drop(slot);
    let (socket, checked) = match result {
        Ok(Ok(upgraded)) => upgraded,
        Ok(Err(refusal)) => {
            edge.metrics.upgrade(refusal.result());
            tracing::debug!(target: "m2_server", "websocket: {peer}: {refusal}");
            return;
        }
        Err(_) => {
            edge.metrics.upgrade("timed_out");
            tracing::debug!(target: "m2_server", "websocket: {peer}: its handshake timed out");
            return;
        }
    };
    edge.metrics.upgrade("ok");
    if checked.player != peer.ip().to_canonical() {
        tracing::debug!(target: "m2_server", "websocket: {peer}: forwarded for {}", checked.player);
    }
    let conn = ConnId(edge.numbers.fetch_add(1, Ordering::Relaxed) + 1);
    let message = Message::Accepted {
        conn,
        listener: checked.listener,
        peer: checked.player,
        page: Some(checked.page),
        link: Link::WebSocket(Box::new(socket)),
        binding: None,
    };
    let _ = inputs.send(message).await;
}

/// Reads a WebSocket: its binary messages carry frames, as a TCP
/// connection does; a text message closes it. Every WebSocket message
/// counts against the limit a second, as every frame does.
pub(super) async fn read_loop(
    conn: ConnId,
    mut read: SplitStream<Socket>,
    inputs: mpsc::Sender<Message>,
) {
    let mut reader = Reader::new(conn, inputs);
    let mut pace = Pace::new();
    let stop = loop {
        let message = match read.next().await {
            Some(Ok(message)) => message,
            Some(Err(error)) => break Stop::Close(error.to_string()),
            None => break Stop::Close("the client closed the connection".to_owned()),
        };
        if pace.over() {
            break Stop::Close("too many WebSocket messages".to_owned());
        }
        match message {
            tungstenite::Message::Binary(bytes) => {
                if let Err(stop) = reader.take(&bytes).await {
                    break stop;
                }
            }
            // tungstenite answers pings itself.
            tungstenite::Message::Ping(_) | tungstenite::Message::Pong(_) => {}
            tungstenite::Message::Text(_) => {
                break Stop::Close("a text message".to_owned());
            }
            tungstenite::Message::Close(_) | tungstenite::Message::Frame(_) => {
                break Stop::Close("the client closed the connection".to_owned());
            }
        }
    };
    reader.stop(stop).await;
}

/// Writes what is queued for a WebSocket: everything waiting goes out in
/// one binary message, up to [`MAX_MESSAGE`]. When the queue closes, the
/// WebSocket and then TLS say goodbye.
pub(super) async fn write_loop(
    mut write: SplitSink<Socket, tungstenite::Message>,
    mut queue: mpsc::Receiver<Vec<u8>>,
) {
    let mut held = None;
    loop {
        let mut batch = match held.take() {
            Some(bytes) => bytes,
            None => match queue.recv().await {
                Some(bytes) => bytes,
                None => break,
            },
        };
        while let Ok(more) = queue.try_recv() {
            if batch.len() + more.len() > MAX_MESSAGE {
                held = Some(more);
                break;
            }
            batch.extend_from_slice(&more);
        }
        let message = tungstenite::Message::Binary(batch.into());
        if write.send(message).await.is_err() {
            break;
        }
    }
    let _ = write.close().await;
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use super::*;

    fn config(tls: WebSocketTls, proxies: &[&str]) -> WebSocketConfig {
        WebSocketConfig {
            port: 0,
            origins: vec!["https://play.example.org".to_owned()],
            tls,
            proxies: proxies.iter().map(|p| (*p).to_owned()).collect(),
        }
    }

    #[test]
    fn no_tls_off_a_loopback_address_only_behind_proxies() {
        let identity = Identity::self_signed().unwrap();
        let everywhere = IpAddr::V4(Ipv4Addr::UNSPECIFIED);
        let plain = config(WebSocketTls::Plain, &[]);
        let Err(WebSocketError::PlainNotLoopback(_)) = Upgrade::new(&plain, everywhere, &identity)
        else {
            panic!("no TLS on every address");
        };
        let behind = config(WebSocketTls::Plain, &["10.0.0.0/8"]);
        let upgrade = Upgrade::new(&behind, everywhere, &identity).unwrap();
        assert_eq!(upgrade.describe(), "no TLS, behind the proxies 10.0.0.0/8");
        assert!(upgrade.admits("10.1.2.3".parse().unwrap()));
        assert!(upgrade.is_proxy("::ffff:10.1.2.3".parse().unwrap()));
        assert!(!upgrade.admits("198.51.100.7".parse().unwrap()));
        let direct =
            Upgrade::new(&config(WebSocketTls::Server, &[]), everywhere, &identity).unwrap();
        assert!(direct.admits("198.51.100.7".parse().unwrap()));
        assert!(!direct.is_proxy("198.51.100.7".parse().unwrap()));
    }
}
