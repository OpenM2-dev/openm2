//! The network in a browser's page: the server's WebSocket
//! (`m2_net::web::PageNet`), or a world the page serves itself, on the
//! page's one thread. A session runs while its handle is kept: the
//! browser's events step it, and each frame the window looks at what it
//! heard. Nothing waits.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Result, anyhow, bail};
use m2_core::{Command, Event, Millis, Session, SessionConfig, SignInProvider};
use m2_net::Controller;
use m2_net::web::{PageNet, WebConfig};
use web_time::Instant;

use super::{PINGS_AT_ONCE, Publisher, Shared, Snapshot, providers_of};
use crate::play::PlayArgs;
use crate::servers::{Answers, AskError, Check, Reach, ServerAddress, asking};

/// How long the Servers board waits for a server to answer, as the
/// desktop's connection does.
const PING_TIMEOUT: Duration = Duration::from_secs(5);

/// Where a server is, as a page's driver takes it: its WebSocket, or a
/// world of the page's own.
pub type ServerNet = WebConfig;

/// How a page trusts a server: by the browser's own authorities (`wss://`;
/// `ws://` only on this machine). A page cannot pin a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trust {
    /// The browser checks the server's certificate.
    Browser,
}

/// Sends commands to the session from the window; each steps it at once.
#[derive(Clone)]
pub(crate) struct Remote(Rc<PageNet>);

impl Remote {
    /// Sends the session a command; false once it has ended.
    pub(crate) fn send(&self, command: Command) -> bool {
        self.0.send(command)
    }
}

/// A controller the page's driver owns, shared with what looks at what it
/// heard.
struct Heard<C>(Rc<RefCell<C>>);

impl<C: Controller> Controller for Heard<C> {
    fn on_event(&mut self, now: Millis, event: &Event) -> Vec<Command> {
        self.0.borrow_mut().on_event(now, event)
    }

    fn on_tick(&mut self, now: Millis) -> Vec<Command> {
        self.0.borrow_mut().on_tick(now)
    }

    fn on_update(&mut self, now: Millis, session: &Session) {
        self.0.borrow_mut().on_update(now, session);
    }
}

/// The session, stepped by the page's events.
pub(crate) struct Connection {
    /// Sends it commands.
    pub(crate) remote: Remote,
    shared: Arc<Mutex<Shared>>,
    /// It signs in with a key: in a page, only to a world of the page's
    /// own, which needs none (`m2_net::web`).
    pub(crate) key: bool,
}

impl Connection {
    /// Logs in from the page. A provider's sign-in opens its window here,
    /// so this runs soon after the player's click. A page keeps no capture,
    /// and signs in with a key only to a world of its own.
    pub(crate) fn start(
        args: &PlayArgs,
        net: ServerNet,
        config: SessionConfig,
        _login: u32,
    ) -> Result<Self> {
        let key = config.signs_with_key();
        if key && !net.address.is_local() {
            bail!("a page cannot sign in with the device's key: sign in with a provider");
        }
        let shared = Arc::new(Mutex::new(Shared::new(args.agent)));
        let publisher = Publisher {
            shared: Arc::clone(&shared),
            events: Vec::new(),
        };
        let net = PageNet::start(Session::new(config), net, Box::new(publisher))
            .map_err(|why| anyhow!("starting the session: {why}"))?;
        Ok(Self {
            remote: Remote(Rc::new(net)),
            shared,
            key,
        })
    }

    /// Every event since the last call, for the agent that plays.
    pub(crate) fn heard(&self) -> Vec<Event> {
        super::heard(&self.shared)
    }

    /// The session's state; takes the events not taken yet.
    pub(crate) fn snapshot(&self) -> Result<Snapshot> {
        super::snapshot(&self.shared)
    }

    /// Logs out. A page cannot wait for the server to answer: the session
    /// goes on until it has, then lets its sockets go. Why the session
    /// failed, if it already had, in words for the player.
    pub(crate) fn finish(&mut self) -> Option<String> {
        if !self.remote.0.has_ended() {
            self.remote.send(Command::Logout);
            let net = Rc::clone(&self.remote.0);
            wasm_bindgen_futures::spawn_local(async move { net.ended().await });
            return None;
        }
        self.shared.lock().ok()?.ended_why()
    }
}

