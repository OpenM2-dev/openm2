//! The driver in a browser's page: the session on the page's one thread,
//! over openm2's server's WebSocket (`m2_protocol::websocket`;
//! `docs/specs/protocol/openm2/README.md`, "WebSocket"). Nothing waits: the
//! sockets' events and a timer step the session, one at a time.
//!
//! - [`WebDriver`] is the driver's logic. It is plain Rust on any system, so
//!   it is tested on the desktop. It steps the session with what the
//!   sockets report, and carries out what the session asks through
//!   [`Sockets`].
//! - `PageNet`, in a browser only, gives it the browser's WebSockets and a
//!   timer, and gives the page a handle that sends commands.
//!
//! Like the desktop's driver:
//!
//! - **Pinned address:** the session only ever asks for "the auth server"
//!   or "the game server", which are the paths `/auth` and `/game` at the
//!   one [`WebAddress`] the player gave. An address sent by the server is
//!   never used.
//! - **The protocol's version:** a socket counts as open only once the
//!   server took the subprotocol `openm2.1`, as with ALPN's `openm2/1` on TLS.
//! - A frame over the server's limit, a message that does not decode, or a
//!   text message closes that connection, and the session hears it as
//!   `Input::Closed`. A message with an id this build does not know is
//!   skipped: a newer server may send it.
//!
//! Unlike it:
//!
//! - **TLS is the browser's:** `wss://`, with the server's certificate
//!   checked against the browser's own authorities, since a page cannot pin
//!   a key. `ws://` goes only to this machine ([`WebAddress`]).
//! - **One message a step:** the messages one step sends go out together,
//!   in one binary message (more past [`MAX_MESSAGE`]). The server joins
//!   them into one stream again.
//! - **Nothing waits to write:** a socket buffers what it cannot send yet.
//!   Past [`WebConfig::max_buffered`] unsent bytes the driver closes it, as
//!   the desktop's write timeout would.
//! - **Signing in with a provider:** in a window of the page's own, which
//!   the page opens on the player's click (browsers let a page open one
//!   only then). The driver hands the sign-in over
//!   ([`WebDriver::take_sign_in`]), takes its code back
//!   ([`WebDriver::signed_in`]) and gives up after
//!   [`WebConfig::sign_in_timeout`]. `PageNet` sends the window to the
//!   provider ([`crate::authorize`]), with the page's own
//!   `<origin>/signin.html` as the redirect, and hears the code from that
//!   page.
//! - **Not with the device's key:** a page cannot read the connection's
//!   TLS channel binding that the signature covers. That fails the sign-in
//!   and says why. The one exception is a world the page serves itself.
//! - No capture, and no count of the bytes.
//!
//! **A world the page serves itself** (`m2_server::page`, in a worker of
//! the page) is a local place, [`WebAddress::local`], which no typed
//! address names. Its connections are not WebSockets but channels of the
//! page's own ([`local`]), and they carry the same stream. Nothing but
//! the page reaches it and it is played as its owner, so its sign-in with
//! a key needs no key: the driver answers the session's
//! `Effect::SignWithKey` with zeros for the key and the signature, for a
//! local place only.

#[cfg(target_arch = "wasm32")]
mod page;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::rc::Rc;
use std::time::Duration;

use m2_core::{
    Command, ConnId, Effect, Input, Millis, ServerKind, Session, SignInCode, SignInProvider,
};
use m2_protocol::profile::openm2::{
    ClientMessage, MAX_CLIENT_FRAME, MAX_SERVER_FRAME, ServerMessage,
};
use m2_protocol::websocket::{AUTH_PATH, GAME_PATH, MAX_MESSAGE, PROTOCOL};
use m2_protocol::{DecodeError, Deframer, wire};
use thiserror::Error;
use url::{Host, Url};
use web_time::Instant;

use crate::Controller;
use crate::authorize::{SIGN_IN_TIMEOUT, SignInPrompt};

#[cfg(target_arch = "wasm32")]
pub use page::PageNet;

/// How often the session gets an `Input::Tick` by default, as on the
/// desktop.
pub const TICK: Duration = Duration::from_millis(100);

/// The most unsent bytes a socket may hold by default before the driver
/// closes it.
pub const MAX_BUFFERED: u64 = 1024 * 1024;

/// The `BroadcastChannel` on which the page's sign-in page
/// (`<origin>/signin.html`) passes the provider's redirect back: its query,
/// without the `?`, as a string. A channel and not the window's opener,
/// since a provider's pages often cut the window off from the page that
/// opened it (`Cross-Origin-Opener-Policy`); only pages of the same origin
/// hear it.
pub const SIGN_IN_CHANNEL: &str = "openm2-sign-in";

/// How a world the page serves takes its connections ([`WebAddress::local`]).
///
/// - **A connection** is a `MessageChannel` of the page's. One of its ports
///   goes to the world on the world's port, in a message whose data is the
///   server's name: [`AUTH`] or [`GAME`].
/// - **On a connection's ports:**
///   - the world says [`OPEN`] once it took the connection;
///   - either side sends the stream's bytes as `ArrayBuffer`s, framed as on
///     a WebSocket and cut anywhere;
///   - either side says [`CLOSE`] when it closes the connection, and then
///     hears nothing more from it. Anything else closes it too.
pub mod local {
    /// A connection to the world's auth server.
    pub const AUTH: &str = "auth";
    /// A connection to the world's game server.
    pub const GAME: &str = "game";
    /// The world took the connection.
    pub const OPEN: &str = "open";
    /// The connection is closed.
    pub const CLOSE: &str = "close";
}

