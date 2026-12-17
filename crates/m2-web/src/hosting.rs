//! A world the page serves itself, for the launcher's page
//! (`launcher_page`), as the launcher hosts a local save on the desktop:
//! its worker (`server.js`, `server_worker`) started on the world's name
//! and the import's server content, its game reaching it through a
//! channel only the page holds (`m2_net::web::local`). Once the game ends,
//! or the page goes, the page tells it to save everyone in game
//! ([`Served::stop`]); it says when it has ([`Heard::Saved`]).

use std::cell::RefCell;
use std::rc::Rc;

use anyhow::{Result, bail};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{ErrorEvent, MessageChannel, MessageEvent, Worker, WorkerOptions, WorkerType};

use crate::page::js;
use crate::server_worker::SHUTDOWN;

/// What the world's worker said once it was open.
pub(crate) enum Heard {
    /// A write of the world failed: why.
    Said(String),
    /// The page's word to stop has saved everyone in game.
    Saved,
    /// It stopped: why.
    Failed(String),
}

/// The world's worker while the page plays it.
pub(crate) struct Served {
    worker: Worker,
    state: RefCell<State>,
}

struct State {
    /// Called with the worker's first answer while the page waits for it.
    starting: Option<js_sys::Function>,
    /// Hears the rest.
    heard: Option<Rc<dyn Fn(Heard)>>,
    /// True once the page told the world to save and stop.
    stopping: bool,
    /// True once the worker is ended: it says no more.
    ended: bool,
}

impl Served {
    /// Starts the world's worker on `name`, its game reaching it through
    /// `channel`'s first port; once the world is open. `heard` hears what
    /// the worker says after that.
    pub(crate) async fn start(
        name: &str,
        channel: &MessageChannel,
        heard: impl Fn(Heard) + 'static,
    ) -> Result<Rc<Self>> {
        let options = WorkerOptions::new();
        options.set_type(WorkerType::Module);
        let worker = Worker::new_with_options("./server.js", &options).map_err(js)?;
        let served = Rc::new(Self {
            worker,
            state: RefCell::new(State {
                starting: None,
                heard: Some(Rc::new(heard)),
                stopping: false,
                ended: false,
            }),
        });

        let heard = Rc::downgrade(&served);
        let on_message = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
            if let Some(served) = heard.upgrade() {
                served.heard(&event.data());
            }
        });
        served
            .worker
            .set_onmessage(Some(on_message.as_ref().unchecked_ref()));
        on_message.forget();
        let crashed = Rc::downgrade(&served);
        let on_error = Closure::<dyn FnMut(ErrorEvent)>::new(move |event: ErrorEvent| {
            if let Some(served) = crashed.upgrade() {
                served.heard(&said(
                    "failed",
                    &format!("The world stopped: {}.", event.message()),
                ));
            }
        });
        served
            .worker
            .set_onerror(Some(on_error.as_ref().unchecked_ref()));
        on_error.forget();

        let answered = js_sys::Promise::new(&mut |resolve, _| {
            served.state.borrow_mut().starting = Some(resolve);
        });
        let message = js_sys::Object::new();
        let port = channel.port2();
        js_sys::Reflect::set(&message, &"module".into(), &wasm_bindgen::module()).map_err(js)?;
        js_sys::Reflect::set(&message, &"name".into(), &name.into()).map_err(js)?;
        js_sys::Reflect::set(&message, &"port".into(), &port).map_err(js)?;
        served
            .worker
            .post_message_with_transfer(&message, &js_sys::Array::of1(&port))
            .map_err(js)?;

        let answer = JsFuture::from(answered).await.map_err(js)?;
        let (kind, text) = kind_and_text(&answer);
        if kind != "ready" {
            served.end();
            bail!("{text}");
        }
        Ok(served)
    }

    /// What the worker said: `{kind, text}`.
    fn heard(&self, message: &JsValue) {
        let (starting, listener) = {
            let mut state = self.state.borrow_mut();
            if state.ended {
                return;
            }
            (state.starting.take(), state.heard.clone())
        };
        if let Some(starting) = starting {
            let _ = starting.call1(&JsValue::UNDEFINED, message);
            return;
        }
        let (kind, text) = kind_and_text(message);
        let heard = match kind.as_str() {
            "said" => Heard::Said(text),
            "saved" => Heard::Saved,
            "failed" => Heard::Failed(text),
            _ => return,
        };
        // No borrow held: the listener may stop or end this worker.
        if let Some(listener) = listener {
            listener(heard);
        }
    }

    /// Tells the world to save everyone in game and stop, once.
    pub(crate) fn stop(&self) {
        let mut state = self.state.borrow_mut();
        if !state.ended && !std::mem::replace(&mut state.stopping, true) {
            let _ = self.worker.post_message(&JsValue::from_str(SHUTDOWN));
        }
    }

    /// Ends the worker at once: once the world is saved, or when it never
    /// served a game.
    pub(crate) fn end(&self) {
        self.worker.terminate();
        let mut state = self.state.borrow_mut();
        state.ended = true;
        state.heard = None;
    }
}

/// A message as the worker says it.
fn said(kind: &str, text: &str) -> JsValue {
    let message = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&message, &"kind".into(), &kind.into());
    let _ = js_sys::Reflect::set(&message, &"text".into(), &text.into());
    message.into()
}

/// A message's `kind` and `text`.
fn kind_and_text(message: &JsValue) -> (String, String) {
    let field = |name: &str| {
        js_sys::Reflect::get(message, &name.into())
            .ok()
            .and_then(|value| value.as_string())
            .unwrap_or_default()
    };
    (field("kind"), field("text"))
}
