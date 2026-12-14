//! The browser's side of the page's driver: [`PageNet`] runs a
//! [`WebDriver`] on the browser's WebSockets and a timer. Each socket's
//! events and each tick step the driver in turn, as the browser calls
//! them; none of them waits.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::{Rc, Weak};

use js_sys::{ArrayBuffer, Function, Promise, Uint8Array};
use m2_core::{Command, ConnId, Session};
use m2_protocol::websocket::PROTOCOL;
use wasm_bindgen::JsCast as _;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{BinaryType, CloseEvent, Event, MessageEvent, WebSocket};

use super::{Sockets, WebConfig, WebDriver, WebRemote};
use crate::Controller;

/// A session running in the page over the server's WebSocket, from
/// [`PageNet::start`] until it logs out or fails. Dropping it stops its
/// timer and closes its sockets, whether or not the session has ended.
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
}

/// The timer that ticks the session.
struct Timer {
    id: i32,
    _tick: Closure<dyn FnMut()>,
}

impl PageNet {
    /// Starts `session` against the server at `config`'s address.
    pub fn start(
        session: Session,
        config: WebConfig,
        controller: Box<dyn Controller>,
    ) -> Result<Self, String> {
        let window = web_sys::window().ok_or("the page has no window")?;
        let every = i32::try_from(config.tick.as_millis())
            .unwrap_or(i32::MAX)
            .max(1);
        let shared = Rc::new_cyclic(|owner: &Weak<Shared>| {
            let sockets = PageSockets {
                owner: owner.clone(),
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
    }
}

impl Shared {
    /// Runs `f` on the driver, unless a step is under way (a command sent
    /// from inside one waits in its queue until it ends). Stops the timer
    /// once the session has ended.
    fn step(&self, f: impl FnOnce(&mut WebDriver<PageSockets>)) {
        let ended = {
            let Ok(mut driver) = self.driver.try_borrow_mut() else {
                return;
            };
            f(&mut driver);
            driver.is_finished()
        };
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

/// The browser's WebSockets.
struct PageSockets {
    owner: Weak<Shared>,
    open: BTreeMap<ConnId, PageSocket>,
    /// Sockets closed and silenced, kept until the next tick: one may be
    /// closed from inside its own callback, which must not go while it
    /// runs.
    closed: Vec<PageSocket>,
}

/// A WebSocket and the callbacks it reports through.
struct PageSocket {
    socket: WebSocket,
    _open: Closure<dyn FnMut(Event)>,
    _message: Closure<dyn FnMut(MessageEvent)>,
    _close: Closure<dyn FnMut(CloseEvent)>,
}

impl PageSocket {
    /// Closes the socket, and silences it.
    fn silence(&self) {
        self.socket.set_onopen(None);
        self.socket.set_onmessage(None);
        self.socket.set_onclose(None);
        let _ = self.socket.close();
    }
}

impl Drop for PageSocket {
    fn drop(&mut self) {
        self.silence();
    }
}

impl Sockets for PageSockets {
    fn open(&mut self, conn: ConnId, url: &str) -> Result<(), String> {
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
        self.open.insert(
            conn,
            PageSocket {
                socket,
                _open: on_open,
                _message: on_message,
                _close: on_close,
            },
        );
        Ok(())
    }

    fn send(&mut self, conn: ConnId, bytes: &[u8]) -> Result<(), String> {
        let socket = self.open.get(&conn).ok_or("the socket is closed")?;
        socket
            .socket
            .send_with_u8_array(bytes)
            .map_err(|e| words(&e))
    }

    fn buffered(&self, conn: ConnId) -> u64 {
        self.open
            .get(&conn)
            .map_or(0, |socket| u64::from(socket.socket.buffered_amount()))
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
