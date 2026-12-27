//! The servers a player keeps (`docs/specs/client.md`, "The player's
//! servers"): where each one is, its key once trusted, and
//! asking a server about itself.
//!
//! - **An address** is `host` (ports 11002 and 13001), or `host:AUTH:GAME`,
//!   an IPv6 address in brackets, and optionally `#sha256:…`, the key: a
//!   server's link, which its owner can publish. In a browser's page it is
//!   the server's WebSocket instead, `wss://HOST[:PORT]` (`ws://` only on
//!   this machine), and holds no key: the browser checks the server's
//!   certificate against its own authorities. Or it is a world the page
//!   serves itself (`local:NAME`), which no one types and the file never
//!   keeps.
//! - **The player's servers file** ([`PlayerFile`]): the servers added in
//!   the game's Servers board and the one joined last. On disk it is
//!   `servers.toml`, beside the player's settings (`--servers FILE` over
//!   it). As with the settings, nothing in it stops the game.
//! - **Asking a server** runs the session the login screen runs for its
//!   providers: TLS, `Hello`, `Welcome`, the providers ([`Answers`]). On
//!   the desktop [`ask`], [`ping`] and [`check`] wait for it, on a thread
//!   of their own (`net.rs`); a page's driver steps it as its socket's
//!   events come.

use std::fmt;
#[cfg(not(target_arch = "wasm32"))]
use std::net::Ipv6Addr;
use std::path::{Path, PathBuf};
#[cfg(not(target_arch = "wasm32"))]
use std::time::Duration;

use anyhow::{Result, bail};
use m2_core::{
    Command, Event, Millis, Refusal, ServerKind, Session, SessionConfig, SessionError,
    SignInProvider, Stage,
};
use m2_net::Controller;
#[cfg(not(target_arch = "wasm32"))]
use m2_net::ProbeError;
#[cfg(target_arch = "wasm32")]
use m2_net::web::{LocalPort, WebAddress};
use m2_protocol::tls::KeyPin;
use serde::{Deserialize, Serialize};
use web_time::Instant;

#[cfg(not(target_arch = "wasm32"))]
use crate::cli::{AUTH_PORT, GAME_PORT};
use crate::net::{ServerNet, Trust};
use crate::player_file::PlayerFile;

/// The file's name beside the player's settings.
pub const FILE_NAME: &str = "servers.toml";

/// The most servers a file keeps.
pub const MAX_SERVERS: usize = 64;

/// The longest name, in characters.
pub const MAX_NAME: usize = 32;

/// The format this build reads and writes.
const FORMAT: u32 = 1;

/// The longest host name, in bytes (a DNS name's limit).
#[cfg(not(target_arch = "wasm32"))]
const MAX_HOST: usize = 253;

/// Where a server is, and the key it holds when its link names one.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerAddress {
    /// A name or an address (an IPv6 one without its brackets).
    pub host: String,
    /// The auth server's port.
    pub auth_port: u16,
    /// The game server's port.
    pub game_port: u16,
    /// The key its certificate must hold.
    pub key: Option<KeyPin>,
}

#[cfg(not(target_arch = "wasm32"))]
impl ServerAddress {
    /// Reads an address: `host`, `host:AUTH:GAME` or `[v6]:AUTH:GAME`, then
    /// optionally `#` and the key. The error is a sentence for the player.
    pub fn parse(text: &str) -> Result<Self, String> {
        let text = text.trim();
        let (place, key) = match text.split_once('#') {
            Some((place, key)) => {
                let key = key.trim().parse::<KeyPin>().map_err(|_| {
                    "The key after # is sha256: and 64 hexadecimal digits.".to_owned()
                })?;
                (place.trim(), Some(key))
            }
            None => (text, None),
        };
        if place.is_empty() {
            return Err("Give the server's address.".to_owned());
        }
        if place.parse::<Ipv6Addr>().is_ok() {
            return Err("Put an IPv6 address in brackets: [::1]:11002:13001.".to_owned());
        }
        let (host, ports) = if let Some(rest) = place.strip_prefix('[') {
            let (inside, after) = rest
                .split_once(']')
                .ok_or_else(|| "An IPv6 address ends with ].".to_owned())?;
            if inside.parse::<Ipv6Addr>().is_err() {
                return Err(format!("{inside} is not an IPv6 address."));
            }
            let ports = match after {
                "" => None,
                ports => Some(ports.strip_prefix(':').ok_or_else(|| {
                    "After the IPv6 address come :AUTH:GAME, or nothing.".to_owned()
                })?),
            };
            (inside.to_owned(), ports)
        } else {
            match place.split_once(':') {
                None => (place.to_owned(), None),
                Some((host, ports)) => {
                    if ports.matches(':').count() > 1 {
                        return Err(
                            "Put an IPv6 address in brackets: [::1]:11002:13001.".to_owned()
                        );
                    }
                    (host.to_owned(), Some(ports))
                }
            }
        };
        if !host.contains(':') {
            check_host(&host)?;
        }
        let (auth_port, game_port) = match ports {
            None => (AUTH_PORT, GAME_PORT),
            Some(ports) => {
                let (auth, game) = ports.split_once(':').ok_or_else(|| {
                    format!(
                        "Give both ports, host:AUTH:GAME, or the host alone for {AUTH_PORT} and {GAME_PORT}."
                    )
                })?;
                (port(auth)?, port(game)?)
            }
        };
        Ok(Self {
            host,
            auth_port,
            game_port,
            key,
        })
    }