/// What a page reaches a world it serves through ([`WebAddress::local`]).
/// In a browser it is a `MessagePort`, which takes each connection as a port
/// of its own ([`local`]).
#[cfg(target_arch = "wasm32")]
pub type LocalPort = web_sys::MessagePort;

/// What a page reaches a world it serves through ([`WebAddress::local`]).
/// On other systems it is nothing: the driver's logic runs there in tests,
/// and their [`Sockets`] reach the world themselves.
#[cfg(not(target_arch = "wasm32"))]
pub type LocalPort = ();

/// Where a page finds the server: its WebSocket's scheme, host and port,
/// and nothing else. `wss://`, or `ws://` only to this machine (a loopback
/// address or `localhost`), since `ws://` carries no TLS. Or a world the
/// page serves itself ([`WebAddress::local`]), which [`WebAddress::parse`]
/// never gives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebAddress {
    place: Place,
}

/// What a [`WebAddress`] names.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Place {
    /// A server's WebSocket.
    Socket(Url),
    /// A world the page serves: its name, and the port its connections go
    /// through.
    Local { name: String, port: LocalPort },
}

/// Why an address is not a server's WebSocket.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum WebAddressError {
    /// It does not parse as an address.
    #[error("{given:?} is not an address: {why}")]
    NotAnAddress {
        /// The address given.
        given: String,
        /// Why, in words.
        why: String,
    },
    /// Its scheme is neither `wss` nor `ws`.
    #[error("{0:?} is not a WebSocket's address: wss://HOST:PORT, or ws:// on this machine")]
    Scheme(String),
    /// `ws://` to another machine.
    #[error(
        "{0:?}: ws:// carries no TLS, so it only goes to this machine (127.0.0.1, [::1] or localhost); elsewhere, wss://"
    )]
    PlainNotLoopback(String),
    /// A path, a query, a fragment or a user name: the paths are the
    /// server's own.
    #[error("{0:?}: only a scheme, a host and a port; the server's paths are its own")]
    Extra(String),
}

impl WebAddress {
    /// Reads `wss://HOST[:PORT]`, or `ws://` with a loopback host.
    pub fn parse(text: &str) -> Result<Self, WebAddressError> {
        let given = text.trim();
        let url = Url::parse(given).map_err(|e| WebAddressError::NotAnAddress {
            given: given.to_owned(),
            why: e.to_string(),
        })?;
        match url.scheme() {
            "wss" => {}
            "ws" if url.host().is_some_and(|host| is_loopback(&host)) => {}
            "ws" => return Err(WebAddressError::PlainNotLoopback(given.to_owned())),
            _ => return Err(WebAddressError::Scheme(given.to_owned())),
        }
        if !url.username().is_empty()
            || url.password().is_some()
            || url.path() != "/"
            || url.query().is_some()
            || url.fragment().is_some()
        {
            return Err(WebAddressError::Extra(given.to_owned()));
        }
        Ok(Self {
            place: Place::Socket(url),
        })
    }

    /// A world the page serves itself under `name`, reached through `port`
    /// ([`local`]). Only the page that serves it makes this address. It
    /// shows as `local:NAME`.
    pub fn local(name: &str, port: LocalPort) -> Self {
        Self {
            place: Place::Local {
                name: name.to_owned(),
                port,
            },
        }
    }

    /// True for a world the page serves itself ([`WebAddress::local`]).
    pub fn is_local(&self) -> bool {
        matches!(self.place, Place::Local { .. })
    }

    /// The port of a world the page serves itself.
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    fn port(&self) -> Option<&LocalPort> {
        match &self.place {
            Place::Socket(_) => None,
            Place::Local { port, .. } => Some(port),
        }
    }

    /// Where a server kind is on this address: its WebSocket, or for a
    /// world of the page's, `local:NAME/auth` or `local:NAME/game`.
    pub fn url(&self, server: ServerKind) -> String {
        let path = match server {
            ServerKind::Auth => AUTH_PATH,
            ServerKind::Game => GAME_PATH,
        };
        match &self.place {
            Place::Socket(url) => {
                let mut url = url.clone();
                url.set_path(path);
                url.into()
            }
            Place::Local { name, .. } => format!("local:{name}{path}"),
        }
    }

    /// True when the server is on this machine: only then may a provider's
    /// authorization endpoint be plain `http` on this machine too. A world
    /// of the page's is.
    pub fn is_this_machine(&self) -> bool {
        match &self.place {
            Place::Socket(url) => url.host().is_some_and(|host| is_loopback(&host)),
            Place::Local { .. } => true,
        }
    }
}

impl fmt::Display for WebAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.place {
            Place::Socket(url) => f.write_str(url.as_str().trim_end_matches('/')),
            Place::Local { name, .. } => write!(f, "local:{name}"),
        }
    }
}

/// This machine: a loopback address, or `localhost`.
fn is_loopback(host: &Host<&str>) -> bool {
    match host {
        Host::Domain(name) => name.eq_ignore_ascii_case("localhost"),
        Host::Ipv4(address) => address.is_loopback(),
        Host::Ipv6(address) => address.is_loopback(),
    }
}

/// Where to connect, how often to tick, and how long to wait.
#[derive(Debug, Clone)]
pub struct WebConfig {
    /// The server's WebSocket: both servers' paths are on it.
    pub address: WebAddress,
    /// How often the session gets an `Input::Tick`.
    pub tick: Duration,
    /// The most unsent bytes a socket may hold before the driver closes
    /// it: the server is not reading them.
    pub max_buffered: u64,
    /// How long a provider's sign-in may take, from the window sent to the
    /// provider to its code back.
    pub sign_in_timeout: Duration,
    /// What the provider shows at a sign-in (OpenID Connect's `prompt`),
    /// when the settings name it.
    pub sign_in_prompt: Option<SignInPrompt>,
}

