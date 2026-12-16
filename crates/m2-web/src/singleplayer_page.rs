//! `?singleplayer`: worlds of the player's own, kept in this browser and
//! served by the page itself, as the launcher's Singleplayer plays local
//! saves on the desktop.
//!
//! - **The list** (`?singleplayer`) shows the worlds by name, the last
//!   played first (`worlds`), with Play and Delete; Delete asks "for
//!   good?" in the page first. New world makes one by the desktop's name
//!   rules (`world_files`).
//! - **Play** (`?singleplayer=NAME`) starts the world in a worker of the
//!   page (`server.js`, `server_worker`) on the import's server content,
//!   then the game (`play_page`), which signs in to it at once through a
//!   channel only the page holds (`m2_net::web::local`).
//! - **When the game ends**, or the page goes, the page tells the world to
//!   save everyone in game; once it has, it says so and the worker ends.

use std::cell::RefCell;
use std::rc::Rc;

use anyhow::{Context, Result, anyhow, bail};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    Document, Element, ErrorEvent, HtmlButtonElement, HtmlCanvasElement, HtmlInputElement,
    KeyboardEvent, MessageChannel, MessageEvent, MouseEvent, Window, Worker, WorkerOptions,
    WorkerType,
};

use crate::page::{js, now, status};
use crate::play_page::{self, Ended};
use crate::server_worker::SHUTDOWN;
use crate::stored::{self, Held};
use crate::world_files;
use crate::worlds::{Listed, MAX_NAME};

/// What the list says above everything else.
const ABOUT: &str = "Singleplayer: worlds of your own, kept in this browser and played in this \
                     page on its import of your client. Nothing leaves this computer. You play \
                     each world as its owner and game master.";

/// The list, or the world `name` played.
pub(crate) async fn show(
    window: Window,
    canvas: HtmlCanvasElement,
    name: Option<String>,
) -> Result<()> {
    match name {
        None => list(window).await,
        Some(name) => play(window, canvas, name).await,
    }
}

/// The list's controls and what it shows.
struct List {
    window: Window,
    document: Document,
    /// Where the worlds' rows go.
    rows: Element,
    /// The new world's name.
    typed: HtmlInputElement,
    /// What the list says of the import, under [`ABOUT`].
    import: String,
    worlds: RefCell<Vec<Listed>>,
    /// The world whose Delete asks "for good?".
    confirming: RefCell<Option<String>>,
}

/// Shows the worlds, New world, and what the import lacks if it lacks
/// anything.
async fn list(window: Window) -> Result<()> {
    let document = window.document().context("no document")?;
    let rows = document
        .get_element_by_id("worlds")
        .ok_or_else(|| anyhow!("the page has no #worlds"))?;
    let actions = document
        .get_element_by_id("actions")
        .ok_or_else(|| anyhow!("the page has no #actions"))?;
    let typed: HtmlInputElement = document
        .create_element("input")
        .map_err(js)?
        .dyn_into()
        .map_err(|_| anyhow!("not an input"))?;
    typed.set_placeholder("A new world's name");
    typed.set_max_length(MAX_NAME as i32 * 2);
    actions.append_child(&typed).map_err(js)?;
    let new = button(&document, "New world", "new", None)?;
    actions.append_child(&new).map_err(js)?;

    let list = Rc::new(List {
        window,
        document,
        rows,
        typed,
        import: import_note().await?,
        worlds: RefCell::new(world_files::list().await?),
        confirming: RefCell::new(None),
    });
    list.render()?;
    list.say("");

    // One listener for every button of the panel, by what each does.
    let panel = list
        .document
        .get_element_by_id("panel")
        .ok_or_else(|| anyhow!("the page has no #panel"))?;
    let clicked = Rc::clone(&list);
    let on_click = Closure::<dyn FnMut(MouseEvent)>::new(move |event: MouseEvent| {
        let Some(button) = event
            .target()
            .and_then(|target| target.dyn_into::<Element>().ok())
            .and_then(|element| element.closest("button[data-do]").ok().flatten())
        else {
            return;
        };
        let action = button.get_attribute("data-do").unwrap_or_default();
        let world = button.get_attribute("data-world").unwrap_or_default();
        let list = Rc::clone(&clicked);
        wasm_bindgen_futures::spawn_local(async move {
            if let Err(error) = list.act(&action, &world).await {
                list.say(&format!("{error:#}"));
            }
        });
    });
    panel
        .add_event_listener_with_callback("click", on_click.as_ref().unchecked_ref())
        .map_err(js)?;
    on_click.forget();
    let entered = Rc::clone(&list);
    let on_key = Closure::<dyn FnMut(KeyboardEvent)>::new(move |event: KeyboardEvent| {
        if event.key() != "Enter" {
            return;
        }
        let list = Rc::clone(&entered);
        wasm_bindgen_futures::spawn_local(async move {
            if let Err(error) = list.act("new", "").await {
                list.say(&format!("{error:#}"));
            }
        });
    });
    list.typed
        .add_event_listener_with_callback("keydown", on_key.as_ref().unchecked_ref())
        .map_err(js)?;
    on_key.forget();
    Ok(())
}