    /// Where it is, without the key: the host alone with the usual ports,
    /// else `host:AUTH:GAME`.
    pub fn place(&self) -> String {
        let host = if self.host.contains(':') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        if (self.auth_port, self.game_port) == (AUTH_PORT, GAME_PORT) {
            host
        } else {
            format!("{host}:{}:{}", self.auth_port, self.game_port)
        }
    }

    /// Its link: the place, and `#` and the key when there is one.
    pub fn link(&self) -> String {
        match self.key {
            Some(key) => format!("{}#{key}", self.place()),
            None => self.place(),
        }
    }

    /// True if `other` is the same place: the host (case aside) and both
    /// ports.
    pub fn same_place(&self, other: &Self) -> bool {
        self.host.eq_ignore_ascii_case(&other.host)
            && self.auth_port == other.auth_port
            && self.game_port == other.game_port
    }

    /// True for a server on this machine, by its address.
    pub fn on_this_machine(&self) -> bool {
        self.host.eq_ignore_ascii_case("localhost")
            || self
                .host
                .parse::<std::net::IpAddr>()
                .is_ok_and(|address| address.is_loopback())
    }

    /// False: only a page serves a world of its own.
    pub fn is_local(&self) -> bool {
        false
    }

    /// The key its certificate must hold, if one is trusted.
    pub fn key(&self) -> Option<KeyPin> {
        self.key
    }

    /// Trusts `key` for it, or none.
    pub fn set_key(&mut self, key: Option<KeyPin>) {
        self.key = key;
    }

    /// How the client trusts it: its key when it has one, else the system's
    /// authorities.
    pub fn trust(&self) -> Trust {
        self.key.map_or(Trust::System, Trust::Pinned)
    }

    /// Where to connect, trusting it by `trust`.
    pub fn net_config(&self, trust: Trust) -> ServerNet {
        ServerNet::new(self.host.clone(), self.auth_port, self.game_port, trust)
    }
}

/// Where a server is, as a page reaches it: its WebSocket. It holds no
/// key, as a page cannot pin one: the browser checks the server's
/// certificate against its own authorities.
#[cfg(target_arch = "wasm32")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerAddress(WebAddress);

#[cfg(target_arch = "wasm32")]
impl ServerAddress {
    /// Reads an address: `wss://HOST[:PORT]`, or `ws://` to this machine.
    /// The error is a sentence for the player.
    pub fn parse(text: &str) -> Result<Self, String> {
        let text = text.trim();
        if text.is_empty() {
            return Err("Give the server's address.".to_owned());
        }
        WebAddress::parse(text)
            .map(Self)
            .map_err(|why| crate::screens::sentence(&why.to_string()))
    }

    /// A world the page serves itself under `name`, reached through `port`
    /// (`m2_net::web::WebAddress::local`). Only the page that serves it
    /// makes one: [`ServerAddress::parse`] never gives it.
    pub fn local(name: &str, port: LocalPort) -> Self {
        Self(WebAddress::local(name, port))
    }

    /// True for a server on this machine, by its address: a world the page
    /// serves itself, or a WebSocket without TLS, which is only for this
    /// machine.
    pub fn on_this_machine(&self) -> bool {
        self.is_local() || self.place().starts_with("ws://")
    }