impl WebConfig {
    /// Defaults: a tick every [`TICK`], at most [`MAX_BUFFERED`] unsent
    /// bytes, [`SIGN_IN_TIMEOUT`] for a sign-in, and no prompt.
    pub fn new(address: WebAddress) -> Self {
        Self {
            address,
            tick: TICK,
            max_buffered: MAX_BUFFERED,
            sign_in_timeout: SIGN_IN_TIMEOUT,
            sign_in_prompt: None,
        }
    }
}

/// A sign-in at a provider for the page to carry out, from
/// [`WebDriver::take_sign_in`]: its window goes to the provider's
/// authorization endpoint with this nonce, and the code comes back through
/// [`WebDriver::signed_in`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignInRequest {
    /// The provider, as the server offers it.
    pub provider: SignInProvider,
    /// The server's nonce, for the authorization request.
    pub nonce: String,
}

/// The page's WebSockets, as the driver uses them (and a world of the
/// page's connections, [`local`]). Each socket reports to the driver:
/// [`WebDriver::opened`] once it is open, [`WebDriver::received`] or
/// [`WebDriver::received_text`] for each message, and
/// [`WebDriver::closed`] once, when it closes or fails to open. It reports
/// nothing after [`Sockets::close`], and never from inside a call of the
/// driver's: always later, from the page's own events.
pub trait Sockets {
    /// Opens a WebSocket to `url`, the `server`'s, asking for the
    /// subprotocol [`PROTOCOL`]. An error, in words, when it cannot even
    /// start.
    fn open(&mut self, conn: ConnId, server: ServerKind, url: &str) -> Result<(), String>;
    /// Sends `bytes` as one binary message on an open socket. An error, in
    /// words, when the socket cannot take it.
    fn send(&mut self, conn: ConnId, bytes: &[u8]) -> Result<(), String>;
    /// The bytes sent on a socket that it has not passed to the network
    /// yet.
    fn buffered(&self, conn: ConnId) -> u64;
    /// Closes a socket, and forgets it.
    fn close(&mut self, conn: ConnId);
}

/// Sends commands to a session that a [`WebDriver`] runs. A command waits
/// in a queue until the driver next steps the session: at the end of the
/// step under way when one is (a controller sending it), at once when
/// `PageNet::send` sends it.
#[derive(Debug, Clone)]
pub struct WebRemote {
    queue: Rc<RefCell<VecDeque<Command>>>,
    ended: Rc<Cell<bool>>,
}

impl WebRemote {
    /// Queues a command for the session; false once the session has ended.
    pub fn send(&self, command: Command) -> bool {
        if self.ended.get() {
            return false;
        }
        self.queue.borrow_mut().push_back(command);
        true
    }

    /// True once the session has logged out or failed.
    pub fn has_ended(&self) -> bool {
        self.ended.get()
    }
}

/// A connection the session asked for.
struct Link {
    server: ServerKind,
    url: String,
    /// The socket opened with our subprotocol.
    open: bool,
    deframer: Deframer,
    /// What this step sends, framed, not handed to the socket yet.
    out: Vec<u8>,
}

/// The driver's logic: it owns the session and the controller, as nothing
/// in a page can wait for them to finish; it steps the session with what
/// the [`Sockets`] report, the ticks and the commands; and it carries out
/// what the session asks.
pub struct WebDriver<S> {
    session: Session,
    config: WebConfig,
    controller: Box<dyn Controller>,
    sockets: S,
    links: BTreeMap<ConnId, Link>,
    remote: WebRemote,
    start: Instant,
    /// The sign-in the session asked for, until the page takes it.
    sign_in: Option<SignInRequest>,
    /// When the sign-in under way gives up; none when there is none.
    sign_in_until: Option<Millis>,
}

impl<S: Sockets> WebDriver<S> {
    /// A driver for `session`: [`WebDriver::start`] starts it.
    pub fn new(
        session: Session,
        config: WebConfig,
        controller: Box<dyn Controller>,
        sockets: S,
    ) -> Self {
        Self {
            session,
            config,
            controller,
            sockets,
            links: BTreeMap::new(),
            remote: WebRemote {
                queue: Rc::default(),
                ended: Rc::default(),
            },
            start: Instant::now(),
            sign_in: None,
            sign_in_until: None,
        }
    }

    /// A handle that sends the session commands.
    pub fn remote(&self) -> WebRemote {
        self.remote.clone()
    }

    /// The session.
    pub fn session(&self) -> &Session {
        &self.session
    }

    /// The settings.
    pub fn config(&self) -> &WebConfig {
        &self.config
    }

    /// The sockets.
    pub fn sockets(&self) -> &S {
        &self.sockets
    }

    /// The sockets, to change.
    pub fn sockets_mut(&mut self) -> &mut S {
        &mut self.sockets
    }

    /// True once the session has logged out or failed. Its sockets are
    /// closed then.
    pub fn is_finished(&self) -> bool {
        self.session.is_finished()
    }

    /// The sign-in at a provider the session asked for, once: the page
    /// sends its window to the provider, then reports with
    /// [`WebDriver::signed_in`].
    pub fn take_sign_in(&mut self) -> Option<SignInRequest> {
        self.sign_in.take()
    }

    /// True while a provider's sign-in waits for its code: from the
    /// session's asking until [`WebDriver::signed_in`], the time running
    /// out, or the session ending.
    pub fn is_signing_in(&self) -> bool {
        self.sign_in_until.is_some()
    }