/// The server asked how to sign in.
pub(crate) struct Asking {
    net: Option<PageNet>,
    answers: Rc<RefCell<Answers>>,
    /// It is a world of the page's own, which takes a key.
    with_key: bool,
    /// Why the session could not start.
    failed: Option<String>,
}

impl Asking {
    /// Asks the auth server at `net` for its providers; the login screen
    /// shows a button each when they come, or why there are none.
    pub(crate) fn start(net: &ServerNet) -> Self {
        let answers = Rc::new(RefCell::new(Answers::default()));
        let heard = Box::new(Heard(Rc::clone(&answers)));
        let with_key = net.address.is_local();
        match PageNet::start(asking(), net.clone(), heard) {
            Ok(net) => Self {
                net: Some(net),
                answers,
                with_key,
                failed: None,
            },
            Err(why) => Self {
                net: None,
                answers,
                with_key,
                failed: Some(why),
            },
        }
    }

    /// The providers once the server said, or why there are none. This
    /// device is among them only for a world of the page's own.
    pub(crate) fn poll(&mut self) -> Option<Result<Vec<SignInProvider>, String>> {
        if let Some(why) = self.failed.take() {
            return Some(providers_of(Err(AskError::Net(why)), self.with_key));
        }
        if !self.net.as_ref()?.has_ended() {
            return None;
        }
        self.net = None;
        Some(providers_of(self.answers.borrow().answer(), self.with_key))
    }
}

/// The Servers board's servers asked how they answer, a few at once.
/// Dropping it closes the questions still under way.
pub(crate) struct Pings {
    waiting: VecDeque<(usize, ServerAddress)>,
    running: Vec<Ping>,
}

/// A server of the board being asked.
struct Ping {
    at: usize,
    started: Instant,
    net: PageNet,
    answers: Rc<RefCell<Answers>>,
}

impl Pings {
    /// Asks each server of `rows` (its row, its address) how it answers,
    /// from the next [`Pings::poll`] on.
    pub(crate) fn start(rows: Vec<(usize, ServerAddress)>) -> Self {
        Self {
            waiting: rows.into(),
            running: Vec::new(),
        }
    }

    /// The answers that came since the last call: (row, answer). The time
    /// is until the server's Welcome. Starts more questions while fewer
    /// than [`PINGS_AT_ONCE`] are under way.
    pub(crate) fn poll(&mut self) -> Vec<(usize, Reach)> {
        let mut came = Vec::new();
        self.running.retain(|ping| {
            if ping.net.has_ended() {
                let answers = ping.answers.borrow();
                let millis = answers.welcomed_at().map_or(0, |at| {
                    u64::try_from(at.duration_since(ping.started).as_millis()).unwrap_or(u64::MAX)
                });
                came.push((ping.at, Reach::of(answers.answer(), millis)));
                false
            } else if ping.started.elapsed() >= PING_TIMEOUT {
                came.push((ping.at, Reach::NoAnswer));
                false
            } else {
                true
            }
        });
        while self.running.len() < PINGS_AT_ONCE
            && let Some((at, address)) = self.waiting.pop_front()
        {
            let answers = Rc::new(RefCell::new(Answers::default()));
            let heard = Box::new(Heard(Rc::clone(&answers)));
            match PageNet::start(asking(), address.net_config(address.trust()), heard) {
                Ok(net) => self.running.push(Ping {
                    at,
                    started: Instant::now(),
                    net,
                    answers,
                }),
                Err(_) => came.push((at, Reach::NoAnswer)),
            }
        }
        came
    }
}

/// A server checked before joining it. A page holds no key to check: the
/// browser checks the server's certificate when the session connects, so
/// the server is joined at once.
pub(crate) struct Checking(Option<(usize, Check)>);

impl Checking {
    /// The server of row `at`, trusted as the browser trusts it.
    pub(crate) fn start(
        at: usize,
        _address: ServerAddress,
        _may_ask: bool,
    ) -> Result<Self, String> {
        Ok(Self(Some((at, Check::Trusted(Trust::Browser)))))
    }

    /// What the check found: (row, found), at the first call.
    pub(crate) fn poll(&mut self) -> Option<(usize, Check)> {
        self.0.take()
    }
}
