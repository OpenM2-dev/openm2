//! The browser's side of the page's driver: [`PageNet`] runs a
//! [`WebDriver`] on the browser's WebSockets and a timer. Each socket's
//! events and each tick step the driver in turn, as the browser calls
//! them; none of them waits.
//!
//! For a world the page serves itself ([`super::WebAddress::local`]) the
//! sockets are channels to it instead ([`super::local`]): each connection a
//! `MessageChannel`, one of its ports sent on the world's port. A port
//! hands its messages over later, as a WebSocket does.
//!
//! A provider's sign-in has a window of its own:
//!
//! 1. [`PageNet::start`] opens it, on the player's click, at the page's own
//!    `/signin.html`, which waits;
//! 2. once the session asks, it goes to the provider's authorization
//!    endpoint, with a PKCE verifier and a state from the browser's
//!    `crypto`, and the page listens on [`SIGN_IN_CHANNEL`];
//! 3. the provider sends it back to `/signin.html`, which passes the query
//!    on that channel and closes; the answer with our state goes to the
//!    session.
//!
//! The window closes when the sign-in ends, however it ends.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::{Rc, Weak};

use js_sys::{Array, ArrayBuffer, Function, Promise, Uint8Array};
use m2_core::{Command, ConnId, ServerKind, Session, SignInCode};
use m2_protocol::key_sign_in::PROVIDER as KEY_PROVIDER;
use m2_protocol::websocket::{PROTOCOL, SIGN_IN_PATH};
use secrecy::SecretString;
use wasm_bindgen::JsCast as _;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    BinaryType, BroadcastChannel, CloseEvent, Event, MessageChannel, MessageEvent, MessagePort,
    WebSocket, Window,
};

use super::{SIGN_IN_CHANNEL, SignInRequest, Sockets, WebConfig, WebDriver, WebRemote, local};
use crate::Controller;
use crate::authorize::{self, Answer, STATE_BYTES, SignInPrompt, VERIFIER_BYTES};

/// The sign-in window's name: a second sign-in reuses an open one.
const WINDOW_NAME: &str = "openm2-sign-in";
/// The sign-in window's look: a small window of its own.
const WINDOW_FEATURES: &str = "popup,width=480,height=640";

/// A session running in the page over the server's WebSocket, from
/// [`PageNet::start`] until it logs out or fails. Dropping it stops its
/// timer, closes its sockets and its sign-in window, whether or not the
/// session has ended.
pub struct PageNet {
    shared: Rc<Shared>,
}

/// What the page's handle and the browser's callbacks share. The callbacks
/// hold it weakly, so dropping the [`PageNet`] drops it.
struct Shared {
    driver: RefCell<WebDriver<PageSockets>>,
    remote: WebRemote,
    timer: RefCell<Option<Timer>>,
    /// [`PageNet::ended`]'s promises, resolved when the session ends.
    waiting: RefCell<Vec<Function>>,
    stopped: Cell<bool>,
    /// The provider's sign-in window, while a sign-in may still need it.
    sign_in: RefCell<Option<SignInWindow>>,
    /// Sign-in windows shut, kept until the next tick: one may be shut from
    /// inside its own channel's callback, which must not go while it runs.
    retired: RefCell<Vec<SignInWindow>>,
    /// Itself, for the sign-in's callbacks.
    owner: Weak<Shared>,
}

/// The timer that ticks the session.
struct Timer {
    id: i32,
    _tick: Closure<dyn FnMut()>,
}

/// A provider's sign-in window and, once it went to the provider, the
/// channel its answer comes back on.
struct SignInWindow {
    window: Window,
    channel: Option<Listening>,
}

/// The channel a sign-in's answer comes back on, and its callback.
struct Listening {
    channel: BroadcastChannel,
    _message: Closure<dyn FnMut(MessageEvent)>,
}

impl SignInWindow {
    /// Stops listening and closes the window (a provider's page may have
    /// cut it off, and then it stays for the player to close).
    fn shut(&self) {
        if let Some(Listening { channel, .. }) = &self.channel {
            channel.set_onmessage(None);
            channel.close();
        }
        let _ = self.window.close();
    }
}