    /// The provider's code came back with its verifier and redirect, or
    /// the sign-in failed, in words. Ignored when no sign-in waits.
    pub fn signed_in(&mut self, result: Result<SignInCode, String>) {
        if self.sign_in_until.take().is_some() {
            self.sign_in = None;
            self.feed(match result {
                Ok(code) => Input::SignInCode(code),
                Err(reason) => Input::SignInFailed { reason },
            });
        }
        self.settle();
    }

    /// Starts the session: it connects to the auth server.
    pub fn start(&mut self) {
        self.feed(Input::Start);
        self.settle();
    }

    /// A socket opened, with the subprotocol the server chose (empty for
    /// none). Anything but [`PROTOCOL`] closes it.
    pub fn opened(&mut self, conn: ConnId, protocol: &str) {
        let refused = match self.links.get_mut(&conn) {
            Some(link) if protocol == PROTOCOL => {
                link.open = true;
                tracing::info!(%conn, server = %link.server, url = %link.url, "connected");
                None
            }
            Some(link) => Some(format!(
                "the {} server at {} does not speak {PROTOCOL}",
                link.server, link.url
            )),
            None => {
                self.settle();
                return;
            }
        };
        match refused {
            None => self.feed(Input::Connected(conn)),
            Some(reason) => self.fail_link(conn, reason),
        }
        self.settle();
    }

    /// A binary message arrived: the stream's next bytes.
    pub fn received(&mut self, conn: ConnId, bytes: &[u8]) {
        if let Some(link) = self.links.get_mut(&conn) {
            link.deframer.push(bytes);
            self.read_frames(conn);
        }
        self.settle();
    }

    /// A text message arrived, which openm2's server never sends: it
    /// closes the socket.
    pub fn received_text(&mut self, conn: ConnId) {
        self.fail_link(conn, "the server sent text, not binary".to_owned());
        self.settle();
    }

    /// A socket closed, or failed to open. `clean` when the server closed
    /// it with a closing handshake, saying `reason` (often nothing).
    pub fn closed(&mut self, conn: ConnId, clean: bool, reason: &str) {
        if let Some(link) = self.links.remove(&conn) {
            self.sockets.close(conn);
            let reason = if !link.open {
                // The browser does not tell a page why.
                format!("cannot reach the {} server at {}", link.server, link.url)
            } else if !clean {
                "the connection was lost".to_owned()
            } else if reason.is_empty() {
                "closed by the server".to_owned()
            } else {
                format!("closed by the server: {reason}")
            };
            tracing::info!(%conn, %reason, "connection closed");
            self.feed(Input::Closed { conn, reason });
        }
        self.settle();
    }

    /// Time passed: the session checks its timeouts, a sign-in past its
    /// time fails, the controller acts.
    pub fn tick(&mut self) {
        if !self.session.is_finished() {
            self.feed(Input::Tick);
            let now = self.now();
            if self.sign_in_until.is_some_and(|until| now >= until) {
                self.sign_in = None;
                self.sign_in_until = None;
                let reason = format!(
                    "the provider's window did not come back within {} s",
                    self.config.sign_in_timeout.as_secs()
                );
                self.feed(Input::SignInFailed { reason });
            }
            for command in self.controller.on_tick(now) {
                self.feed(Input::Command(command));
            }
        }
        self.settle();
    }

    /// Runs the commands the [`WebRemote`]s queued.
    pub fn run_commands(&mut self) {
        self.settle();
    }

    /// Stops: says what the session queued to the server, then closes its
    /// sockets, whether or not the session has ended.
    pub fn stop(&mut self, reason: &str) {
        let conns: Vec<ConnId> = self.links.keys().copied().collect();
        for conn in conns {
            // Closing anyway: a socket that cannot take it is closed too.
            let _ = self.flush_link(conn);
            self.drop_link(conn, reason);
        }
    }

