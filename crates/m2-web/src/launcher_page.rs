//! The launcher's page, the page's start: the desktop launcher's screens
//! (`m2_launcher_ui`, drawn in the canvas `launcher` by `launcher_draw`)
//! for what the page does itself, as the launcher's window does on the
//! desktop (`m2-launcher`'s `window`).
//!
//! - **The look** is the game's: `window.toml` beside the page, with its
//!   picture, a `.png` file there; without them the launcher's own.
//! - **The client**: without a current import the page asks for the client
//!   folder and keys file, picked with the browser's own pickers (Browse…,
//!   the page's hidden file inputs), and imports them into the browser's
//!   own storage (`importing`), the gauge showing how far it has got. Stop
//!   ends it, Remove the import takes the import away, and Import again on
//!   the ready screen asks again.
//! - **Singleplayer**: the worlds kept in the browser (`world_files`),
//!   made, deleted after a question, and played: served by the page itself
//!   (`hosting`) to the game (`play_page`), which takes the page while it
//!   plays. Once the game ends, the world is saved and the worlds show
//!   again, saying how the game ended.
//! - **Multiplayer**: the game from its Servers board, the same way.
//! - **The address** asks for a stage at once ([`Start`]). The browser
//!   starts the game's event loop once a page, so playing after a game
//!   loads the page again at the address that plays.
//!
//! A line only screen readers read (`said`) repeats what the screen says.
//! The import's report and the maps it holds go to the console.

use std::cell::{Cell, RefCell};
use std::future::Future;
use std::rc::Rc;

use anyhow::{Context, Result, anyhow, bail};
use m2_launcher_ui::{
    Action, Host, Look, MAX_PICTURE, SaveRow, Stage, VERSION_WINDOW, WindowLook, action,
    main_action, new_ui, page as first_row, show, size_text,
};
use m2_ui::{Fonts, Ui, UiEvent};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    Document, Element, HtmlCanvasElement, HtmlInputElement, MessageChannel, Response, Window,
};

use crate::hosting::{self, Served};
use crate::importing::{self, Importing};
use crate::launcher_draw::{Canvas, Input, listen};
use crate::model::picture_beside;
use crate::page::{js, now, status};
use crate::play_page::{self, Ended};
use crate::stored::{self, Held};
use crate::world_files;
use crate::worlds::Listed;

/// What the page's address asks the launcher for.
pub(crate) enum Start {
    /// The start: the ready screen with a current import, else the
    /// question for the client.
    Home,
    /// The question for the client (`?import`): the import by this many
    /// helpers, if given.
    Import(Option<usize>),
    /// The worlds (`?singleplayer`).
    Worlds,
    /// The world of this name, played (`?singleplayer=NAME`).
    World(String),
    /// The game from its Servers board, with the game's own server at this
    /// address first on it, if given (`?play[=ADDRESS]`).
    Play(Option<String>),
}

/// The longest folder or file name a picked box shows, in characters.
const PICKED_NAME: usize = 32;
/// How often the import's or the start's clock goes on, in milliseconds.
const TICK: i32 = 1000;
/// The largest `window.toml` read, in bytes.
const MAX_WINDOW_FILE: usize = 64 * 1024;
/// The root element's class while the launcher shows, and while the game
/// plays (`index.html`).
const SHOWING: &str = "launcher";
const PLAYING: &str = "playing";

/// What the browser holds.
#[derive(Clone, Debug, PartialEq)]
enum Kept {
    Nothing,
    /// An import without its index.
    Unfinished,
    /// One this openm2 can't use.
    Unusable,
    /// One without the server's content a world needs: it plays only the
    /// Servers board.
    NoContent,
    Current,
}

impl Kept {
    /// What the browser holds now; why an import is no use goes to the
    /// console, as do a current one's maps with `maps`.
    async fn now(maps: bool) -> Result<Self> {
        Ok(match stored::held().await? {
            Held::Nothing => Self::Nothing,
            Held::Unfinished => Self::Unfinished,
            Held::Unusable(why) => {
                log(&format!("this browser's import can't be used: {why}"));
                Self::Unusable
            }
            Held::Current(import, folder) => {
                if maps {
                    log(&format!(
                        "this browser holds an import of the client, with the maps {}; open one with \
                     ?map=NAME&imported=1, or a model with ?model=PATH&imported=1",
                        importing::maps(&folder).join(", ")
                    ));
                }
                match import.content_current().await {
                    Ok(()) => Self::Current,
                    Err(why) => {
                        log(&format!(
                            "this browser's import has no server content: {why}"
                        ));
                        Self::NoContent
                    }
                }
            }
        })
    }

    /// What the question for the client says of it, if anything.
    fn problem(&self) -> Option<String> {
        match self {
            Self::Nothing | Self::Current => None,
            Self::Unfinished => Some("Your last import is unfinished: import again".to_owned()),
            Self::Unusable => Some("Your import can't be used here: import again".to_owned()),
            Self::NoContent => {
                Some("Your import lacks the server's content: import again".to_owned())
            }
        }
    }

    /// Why the client is imported, as the importing screen says it.
    fn why(&self) -> &'static str {
        match self {
            Self::Nothing => "no import yet",
            Self::Unfinished => "the last one is unfinished",
            Self::Unusable => "the last one can't be used",
            Self::NoContent => "the last one lacks the server's content",
            Self::Current => "as asked",
        }
    }
}

