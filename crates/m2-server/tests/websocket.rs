//! The WebSocket listener, for clients in a browser (`docs/server.md`,
//! "WebSocket"): a player signing in and logging in through it, as a page
//! would, without TLS on the loopback address and with TLS; and what it
//! refuses: other paths, pages and subprotocols, text, frames and messages
//! over the limits, too many messages, a device's key, an upgrade that
//! never comes, and no TLS off the loopback address. Behind proxies: the
//! limits by the address they forward, an upgrade refused when they
//! forward none, other clients closed, and the header not read when no
//! proxies are named.

mod support;

use std::io::Read as _;
use std::net::{IpAddr, Ipv4Addr, TcpStream as StdTcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::{SinkExt as _, StreamExt as _};
use m2_core::SignInProvider;
use m2_net::{Trust, authorize};
use m2_protocol::profile::openm2::{
    ClientMessage, Hello, KeyLogin, MAX_CLIENT_FRAME, MAX_SERVER_FRAME, PROTOCOL, Pong,
    ProviderLogin, ServerMessage, StartSignIn, TicketLogin,
};
use m2_protocol::tls::KeyPin;
use m2_protocol::websocket::{self, AUTH_PATH, GAME_PATH, MAX_MESSAGE};
use m2_protocol::{Deframer, wire};
use m2_server::tls::Identity;
use m2_server::{ServerConfig, StartError, WebSocketConfig, WebSocketError, WebSocketTls};
use rustls::pki_types::ServerName;
use secrecy::ExposeSecret as _;
use support::Harness;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::client::IntoClientRequest as _;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use tokio_tungstenite::tungstenite::{self, Message as WsMessage};

/// The page the server lets in.
const PAGE: &str = "https://play.example.org";
/// How long a test waits for the server.
const PATIENCE: Duration = Duration::from_secs(5);

/// A server with a WebSocket listener on `tls`, letting in [`PAGE`], and
/// the fake provider.
fn server(tls: WebSocketTls) -> Harness {
    server_with(tls, |config| config)
}

fn server_with(tls: WebSocketTls, change: impl FnOnce(ServerConfig) -> ServerConfig) -> Harness {
    let mut harness = Harness::new();
    let store = harness.memory();
    let config = ServerConfig {
        providers: harness.providers(),
        websocket: Some(WebSocketConfig {
            port: 0,
            origins: vec![PAGE.to_owned()],
            tls,
            proxies: Vec::new(),
        }),
        ..Harness::config()
    };
    harness.start_config(store, change(config));
    harness
}

trait Io: AsyncRead + AsyncWrite + Unpin + Send {}

impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}

/// What a page asks for when it connects.
struct Ask<'a> {
    path: &'a str,
    origin: Option<&'a str>,
    protocol: Option<&'a str>,
    /// TLS, pinning this key; none for plain.
    pin: Option<KeyPin>,
    /// The lines of X-Forwarded-For it sends, as a proxy would.
    forwarded: &'a [&'a str],
}

impl Ask<'_> {
    /// As the game's page asks: from [`PAGE`], speaking `openm2.1`.
    fn page(path: &str, pin: Option<KeyPin>) -> Ask<'_> {
        Ask {
            path,
            origin: Some(PAGE),
            protocol: Some(websocket::PROTOCOL),
            pin,
            forwarded: &[],
        }
    }
}

/// A page's WebSocket to the server.
struct Page {
    socket: WebSocketStream<Box<dyn Io>>,
    deframer: Deframer,
}