    fn now(&self) -> Millis {
        Millis(u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX))
    }

    /// After each report: the queued commands run, the controller looks at
    /// the session, and a session that ended closes its sockets.
    fn settle(&mut self) {
        loop {
            let next = self.remote.queue.borrow_mut().pop_front();
            let Some(command) = next else { break };
            if !self.session.is_finished() {
                self.feed(Input::Command(command));
            }
        }
        let now = self.now();
        self.controller.on_update(now, &self.session);
        if self.session.is_finished() && !self.remote.ended.get() {
            self.remote.ended.set(true);
            self.remote.queue.borrow_mut().clear();
            self.sign_in = None;
            self.sign_in_until = None;
            self.stop("session ended");
        }
    }

    /// Steps the session with `input` and carries out the effects,
    /// including the inputs they lead to; then hands what it sends to the
    /// sockets.
    fn feed(&mut self, input: Input) {
        let mut queue = VecDeque::from([input]);
        while !queue.is_empty() {
            while let Some(input) = queue.pop_front() {
                let now = self.now();
                for effect in self.session.step(now, input) {
                    self.carry_out(now, effect, &mut queue);
                }
            }
            self.flush(&mut queue);
        }
    }

    fn carry_out(&mut self, now: Millis, effect: Effect, queue: &mut VecDeque<Input>) {
        match effect {
            Effect::Connect { conn, server } => {
                let url = self.config.address.url(server);
                match self.sockets.open(conn, server, &url) {
                    Ok(()) => {
                        tracing::info!(%conn, %server, %url, "connecting");
                        self.links.insert(
                            conn,
                            Link {
                                server,
                                url,
                                open: false,
                                deframer: Deframer::new(MAX_SERVER_FRAME),
                                out: Vec::new(),
                            },
                        );
                    }
                    Err(why) => queue.push_back(Input::Closed {
                        conn,
                        reason: format!("cannot connect to the {server} server at {url}: {why}"),
                    }),
                }
            }
            Effect::Send { conn, message } => match encode(&message) {
                Ok(framed) => {
                    if let Some(link) = self.links.get_mut(&conn) {
                        tracing::debug!(%conn, message = message.name(), len = framed.len(), "send");
                        link.out.extend_from_slice(&framed);
                    }
                }
                Err(reason) => {
                    self.drop_link(conn, &reason);
                    queue.push_back(Input::Closed { conn, reason });
                }
            },
            Effect::Disconnect { conn } => {
                // What the session sent before goes first, if it can.
                let _ = self.flush_link(conn);
                self.drop_link(conn, "closed by us");
            }
            Effect::SignIn { provider, nonce } => {
                let timeout =
                    u64::try_from(self.config.sign_in_timeout.as_millis()).unwrap_or(u64::MAX);
                tracing::info!(provider = %provider.id, "signing in at the provider");
                self.sign_in = Some(SignInRequest { provider, nonce });
                self.sign_in_until = Some(Millis(now.0.saturating_add(timeout)));
            }
            // A world of the page's is played as its owner: no key to show.
            Effect::SignWithKey { conn, .. } if self.config.address.is_local() => {
                tracing::info!(%conn, "signing in to the page's own world");
                queue.push_back(Input::KeySigned {
                    conn,
                    public_key: [0; 32],
                    signature: [0; 64],
                });
            }
            Effect::SignWithKey { .. } => queue.push_back(Input::SignInFailed {
                reason: "a page cannot sign in with the device's key: it cannot read the \
                         connection's TLS channel binding that the signature covers"
                    .to_owned(),
            }),
            Effect::Event(event) => {
                for command in self.controller.on_event(now, &event) {
                    queue.push_back(Input::Command(command));
                }
            }
        }
    }

    /// Hands each socket what the step sent it. A socket that cannot take
    /// it is closed, and the session hears so.
    fn flush(&mut self, queue: &mut VecDeque<Input>) {
        let conns: Vec<ConnId> = self
            .links
            .iter()
            .filter(|(_, link)| !link.out.is_empty())
            .map(|(conn, _)| *conn)
            .collect();
        for conn in conns {
            if let Err(reason) = self.flush_link(conn) {
                tracing::warn!(%conn, %reason, "dropping connection");
                self.drop_link(conn, &reason);
                queue.push_back(Input::Closed { conn, reason });
            }
        }
    }

    fn flush_link(&mut self, conn: ConnId) -> Result<(), String> {
        let Some(link) = self.links.get_mut(&conn) else {
            return Ok(());
        };
        if !link.open || link.out.is_empty() {
            return Ok(());
        }
        let out = std::mem::take(&mut link.out);
        let server = link.server;
        let waiting = self.sockets.buffered(conn).saturating_add(out.len() as u64);
        if waiting > self.config.max_buffered {
            return Err(format!(
                "the {server} server is not taking what we send: {waiting} bytes wait"
            ));
        }
        for message in out.chunks(MAX_MESSAGE) {
            self.sockets
                .send(conn, message)
                .map_err(|why| format!("cannot send to the {server} server: {why}"))?;
        }
        Ok(())
    }

    /// Reads the frames a connection's bytes hold, and steps the session
    /// with each message.
    fn read_frames(&mut self, conn: ConnId) {
        loop {
            let Some(link) = self.links.get_mut(&conn) else {
                return;
            };
            let frame = match link.deframer.next_frame() {
                Ok(Some(frame)) => frame,
                Ok(None) => return,
                Err(error) => return self.fail_link(conn, error.to_string()),
            };
            let message = match ServerMessage::decode(&frame) {
                Ok(message) => message,
                Err(DecodeError::UnknownId { id }) => {
                    tracing::debug!(%conn, id, len = frame.len(), "skipping an unknown message");
                    continue;
                }
                Err(error) => {
                    return self.fail_link(conn, format!("cannot decode a message: {error}"));
                }
            };
            tracing::debug!(%conn, message = message.name(), len = frame.len(), "receive");
            self.feed(Input::Message(conn, message));
        }
    }

    /// Closes a connection we can no longer read, and tells the session.
    fn fail_link(&mut self, conn: ConnId, reason: String) {
        if self.links.remove(&conn).is_some() {
            self.sockets.close(conn);
            tracing::warn!(%conn, %reason, "dropping connection");
            self.feed(Input::Closed { conn, reason });
        }
    }

    fn drop_link(&mut self, conn: ConnId, reason: &str) {
        if let Some(link) = self.links.remove(&conn) {
            self.sockets.close(conn);
            tracing::info!(%conn, server = %link.server, %reason, "closing");
        }
    }
}

/// A message in its frame.
fn encode(message: &ClientMessage) -> Result<Vec<u8>, String> {
    message
        .to_bytes()
        .map_err(|e| e.to_string())
        .and_then(|bytes| wire::frame(&bytes, MAX_CLIENT_FRAME).map_err(|e| e.to_string()))
        .map_err(|e| format!("cannot encode {}: {e}", message.name()))
}

#[cfg(test)]
mod tests {
    use m2_core::{Event, SessionConfig, SessionError, Stage};
    use m2_protocol::profile::openm2::{Provider, SignInOptions, Welcome};
    use secrecy::SecretString;

    use super::*;

    const ADDRESS: &str = "wss://play.example.org:11443";

    /// Sockets that remember what the driver asked of them.
    #[derive(Default)]
    struct Fake {
        opened: Vec<(ConnId, String)>,
        sent: BTreeMap<ConnId, Vec<Vec<u8>>>,
        closed: Vec<ConnId>,
        buffered: u64,
        refuse: Option<String>,
    }