/// What Try again does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Retry {
    /// Ask for the client again.
    Ask,
    /// Read the worlds again.
    Read,
    /// Play the world again.
    World,
    /// Delete it again.
    Delete,
    /// Start the game again.
    Play,
}

/// A world played: its worker, and how the game and the world ended.
struct Playing {
    name: String,
    served: Rc<Served>,
    /// How the game ended, in words, once it has.
    ended: Option<String>,
    /// Why the game stopped, if it failed.
    error: Option<String>,
    /// Why the world stopped while the game played.
    failed: Option<String>,
}

/// The launcher: the page's elements, the interface and its canvas, and
/// where it is.
struct Launcher {
    window: Window,
    document: Document,
    look: Look,
    /// The launcher's canvas, and the game's.
    element: HtmlCanvasElement,
    view: HtmlCanvasElement,
    /// The pickers: the page's hidden file inputs.
    folder: HtmlInputElement,
    keys: HtmlInputElement,
    /// The line only screen readers read.
    said: Element,
    /// The helpers the address asks for (`helpers=N`), and the game's own
    /// server (`?play=ADDRESS`).
    helpers: Option<usize>,
    server: Option<String>,
    ui: RefCell<Ui>,
    canvas: RefCell<Canvas>,
    state: RefCell<State>,
    /// True while a frame is asked for.
    framing: Cell<bool>,
}

struct State {
    stage: Stage,
    kept: Kept,
    /// False while the game takes the page.
    shown: bool,
    /// True once a game started in this page: the next one loads it again.
    played: bool,
    /// True while an action runs that clicks wait for.
    busy: bool,
    worlds: Vec<Listed>,
    first: usize,
    selected: Option<usize>,
    /// What the worlds' screen says next (a world was deleted, a game
    /// ended).
    note: Option<String>,
    import: Option<Importing>,
    /// When the import or the start began, in the browser's milliseconds.
    since: f64,
    retry: Retry,
    /// The world last played or deleted, for Try again.
    world: Option<String>,
    deleting: Option<String>,
    playing: Option<Playing>,
}

/// Shows the launcher in the page, at the stage `start` asks for, the game
/// in `view` when it plays.
pub(crate) async fn show_launcher(
    window: Window,
    view: HtmlCanvasElement,
    start: Start,
) -> Result<()> {
    let document = window.document().context("no document")?;
    let element = |id: &str| {
        document
            .get_element_by_id(id)
            .with_context(|| format!("the page has no #{id}"))
    };
    let canvas: HtmlCanvasElement = element("launcher")?
        .dyn_into()
        .map_err(|_| anyhow!("`launcher` is not a canvas"))?;
    let input = |id: &str| -> Result<HtmlInputElement> {
        element(id)?
            .dyn_into()
            .map_err(|_| anyhow!("`{id}` is not an input"))
    };
    let (folder, keys) = (input("pick-folder")?, input("pick-keys")?);
    let said = element("said")?;
    let root = document.document_element().context("no root element")?;

    let look = look(&window).await;
    document.set_title(&look.name);
    let [r, g, b] = look.background;
    root.set_attribute("style", &format!("--background: rgb({r}, {g}, {b})"))
        .map_err(js)?;
    root.set_class_name(SHOWING);
    let mut ui = new_ui(&look, Fonts::built_in(), Host::Page)?;
    let painter = match Canvas::open(window.clone(), canvas.clone(), &look, &mut ui).await {
        Ok(painter) => painter,
        Err(error) => {
            root.set_class_name("");
            bail!("The launcher draws with WebGPU, which this browser didn't give it: {error:#}");
        }
    };
    status("");
    let kept = Kept::now(false).await?;
    let (helpers, server) = match &start {
        Start::Import(helpers) => (*helpers, None),
        Start::Play(server) => (None, server.clone()),
        _ => (None, None),
    };
    let launcher = Rc::new(Launcher {
        window,
        document,
        look,
        element: canvas,
        view,
        folder,
        keys,
        said,
        helpers,
        server,
        ui: RefCell::new(ui),
        canvas: RefCell::new(painter),
        state: RefCell::new(State {
            stage: Stage::Starting,
            kept,
            shown: true,
            played: false,
            busy: false,
            worlds: Vec::new(),
            first: 0,
            selected: None,
            note: None,
            import: None,
            since: 0.0,
            retry: Retry::Ask,
            world: None,
            deleting: None,
            playing: None,
        }),
        framing: Cell::new(false),
    });
    launcher.listen()?;
    launcher.begin(start);
    Ok(())
}

impl Launcher {
    /// The stage the address asks for, where the import has what it needs;
    /// else the question for the client, saying why.
    fn begin(self: &Rc<Self>, start: Start) {
        let kept = self.state.borrow().kept.clone();
        let current = kept == Kept::Current;
        match start {
            Start::Home if current => self.ready(Vec::new()),
            Start::Worlds if current => self.spawn(|launcher| launcher.show_worlds(None)),
            Start::World(name) if current => self.spawn(move |launcher| launcher.host(name)),
            Start::Play(_) if current || kept == Kept::NoContent => {
                self.spawn(|launcher| launcher.launch());
            }
            _ => self.ask(None),
        }
    }