impl Page {
    async fn open(harness: &Harness, ask: Ask<'_>) -> Result<Page, tungstenite::Error> {
        let port = harness.running().websocket_port().unwrap();
        let tcp = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let (io, scheme): (Box<dyn Io>, _) = match ask.pin {
            Some(pin) => {
                let mut config = (*m2_net::tls::client_config(Trust::Pinned(pin)).unwrap()).clone();
                config.alpn_protocols = vec![b"http/1.1".to_vec()];
                let name = ServerName::try_from("127.0.0.1").unwrap();
                let tls = TlsConnector::from(Arc::new(config))
                    .connect(name, tcp)
                    .await
                    .map_err(tungstenite::Error::Io)?;
                (Box::new(tls), "wss")
            }
            None => (Box::new(tcp), "ws"),
        };
        let mut request = format!("{scheme}://127.0.0.1:{port}{}", ask.path)
            .into_client_request()
            .unwrap();
        let headers = request.headers_mut();
        if let Some(origin) = ask.origin {
            headers.insert("origin", HeaderValue::from_str(origin).unwrap());
        }
        if let Some(protocol) = ask.protocol {
            headers.insert(
                "sec-websocket-protocol",
                HeaderValue::from_str(protocol).unwrap(),
            );
        }
        for line in ask.forwarded {
            headers.append("x-forwarded-for", HeaderValue::from_str(line).unwrap());
        }
        let (socket, response) = tokio_tungstenite::client_async(request, io).await?;
        assert_eq!(
            response.headers().get("sec-websocket-protocol").unwrap(),
            websocket::PROTOCOL
        );
        Ok(Page {
            socket,
            deframer: Deframer::new(MAX_SERVER_FRAME),
        })
    }

    async fn send(&mut self, message: ClientMessage) {
        let frame = wire::frame(&message.to_bytes().unwrap(), MAX_CLIENT_FRAME).unwrap();
        self.socket
            .send(WsMessage::Binary(frame.into()))
            .await
            .unwrap();
    }

    /// The server's next message; its pings are answered and skipped.
    async fn receive(&mut self) -> ServerMessage {
        loop {
            if let Some(frame) = self.deframer.next_frame().unwrap() {
                match ServerMessage::decode(&frame).unwrap() {
                    ServerMessage::Ping(_) => self.send(ClientMessage::Pong(Pong)).await,
                    message => return message,
                }
                continue;
            }
            match tokio::time::timeout(PATIENCE, self.socket.next()).await {
                Ok(Some(Ok(WsMessage::Binary(bytes)))) => self.deframer.push(&bytes),
                Ok(Some(Ok(WsMessage::Ping(_) | WsMessage::Pong(_)))) => {}
                other => panic!("no message from the server: {other:?}"),
            }
        }
    }

    /// Hello, and the server's Welcome.
    async fn hello(&mut self) {
        self.send(ClientMessage::Hello(Hello {
            protocol: PROTOCOL,
            build: "websocket test".to_owned(),
        }))
        .await;
        let welcome = self.receive().await;
        assert!(matches!(welcome, ServerMessage::Welcome(_)), "{welcome:?}");
    }

    /// True once the server closes the WebSocket, false if it is still open
    /// after [`PATIENCE`].
    async fn closed(&mut self) -> bool {
        loop {
            match tokio::time::timeout(PATIENCE, self.socket.next()).await {
                Err(_) => return false,
                Ok(None | Some(Err(_)) | Some(Ok(WsMessage::Close(_)))) => return true,
                Ok(Some(Ok(_))) => {}
            }
        }
    }
}

/// The page's sign-in at the fake provider, as its window would go:
/// the authorization request with the page's own `signin.html` as the
/// redirect, and the code the provider sends back there. Returns the
/// ProviderLogin to send.
async fn page_sign_in(provider: &SignInProvider, nonce: &str, subject: &str) -> ProviderLogin {
    let redirect = format!("{PAGE}{}", websocket::SIGN_IN_PATH);
    let verifier = authorize::encode(&[7; authorize::VERIFIER_BYTES]);
    let state = authorize::encode(&[9; authorize::STATE_BYTES]);
    let challenge = authorize::encode(
        aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, verifier.as_bytes()).as_ref(),
    );
    let endpoint = authorize::endpoint(provider, true).unwrap();
    let url = authorize::Request {
        provider,
        nonce,
        redirect: &redirect,
        state: &state,
        challenge: &challenge,
        prompt: None,
    }
    .url(endpoint);
    let player = subject.to_owned();
    let back = tokio::task::spawn_blocking(move || support::issuer::redirect_as(&url, &player))
        .await
        .unwrap()
        .unwrap();
    let (to, query) = back.split_once('?').unwrap();
    assert_eq!(
        to, redirect,
        "the provider sends the window back to the page"
    );
    let Some(authorize::Answer::Code(code)) = authorize::answer(query, &state) else {
        panic!("no code in {back}");
    };
    ProviderLogin {
        provider: provider.id.clone(),
        code: code.expose_secret().to_owned(),
        verifier,
        redirect,
    }
}