    impl Sockets for Fake {
        fn open(&mut self, conn: ConnId, _server: ServerKind, url: &str) -> Result<(), String> {
            if let Some(why) = &self.refuse {
                return Err(why.clone());
            }
            self.opened.push((conn, url.to_owned()));
            Ok(())
        }
        fn send(&mut self, conn: ConnId, bytes: &[u8]) -> Result<(), String> {
            self.sent.entry(conn).or_default().push(bytes.to_vec());
            Ok(())
        }
        fn buffered(&self, _conn: ConnId) -> u64 {
            self.buffered
        }
        fn close(&mut self, conn: ConnId) {
            self.closed.push(conn);
        }
    }

    impl Fake {
        /// The messages sent on `conn`, decoded.
        fn messages(&self, conn: ConnId) -> Vec<ClientMessage> {
            let mut deframer = Deframer::new(MAX_CLIENT_FRAME);
            for message in self.sent.get(&conn).into_iter().flatten() {
                deframer.push(message);
            }
            let mut messages = Vec::new();
            while let Some(frame) = deframer.next_frame().unwrap() {
                messages.push(ClientMessage::decode(&frame).unwrap());
            }
            messages
        }
    }

    /// A controller that keeps the events, and sends a command through a
    /// remote on the first one it is given.
    #[derive(Default, Clone)]
    struct Keeper {
        events: Rc<RefCell<Vec<Event>>>,
        on_welcome: Rc<RefCell<Option<(WebRemote, Command)>>>,
    }

    impl Controller for Keeper {
        fn on_event(&mut self, _now: Millis, event: &Event) -> Vec<Command> {
            self.events.borrow_mut().push(event.clone());
            if matches!(event, Event::Welcomed { .. })
                && let Some((remote, command)) = self.on_welcome.borrow_mut().take()
            {
                assert!(remote.send(command));
            }
            Vec::new()
        }
        fn on_tick(&mut self, _now: Millis) -> Vec<Command> {
            Vec::new()
        }
    }

    fn new_driver(config: SessionConfig, sockets: Fake) -> (WebDriver<Fake>, Keeper) {
        driver_at(WebAddress::parse(ADDRESS).unwrap(), config, sockets)
    }

    fn driver_at(
        address: WebAddress,
        config: SessionConfig,
        sockets: Fake,
    ) -> (WebDriver<Fake>, Keeper) {
        let keeper = Keeper::default();
        let config_web = WebConfig::new(address);
        let driver = WebDriver::new(
            Session::new(config),
            config_web,
            Box::new(keeper.clone()),
            sockets,
        );
        (driver, keeper)
    }

    /// Started and open: the auth server's connection.
    fn open(config: SessionConfig) -> (WebDriver<Fake>, Keeper, ConnId) {
        let (mut driver, keeper) = new_driver(config, Fake::default());
        driver.start();
        let conn = driver.sockets().opened[0].0;
        driver.opened(conn, PROTOCOL);
        (driver, keeper, conn)
    }

    fn framed(message: ServerMessage) -> Vec<u8> {
        wire::frame(&message.to_bytes().unwrap(), MAX_SERVER_FRAME).unwrap()
    }

    fn welcome() -> Vec<u8> {
        framed(ServerMessage::Welcome(Welcome {
            protocol: m2_protocol::profile::openm2::PROTOCOL,
            server: "test server".to_owned(),
        }))
    }

    fn options() -> Vec<u8> {
        framed(ServerMessage::SignInOptions(SignInOptions {
            providers: vec![Provider {
                id: "test".to_owned(),
                name: "Test ID".to_owned(),
                authorize: "https://id.example.org/authorize".to_owned(),
                client_id: "openm2".to_owned(),
            }],
            nonce: "nonce".to_owned(),
            key_sign_in: true,
        }))
    }

    fn failure_of(driver: &WebDriver<Fake>) -> String {
        assert_eq!(driver.session().stage(), Stage::Failed);
        driver.session().error().unwrap().to_string()
    }

    #[test]
    fn an_address_is_wss_or_ws_on_this_machine() {
        let address = WebAddress::parse(ADDRESS).unwrap();
        assert_eq!(address.to_string(), ADDRESS);
        assert!(!address.is_this_machine());
        assert!(
            WebAddress::parse("wss://127.0.0.1:11443")
                .unwrap()
                .is_this_machine()
        );
        assert_eq!(
            address.url(ServerKind::Auth),
            "wss://play.example.org:11443/auth"
        );
        assert_eq!(
            address.url(ServerKind::Game),
            "wss://play.example.org:11443/game"
        );
        for local in [
            "ws://127.0.0.1:11443",
            "ws://[::1]:11443/",
            "ws://localhost:11443",
            "ws://LOCALHOST",
        ] {
            let address = WebAddress::parse(local).unwrap();
            assert!(address.is_this_machine(), "{local}");
        }
        assert!(matches!(
            WebAddress::parse("ws://play.example.org:11443"),
            Err(WebAddressError::PlainNotLoopback(_))
        ));
        assert!(matches!(
            WebAddress::parse("ws://192.168.1.2:11443"),
            Err(WebAddressError::PlainNotLoopback(_))
        ));
        assert!(matches!(
            WebAddress::parse("https://play.example.org"),
            Err(WebAddressError::Scheme(_))
        ));
        for extra in [
            "wss://play.example.org/auth",
            "wss://play.example.org/?a=b",
            "wss://play.example.org/#here",
            "wss://me@play.example.org",
        ] {
            assert!(
                matches!(WebAddress::parse(extra), Err(WebAddressError::Extra(_))),
                "{extra}"
            );
        }
        assert!(matches!(
            WebAddress::parse("play.example.org:11443"),
            Err(WebAddressError::NotAnAddress { .. } | WebAddressError::Scheme(_))
        ));
        assert!(!address.is_local());
    }