/// What the list says of the import: nothing when it holds the server
/// content a world needs, else what to do.
async fn import_note() -> Result<String> {
    let again = "?import imports your client again, with the server content a world needs";
    Ok(match stored::held().await? {
        Held::Nothing => "This browser holds no import of your client: ?import imports it, \
                          with the server content a world needs."
            .to_owned(),
        Held::Unfinished => format!("This browser's import is unfinished: {again}."),
        Held::Unusable(why) => format!("This browser's import can't be used ({why}): {again}."),
        Held::Current(import, _) => match import.content_current().await {
            Ok(()) => String::new(),
            Err(why) => format!("This browser's import has no server content ({why}): {again}."),
        },
    })
}

impl List {
    /// Does what a button asks: `play`, `delete` (which asks first), `yes`
    /// or `no` to that, or `new`.
    async fn act(&self, action: &str, world: &str) -> Result<()> {
        match action {
            "play" => {
                let query = format!(
                    "?singleplayer={}",
                    String::from(js_sys::encode_uri_component(world))
                );
                self.window.location().set_search(&query).map_err(js)?;
            }
            "delete" => {
                *self.confirming.borrow_mut() = Some(world.to_owned());
                self.render()?;
            }
            "no" => {
                *self.confirming.borrow_mut() = None;
                self.render()?;
            }
            "yes" => {
                *self.confirming.borrow_mut() = None;
                let removed = world_files::remove(world).await;
                self.reload().await?;
                removed?;
                self.say(&format!("The world {world} is deleted."));
            }
            "new" => {
                let typed = self.typed.value();
                let listed = self.worlds.borrow().clone();
                let name = world_files::create(&typed, &listed).await?;
                self.typed.set_value("");
                self.reload().await?;
                self.say(&format!("The world {name} is made: Play starts it."));
            }
            _ => {}
        }
        Ok(())
    }

    /// Lists the worlds again.
    async fn reload(&self) -> Result<()> {
        *self.worlds.borrow_mut() = world_files::list().await?;
        self.render()
    }

    /// Shows a row for each world: its name, when it was last played, Play
    /// and Delete; or the question Delete asks.
    fn render(&self) -> Result<()> {
        self.rows.set_text_content(None);
        let confirming = self.confirming.borrow();
        for world in self.worlds.borrow().iter() {
            let row = self.document.create_element("div").map_err(js)?;
            let name = world.name.as_str();
            let parts: Vec<Element> = if confirming.as_deref() == Some(name) {
                let question = format!("Delete {name} for good? Its characters go with it.");
                vec![
                    self.text("question", &question)?,
                    button(&self.document, "Yes", "yes", Some(name))?.into(),
                    button(&self.document, "No", "no", Some(name))?.into(),
                ]
            } else {
                vec![
                    self.text("name", name)?,
                    self.text("detail", &world.detail())?,
                    button(&self.document, "Play", "play", Some(name))?.into(),
                    button(&self.document, "Delete", "delete", Some(name))?.into(),
                ]
            };
            for part in parts {
                row.append_child(&part).map_err(js)?;
            }
            self.rows.append_child(&row).map_err(js)?;
        }
        Ok(())
    }

    /// A piece of a row's text, of the class `class`.
    fn text(&self, class: &str, text: &str) -> Result<Element> {
        let span = self.document.create_element("span").map_err(js)?;
        span.set_class_name(class);
        span.set_text_content(Some(text));
        Ok(span)
    }

    /// Shows `said` in the status line, above what the list always says.
    fn say(&self, said: &str) {
        let mut text = String::from(ABOUT);
        if !self.import.is_empty() {
            text = format!("{text}\n{}", self.import);
        }
        if self.worlds.borrow().is_empty() {
            text.push_str("\nThis browser holds no world yet: name one, then New world.");
        }
        if !said.is_empty() {
            text = format!("{said}\n\n{text}");
        }
        status(&text);
    }
}