    /// Listens to the page: its input, the pickers, the clock, and the page
    /// going.
    fn listen(self: &Rc<Self>) -> Result<()> {
        let launcher = Rc::clone(self);
        listen(
            &self.window,
            &self.element,
            Rc::new(move |input| launcher.input(input)),
        )?;
        for (picker, keys) in [(&self.folder, false), (&self.keys, true)] {
            let launcher = Rc::clone(self);
            let picked = Closure::<dyn FnMut()>::new(move || launcher.picked(keys));
            picker
                .add_event_listener_with_callback("change", picked.as_ref().unchecked_ref())
                .map_err(js)?;
            picked.forget();
        }
        let launcher = Rc::clone(self);
        let tick = Closure::<dyn FnMut()>::new(move || launcher.tick());
        self.window
            .set_interval_with_callback_and_timeout_and_arguments_0(
                tick.as_ref().unchecked_ref(),
                TICK,
            )
            .map_err(js)?;
        tick.forget();
        // The page going: the world saves everyone in game, if it can in
        // time.
        let launcher = Rc::clone(self);
        let leaving = Closure::<dyn FnMut()>::new(move || {
            let served = launcher
                .state
                .borrow()
                .playing
                .as_ref()
                .map(|playing| Rc::clone(&playing.served));
            if let Some(served) = served {
                served.stop();
            }
        });
        self.window
            .add_event_listener_with_callback("pagehide", leaving.as_ref().unchecked_ref())
            .map_err(js)?;
        leaving.forget();
        Ok(())
    }

    /// Runs `act`, an action that takes a while, holding clicks until it
    /// ends.
    fn spawn<F, A>(self: &Rc<Self>, act: A)
    where
        A: FnOnce(Rc<Self>) -> F + 'static,
        F: Future<Output = ()> + 'static,
    {
        // Held at once: the task starts later, and a second click may come
        // first.
        self.state.borrow_mut().busy = true;
        let launcher = Rc::clone(self);
        wasm_bindgen_futures::spawn_local(async move {
            act(Rc::clone(&launcher)).await;
            launcher.state.borrow_mut().busy = false;
        });
    }

    /// Shows `stage`, saying it in the line screen readers read.
    fn set_stage(self: &Rc<Self>, stage: Stage) {
        {
            let mut ui = self.ui.borrow_mut();
            show(&mut ui, &stage, &self.look, Host::Page);
            let status = ui.text("launcher.status").unwrap_or_default();
            // Not the clocks, which change every second.
            let detail = match stage {
                Stage::Importing { .. } | Stage::Hosting { .. } => "",
                _ => ui.text("launcher.detail").unwrap_or_default(),
            };
            let said = if detail.is_empty() {
                status.to_owned()
            } else {
                format!("{status}. {detail}")
            };
            if self.said.text_content().as_deref() != Some(said.as_str()) {
                self.said.set_text_content(Some(&said));
            }
        }
        self.state.borrow_mut().stage = stage;
        self.redraw();
    }

    /// Asks for a frame, if none is asked for yet.
    fn redraw(self: &Rc<Self>) {
        if self.framing.replace(true) {
            return;
        }
        let launcher = Rc::downgrade(self);
        let frame = Closure::once_into_js(move || {
            if let Some(launcher) = launcher.upgrade() {
                launcher.framing.set(false);
                launcher.draw();
            }
        });
        if self
            .window
            .request_animation_frame(frame.unchecked_ref())
            .is_err()
        {
            self.framing.set(false);
        }
    }

    fn draw(&self) {
        if !self.state.borrow().shown {
            return;
        }
        let drawn = self.canvas.borrow_mut().draw(&mut self.ui.borrow_mut());
        if let Err(error) = drawn {
            log(&format!("drawing the launcher: {error:#}"));
        }
    }

    /// The page's input, while the launcher shows: true if it took it.
    fn input(self: &Rc<Self>, input: Input) -> bool {
        let (shown, saves, main) = {
            let state = self.state.borrow();
            (
                state.shown,
                matches!(state.stage, Stage::Saves { .. }),
                main_action(&state.stage),
            )
        };
        if !shown {
            return false;
        }
        let mut taken = true;
        let mut chosen = None;
        match input {
            Input::Resized => self.canvas.borrow_mut().fit(&mut self.ui.borrow_mut()),
            Input::Wheel(lines) if saves => {
                // Up the wheel, up the list.
                if lines.abs() >= 0.5 {
                    self.scroll(if lines > 0.0 { -1 } else { 1 });
                }
            }
            input => {
                let mut ui = self.ui.borrow_mut();
                match input {
                    Input::Moved(x, y) => ui.pointer_moved(x, y),
                    Input::Left => ui.pointer_left(),
                    Input::Pressed => taken = ui.press(),
                    Input::Released => taken = ui.release(),
                    Input::Wheel(lines) => taken = ui.wheel(lines),
                    Input::Key { key, text, enter } => {
                        let used = key.is_some_and(|key| ui.key(key))
                            || text.as_deref().is_some_and(|text| ui.text_input(text));
                        if !used && enter {
                            chosen = main;
                        }
                        taken = used || chosen.is_some();
                    }
                    Input::Paste(text) => taken = ui.paste(&text),
                    Input::Resized => {}
                }
            }
        }
        let events = self.ui.borrow_mut().take_events();
        let naming = matches!(self.state.borrow().stage, Stage::Naming { .. });
        for event in events {
            let asked = match event {
                UiEvent::Clicked(id) => action(&id),
                UiEvent::Submitted { .. } if naming => Some(Action::Create),
                UiEvent::Cancelled(_) if naming => Some(Action::Back),
                _ => None,
            };
            if asked.is_some() {
                chosen = asked;
                break;
            }
        }
        if let Some(action) = chosen {
            self.act(action);
        }
        self.redraw();
        taken
    }

