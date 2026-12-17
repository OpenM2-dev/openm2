//! The page's driver against openm2's own server's WebSocket: the driver's
//! logic as a page runs it, on sockets the test opens with
//! tokio-tungstenite the way a browser would, from a page the server lets
//! in or from one it does not.

use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use futures_util::{SinkExt as _, StreamExt as _};
use m2_core::{
    Command, ConnId, Event, Millis, ServerKind, Session, SessionConfig, SessionError, Stage,
};
use m2_net::Controller;
use m2_net::web::{Sockets, TICK, WebAddress, WebConfig, WebDriver};
use m2_protocol::websocket::PROTOCOL;
use m2_server::store::Store;
use m2_server::{Running, ServerConfig, WebSocketConfig, WebSocketTls};
use tokio::net::TcpStream;
use tokio::runtime::{Handle, Runtime};
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest as _;
use tokio_tungstenite::tungstenite::http::HeaderValue;
use url::Url;

/// The page the server lets in.
const PAGE: &str = "http://127.0.0.1:8080";
/// How long a test waits for the session to end.
const PATIENCE: Duration = Duration::from_secs(10);

/// What a socket reports, as a browser's events would.
enum Report {
    Opened(ConnId, String),
    Binary(ConnId, Vec<u8>),
    Text(ConnId),
    Closed(ConnId, bool, String),
}

/// WebSockets opened on the test's runtime, from `origin`, reporting
/// through a channel.
struct TestSockets {
    runtime: Handle,
    origin: &'static str,
    reports: Sender<Report>,
    /// Each open socket's messages to send; `None` closes it.
    open: BTreeMap<ConnId, UnboundedSender<Option<Vec<u8>>>>,
}

impl Sockets for TestSockets {
    fn open(&mut self, conn: ConnId, _server: ServerKind, url: &str) -> Result<(), String> {
        let parsed = Url::parse(url).map_err(|e| e.to_string())?;
        let (host, port) = (
            parsed.host_str().unwrap_or_default().to_owned(),
            parsed.port().unwrap_or(80),
        );
        let mut request = url.into_client_request().map_err(|e| e.to_string())?;
        let headers = request.headers_mut();
        headers.insert("origin", HeaderValue::from_static(self.origin));
        headers.insert("sec-websocket-protocol", HeaderValue::from_static(PROTOCOL));
        let (tx, mut rx) = unbounded_channel::<Option<Vec<u8>>>();
        let reports = self.reports.clone();
        self.runtime.spawn(async move {
            let refused = || Report::Closed(conn, false, String::new());
            let Ok(tcp) = TcpStream::connect((host.as_str(), port)).await else {
                let _ = reports.send(refused());
                return;
            };
            let Ok((socket, response)) = tokio_tungstenite::client_async(request, tcp).await
            else {
                let _ = reports.send(refused());
                return;
            };
            let protocol = response
                .headers()
                .get("sec-websocket-protocol")
                .and_then(|value| value.to_str().ok())
                .unwrap_or_default()
                .to_owned();
            let _ = reports.send(Report::Opened(conn, protocol));
            let (mut write, mut read) = socket.split();
            loop {
                tokio::select! {
                    out = rx.recv() => match out {
                        Some(Some(bytes)) => {
                            if write.send(Message::Binary(bytes.into())).await.is_err() {
                                return;
                            }
                        }
                        Some(None) | None => {
                            let _ = write.close().await;
                            return;
                        }
                    },
                    message = read.next() => {
                        let report = match message {
                            Some(Ok(Message::Binary(bytes))) => Report::Binary(conn, bytes.to_vec()),
                            Some(Ok(Message::Text(_))) => Report::Text(conn),
                            Some(Ok(Message::Close(frame))) => Report::Closed(
                                conn,
                                true,
                                frame.map(|f| f.reason.to_string()).unwrap_or_default(),
                            ),
                            Some(Ok(_)) => continue,
                            Some(Err(_)) | None => Report::Closed(conn, false, String::new()),
                        };
                        let closed = matches!(report, Report::Closed(..));
                        let _ = reports.send(report);
                        if closed {
                            return;
                        }
                    }
                }
            }
        });
        self.open.insert(conn, tx);
        Ok(())
    }

    fn send(&mut self, conn: ConnId, bytes: &[u8]) -> Result<(), String> {
        self.open
            .get(&conn)
            .ok_or("the socket is closed")?
            .send(Some(bytes.to_vec()))
            .map_err(|_| "the socket is closed".to_owned())
    }