/// A button of the panel that does `action`, for `world` if it names one.
fn button(
    document: &Document,
    text: &str,
    action: &str,
    world: Option<&str>,
) -> Result<HtmlButtonElement> {
    let button: HtmlButtonElement = document
        .create_element("button")
        .map_err(js)?
        .dyn_into()
        .map_err(|_| anyhow!("not a button"))?;
    button.set_text_content(Some(text));
    button.set_attribute("data-do", action).map_err(js)?;
    if let Some(world) = world {
        button.set_attribute("data-world", world).map_err(js)?;
    }
    Ok(button)
}

/// The world's worker while the page plays it.
struct Served {
    worker: Worker,
    state: RefCell<ServedState>,
}

#[derive(Default)]
struct ServedState {
    /// Called with the worker's first answer while the page waits for it.
    starting: Option<js_sys::Function>,
    /// How the game ended, once it has: said again once the world is saved.
    ended: Option<String>,
    /// True once the page told the world to save and stop.
    stopping: bool,
}

/// Starts the world `name` and plays it.
async fn play(window: Window, canvas: HtmlCanvasElement, name: String) -> Result<()> {
    status(&format!("Starting the world {name}…"));
    // Checked here first, to say what is missing in the player's words; the
    // world's worker checks again.
    world_files::open(&name).await?;
    let import = stored::current().await?;
    if let Err(why) = import.content_current().await {
        bail!(
            "This browser's import has no server content for a world ({why}): ?import imports \
             your client again."
        );
    }
    drop(import);

    let started = now(&window);
    let channel = MessageChannel::new().map_err(js)?;
    let served = start(&name, &channel).await?;
    web_sys::console::log_1(&JsValue::from_str(&format!(
        "the world {name} started in {:.1} s",
        (now(&window) - started) / 1000.0
    )));

    // The page going: the world saves everyone in game, if it can in time.
    let leaving = Rc::clone(&served);
    let on_hide = Closure::<dyn FnMut()>::new(move || leaving.stop());
    window
        .add_event_listener_with_callback("pagehide", on_hide.as_ref().unchecked_ref())
        .map_err(js)?;
    on_hide.forget();

    let ending = Rc::clone(&served);
    let ended: Ended = Box::new(move |error| {
        let ended = match error {
            Some(error) => format!("The game stopped: {error:#}"),
            None => "You left the game.".to_owned(),
        };
        status(&format!("{ended} Saving the world…"));
        ending.state.borrow_mut().ended = Some(ended);
        ending.stop();
    });
    let played = play_page::play(window, canvas, None, Some((name, channel.port1())), ended).await;
    if played.is_err() {
        // The game never started: nothing in the world to save.
        served.worker.terminate();
    }
    played
}

/// Starts the world's worker on `name`, its game reaching it through
/// `channel`'s first port; once the world is open.
async fn start(name: &str, channel: &MessageChannel) -> Result<Rc<Served>> {
    let options = WorkerOptions::new();
    options.set_type(WorkerType::Module);
    let worker = Worker::new_with_options("./server.js", &options).map_err(js)?;
    let served = Rc::new(Served {
        worker,
        state: RefCell::default(),
    });

    let heard = Rc::clone(&served);
    let on_message = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
        heard.heard(&event.data());
    });
    served
        .worker
        .set_onmessage(Some(on_message.as_ref().unchecked_ref()));
    on_message.forget();
    let crashed = Rc::clone(&served);
    let on_error = Closure::<dyn FnMut(ErrorEvent)>::new(move |event: ErrorEvent| {
        crashed.heard(&said(
            "failed",
            &format!("The world stopped: {}.", event.message()),
        ));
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
        served.worker.terminate();
        bail!("{text}");
    }
    Ok(served)
}

impl Served {
    /// What the worker said: `{kind, text}`.
    fn heard(&self, message: &JsValue) {
        let starting = self.state.borrow_mut().starting.take();
        if let Some(starting) = starting {
            let _ = starting.call1(&JsValue::UNDEFINED, message);
            return;
        }
        let (kind, text) = kind_and_text(message);
        let ended = self.state.borrow().ended.clone();
        let before = ended.map(|ended| format!("{ended} ")).unwrap_or_default();
        match kind.as_str() {
            "said" => status(&text),
            "saved" => {
                self.worker.terminate();
                status(&format!(
                    "{before}The world is saved. Reload the page to play again."
                ));
            }
            "failed" => {
                self.worker.terminate();
                status(&format!("{before}{text} Reload the page to play again."));
            }
            _ => {}
        }
    }

    /// Tells the world to save everyone in game and stop, once.
    fn stop(&self) {
        let mut state = self.state.borrow_mut();
        if !std::mem::replace(&mut state.stopping, true) {
            let _ = self.worker.post_message(&JsValue::from_str(SHUTDOWN));
        }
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