    /// Does what a click or Enter asks.
    fn act(self: &Rc<Self>, action: Action) {
        let (busy, stage, retry, world, deleting) = {
            let state = self.state.borrow();
            (
                state.busy,
                state.stage.clone(),
                state.retry,
                state.world.clone(),
                state.deleting.clone(),
            )
        };
        if busy {
            return;
        }
        log(&format!("the player chose {action:?}"));
        match action {
            Action::Play => match stage {
                Stage::Saves { .. } => {
                    if let Some(name) = self.selected() {
                        self.spawn(move |launcher| launcher.host(name));
                    }
                }
                Stage::Ready { .. } | Stage::GameFailed { .. } => {
                    self.spawn(|launcher| launcher.launch());
                }
                _ => {}
            },
            Action::Saves => self.spawn(|launcher| launcher.show_worlds(None)),
            Action::NewSave => self.naming(None),
            Action::Create => self.spawn(|launcher| launcher.create()),
            Action::Delete => {
                if let (Stage::Saves { .. }, Some(name)) = (&stage, self.selected()) {
                    self.set_stage(Stage::Confirm { name });
                }
            }
            Action::ConfirmDelete => {
                if let Stage::Confirm { name } = stage {
                    self.spawn(move |launcher| launcher.delete(name));
                }
            }
            Action::Back => self.back(&stage),
            Action::Pick(at) => {
                let picked = {
                    let mut state = self.state.borrow_mut();
                    let index = state.first + at;
                    let there = index < state.worlds.len();
                    if there {
                        state.selected = Some(index);
                    }
                    there
                };
                if picked {
                    self.show_worlds_stage();
                }
            }
            Action::Up => self.scroll(-1),
            Action::Down => self.scroll(1),
            Action::Import => self.spawn(|launcher| launcher.import()),
            // While the click's activation lasts, as the pickers want.
            Action::BrowseClient => self.folder.click(),
            Action::BrowseKeys => self.keys.click(),
            Action::Stop => self.stop_import(),
            Action::ImportAgain => self.ask(None),
            Action::RemoveImport => self.spawn(|launcher| launcher.remove_import()),
            Action::Retry => match retry {
                Retry::Ask => self.ask(None),
                Retry::Read => self.spawn(|launcher| launcher.show_worlds(None)),
                Retry::World => {
                    if let Some(name) = world {
                        self.spawn(move |launcher| launcher.host(name));
                    }
                }
                Retry::Delete => {
                    if let Some(name) = deleting {
                        self.spawn(move |launcher| launcher.delete(name));
                    }
                }
                Retry::Play => self.spawn(|launcher| launcher.launch()),
            },
            Action::Previous | Action::Close => {}
        }
    }

    /// Back: to the ready screen from the worlds, the question for the
    /// client and a failure; to the worlds from a new world, the question
    /// before one is deleted and a world's failure.
    fn back(self: &Rc<Self>, stage: &Stage) {
        match stage {
            Stage::Saves { .. }
            | Stage::Asking { .. }
            | Stage::GameFailed { .. }
            | Stage::Failed { .. } => {
                if self.state.borrow().kept == Kept::Current {
                    self.ready(Vec::new());
                } else {
                    self.ask(None);
                }
            }
            Stage::Naming { .. } | Stage::Confirm { .. } | Stage::SaveFailed { .. } => {
                self.spawn(|launcher| launcher.show_worlds(None));
            }
            _ => {}
        }
    }

    /// The ready screen: Singleplayer and Multiplayer, saying `notes`.
    fn ready(self: &Rc<Self>, notes: Vec<String>) {
        self.set_stage(Stage::Ready {
            version: None,
            notes,
            saves: true,
        });
    }

    /// The question for the client, saying `problem`, else what the browser
    /// holds if it isn't a current import.
    fn ask(self: &Rc<Self>, problem: Option<String>) {
        let kept = self.state.borrow().kept.clone();
        self.state.borrow_mut().retry = Retry::Ask;
        self.set_stage(Stage::Asking {
            problem: problem.or_else(|| kept.problem()),
            remove: kept != Kept::Nothing,
            back: kept == Kept::Current,
        });
    }