    /// True for a world the page serves itself. It is never kept in the
    /// player's servers file.
    pub fn is_local(&self) -> bool {
        self.0.is_local()
    }

    /// Where it is: its WebSocket, or `local:NAME`.
    pub fn place(&self) -> String {
        self.0.to_string()
    }

    /// Its link: its place, as it holds no key.
    pub fn link(&self) -> String {
        self.place()
    }

    /// True if `other` is the same WebSocket.
    pub fn same_place(&self, other: &Self) -> bool {
        self.0 == other.0
    }

    /// None: a page trusts no key of its own.
    pub fn key(&self) -> Option<KeyPin> {
        None
    }

    /// Keeps no key: a page cannot pin one.
    pub fn set_key(&mut self, _key: Option<KeyPin>) {}

    /// How a page trusts it: by the browser's authorities.
    pub fn trust(&self) -> Trust {
        Trust::Browser
    }

    /// Where to connect.
    pub fn net_config(&self, _trust: Trust) -> ServerNet {
        ServerNet::new(self.0.clone())
    }
}

impl fmt::Display for ServerAddress {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.place())
    }
}

/// A host name or an IPv4 address: letters, digits, `-` and `.`.
#[cfg(not(target_arch = "wasm32"))]
fn check_host(host: &str) -> Result<(), String> {
    let fine = !host.is_empty()
        && host.len() <= MAX_HOST
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
        && !host.starts_with(['-', '.']);
    if fine {
        Ok(())
    } else {
        Err(format!(
            "{} is not a host name or an address.",
            crate::interface::printable(host)
        ))
    }
}

/// A port, 1 to 65535.
#[cfg(not(target_arch = "wasm32"))]
fn port(text: &str) -> Result<u16, String> {
    match text.trim().parse::<u16>() {
        Ok(port) if port > 0 => Ok(port),
        _ => Err(format!(
            "{} is not a port: a port is 1 to 65535.",
            crate::interface::printable(text)
        )),
    }
}

/// A server's name as the player gives it: 1 to 32 characters, no control
/// characters, spaces at its ends left out. The error is a sentence.
pub fn check_name(text: &str) -> Result<String, String> {
    let name = text.trim();
    if name.is_empty() {
        return Err("Give the server a name.".to_owned());
    }
    if name.chars().count() > MAX_NAME {
        return Err(format!("A name has at most {MAX_NAME} characters."));
    }
    if name.chars().any(char::is_control) {
        return Err("A name is text on one line.".to_owned());
    }
    Ok(name.to_owned())
}

/// A server the player added.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedServer {
    /// What the player calls it.
    pub name: String,
    /// Where it is, and its key once trusted.
    pub address: ServerAddress,
}

/// The player's servers, as their file keeps them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServersFile {
    /// The place ([`ServerAddress::place`]) of the server joined last.
    pub last: Option<String>,
    /// The servers, in the player's order.
    pub servers: Vec<SavedServer>,
}

/// The file as written. Keys a later version writes are left alone.
#[derive(Serialize, Deserialize)]
struct FileText {
    format: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    last: Option<String>,
    #[serde(default, rename = "server")]
    servers: Vec<EntryText>,
}

#[derive(Serialize, Deserialize)]
struct EntryText {
    name: String,
    address: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    key: Option<String>,
}

impl ServersFile {
    /// The servers in `file`: none when there are none, and, with a note,
    /// when they can't be read. A server that doesn't read is left out,
    /// with a note.
    pub fn load(file: &dyn PlayerFile) -> Self {
        match file
            .read()
            .and_then(|text| text.map(|t| Self::parse(&t)).transpose())
        {
            Ok(Some((servers, notes))) => {
                for note in notes {
                    say!("note: {file}: {note}");
                }
                servers
            }
            Ok(None) => Self::default(),
            Err(error) => {
                say!("note: {file}: {error:#}; the servers list starts empty");
                Self::default()
            }
        }
    }