impl Drop for SignInWindow {
    fn drop(&mut self) {
        self.shut();
    }
}

impl PageNet {
    /// Starts `session` against the server at `config`'s address. A session
    /// that signs in at a provider opens its window here, so call this from
    /// the player's click: browsers let a page open a window only then. A
    /// window the browser blocks is an error.
    pub fn start(
        session: Session,
        config: WebConfig,
        controller: Box<dyn Controller>,
    ) -> Result<Self, String> {
        let window = web_sys::window().ok_or("the page has no window")?;
        let every = i32::try_from(config.tick.as_millis())
            .unwrap_or(i32::MAX)
            .max(1);
        let signs_in = session
            .config()
            .provider_id()
            .is_some_and(|id| id != KEY_PROVIDER);
        let sign_in = if signs_in {
            let opened = window
                .open_with_url_and_target_and_features(SIGN_IN_PATH, WINDOW_NAME, WINDOW_FEATURES)
                .map_err(|e| words(&e))?
                .ok_or(
                    "the browser blocked the sign-in window: let this page open windows, then \
                     try again",
                )?;
            Some(SignInWindow {
                window: opened,
                channel: None,
            })
        } else {
            None
        };
        let shared = Rc::new_cyclic(|owner: &Weak<Shared>| {
            let sockets = PageSockets {
                owner: owner.clone(),
                world: config.address.port().cloned(),
                open: BTreeMap::new(),
                closed: Vec::new(),
            };
            let driver = WebDriver::new(session, config, controller, sockets);
            Shared {
                remote: driver.remote(),
                driver: RefCell::new(driver),
                timer: RefCell::default(),
                waiting: RefCell::default(),
                stopped: Cell::new(false),
                sign_in: RefCell::new(sign_in),
                retired: RefCell::default(),
                owner: owner.clone(),
            }
        });
        let owner = Rc::downgrade(&shared);
        let tick = Closure::<dyn FnMut()>::new(move || {
            step(&owner, |driver| {
                driver.tick();
                // Sockets closed in their own callbacks are let go here, in
                // another one.
                driver.sockets_mut().closed.clear();
            });
            if let Some(shared) = owner.upgrade() {
                shared.retired.take();
            }
        });
        let id = window
            .set_interval_with_callback_and_timeout_and_arguments_0(
                tick.as_ref().unchecked_ref(),
                every,
            )
            .map_err(|e| words(&e))?;
        *shared.timer.borrow_mut() = Some(Timer { id, _tick: tick });
        shared.step(WebDriver::start);
        Ok(Self { shared })
    }

    /// Sends the session a command: at once, or at the end of the step
    /// under way when a controller sends it. False once the session has
    /// ended.
    pub fn send(&self, command: Command) -> bool {
        if !self.shared.remote.send(command) {
            return false;
        }
        self.shared.step(WebDriver::run_commands);
        true
    }

    /// A handle that sends the session commands, for a controller.
    pub fn remote(&self) -> WebRemote {
        self.shared.remote.clone()
    }

    /// True once the session has logged out or failed.
    pub fn has_ended(&self) -> bool {
        self.shared.remote.has_ended()
    }

    /// Waits until the session has logged out or failed, or this handle
    /// stops it.
    pub async fn ended(&self) {
        if self.has_ended() || self.shared.stopped.get() {
            return;
        }
        let promise = Promise::new(&mut |resolve, _reject| {
            self.shared.waiting.borrow_mut().push(resolve);
        });
        let _ = JsFuture::from(promise).await;
    }
}

impl Drop for PageNet {
    fn drop(&mut self) {
        self.shared.stop();
        if let Ok(mut driver) = self.shared.driver.try_borrow_mut() {
            driver.stop("the page stopped");
        }
        drop(self.shared.sign_in.take());
        self.shared.retired.take();
    }
}