    /// A picker took a folder or a file (`keys`): its box says what.
    fn picked(self: &Rc<Self>, keys: bool) {
        let (picker, id, none) = if keys {
            (&self.keys, "launcher.keys.picked.text", "No file picked")
        } else {
            (
                &self.folder,
                "launcher.client.picked.text",
                "No folder picked",
            )
        };
        let files: Vec<web_sys::File> = picker
            .files()
            .map(|files| (0..files.length()).filter_map(|i| files.get(i)).collect())
            .unwrap_or_default();
        let size = files.iter().map(|file| file.size()).sum::<f64>() as u64;
        let text = match files.first() {
            None => none.to_owned(),
            Some(file) if keys => format!("{} · {}", cut(&file.name()), size_text(size)),
            Some(file) => {
                // `webkitRelativePath`: the folder picked, then the file's
                // path in it; else its name, as the import reads it.
                let path = js_sys::Reflect::get(file, &"webkitRelativePath".into())
                    .ok()
                    .and_then(|path| path.as_string())
                    .filter(|path| !path.is_empty())
                    .unwrap_or_else(|| file.name());
                let folder = path.split('/').next().unwrap_or_default();
                format!(
                    "{} · {} files · {}",
                    cut(folder),
                    files.len(),
                    size_text(size)
                )
            }
        };
        self.ui.borrow_mut().set_text(id, &text);
        self.redraw();
    }

    /// Imports the picked folder with the picked keys.
    async fn import(self: Rc<Self>) {
        if let Err(error) = self.start_import().await {
            self.state.borrow_mut().import = None;
            self.import_failed(&format!("{error:#}"));
        }
    }

    async fn start_import(self: &Rc<Self>) -> Result<()> {
        let Some(files) = self.folder.files().filter(|files| files.length() > 0) else {
            self.ask(Some("Pick your client folder first".to_owned()));
            return Ok(());
        };
        let Some(keys) = self.keys.files().and_then(|files| files.get(0)) else {
            self.ask(Some("Pick your keys file first".to_owned()));
            return Ok(());
        };
        let why = self.state.borrow().kept.why();
        self.state.borrow_mut().since = now(&self.window);
        self.set_stage(Stage::Importing {
            why: why.to_owned(),
            line: "getting ready".to_owned(),
            seconds: 0,
            share: Some(0.0),
        });
        let keys = JsFuture::from(keys.text())
            .await
            .map_err(js)?
            .as_string()
            .context("the keys file is not text")?;
        let size = (0..files.length())
            .filter_map(|i| files.get(i))
            .map(|file| file.size())
            .sum();
        let (note, tight) = importing::make_room(files.length(), size).await?;
        log(&note);
        // What it held is gone; until the import's index is written, it
        // holds an unfinished one.
        self.state.borrow_mut().kept = Kept::Unfinished;
        let heard = Rc::downgrade(self);
        let import = Importing::start(&files, keys, self.helpers, move |said| {
            if let Some(launcher) = heard.upgrade() {
                launcher.import_heard(said);
            }
        })?;
        self.state.borrow_mut().import = Some(import);
        if tight {
            self.set_line("your client may not fit in the room this browser gives the page");
        }
        Ok(())
    }

    /// What the import's worker said.
    fn import_heard(self: &Rc<Self>, heard: importing::Heard) {
        match heard {
            importing::Heard::Progress { text, share } => {
                let mut stage = self.state.borrow().stage.clone();
                if let Stage::Importing {
                    line, share: was, ..
                } = &mut stage
                {
                    *line = text;
                    // Never back.
                    *was = Some(was.unwrap_or(0.0).max(share));
                    self.set_stage(stage);
                }
            }
            importing::Heard::Said(line) => log(&line),
            importing::Heard::Done(report) => {
                let seconds = self.seconds();
                self.state.borrow_mut().import = None;
                log(&format!("the import, in {seconds} s: {report}"));
                self.spawn(move |launcher| launcher.imported(seconds));
            }
            importing::Heard::Failed(why) => {
                self.state.borrow_mut().import = None;
                self.import_failed(&why);
            }
        }
    }

    /// The import is done: the ready screen, saying how long it took.
    async fn imported(self: Rc<Self>, seconds: u64) {
        match Kept::now(true).await {
            Ok(kept) => {
                self.state.borrow_mut().kept = kept.clone();
                if kept == Kept::Current {
                    self.ready(vec![format!(
                        "Your client is imported, in {}:{:02}",
                        seconds / 60,
                        seconds % 60
                    )]);
                } else {
                    self.ask(None);
                }
            }
            Err(error) => self.failed("The import can't be read", &error, Retry::Ask),
        }
    }

    fn import_failed(self: &Rc<Self>, why: &str) {
        self.state.borrow_mut().kept = Kept::Unfinished;
        self.state.borrow_mut().retry = Retry::Ask;
        self.set_stage(Stage::Failed {
            what: "The import failed".to_owned(),
            why: vec![
                why.to_owned(),
                "The import is unfinished: Try again imports again.".to_owned(),
            ],
            play: false,
            previous: false,
        });
    }

    /// Stop: ends the import, leaving an unfinished one.
    fn stop_import(self: &Rc<Self>) {
        let import = self.state.borrow_mut().import.take();
        if import.is_some() {
            drop(import);
            self.state.borrow_mut().kept = Kept::Unfinished;
            self.ask(Some("Stopped: the import is unfinished".to_owned()));
        }
    }

    /// Remove the import: takes it away from the browser.
    async fn remove_import(self: Rc<Self>) {
        match stored::remove().await {
            Ok(()) => {
                self.state.borrow_mut().kept = Kept::Nothing;
                self.ask(Some("The import is removed from this browser".to_owned()));
            }
            Err(error) => self.failed("The import can't be removed", &error, Retry::Ask),
        }
    }