    /// The servers from a file's text, and a note for each one left out.
    pub fn parse(text: &str) -> Result<(Self, Vec<String>)> {
        let file: FileText = toml::from_str(text)?;
        if file.format != FORMAT {
            bail!(
                "format {} is not one this build reads (it reads {FORMAT})",
                file.format
            );
        }
        let mut notes = Vec::new();
        let mut servers: Vec<SavedServer> = Vec::new();
        for (at, entry) in file.servers.into_iter().enumerate() {
            let number = at + 1;
            if servers.len() == MAX_SERVERS {
                notes.push(format!(
                    "server {number} and after left out: at most {MAX_SERVERS}"
                ));
                break;
            }
            let read = || -> Result<SavedServer, String> {
                let name = check_name(&entry.name)?;
                let mut address = ServerAddress::parse(&entry.address)?;
                if let Some(key) = &entry.key {
                    address
                        .set_key(Some(key.parse().map_err(|_| {
                            "Its key is not sha256: and 64 digits.".to_owned()
                        })?));
                }
                Ok(SavedServer { name, address })
            };
            match read() {
                Ok(server)
                    if servers
                        .iter()
                        .any(|s| s.address.same_place(&server.address)) =>
                {
                    notes.push(format!(
                        "server {number} left out: its place is listed already"
                    ));
                }
                Ok(server) => servers.push(server),
                Err(why) => notes.push(format!("server {number} left out: {why}")),
            }
        }
        Ok((
            Self {
                last: file.last,
                servers,
            },
            notes,
        ))
    }

    /// The file's text.
    pub fn to_text(&self) -> String {
        let file = FileText {
            format: FORMAT,
            last: self.last.clone(),
            servers: self
                .servers
                .iter()
                .map(|server| EntryText {
                    name: server.name.clone(),
                    address: server.address.place(),
                    key: server.address.key().map(|key| key.to_string()),
                })
                .collect(),
        };
        toml::to_string(&file).unwrap_or_default()
    }

    /// Keeps the servers in `file`.
    pub fn write(&self, file: &dyn PlayerFile) -> Result<()> {
        file.write(&self.to_text())
    }
}

/// Where the player's servers file is: `--servers`, else beside the
/// player's settings file; none without either (the list lasts for the
/// session).
pub fn file_path(servers: Option<&Path>, settings: Option<&Path>) -> Option<PathBuf> {
    servers
        .map(Path::to_path_buf)
        .or_else(|| settings.map(|path| path.with_file_name(FILE_NAME)))
}

/// What a server said about itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    /// The minor version of the protocol it speaks.
    pub protocol: u16,
    /// Its name and version (`openm2-server 0.17.0`).
    pub name: String,
    /// How to sign in on it.
    pub providers: Vec<SignInProvider>,
    /// Whether it takes a device's own key.
    pub key_sign_in: bool,
}

/// Why asking a server failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AskError {
    /// The session stopped: the server refused it, or a connection failed.
    Session(SessionError),
    /// The session ended without saying how to sign in.
    Silent,
    /// The connection could not be set up, in words.
    Net(String),
}

impl AskError {
    /// True if the server speaks another version of the protocol.
    pub fn other_version(&self) -> bool {
        matches!(
            self,
            Self::Session(SessionError::Refused {
                refusal: Refusal::Version { .. },
                ..
            })
        )
    }
}

impl fmt::Display for AskError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Session(error) => write!(f, "{error}"),
            Self::Silent => f.write_str("the server did not say how to sign in"),
            Self::Net(words) => f.write_str(words),
        }
    }
}

/// The session that asks a server about itself, without signing in: the
/// one the login screen runs for the providers (TLS, `Hello`, `Welcome`,
/// then the providers).
pub(crate) fn asking() -> Session {
    Session::new(SessionConfig::sign_in_options())
}

/// Keeps what the session of [`asking`] hears, for its [`Answer`] once it
/// ends.
#[derive(Debug, Default)]
pub(crate) struct Answers {
    welcome: Option<(u16, String)>,
    /// When the server's Welcome came.
    welcomed_at: Option<Instant>,
    providers: Vec<SignInProvider>,
    key: bool,
    stage: Option<Stage>,
    error: Option<SessionError>,
}

impl Answers {
    /// What the server said, once the session has ended: an answer only
    /// when it logged out.
    pub(crate) fn answer(&self) -> Result<Answer, AskError> {
        if self.stage != Some(Stage::LoggedOut) {
            return Err(self
                .error
                .clone()
                .map_or(AskError::Silent, AskError::Session));
        }
        let (protocol, name) = self.welcome.clone().unwrap_or_default();
        Ok(Answer {
            protocol,
            name,
            providers: self.providers.clone(),
            key_sign_in: self.key,
        })
    }