    #[test]
    fn a_world_of_the_pages_is_never_a_typed_address() {
        let world = WebAddress::local("My world", ());
        assert!(world.is_local() && world.is_this_machine());
        assert_eq!(world.to_string(), "local:My world");
        assert_eq!(world.url(ServerKind::Auth), "local:My world/auth");
        assert_eq!(world.url(ServerKind::Game), "local:My world/game");
        for typed in ["local:My world", "local:w", "local://w"] {
            assert!(
                matches!(WebAddress::parse(typed), Err(WebAddressError::Scheme(_))),
                "{typed}"
            );
        }
    }

    #[test]
    fn a_world_of_the_pages_signs_in_with_no_key() {
        let world = WebAddress::local("w", ());
        let (mut driver, _) = driver_at(world, SessionConfig::device_key(), Fake::default());
        driver.start();
        let (conn, url) = driver.sockets().opened[0].clone();
        assert_eq!(url, "local:w/auth");
        driver.opened(conn, PROTOCOL);
        driver.received(conn, &welcome());
        driver.received(conn, &options());
        assert_eq!(driver.session().error(), None);
        let Some(ClientMessage::KeyLogin(login)) = driver.sockets().messages(conn).pop() else {
            panic!("no KeyLogin");
        };
        assert_eq!(login.public_key, [0; 32]);
        assert_eq!(login.signature, [0; 64]);
    }

    #[test]
    fn it_opens_the_auth_path_and_says_hello_once_open() {
        let (mut driver, _) = new_driver(SessionConfig::sign_in_options(), Fake::default());
        driver.start();
        let (conn, url) = driver.sockets().opened[0].clone();
        assert_eq!(url, "wss://play.example.org:11443/auth");
        assert!(driver.sockets().sent.is_empty());
        driver.opened(conn, PROTOCOL);
        let sent = driver.sockets().messages(conn);
        assert!(
            matches!(sent.as_slice(), [ClientMessage::Hello(_)]),
            "{sent:?}"
        );
        assert_eq!(driver.sockets().sent[&conn].len(), 1);
    }

    #[test]
    fn it_asks_for_the_ways_in_and_logs_out() {
        let (mut driver, keeper, conn) = open(SessionConfig::sign_in_options());
        let remote = driver.remote();
        // Messages cut anywhere are joined again.
        let mut bytes = welcome();
        bytes.extend(options());
        let (first, rest) = bytes.split_at(3);
        driver.received(conn, first);
        assert!(keeper.events.borrow().is_empty());
        driver.received(conn, rest);
        let events = keeper.events.borrow();
        assert!(
            matches!(
                events.as_slice(),
                [
                    Event::Welcomed { server: ServerKind::Auth, name, .. },
                    Event::SignInOptions(offer),
                    Event::LoggedOut,
                ] if name == "test server" && offer.providers[0].name == "Test ID" && offer.key
            ),
            "{events:?}"
        );
        assert!(driver.is_finished());
        assert_eq!(driver.sockets().closed, [conn]);
        assert!(remote.has_ended());
        assert!(!remote.send(Command::Logout));
    }

    #[test]
    fn a_server_without_the_subprotocol_is_refused() {
        let (mut driver, _) = new_driver(SessionConfig::sign_in_options(), Fake::default());
        driver.start();
        let conn = driver.sockets().opened[0].0;
        driver.opened(conn, "");
        assert_eq!(driver.sockets().closed, [conn]);
        assert!(driver.sockets().sent.is_empty());
        let failure = failure_of(&driver);
        assert!(failure.contains("does not speak openm2.1"), "{failure}");
    }

    #[test]
    fn unknown_messages_are_skipped_and_bad_ones_close() {
        let (mut driver, keeper, conn) = open(SessionConfig::sign_in_options());
        // A message id from a newer server (1000, as a varint).
        let unknown = wire::frame(&[0xE8, 0x07], MAX_SERVER_FRAME).unwrap();
        driver.received(conn, &unknown);
        driver.received(conn, &welcome());
        assert!(matches!(
            keeper.events.borrow().as_slice(),
            [Event::Welcomed { .. }]
        ));
        let too_large = wire::frame(&[0; 5000], u32::MAX).unwrap();
        driver.received(conn, &too_large);
        assert_eq!(driver.sockets().closed, [conn]);
        assert!(matches!(
            driver.session().error(),
            Some(SessionError::Disconnected { .. })
        ));
    }

    #[test]
    fn text_closes() {
        let (mut driver, _, conn) = open(SessionConfig::sign_in_options());
        driver.received_text(conn);
        assert_eq!(driver.sockets().closed, [conn]);
        let failure = failure_of(&driver);
        assert!(failure.contains("text"), "{failure}");
    }

    #[test]
    fn closes_say_what_happened() {
        // Before it opened: the browser does not say why.
        let (mut driver, _) = new_driver(SessionConfig::sign_in_options(), Fake::default());
        driver.start();
        let conn = driver.sockets().opened[0].0;
        driver.closed(conn, false, "");
        let failure = failure_of(&driver);
        assert!(
            failure.contains("cannot reach the auth server at wss://play.example.org:11443/auth"),
            "{failure}"
        );
        // Once open.
        for (clean, reason, said) in [
            (true, "", "closed by the server"),
            (true, "going away", "closed by the server: going away"),
            (false, "", "the connection was lost"),
        ] {
            let (mut driver, _, conn) = open(SessionConfig::sign_in_options());
            driver.closed(conn, clean, reason);
            let failure = failure_of(&driver);
            assert!(failure.contains(said), "{failure}");
            // Reported once: the driver forgot it.
            assert_eq!(driver.sockets().closed, [conn]);
        }
    }