    /// Shows what failed, which Try again does again.
    fn failed(self: &Rc<Self>, what: &str, error: &anyhow::Error, retry: Retry) {
        self.state.borrow_mut().retry = retry;
        self.set_stage(Stage::Failed {
            what: what.to_owned(),
            why: vec![format!("{error:#}")],
            play: false,
            previous: false,
        });
    }

    /// Shows what failed of the worlds, which Try again does again.
    fn world_failed(self: &Rc<Self>, what: &str, why: Vec<String>, retry: Retry) {
        self.state.borrow_mut().retry = retry;
        self.set_stage(Stage::SaveFailed {
            what: what.to_owned(),
            why,
        });
    }

    /// Lists the worlds, `chosen` chosen if given, else the one chosen
    /// before, else the first.
    async fn show_worlds(self: Rc<Self>, chosen: Option<String>) {
        if self.state.borrow().kept != Kept::Current {
            return self.ask(None);
        }
        let worlds = match world_files::list().await {
            Ok(worlds) => worlds,
            Err(error) => {
                return self.world_failed(
                    "The worlds can't be read",
                    vec![format!("{error:#}")],
                    Retry::Read,
                );
            }
        };
        {
            let mut state = self.state.borrow_mut();
            let before = state
                .selected
                .and_then(|at| state.worlds.get(at))
                .map(|world| world.name.clone());
            let named = |name: &str| worlds.iter().position(|world| world.name == name);
            let selected = chosen
                .as_deref()
                .and_then(named)
                .or_else(|| before.as_deref().and_then(named))
                .or((!worlds.is_empty()).then_some(0));
            state.first = first_row(state.first, selected, worlds.len());
            state.selected = selected;
            state.worlds = worlds;
        }
        self.show_worlds_stage();
    }

    fn show_worlds_stage(self: &Rc<Self>) {
        let stage = {
            let mut state = self.state.borrow_mut();
            Stage::Saves {
                rows: state
                    .worlds
                    .iter()
                    .map(|world| SaveRow {
                        name: world.name.clone(),
                        detail: world.detail(),
                    })
                    .collect(),
                first: state.first,
                selected: state.selected,
                note: state.note.take(),
            }
        };
        self.set_stage(stage);
    }

    /// Moves the worlds' page by `rows`.
    fn scroll(self: &Rc<Self>, rows: isize) {
        {
            let mut state = self.state.borrow_mut();
            let last = state.worlds.len().saturating_sub(m2_launcher_ui::ROWS);
            state.first = state.first.saturating_add_signed(rows).min(last);
        }
        self.show_worlds_stage();
    }

    /// The world chosen's name.
    fn selected(&self) -> Option<String> {
        let state = self.state.borrow();
        state
            .selected
            .and_then(|at| state.worlds.get(at))
            .map(|world| world.name.clone())
    }

    /// Asks for a new world's name, the field emptied (the stage gives it
    /// the keyboard).
    fn naming(self: &Rc<Self>, problem: Option<String>) {
        if problem.is_none() {
            self.ui.borrow_mut().set_text("launcher.save.name", "");
        }
        self.set_stage(Stage::Naming { problem });
    }

    /// Makes the world named in the field, and chooses it.
    async fn create(self: Rc<Self>) {
        let typed = self
            .ui
            .borrow()
            .text("launcher.save.name")
            .unwrap_or_default()
            .to_owned();
        let listed = self.state.borrow().worlds.clone();
        match world_files::create(&typed, &listed).await {
            Ok(name) => {
                log(&format!("made the world {name}"));
                self.show_worlds(Some(name)).await;
            }
            Err(error) => self.naming(Some(format!("{error:#}"))),
        }
    }

    /// Deletes the world `name`, then shows the worlds saying so.
    async fn delete(self: Rc<Self>, name: String) {
        match world_files::remove(&name).await {
            Ok(()) => {
                log(&format!("deleted the world {name}"));
                {
                    let mut state = self.state.borrow_mut();
                    state.deleting = None;
                    state.note = Some(format!("The world {name} is deleted"));
                }
                self.show_worlds(None).await;
            }
            Err(error) => {
                self.state.borrow_mut().deleting = Some(name.clone());
                self.world_failed(
                    &format!("The world {name} can't be deleted"),
                    vec![format!("{error:#}")],
                    Retry::Delete,
                );
            }
        }
    }

    /// Plays the world `name`: its worker, then the game.
    async fn host(self: Rc<Self>, name: String) {
        if self.state.borrow().played {
            return self.reload(&format!(
                "?singleplayer={}",
                String::from(js_sys::encode_uri_component(&name))
            ));
        }
        {
            let mut state = self.state.borrow_mut();
            state.world = Some(name.clone());
            state.retry = Retry::World;
            state.since = now(&self.window);
        }
        self.set_stage(Stage::Hosting {
            step: format!("Starting the world {name}"),
            line: String::new(),
            seconds: 0,
        });
        if let Err(error) = self.start_world(&name).await {
            self.come_back();
            self.world_failed(
                &format!("The world {name} didn't start"),
                vec![format!("{error:#}")],
                Retry::World,
            );
        }
    }