    fn buffered(&self, _conn: ConnId) -> u64 {
        0
    }

    fn close(&mut self, conn: ConnId) {
        if let Some(socket) = self.open.remove(&conn) {
            let _ = socket.send(None);
        }
    }
}

/// Keeps the session's events.
#[derive(Default, Clone)]
struct Keeper {
    events: std::rc::Rc<std::cell::RefCell<Vec<Event>>>,
}

impl Controller for Keeper {
    fn on_event(&mut self, _now: Millis, event: &Event) -> Vec<Command> {
        self.events.borrow_mut().push(event.clone());
        Vec::new()
    }
    fn on_tick(&mut self, _now: Millis) -> Vec<Command> {
        Vec::new()
    }
}

/// openm2's server on free ports of 127.0.0.1, its WebSocket without TLS,
/// letting in [`PAGE`].
fn server(runtime: &Runtime) -> Running {
    let config = ServerConfig {
        listen: IpAddr::V4(Ipv4Addr::LOCALHOST),
        auth_port: 0,
        game_port: 0,
        websocket: Some(WebSocketConfig {
            port: 0,
            origins: vec![PAGE.to_owned()],
            tls: WebSocketTls::Plain,
            proxies: Vec::new(),
        }),
        ..ServerConfig::default()
    };
    runtime
        .block_on(m2_server::start(config, Store::memory()))
        .unwrap()
}

/// Runs `session` from a page at `origin` until it ends, as the browser
/// would: each report steps the driver, and so does a tick when none comes.
fn run(
    runtime: &Runtime,
    running: &Running,
    origin: &'static str,
    session: Session,
) -> (Stage, Option<SessionError>, Vec<Event>) {
    let port = running.websocket_port().unwrap();
    let address = WebAddress::parse(&format!("ws://127.0.0.1:{port}")).unwrap();
    let (reports, received): (Sender<Report>, Receiver<Report>) = mpsc::channel();
    let sockets = TestSockets {
        runtime: runtime.handle().clone(),
        origin,
        reports,
        open: BTreeMap::new(),
    };
    let keeper = Keeper::default();
    let mut driver = WebDriver::new(
        session,
        WebConfig::new(address),
        Box::new(keeper.clone()),
        sockets,
    );
    driver.start();
    let deadline = Instant::now() + PATIENCE;
    while !driver.is_finished() {
        assert!(Instant::now() < deadline, "the session did not end");
        match received.recv_timeout(TICK) {
            Ok(Report::Opened(conn, protocol)) => driver.opened(conn, &protocol),
            Ok(Report::Binary(conn, bytes)) => driver.received(conn, &bytes),
            Ok(Report::Text(conn)) => driver.received_text(conn),
            Ok(Report::Closed(conn, clean, reason)) => driver.closed(conn, clean, &reason),
            Err(_) => driver.tick(),
        }
    }
    let (stage, error) = (driver.session().stage(), driver.session().error().cloned());
    let events = keeper.events.borrow().clone();
    (stage, error, events)
}

#[test]
fn a_page_asks_the_server_how_to_sign_in() {
    let runtime = m2_server::runtime().unwrap();
    let running = server(&runtime);
    let (stage, error, events) = run(
        &runtime,
        &running,
        PAGE,
        Session::new(SessionConfig::sign_in_options()),
    );
    assert_eq!(stage, Stage::LoggedOut, "{error:?}");
    assert!(
        matches!(
            events.as_slice(),
            [
                Event::Welcomed { server: ServerKind::Auth, name, .. },
                Event::SignInOptions(offer),
                Event::LoggedOut,
            ] if name.starts_with("openm2") && offer.providers.is_empty() && !offer.key
        ),
        "{events:?}"
    );
    runtime.block_on(running.stop());
}

#[test]
fn a_page_the_server_does_not_let_in_cannot_reach_it() {
    let runtime = m2_server::runtime().unwrap();
    let running = server(&runtime);
    let port = running.websocket_port().unwrap();
    let (stage, error, _) = run(
        &runtime,
        &running,
        "https://elsewhere.example.org",
        Session::new(SessionConfig::sign_in_options()),
    );
    assert_eq!(stage, Stage::Failed);
    let error = error.unwrap().to_string();
    assert!(
        error.contains(&format!(
            "cannot reach the auth server at ws://127.0.0.1:{port}/auth"
        )),
        "{error}"
    );
    runtime.block_on(running.stop());
}