impl Shared {
    /// Runs `f` on the driver, unless a step is under way (a command sent
    /// from inside one waits in its queue until it ends). Then sends the
    /// sign-in window to the provider when the session asks, shuts it once
    /// the sign-in is over, and stops the timer once the session has ended.
    fn step(&self, f: impl FnOnce(&mut WebDriver<PageSockets>)) {
        let Ok(mut driver) = self.driver.try_borrow_mut() else {
            return;
        };
        f(&mut driver);
        drop(driver);
        self.stepped();
    }

    /// After a step (not generic, so that the sign-in's own steps don't
    /// make the compiler instantiate [`Shared::step`] without end).
    fn stepped(&self) {
        let (ended, request, signing_in, local, prompt) = {
            let mut driver = self.driver.borrow_mut();
            (
                driver.is_finished(),
                driver.take_sign_in(),
                driver.is_signing_in(),
                driver.config().address.is_this_machine(),
                driver.config().sign_in_prompt,
            )
        };
        if let Some(request) = request {
            let owner = self.owner.clone();
            wasm_bindgen_futures::spawn_local(async move {
                if let Err(reason) = send_to_provider(&owner, request, local, prompt).await {
                    step(&owner, |driver| driver.signed_in(Err(reason)));
                }
            });
        }
        // A window still waiting for the session's ask stays; one that went
        // to the provider stays while the sign-in waits.
        let over = self
            .sign_in
            .borrow()
            .as_ref()
            .is_some_and(|window| ended || (window.channel.is_some() && !signing_in));
        if over && let Some(window) = self.sign_in.take() {
            window.shut();
            self.retired.borrow_mut().push(window);
        }
        if ended {
            self.stop();
        }
    }

    /// Stops the timer (its callback stays until the page's handle goes,
    /// as it may be running) and lets [`PageNet::ended`] go on.
    fn stop(&self) {
        if self.stopped.replace(true) {
            return;
        }
        if let (Some(window), Some(timer)) = (web_sys::window(), self.timer.borrow().as_ref()) {
            window.clear_interval_with_handle(timer.id);
        }
        for resolve in self.waiting.take() {
            let _ = resolve.call0(&JsValue::NULL);
        }
    }
}

/// Runs `f` on the driver of `owner`, if the page still holds it.
fn step(owner: &Weak<Shared>, f: impl FnOnce(&mut WebDriver<PageSockets>)) {
    if let Some(shared) = owner.upgrade() {
        shared.step(f);
    }
}