    async fn start_world(self: &Rc<Self>, name: &str) -> Result<()> {
        // Checked here first, to say what is missing in the player's words;
        // the world's worker checks again.
        world_files::open(name).await?;
        if self.state.borrow().kept != Kept::Current {
            bail!("this browser's import has no server content for a world: import again");
        }
        let started = now(&self.window);
        let channel = MessageChannel::new().map_err(js)?;
        let heard = Rc::downgrade(self);
        let served = Served::start(name, &channel, move |said| {
            if let Some(launcher) = heard.upgrade() {
                launcher.world_heard(said);
            }
        })
        .await?;
        log(&format!(
            "the world {name} started in {:.1} s",
            (now(&self.window) - started) / 1000.0
        ));
        self.state.borrow_mut().playing = Some(Playing {
            name: name.to_owned(),
            served: Rc::clone(&served),
            ended: None,
            error: None,
            failed: None,
        });
        self.set_step("Starting the game");
        let world = Some((name.to_owned(), channel.port1()));
        let played = self.play(None, world).await;
        if played.is_err() {
            // The game never started: nothing in the world to save.
            served.end();
            self.state.borrow_mut().playing = None;
        }
        played
    }

    /// Multiplayer: the game from its Servers board.
    async fn launch(self: Rc<Self>) {
        if self.state.borrow().played {
            let query = match &self.server {
                Some(server) => format!(
                    "?play={}",
                    String::from(js_sys::encode_uri_component(server))
                ),
                None => "?play".to_owned(),
            };
            return self.reload(&query);
        }
        {
            let mut state = self.state.borrow_mut();
            state.retry = Retry::Play;
            state.since = now(&self.window);
        }
        self.set_stage(Stage::Hosting {
            step: "Starting the game".to_owned(),
            line: String::new(),
            seconds: 0,
        });
        let official = self.server.clone().map(play_page::official);
        if let Err(error) = self.play(official, None).await {
            self.come_back();
            self.failed("The game didn't start", &error, Retry::Play);
        }
    }

    /// Starts the game in the page's canvas, then makes way for it.
    async fn play(
        self: &Rc<Self>,
        official: Option<(String, String)>,
        world: Option<(String, web_sys::MessagePort)>,
    ) -> Result<()> {
        self.state.borrow_mut().played = true;
        let launcher = Rc::downgrade(self);
        let ended: Ended = Box::new(move |error| {
            if let Some(launcher) = launcher.upgrade() {
                launcher.game_ended(error);
            }
        });
        let say = |line: &str| self.set_line(line);
        play_page::play(
            self.window.clone(),
            self.view.clone(),
            official,
            world,
            ended,
            &say,
        )
        .await?;
        self.state.borrow_mut().shown = false;
        self.set_class(PLAYING);
        Ok(())
    }

    /// The game ended, with why if it failed: a world is saved first, then
    /// the worlds show; else the ready screen, or what failed.
    fn game_ended(self: &Rc<Self>, error: Option<anyhow::Error>) {
        self.come_back();
        let ended = match &error {
            Some(error) => format!("The game stopped: {error:#}"),
            None => "You left the game.".to_owned(),
        };
        log(&ended);
        let world = {
            let mut state = self.state.borrow_mut();
            state.since = now(&self.window);
            state.playing.as_mut().map(|playing| {
                playing.ended = Some(ended.clone());
                playing.error = error.as_ref().map(|error| format!("{error:#}"));
                (
                    playing.name.clone(),
                    Rc::clone(&playing.served),
                    playing.failed.clone(),
                )
            })
        };
        match (world, error) {
            (Some((name, served, None)), _) => {
                self.set_stage(Stage::Hosting {
                    step: format!("Saving the world {name}"),
                    line: String::new(),
                    seconds: 0,
                });
                served.stop();
            }
            (Some((name, served, Some(failed))), _) => {
                served.end();
                self.state.borrow_mut().playing = None;
                self.world_failed(
                    &format!("The world {name} stopped"),
                    vec![ended, failed],
                    Retry::World,
                );
            }
            (None, None) => self.ready(vec![ended]),
            (None, Some(error)) => {
                self.state.borrow_mut().retry = Retry::Play;
                self.set_stage(Stage::GameFailed {
                    code: None,
                    lines: vec![format!("{error:#}")],
                    previous: false,
                });
            }
        }
    }

    /// What the world's worker said while it served.
    fn world_heard(self: &Rc<Self>, heard: hosting::Heard) {
        match heard {
            hosting::Heard::Said(text) => {
                log(&text);
                self.set_line(&text);
            }
            hosting::Heard::Saved => {
                let Some(playing) = self.state.borrow_mut().playing.take() else {
                    return;
                };
                playing.served.end();
                log(&format!("the world {} is saved", playing.name));
                let name = playing.name;
                match playing.error {
                    // Why, in full, with Try again and Back.
                    Some(error) => self.world_failed(
                        "The game stopped",
                        vec![error, format!("The world {name} is saved.")],
                        Retry::World,
                    ),
                    None => {
                        self.state.borrow_mut().note =
                            Some("You left the game. The world is saved.".to_owned());
                        self.spawn(move |launcher| launcher.show_worlds(Some(name)));
                    }
                }
            }
            hosting::Heard::Failed(text) => {
                log(&format!("the world stopped: {text}"));
                let shown = self.state.borrow().shown;
                if !shown {
                    // Said once the game ends.
                    if let Some(playing) = self.state.borrow_mut().playing.as_mut() {
                        playing.failed = Some(text);
                    }
                    return;
                }
                let Some(playing) = self.state.borrow_mut().playing.take() else {
                    return;
                };
                playing.served.end();
                let why = playing.ended.into_iter().chain([text]).collect();
                self.world_failed(
                    &format!("The world {} wasn't saved", playing.name),
                    why,
                    Retry::World,
                );
            }
        }
    }