/// Signs `subject` in with the fake provider on `/auth`, as a page does,
/// then logs in with the ticket on `/game`: the character list comes back.
async fn sign_in_and_log_in(harness: &Harness, subject: &str, pin: Option<KeyPin>) {
    let mut auth = Page::open(harness, Ask::page(AUTH_PATH, pin))
        .await
        .unwrap();
    auth.hello().await;
    auth.send(ClientMessage::StartSignIn(StartSignIn)).await;
    let ServerMessage::SignInOptions(options) = auth.receive().await else {
        panic!("no sign-in options");
    };
    let provider = SignInProvider::from(options.providers[0].clone());
    let login = page_sign_in(&provider, &options.nonce, subject).await;
    auth.send(ClientMessage::ProviderLogin(login)).await;
    let ServerMessage::SignedIn(signed_in) = auth.receive().await else {
        panic!("not signed in");
    };
    auth.socket.close(None).await.unwrap();

    let mut game = Page::open(harness, Ask::page(GAME_PATH, pin))
        .await
        .unwrap();
    game.hello().await;
    game.send(ClientMessage::TicketLogin(TicketLogin {
        username: signed_in.account,
        ticket: signed_in.ticket,
    }))
    .await;
    loop {
        match game.receive().await {
            ServerMessage::CharacterList(list) => {
                assert!(list.characters.is_empty());
                break;
            }
            ServerMessage::LoginRefused(refused) => panic!("refused: {refused:?}"),
            _ => {}
        }
    }
}

#[test]
fn a_player_signs_in_and_logs_in_through_the_websocket() {
    let harness = server(WebSocketTls::Plain);
    harness
        .runtime
        .block_on(sign_in_and_log_in(&harness, "page-player", None));
}

#[test]
fn the_websocket_has_tls_with_a_certificate_of_its_own() {
    let own = Identity::self_signed().unwrap();
    let pin = own.pin();
    let harness = server(WebSocketTls::Own(own));
    assert_ne!(pin, harness.running().server_key());
    harness.runtime.block_on(async {
        sign_in_and_log_in(&harness, "tls-player", Some(pin)).await;
        // Not the server's key: that stays on the two ports.
        let server_key = harness.running().server_key();
        let Err(tungstenite::Error::Io(_)) =
            Page::open(&harness, Ask::page(AUTH_PATH, Some(server_key))).await
        else {
            panic!("the WebSocket showed the server's key");
        };
    });
}

#[test]
fn the_websocket_has_the_servers_certificate_by_default() {
    let harness = server(WebSocketTls::Server);
    harness.runtime.block_on(async {
        let pin = harness.running().server_key();
        let mut page = Page::open(&harness, Ask::page(AUTH_PATH, Some(pin)))
            .await
            .unwrap();
        page.hello().await;
    });
}