/// Sends the sign-in window to the provider for `request`: a PKCE verifier
/// and a state from the browser's `crypto`, the challenge from its SHA-256,
/// the page's own `<origin>/signin.html` as the redirect, and `prompt`
/// when the settings name one. Listens on [`SIGN_IN_CHANNEL`] first; the
/// answer with this state goes to the driver. An error, in words, fails
/// the sign-in; nothing happens when the sign-in ended meanwhile.
async fn send_to_provider(
    owner: &Weak<Shared>,
    request: SignInRequest,
    local: bool,
    prompt: Option<SignInPrompt>,
) -> Result<(), String> {
    let SignInRequest { provider, nonce } = request;
    let endpoint = authorize::endpoint(&provider, local).ok_or_else(|| {
        format!(
            "the server's authorization endpoint for {} is not an https URL",
            provider.name
        )
    })?;
    let page = web_sys::window().ok_or("the page has no window")?;
    let crypto = page.crypto().map_err(|e| words(&e))?;
    let mut random = [0u8; VERIFIER_BYTES + STATE_BYTES];
    crypto
        .get_random_values_with_u8_array(&mut random)
        .map_err(|e| words(&e))?;
    let (verifier, state) = random.split_at(VERIFIER_BYTES);
    let (verifier, state) = (authorize::encode(verifier), authorize::encode(state));
    let digest = crypto
        .subtle()
        .digest_with_str_and_u8_array("SHA-256", verifier.as_bytes())
        .map_err(|e| words(&e))?;
    let digest = JsFuture::from(digest).await.map_err(|e| words(&e))?;
    let challenge = authorize::encode(&Uint8Array::new(&digest).to_vec());
    let origin = page.location().origin().map_err(|e| words(&e))?;
    let redirect = format!("{origin}{SIGN_IN_PATH}");
    let url = authorize::Request {
        provider: &provider,
        nonce: &nonce,
        redirect: &redirect,
        state: &state,
        challenge: &challenge,
        prompt: prompt.map(SignInPrompt::as_str),
    }
    .url(endpoint);

    let Some(shared) = owner.upgrade() else {
        return Ok(());
    };
    let mut slot = shared.sign_in.borrow_mut();
    let Some(window) = slot.as_mut() else {
        return Ok(());
    };
    if window.window.closed().unwrap_or(true) {
        return Err("the sign-in window was closed".to_owned());
    }
    let channel = BroadcastChannel::new(SIGN_IN_CHANNEL).map_err(|e| words(&e))?;
    let listener = owner.clone();
    let mut verifier = Some(SecretString::from(verifier));
    let on_message = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
        let Some(query) = event.data().as_string() else {
            return;
        };
        let result = match authorize::answer(&query, &state) {
            // Another sign-in's, or none.
            None => return,
            Some(Answer::Refused(error)) => Err(format!("the provider refused: {error}")),
            Some(Answer::Code(code)) => {
                let Some(verifier) = verifier.take() else {
                    return;
                };
                Ok(SignInCode {
                    code,
                    verifier,
                    redirect: redirect.clone(),
                })
            }
        };
        step(&listener, |driver| driver.signed_in(result));
    });
    channel.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
    window.channel = Some(Listening {
        channel,
        _message: on_message,
    });
    window
        .window
        .location()
        .set_href(&url)
        .map_err(|e| words(&e))
}

/// The browser's WebSockets, or the connections to a world of the page's
/// ([`super::local`]).
struct PageSockets {
    owner: Weak<Shared>,
    /// For a world of the page's: its port, on which each connection goes
    /// to it.
    world: Option<MessagePort>,
    open: BTreeMap<ConnId, PageSocket>,
    /// Sockets closed and silenced, kept until the next tick: one may be
    /// closed from inside its own callback, which must not go while it
    /// runs.
    closed: Vec<PageSocket>,
}

/// A WebSocket, or a connection to a world of the page's, and the
/// callbacks it reports through.
enum PageSocket {
    Web {
        socket: WebSocket,
        _open: Closure<dyn FnMut(Event)>,
        _message: Closure<dyn FnMut(MessageEvent)>,
        _close: Closure<dyn FnMut(CloseEvent)>,
    },
    Local {
        /// The page's end of the connection's channel.
        port: MessagePort,
        _message: Closure<dyn FnMut(MessageEvent)>,
    },
}

impl PageSocket {
    /// Closes the socket, and silences it.
    fn silence(&self) {
        match self {
            Self::Web { socket, .. } => {
                socket.set_onopen(None);
                socket.set_onmessage(None);
                socket.set_onclose(None);
                let _ = socket.close();
            }
            Self::Local { port, .. } => {
                port.set_onmessage(None);
                // A closed port sends nothing, so the world hears it once.
                let _ = port.post_message(&JsValue::from_str(local::CLOSE));
                port.close();
            }
        }
    }
}

impl Drop for PageSocket {
    fn drop(&mut self) {
        self.silence();
    }
}