    /// The launcher again, the game's canvas behind it.
    fn come_back(self: &Rc<Self>) {
        self.state.borrow_mut().shown = true;
        self.set_class(SHOWING);
        self.canvas.borrow_mut().fit(&mut self.ui.borrow_mut());
        self.redraw();
    }

    fn set_class(&self, class: &str) {
        if let Some(root) = self.document.document_element() {
            root.set_class_name(class);
        }
    }

    /// The page again at `query`, which plays at once: the game's event
    /// loop starts once a page.
    fn reload(&self, query: &str) {
        if let Err(error) = self.window.location().set_search(query) {
            log(&format!("loading {query}: {:#}", js(error)));
        }
    }

    /// The importing or starting screen's line.
    fn set_line(self: &Rc<Self>, new: &str) {
        let mut stage = self.state.borrow().stage.clone();
        if let Stage::Importing { line, .. } | Stage::Hosting { line, .. } = &mut stage {
            new.clone_into(line);
            self.set_stage(stage);
        }
    }

    /// The starting screen's step, its line emptied.
    fn set_step(self: &Rc<Self>, new: &str) {
        let mut stage = self.state.borrow().stage.clone();
        if let Stage::Hosting { step, line, .. } = &mut stage {
            new.clone_into(step);
            line.clear();
            self.set_stage(stage);
        }
    }

    /// Seconds since the import or the start began.
    fn seconds(&self) -> u64 {
        let since = self.state.borrow().since;
        ((now(&self.window) - since) / 1000.0).max(0.0) as u64
    }

    /// The import's or the start's clock goes on.
    fn tick(self: &Rc<Self>) {
        let mut stage = self.state.borrow().stage.clone();
        let seconds = self.seconds();
        match &mut stage {
            Stage::Importing { seconds: shown, .. } | Stage::Hosting { seconds: shown, .. }
                if *shown != seconds =>
            {
                *shown = seconds;
            }
            _ => return,
        }
        if self.state.borrow().shown {
            self.set_stage(stage);
        }
    }
}

/// A name cut to fit a picked box, with an ellipsis.
fn cut(name: &str) -> String {
    if name.chars().count() <= PICKED_NAME {
        return name.to_owned();
    }
    let kept: String = name.chars().take(PICKED_NAME - 1).collect();
    format!("{kept}…")
}

/// The game's look: `window.toml` beside the page, with its picture; else,
/// or when it can't be read, the launcher's own.
async fn look(window: &Window) -> Look {
    match read_look(window).await {
        Ok(look) => look,
        Err(error) => {
            log(&format!(
                "the launcher's look: {error:#}; the launcher's own instead"
            ));
            Look::default()
        }
    }
}

async fn read_look(window: &Window) -> Result<Look> {
    let Some(bytes) = fetch(window, VERSION_WINDOW, MAX_WINDOW_FILE).await? else {
        return Ok(Look::default());
    };
    let text = String::from_utf8(bytes).context("window.toml is not UTF-8")?;
    let settings = WindowLook::parse_version(&text).context("window.toml")?;
    let picture = match &settings.picture {
        None => None,
        Some(name) => {
            let name = picture_beside(name).map_err(anyhow::Error::msg)?;
            let bytes = fetch(window, name, MAX_PICTURE as usize)
                .await?
                .with_context(|| format!("{name} is not beside the page"))?;
            m2_render::png::decode_any(&bytes).with_context(|| name.to_owned())?;
            Some(bytes)
        }
    };
    Ok(Look::new(&settings, picture))
}

/// A file beside the page, at most `most` bytes; none where there is no
/// such file.
async fn fetch(window: &Window, name: &str, most: usize) -> Result<Option<Vec<u8>>> {
    let response: Response = JsFuture::from(window.fetch_with_str(name))
        .await
        .map_err(js)
        .with_context(|| format!("fetching {name}"))?
        .dyn_into()
        .map_err(|_| anyhow!("fetching {name}: not a response"))?;
    if response.status() == 404 {
        return Ok(None);
    }
    if !response.ok() {
        bail!("fetching {name}: HTTP {}", response.status());
    }
    let buffer = JsFuture::from(response.array_buffer().map_err(js)?)
        .await
        .map_err(js)?;
    let bytes = js_sys::Uint8Array::new(&buffer);
    if bytes.length() as usize > most {
        bail!("{name} is larger than {} kB", most / 1000);
    }
    Ok(Some(bytes.to_vec()))
}

fn log(text: &str) {
    web_sys::console::log_1(&JsValue::from_str(text));
}