#[test]
fn upgrades_are_refused_for_other_paths_pages_and_subprotocols() {
    let harness = server(WebSocketTls::Plain);
    let asks = [
        ("no subprotocol", AUTH_PATH, Some(PAGE), None, 400),
        (
            "another version",
            AUTH_PATH,
            Some(PAGE),
            Some("openm2.2"),
            400,
        ),
        (
            "the ALPN name",
            AUTH_PATH,
            Some(PAGE),
            Some("openm2/1"),
            400,
        ),
        ("no origin", AUTH_PATH, None, Some(websocket::PROTOCOL), 403),
        (
            "another page",
            GAME_PATH,
            Some("https://other.example.org"),
            Some(websocket::PROTOCOL),
            403,
        ),
        (
            "the page with a slash",
            GAME_PATH,
            Some("https://play.example.org/"),
            Some(websocket::PROTOCOL),
            403,
        ),
        ("the root", "/", Some(PAGE), Some(websocket::PROTOCOL), 404),
        (
            "another path",
            "/chat",
            Some(PAGE),
            Some(websocket::PROTOCOL),
            404,
        ),
        (
            "a query",
            "/auth?x=1",
            Some(PAGE),
            Some(websocket::PROTOCOL),
            404,
        ),
    ];
    harness.runtime.block_on(async {
        for (what, path, origin, protocol, status) in asks {
            let ask = Ask {
                path,
                origin,
                protocol,
                pin: None,
                forwarded: &[],
            };
            match Page::open(&harness, ask).await {
                Err(tungstenite::Error::Http(response)) => {
                    assert_eq!(response.status().as_u16(), status, "{what}");
                }
                Err(error) => panic!("{what}: {error}"),
                Ok(_) => panic!("{what}: upgraded"),
            }
        }
        // Several subprotocols, ours among them, are fine.
        let ask = Ask {
            protocol: Some("chat, openm2.1"),
            ..Ask::page(AUTH_PATH, None)
        };
        Page::open(&harness, ask).await.unwrap().hello().await;
    });
}

#[test]
fn text_closes_the_connection() {
    let harness = server(WebSocketTls::Plain);
    harness.runtime.block_on(async {
        let mut page = Page::open(&harness, Ask::page(AUTH_PATH, None))
            .await
            .unwrap();
        page.hello().await;
        page.socket.send(WsMessage::text("hello")).await.unwrap();
        assert!(page.closed().await);
    });
}

#[test]
fn a_frame_over_the_limit_closes_the_connection() {
    let harness = server(WebSocketTls::Plain);
    harness.runtime.block_on(async {
        let mut page = Page::open(&harness, Ask::page(AUTH_PATH, None))
            .await
            .unwrap();
        page.hello().await;
        // A frame's length one past the client's limit, as a varint.
        let mut length = Vec::new();
        let mut rest = MAX_CLIENT_FRAME + 1;
        while rest >= 0x80 {
            length.push((rest as u8 & 0x7f) | 0x80);
            rest >>= 7;
        }
        length.push(rest as u8);
        page.socket
            .send(WsMessage::Binary(length.into()))
            .await
            .unwrap();
        assert!(page.closed().await);
    });
}

#[test]
fn a_websocket_message_over_the_limit_closes_the_connection() {
    let harness = server(WebSocketTls::Plain);
    harness.runtime.block_on(async {
        let mut page = Page::open(&harness, Ask::page(AUTH_PATH, None))
            .await
            .unwrap();
        page.hello().await;
        let big = vec![0u8; MAX_MESSAGE + 1];
        let _ = page.socket.send(WsMessage::Binary(big.into())).await;
        assert!(page.closed().await);
    });
}

#[test]
fn too_many_websocket_messages_close_the_connection() {
    let harness = server(WebSocketTls::Plain);
    harness.runtime.block_on(async {
        let mut page = Page::open(&harness, Ask::page(AUTH_PATH, None))
            .await
            .unwrap();
        page.hello().await;
        // Pings carry no frame, but count all the same.
        for _ in 0..150 {
            if page
                .socket
                .send(WsMessage::Ping(Vec::new().into()))
                .await
                .is_err()
            {
                break;
            }
        }
        assert!(page.closed().await);
    });
}