impl PageSockets {
    /// A WebSocket to `url`.
    fn open_web(&self, conn: ConnId, url: &str) -> Result<PageSocket, String> {
        let socket = WebSocket::new_with_str(url, PROTOCOL).map_err(|e| words(&e))?;
        socket.set_binary_type(BinaryType::Arraybuffer);
        let owner = self.owner.clone();
        let opened = socket.clone();
        let on_open = Closure::<dyn FnMut(Event)>::new(move |_: Event| {
            step(&owner, |driver| driver.opened(conn, &opened.protocol()));
        });
        let owner = self.owner.clone();
        let on_message = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
            let data = event.data();
            match data.dyn_ref::<ArrayBuffer>() {
                Some(buffer) => {
                    let bytes = Uint8Array::new(buffer).to_vec();
                    step(&owner, |driver| driver.received(conn, &bytes));
                }
                None => step(&owner, |driver| driver.received_text(conn)),
            }
        });
        let owner = self.owner.clone();
        let on_close = Closure::<dyn FnMut(CloseEvent)>::new(move |event: CloseEvent| {
            step(&owner, |driver| {
                driver.closed(conn, event.was_clean(), &event.reason());
            });
        });
        // An error is always followed by a close, which says enough.
        socket.set_onopen(Some(on_open.as_ref().unchecked_ref()));
        socket.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
        socket.set_onclose(Some(on_close.as_ref().unchecked_ref()));
        Ok(PageSocket::Web {
            socket,
            _open: on_open,
            _message: on_message,
            _close: on_close,
        })
    }

    /// A connection to the `server` of the page's world at `world`: a
    /// channel, one of its ports sent to the world.
    fn open_local(
        &self,
        conn: ConnId,
        server: ServerKind,
        world: &MessagePort,
    ) -> Result<PageSocket, String> {
        let channel = MessageChannel::new().map_err(|e| words(&e))?;
        let (port, theirs) = (channel.port1(), channel.port2());
        let name = match server {
            ServerKind::Auth => local::AUTH,
            ServerKind::Game => local::GAME,
        };
        world
            .post_message_with_transferable(&JsValue::from_str(name), &Array::of1(&theirs))
            .map_err(|e| words(&e))?;
        let owner = self.owner.clone();
        let on_message = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
            let data = event.data();
            if let Some(buffer) = data.dyn_ref::<ArrayBuffer>() {
                let bytes = Uint8Array::new(buffer).to_vec();
                step(&owner, |driver| driver.received(conn, &bytes));
                return;
            }
            match data.as_string().as_deref() {
                Some(local::OPEN) => step(&owner, |driver| driver.opened(conn, PROTOCOL)),
                Some(local::CLOSE) => step(&owner, |driver| driver.closed(conn, true, "")),
                _ => step(&owner, |driver| driver.received_text(conn)),
            }
        });
        // The callback starts the port: what the world said waits until then.
        port.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
        Ok(PageSocket::Local {
            port,
            _message: on_message,
        })
    }
}

impl Sockets for PageSockets {
    fn open(&mut self, conn: ConnId, server: ServerKind, url: &str) -> Result<(), String> {
        let socket = match &self.world {
            Some(world) => self.open_local(conn, server, world)?,
            None => self.open_web(conn, url)?,
        };
        self.open.insert(conn, socket);
        Ok(())
    }

    fn send(&mut self, conn: ConnId, bytes: &[u8]) -> Result<(), String> {
        match self.open.get(&conn).ok_or("the socket is closed")? {
            PageSocket::Web { socket, .. } => {
                socket.send_with_u8_array(bytes).map_err(|e| words(&e))
            }
            PageSocket::Local { port, .. } => {
                // Moved to the world, not copied again.
                let buffer = Uint8Array::from(bytes).buffer();
                port.post_message_with_transferable(&buffer, &Array::of1(&buffer))
                    .map_err(|e| words(&e))
            }
        }
    }

    fn buffered(&self, conn: ConnId) -> u64 {
        match self.open.get(&conn) {
            Some(PageSocket::Web { socket, .. }) => u64::from(socket.buffered_amount()),
            // A channel keeps no count; the world reads as it is sent.
            Some(PageSocket::Local { .. }) | None => 0,
        }
    }

    fn close(&mut self, conn: ConnId) {
        if let Some(socket) = self.open.remove(&conn) {
            socket.silence();
            self.closed.push(socket);
        }
    }
}

/// A JavaScript exception, in words.
fn words(value: &JsValue) -> String {
    value
        .as_string()
        .or_else(|| {
            value
                .dyn_ref::<js_sys::Error>()
                .map(|e| String::from(e.message()))
        })
        .unwrap_or_else(|| format!("{value:?}"))
}