    #[test]
    fn a_socket_that_cannot_start_fails_the_session() {
        let sockets = Fake {
            refuse: Some("not an address".to_owned()),
            ..Fake::default()
        };
        let (mut driver, _) = new_driver(SessionConfig::sign_in_options(), sockets);
        driver.start();
        let failure = failure_of(&driver);
        assert!(
            failure.contains("cannot connect to the auth server")
                && failure.contains("not an address"),
            "{failure}"
        );
    }

    #[test]
    fn a_server_that_does_not_read_is_dropped() {
        let sockets = Fake {
            buffered: MAX_BUFFERED,
            ..Fake::default()
        };
        let (mut driver, _) = new_driver(SessionConfig::sign_in_options(), sockets);
        driver.start();
        let conn = driver.sockets().opened[0].0;
        driver.opened(conn, PROTOCOL);
        assert!(driver.sockets().sent.is_empty());
        assert_eq!(driver.sockets().closed, [conn]);
        let failure = failure_of(&driver);
        assert!(failure.contains("is not taking what we send"), "{failure}");
    }

    /// A code back from the page's sign-in window.
    fn code() -> SignInCode {
        SignInCode {
            code: SecretString::from("c0de"),
            verifier: SecretString::from("v".repeat(43)),
            redirect: "https://page.example/signin.html".to_owned(),
        }
    }

    #[test]
    fn a_providers_sign_in_is_the_pages_and_its_code_goes_to_the_server() {
        let (mut driver, _, conn) = open(SessionConfig::provider("test").unwrap());
        assert!(!driver.is_signing_in());
        driver.received(conn, &welcome());
        driver.received(conn, &options());
        assert!(driver.is_signing_in());
        let request = driver.take_sign_in().unwrap();
        assert_eq!(request.provider.id, "test");
        assert_eq!(
            request.provider.authorize,
            "https://id.example.org/authorize"
        );
        assert_eq!(request.nonce, "nonce");
        assert_eq!(driver.take_sign_in(), None, "handed over once");
        assert_eq!(driver.session().stage(), Stage::SigningIn);

        driver.signed_in(Ok(code()));
        assert!(!driver.is_signing_in());
        let Some(ClientMessage::ProviderLogin(login)) = driver.sockets().messages(conn).pop()
        else {
            panic!("no ProviderLogin");
        };
        assert_eq!(login.provider, "test");
        assert_eq!(login.code, "c0de");
        assert_eq!(login.verifier, "v".repeat(43));
        assert_eq!(login.redirect, "https://page.example/signin.html");

        // A second answer has no sign-in to go to.
        let sent = driver.sockets().messages(conn).len();
        driver.signed_in(Err("late".to_owned()));
        assert_eq!(driver.session().error(), None);
        assert_eq!(driver.sockets().messages(conn).len(), sent);
    }

    #[test]
    fn a_sign_in_that_fails_or_takes_too_long_fails_the_session() {
        let (mut driver, _, conn) = open(SessionConfig::provider("test").unwrap());
        driver.received(conn, &welcome());
        driver.received(conn, &options());
        driver.signed_in(Err("the provider refused: access_denied".to_owned()));
        assert!(failure_of(&driver).contains("access_denied"));
        assert!(!driver.is_signing_in());

        let (mut driver, _, conn) = open(SessionConfig::provider("test").unwrap());
        driver.config.sign_in_timeout = Duration::ZERO;
        driver.received(conn, &welcome());
        driver.received(conn, &options());
        driver.tick();
        assert!(failure_of(&driver).contains("did not come back within 0 s"));
        assert!(!driver.is_signing_in());
        assert_eq!(driver.take_sign_in(), None);
        // Once the session ended, a code is dropped.
        driver.signed_in(Ok(code()));
        assert!(
            !driver
                .sockets()
                .messages(conn)
                .iter()
                .any(|message| matches!(message, ClientMessage::ProviderLogin(_)))
        );
    }

    #[test]
    fn a_page_cannot_sign_in_with_the_devices_key() {
        let (mut driver, _, conn) = open(SessionConfig::device_key());
        driver.received(conn, &welcome());
        driver.received(conn, &options());
        assert!(matches!(
            driver.session().error(),
            Some(SessionError::SignIn { reason }) if reason.contains("TLS channel binding")
        ));
    }

    #[test]
    fn a_command_sent_during_a_step_runs_at_its_end() {
        let (mut driver, keeper, conn) = open(SessionConfig::provider("test").unwrap());
        *keeper.on_welcome.borrow_mut() = Some((driver.remote(), Command::Logout));
        driver.received(conn, &welcome());
        assert_eq!(driver.session().stage(), Stage::LoggedOut);
        assert!(matches!(
            keeper.events.borrow().last(),
            Some(Event::LoggedOut)
        ));
        assert_eq!(driver.sockets().closed, [conn]);
        // Hello, then the provider's login asked for, then nothing more.
        assert!(matches!(
            driver.sockets().messages(conn).first(),
            Some(ClientMessage::Hello(_))
        ));
    }

    #[test]
    fn ticks_time_out_a_socket_that_never_opens() {
        let (mut driver, _) = new_driver(SessionConfig::sign_in_options(), Fake::default());
        driver.start();
        // As if the silence limit had passed.
        driver.start =
            Instant::now() - Duration::from_millis(m2_core::session::SILENCE_LIMIT_MS + 1);
        driver.tick();
        let conn = driver.sockets().opened[0].0;
        assert_eq!(driver.sockets().closed, [conn]);
        assert!(matches!(
            driver.session().error(),
            Some(SessionError::Silent { .. })
        ));
    }
}