#[test]
fn a_devices_key_cannot_sign_in_through_the_websocket() {
    let harness = server_with(WebSocketTls::Plain, |config| ServerConfig {
        core: m2_server_core::Config {
            key_sign_in: true,
            ..config.core
        },
        ..config
    });
    harness.runtime.block_on(async {
        let mut page = Page::open(&harness, Ask::page(AUTH_PATH, None))
            .await
            .unwrap();
        page.hello().await;
        page.send(ClientMessage::StartSignIn(StartSignIn)).await;
        let ServerMessage::SignInOptions(options) = page.receive().await else {
            panic!("no sign-in options");
        };
        assert!(!options.nonce.is_empty());
        // Whatever it signs: the connection has no channel binding.
        page.send(ClientMessage::KeyLogin(KeyLogin {
            public_key: [1; 32],
            signature: [2; 64],
        }))
        .await;
        let ServerMessage::LoginRefused(refused) = page.receive().await else {
            panic!("not refused");
        };
        assert_eq!(refused.reason, 8);
    });
}

#[test]
fn an_upgrade_that_never_comes_is_closed() {
    let harness = server_with(WebSocketTls::Plain, |config| ServerConfig {
        handshake_timeout: Duration::from_millis(300),
        ..config
    });
    let port = harness.running().websocket_port().unwrap();
    let mut stream = StdTcpStream::connect(("127.0.0.1", port)).unwrap();
    stream.set_read_timeout(Some(PATIENCE)).unwrap();
    let started = Instant::now();
    let mut bytes = Vec::new();
    let _ = stream.read_to_end(&mut bytes);
    assert!(bytes.is_empty());
    assert!(started.elapsed() < PATIENCE, "still open");
}

#[test]
fn no_tls_only_on_a_loopback_address() {
    let harness = Harness::new();
    let config = ServerConfig {
        listen: IpAddr::V4(Ipv4Addr::UNSPECIFIED),
        websocket: Some(WebSocketConfig {
            port: 0,
            origins: vec![PAGE.to_owned()],
            tls: WebSocketTls::Plain,
            proxies: Vec::new(),
        }),
        ..Harness::config()
    };
    let started = harness
        .runtime
        .block_on(m2_server::start(config, harness.memory()));
    let Err(StartError::WebSocket(WebSocketError::PlainNotLoopback(_))) = started else {
        panic!("started without TLS on every address");
    };
}

#[test]
fn origins_are_written_as_browsers_send_them() {
    let harness = Harness::new();
    let start = |origins: &[&str]| {
        let config = ServerConfig {
            websocket: Some(WebSocketConfig {
                port: 0,
                origins: origins.iter().map(|o| (*o).to_owned()).collect(),
                tls: WebSocketTls::Plain,
                proxies: Vec::new(),
            }),
            ..Harness::config()
        };
        harness
            .runtime
            .block_on(m2_server::start(config, harness.memory()))
    };
    let Err(StartError::WebSocket(WebSocketError::NoOrigins)) = start(&[]) else {
        panic!("started for no page");
    };
    for (given, should) in [
        ("https://play.example.org/", "https://play.example.org"),
        ("https://Play.Example.org", "https://play.example.org"),
        ("https://play.example.org:443", "https://play.example.org"),
        ("https://play.example.org/page", "https://play.example.org"),
    ] {
        match start(&[given]) {
            Err(StartError::WebSocket(WebSocketError::OriginForm {
                should: written, ..
            })) => {
                assert_eq!(written, should, "{given}");
            }
            other => panic!("{given}: {other:?}"),
        }
    }
    for given in [
        "play.example.org",
        "file:///page.html",
        "wss://play.example.org",
    ] {
        let Err(StartError::WebSocket(WebSocketError::NotAnOrigin(_))) = start(&[given]) else {
            panic!("{given} taken");
        };
    }
    start(&["http://127.0.0.1:8080", PAGE]).unwrap();
}

/// A server behind a proxy, `proxies`, that lets one connection in from an
/// address.
fn behind(proxies: &[&str]) -> Harness {
    let proxies: Vec<String> = proxies.iter().map(|p| (*p).to_owned()).collect();
    server_with(WebSocketTls::Plain, |mut config| {
        config.websocket.as_mut().unwrap().proxies = proxies;
        config.core.max_per_address = 1;
        config
    })
}