    /// When the server's Welcome came, if it did: a page's pings time it.
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub(crate) fn welcomed_at(&self) -> Option<Instant> {
        self.welcomed_at
    }
}

impl Controller for Answers {
    fn on_event(&mut self, _now: Millis, event: &Event) -> Vec<Command> {
        match event {
            Event::Welcomed {
                server: ServerKind::Auth,
                protocol,
                name,
            } => {
                self.welcome = Some((*protocol, name.clone()));
                self.welcomed_at = Some(Instant::now());
            }
            Event::SignInOptions(offer) => {
                self.providers.clone_from(&offer.providers);
                self.key = offer.key;
            }
            _ => {}
        }
        Vec::new()
    }

    fn on_tick(&mut self, _now: Millis) -> Vec<Command> {
        Vec::new()
    }

    fn on_update(&mut self, _now: Millis, session: &Session) {
        self.stage = Some(session.stage());
        self.error = session.error().cloned();
    }
}

/// Asks the auth server at `net` about itself, without signing in
/// ([`asking`]), and waits for its answer.
#[cfg(not(target_arch = "wasm32"))]
pub fn ask(net: &ServerNet) -> Result<Answer, AskError> {
    let mut session = asking();
    let mut answers = Answers::default();
    let ran = m2_net::run(&mut session, net, &mut answers, None);
    answers.on_update(Millis(0), &session);
    match ran {
        Ok(_) => answers.answer(),
        Err(error) => Err(AskError::Net(format!("{error:#}"))),
    }
}

/// How a server in the list answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reach {
    /// It answered, in this long, with its name and version.
    Answered {
        /// The TCP connection and TLS handshake, in milliseconds; in a
        /// page, the WebSocket opened and the server's Welcome.
        millis: u64,
        /// Its name and version.
        name: String,
    },
    /// Its certificate is self-signed and the client holds no key for it:
    /// joining asks.
    NewKey,
    /// It holds another key than the one trusted.
    KeyChanged,
    /// It speaks another version of the protocol.
    OtherVersion,
    /// It didn't answer, or not as openm2 does.
    NoAnswer,
}

impl Reach {
    /// The list's words for it.
    pub fn text(&self) -> String {
        match self {
            Self::Answered { millis, name } => {
                let name = crate::interface::printable(name);
                if name.is_empty() {
                    format!("{millis} ms")
                } else {
                    format!("{millis} ms · {name}")
                }
            }
            Self::NewKey => "new key: Join to check it".to_owned(),
            Self::KeyChanged => "its key changed".to_owned(),
            Self::OtherVersion => "another version".to_owned(),
            Self::NoAnswer => "no answer".to_owned(),
        }
    }

    /// How a server answered that was reached in `millis`, by what asking
    /// it got.
    pub(crate) fn of(asked: Result<Answer, AskError>, millis: u64) -> Self {
        match asked {
            Ok(answer) => Self::Answered {
                millis,
                name: answer.name,
            },
            Err(error) if error.other_version() => Self::OtherVersion,
            Err(_) => Self::NoAnswer,
        }
    }
}

/// Reaches a server for the list, trusting it by `trust`: a TLS handshake
/// with the auth server (timed), then [`ask`] for its name and version.
#[cfg(not(target_arch = "wasm32"))]
pub fn ping(address: &ServerAddress, trust: Trust) -> Reach {
    let mut net = address.net_config(trust);
    net.connect_timeout = Duration::from_secs(5);
    let started = Instant::now();
    match m2_net::probe(&net, ServerKind::Auth) {
        Ok(_) => {}
        Err(ProbeError::Untrusted(_)) => return Reach::NewKey,
        Err(ProbeError::OtherKey(_)) => return Reach::KeyChanged,
        Err(ProbeError::Failed(_)) => return Reach::NoAnswer,
    }
    let millis = started.elapsed().as_millis() as u64;
    Reach::of(ask(&net), millis)
}

/// What joining a server found before signing in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Check {
    /// It is the server meant: join, trusting it so.
    Trusted(Trust),
    /// Its certificate is self-signed and no key is held for it: this is
    /// its key, for the player to trust or not.
    Ask(KeyPin),
    /// It holds another key than the one trusted, in words.
    KeyChanged(String),
    /// It can't be reached, in words.
    Failed(String),
}