/// A page's connection through a proxy on 127.0.0.1, which forwards
/// `forwarded`.
async fn through(harness: &Harness, forwarded: &[&str]) -> Result<Page, tungstenite::Error> {
    let ask = Ask {
        forwarded,
        ..Ask::page(AUTH_PATH, None)
    };
    Page::open(harness, ask).await
}

/// The Refused the server sends a connection it lets in no further.
async fn refused(page: &mut Page) -> u8 {
    let ServerMessage::Refused(refused) = page.receive().await else {
        panic!("not refused");
    };
    refused.reason
}

#[test]
fn behind_a_proxy_the_limits_hold_for_each_players_address() {
    let harness = behind(&["127.0.0.1", "10.0.0.0/8"]);
    harness.runtime.block_on(async {
        let mut first = through(&harness, &["198.51.100.7"]).await.unwrap();
        first.hello().await;
        // The same player, whatever it writes to the left, and through
        // another proxy in front of this one.
        for forwarded in [
            &["198.51.100.7"][..],
            &["203.0.113.9, 198.51.100.7"],
            &["198.51.100.7, 10.1.2.3"],
            &["198.51.100.7", "10.1.2.3"],
        ] {
            let mut again = through(&harness, forwarded).await.unwrap();
            assert_eq!(refused(&mut again).await, 3, "{forwarded:?}");
        }
        // Another player.
        let mut other = through(&harness, &["198.51.100.8"]).await.unwrap();
        other.hello().await;
        drop(first);
    });
}

#[test]
fn without_proxies_the_forwarded_address_is_not_read() {
    let harness = server_with(WebSocketTls::Plain, |mut config| {
        config.core.max_per_address = 1;
        config
    });
    harness.runtime.block_on(async {
        let mut first = through(&harness, &["198.51.100.7"]).await.unwrap();
        first.hello().await;
        // Both come from 127.0.0.1.
        let mut second = through(&harness, &["198.51.100.8"]).await.unwrap();
        assert_eq!(refused(&mut second).await, 3);
        drop(first);
    });
}

#[test]
fn a_proxy_must_forward_the_players_address() {
    let harness = behind(&["127.0.0.1"]);
    harness.runtime.block_on(async {
        for forwarded in [
            &[][..],
            &[""],
            &["unknown"],
            &["198.51.100.7, unknown"],
            &["proxy.example.org"],
        ] {
            match through(&harness, forwarded).await {
                Err(tungstenite::Error::Http(response)) => {
                    assert_eq!(response.status().as_u16(), 400, "{forwarded:?}");
                }
                Err(error) => panic!("{forwarded:?}: {error}"),
                Ok(_) => panic!("{forwarded:?}: upgraded"),
            }
        }
    });
}

#[test]
fn only_the_proxies_may_connect() {
    let harness = behind(&["10.0.0.0/8"]);
    harness.runtime.block_on(async {
        // 127.0.0.1 is no proxy: closed before its upgrade.
        match through(&harness, &["198.51.100.7"]).await {
            Err(tungstenite::Error::Http(response)) => panic!("answered {}", response.status()),
            Err(_) => {}
            Ok(_) => panic!("upgraded"),
        }
    });
}

#[test]
fn proxies_are_written_one_way() {
    let harness = Harness::new();
    let start = |proxy: &str| {
        let config = ServerConfig {
            websocket: Some(WebSocketConfig {
                port: 0,
                origins: vec![PAGE.to_owned()],
                tls: WebSocketTls::Plain,
                proxies: vec![proxy.to_owned()],
            }),
            ..Harness::config()
        };
        harness
            .runtime
            .block_on(m2_server::start(config, harness.memory()))
    };
    match start("10.0.0.1/8") {
        Err(StartError::WebSocket(WebSocketError::ProxyForm { should, .. })) => {
            assert_eq!(should, "10.0.0.0/8");
        }
        other => panic!("{other:?}"),
    }
    let Err(StartError::WebSocket(WebSocketError::NotAProxy(_))) = start("proxy.example.org")
    else {
        panic!("a name taken");
    };
    start("127.0.0.1").unwrap();
}