/// Checks a server before joining: a TLS handshake with its auth server,
/// trusting its key if it has one, else the system's authorities. With
/// `may_ask`, a self-signed certificate's key is read for the player to
/// trust; without it (the game's own server), it is a failure.
#[cfg(not(target_arch = "wasm32"))]
pub fn check(address: &ServerAddress, may_ask: bool) -> Check {
    let trust = address.trust();
    let net = address.net_config(trust);
    match m2_net::probe(&net, ServerKind::Auth) {
        Ok(_) => Check::Trusted(trust),
        Err(ProbeError::Untrusted(_)) if may_ask => {
            match m2_net::server_key(&net, ServerKind::Auth) {
                Ok(pin) => Check::Ask(pin),
                Err(why) => Check::Failed(why),
            }
        }
        Err(ProbeError::OtherKey(why)) => Check::KeyChanged(why),
        Err(error) => Check::Failed(error.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player_file::{DiskFile, MAX_SIZE};

    const PIN: &str = "sha256:5e1f0a2b3c4d5e6f708192a3b4c5d6e7f8091a2b3c4d5e6f708192a3b4c5d6e7";

    fn address(text: &str) -> ServerAddress {
        ServerAddress::parse(text).unwrap()
    }

    #[test]
    fn a_server_of_this_machine_is_told_by_its_address() {
        for here in ["127.0.0.1", "127.0.0.9:1:2", "[::1]:1:2", "LocalHost"] {
            assert!(address(here).on_this_machine(), "{here}");
        }
        for there in [
            "play.example.net",
            "localhost.example.net",
            "10.0.0.1",
            "[::2]:1:2",
        ] {
            assert!(!address(there).on_this_machine(), "{there}");
        }
    }

    #[test]
    fn addresses_read_with_their_ports_and_key() {
        let plain = address(" play.example.net ");
        assert_eq!(plain.host, "play.example.net");
        assert_eq!((plain.auth_port, plain.game_port), (AUTH_PORT, GAME_PORT));
        assert_eq!(plain.key, None);
        assert_eq!(plain.place(), "play.example.net");
        assert_eq!(plain.trust(), Trust::System);

        let ports = address("127.0.0.1:11102:13101");
        assert_eq!(ports.host, "127.0.0.1");
        assert_eq!((ports.auth_port, ports.game_port), (11102, 13101));
        assert_eq!(ports.place(), "127.0.0.1:11102:13101");

        let v6 = address("[::1]:11102:13101");
        assert_eq!(v6.host, "::1");
        assert_eq!(v6.place(), "[::1]:11102:13101");
        assert_eq!(address("[::1]").place(), "[::1]");

        let link = address(&format!("eu.example.org:21002:23001 # {PIN}"));
        assert_eq!(link.key, Some(PIN.parse().unwrap()));
        assert_eq!(link.place(), "eu.example.org:21002:23001");
        assert_eq!(link.link(), format!("eu.example.org:21002:23001#{PIN}"));
        assert_eq!(link.trust(), Trust::Pinned(PIN.parse().unwrap()));
        assert_eq!(address(&link.link()), link);
        // The default ports are left out of the place, written or not.
        assert_eq!(address("a.example:11002:13001").place(), "a.example");
        assert!(address("A.Example").same_place(&address("a.example:11002:13001")));
        assert!(!ports.same_place(&address("127.0.0.1")));
    }

    #[test]
    fn mistaken_addresses_say_what_is_wrong() {
        for (text, says) in [
            ("", "Give the server's address"),
            ("  #sha256:00", "key after #"),
            ("host:11002", "both ports"),
            ("host:0:13001", "not a port"),
            ("host:11002:70000", "not a port"),
            ("host:a:b", "not a port"),
            ("::1", "IPv6 address in brackets"),
            ("[::1", "ends with ]"),
            ("[nope]:1:2", "not an IPv6 address"),
            ("[::1]11002", "After the IPv6 address"),
            ("bad host", "not a host name"),
            ("-bad", "not a host name"),
            ("host/path", "not a host name"),
            (&format!("host#{}", &PIN[..20]), "key after #"),
        ] {
            let error = ServerAddress::parse(text).unwrap_err();
            assert!(error.contains(says), "{text:?}: {error}");
            assert!(error.ends_with('.'), "{error}");
        }
        assert!(ServerAddress::parse(&"a".repeat(MAX_HOST + 1)).is_err());
    }

    #[test]
    fn names_are_one_short_line() {
        assert_eq!(check_name("  My server "), Ok("My server".to_owned()));
        assert_eq!(
            check_name(&"é".repeat(MAX_NAME)).map(|n| n.chars().count()),
            Ok(MAX_NAME)
        );
        assert!(check_name(&"a".repeat(MAX_NAME + 1)).is_err());
        assert!(check_name("   ").is_err());
        assert!(check_name("two\nlines").is_err());
    }

    #[test]
    fn the_file_is_read_and_written_back() {
        let text = format!(
            "format = 1\nlast = \"127.0.0.1:11102:13101\"\n\
             [[server]]\nname = \"Local\"\naddress = \"127.0.0.1:11102:13101\"\nkey = \"{PIN}\"\n\
             [[server]]\nname = \"Friend's\"\naddress = \"eu.example.org\"\n"
        );
        let (file, notes) = ServersFile::parse(&text).unwrap();
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(file.last.as_deref(), Some("127.0.0.1:11102:13101"));
        assert_eq!(file.servers.len(), 2);
        assert_eq!(file.servers[0].name, "Local");
        assert_eq!(file.servers[0].address.key, Some(PIN.parse().unwrap()));
        assert_eq!(file.servers[1].address.place(), "eu.example.org");
        let (again, _) = ServersFile::parse(&file.to_text()).unwrap();
        assert_eq!(again, file);
        // An empty list is a file of its own.
        assert_eq!(
            ServersFile::parse(&ServersFile::default().to_text())
                .unwrap()
                .0,
            ServersFile::default()
        );
    }

    #[test]
    fn a_bad_server_is_left_out_with_a_note() {
        let text = "format = 1\nlater = true\n\
             [[server]]\nname = \"\"\naddress = \"a.example\"\n\
             [[server]]\nname = \"B\"\naddress = \"b example\"\n\
             [[server]]\nname = \"C\"\naddress = \"c.example\"\nkey = \"sha256:00\"\n\
             [[server]]\nname = \"D\"\naddress = \"d.example\"\n\
             [[server]]\nname = \"D again\"\naddress = \"D.example:11002:13001\"\n";
        let (file, notes) = ServersFile::parse(text).unwrap();
        assert_eq!(file.servers.len(), 1);
        assert_eq!(file.servers[0].name, "D");
        assert_eq!(notes.len(), 4, "{notes:?}");
        assert!(notes[0].starts_with("server 1 left out"), "{notes:?}");
        assert!(notes[3].contains("listed already"), "{notes:?}");
        assert!(ServersFile::parse("format = 2\n").is_err());
        assert!(ServersFile::parse("[[server]]\n").is_err());
    }

    #[test]
    fn at_most_64_servers_are_kept() {
        let mut text = "format = 1\n".to_owned();
        for n in 0..MAX_SERVERS + 2 {
            text.push_str(&format!(
                "[[server]]\nname = \"S{n}\"\naddress = \"s{n}.example\"\n"
            ));
        }
        let (file, notes) = ServersFile::parse(&text).unwrap();
        assert_eq!(file.servers.len(), MAX_SERVERS);
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(notes[0].contains("at most 64"), "{notes:?}");
    }

    #[test]
    fn the_file_is_beside_the_settings_and_never_stops_the_game() {
        let dir = std::env::temp_dir().join(format!("openm2-servers-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let settings = dir.join("settings.toml");
        let path = file_path(None, Some(&settings)).unwrap();
        assert_eq!(path, dir.join(FILE_NAME));
        assert_eq!(
            file_path(Some(Path::new("x.toml")), Some(&settings)),
            Some(PathBuf::from("x.toml"))
        );
        assert_eq!(file_path(None, None), None);
        let on_disk = DiskFile(path.clone());
        // Missing, damaged or too large: an empty list.
        assert_eq!(ServersFile::load(&on_disk), ServersFile::default());
        std::fs::write(&path, "not toml [").unwrap();
        assert_eq!(ServersFile::load(&on_disk), ServersFile::default());
        std::fs::write(&path, "#".repeat(MAX_SIZE as usize + 1)).unwrap();
        assert_eq!(ServersFile::load(&on_disk), ServersFile::default());
        // Written into a folder it makes, and read back.
        let deeper = DiskFile(dir.join("new").join(FILE_NAME));
        let file = ServersFile {
            last: Some("a.example".to_owned()),
            servers: vec![SavedServer {
                name: "A".to_owned(),
                address: address("a.example"),
            }],
        };
        file.write(&deeper).unwrap();
        assert_eq!(ServersFile::load(&deeper), file);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Against openm2's own server in this process, with its self-signed
    /// certificate: a first join asks about its key (never for the game's
    /// own server), the key trusted joins and pings, another key is refused.
    #[test]
    fn joining_our_own_server_asks_for_its_key_then_trusts_it() {
        use std::net::{IpAddr, Ipv4Addr};

        let runtime = m2_server::runtime().unwrap();
        let running = runtime
            .block_on(m2_server::start(
                m2_server::ServerConfig {
                    listen: IpAddr::V4(Ipv4Addr::LOCALHOST),
                    auth_port: 0,
                    game_port: 0,
                    ..m2_server::ServerConfig::default()
                },
                m2_server::store::Store::memory(),
            ))
            .unwrap();
        let key = running.server_key();
        let new = ServerAddress {
            host: "127.0.0.1".to_owned(),
            auth_port: running.auth_port(),
            game_port: running.game_port(),
            key: None,
        };
        assert_eq!(check(&new, true), Check::Ask(key));
        assert!(matches!(check(&new, false), Check::Failed(_)));
        assert_eq!(ping(&new, new.trust()), Reach::NewKey);

        let trusted = ServerAddress {
            key: Some(key),
            ..new.clone()
        };
        assert_eq!(check(&trusted, true), Check::Trusted(Trust::Pinned(key)));
        match ping(&trusted, trusted.trust()) {
            Reach::Answered { name, .. } => {
                assert!(name.starts_with("openm2-server "), "{name}");
            }
            other => panic!("{other:?}"),
        }
        let answer = ask(&trusted.net_config(trusted.trust())).unwrap();
        assert!(answer.providers.is_empty(), "{answer:?}");

        let other = ServerAddress {
            key: Some(PIN.parse().unwrap()),
            ..new.clone()
        };
        assert!(matches!(check(&other, true), Check::KeyChanged(_)));
        assert_eq!(ping(&other, other.trust()), Reach::KeyChanged);

        // The window asks the same without waiting (`net.rs`), and looks
        // each frame for what came.
        let until = |what: &str, poll: &mut dyn FnMut() -> bool| {
            let started = Instant::now();
            while !poll() {
                assert!(started.elapsed() < Duration::from_secs(10), "{what}");
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        let mut pings = crate::net::Pings::start(vec![(0, trusted.clone()), (1, new.clone())]);
        let mut reached = Vec::new();
        until("the pings", &mut || {
            reached.extend(pings.poll());
            reached.len() == 2
        });
        reached.sort_by_key(|(at, _)| *at);
        assert!(
            matches!(
                &reached[..],
                [(0, Reach::Answered { .. }), (1, Reach::NewKey)]
            ),
            "{reached:?}"
        );
        let mut checking = crate::net::Checking::start(1, new.clone(), true).unwrap();
        let mut checked = None;
        until("the check", &mut || {
            checked = checking.poll();
            checked.is_some()
        });
        assert_eq!(checked, Some((1, Check::Ask(key))));
        let mut asking = crate::net::Asking::start(&trusted.net_config(trusted.trust()));
        let mut asked = None;
        until("the providers", &mut || {
            asked = asking.poll();
            asked.is_some()
        });
        assert_eq!(asked, Some(Ok(Vec::new())));

        let gone = ServerAddress {
            auth_port: 1,
            ..trusted
        };
        assert!(matches!(check(&gone, true), Check::Failed(_)));
        assert_eq!(ping(&gone, gone.trust()), Reach::NoAnswer);
        runtime.block_on(running.stop());
    }

    #[test]
    fn reaches_read_as_the_list_shows_them() {
        let answered = Reach::Answered {
            millis: 42,
            name: "openm2-server 0.17.0".to_owned(),
        };
        assert_eq!(answered.text(), "42 ms · openm2-server 0.17.0");
        assert_eq!(Reach::OtherVersion.text(), "another version");
        assert!(Reach::NewKey.text().contains("Join"));
    }
}
