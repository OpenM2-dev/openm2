//! A world the page serves itself, in a worker of the page (`server.js`,
//! started by the launcher's page, `hosting`): the server core, stepped by
//! `m2_server::page::PageWorld`, on the server's content from the browser's
//! import of the player's client (`stored::CONTENT`), with its world kept
//! in the browser's storage (`world_files`). The game stays on the page's
//! thread, so loading the content and placing the monsters never holds up
//! a frame.
//!
//! - **Its first message** comes from the page that started it, the only
//!   one that can post to it: the page's compiled module (for `server.js`),
//!   the world's name, and the port the page's game reaches it through. It
//!   takes no address from a message.
//! - **Connections** follow `m2_net::web::local`: each comes on that port
//!   as `auth` or `game` with a channel of its own; the worker answers
//!   `open` on it, then bytes go both ways as `ArrayBuffer`s, and `close`
//!   ends it from either side. Anything else closes it.
//! - **Its world** is read when it starts. It holds the browser's handles
//!   on `world.json` and `world.json.tmp` for as long as it runs, so a
//!   second tab can't open the same world. After each change it writes
//!   the whole file to the temporary file, then over `world.json`, then
//!   empties the temporary file: the browser's storage can't rename a file
//!   held open. On opening, a temporary file holding a whole world is the
//!   newer and wins; a torn one is left out.
//! - **Time** is the browser's clock, ticking every
//!   `m2_server::page::TICK` milliseconds.
//!
//! It tells the page `{kind, text}`: `ready` once its world is open,
//! `failed` with why it couldn't open it, `said` when a write failed, and
//! `saved` once the page's `shutdown` has saved everyone in game; then
//! the page ends it.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Arc;

use anyhow::{Context, Result, anyhow, bail};
use m2_net::web::local;
use m2_server::page::{
    ConnId, Listener, MAX_FILE, Millis, OpenError, Out, PageWorld, PublicKey, TICK, check_file,
};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    DedicatedWorkerGlobalScope, FileSystemDirectoryHandle, FileSystemFileHandle,
    FileSystemGetFileOptions, FileSystemReadWriteOptions, FileSystemSyncAccessHandle, MessageEvent,
    MessagePort,
};

use crate::page::js;
use crate::stored;
use crate::world_files::{self, TEMP_FILE, WORLD_FILE, in_use, random_bytes};

/// The page's word that ends the world: everyone in game is saved.
pub(crate) const SHUTDOWN: &str = "shutdown";

/// How long a world held open elsewhere is tried again, in milliseconds:
/// a page just reloaded may still be letting go of it.
const HELD_PATIENCE: f64 = 3_000.0;

/// The worker's start (`server.js`), with the page's first message
/// `{name, port}`: it opens the world, then says whether it could.
#[wasm_bindgen]
pub fn server_worker(start: JsValue) {
    wasm_bindgen_futures::spawn_local(async move {
        match open(&start).await {
            Ok(()) => tell("ready", ""),
            Err(error) => tell("failed", &format!("{error:#}")),
        }
    });
}

/// Tells the page `{kind, text}`.
fn tell(kind: &str, text: &str) {
    let message = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&message, &"kind".into(), &kind.into());
    let _ = js_sys::Reflect::set(&message, &"text".into(), &text.into());
    let _ = scope().post_message(&message);
}

fn scope() -> DedicatedWorkerGlobalScope {
    js_sys::global().unchecked_into()
}

/// The browser's clock, in milliseconds.
fn clock() -> f64 {
    scope().performance().map_or(0.0, |p| p.now())
}

/// A world being served.
struct Serving {
    world: PageWorld,
    files: WorldFiles,
    /// The browser's clock when the world opened: its time starts there.
    opened: f64,
    /// Each connection's port, and what listens on it.
    conns: BTreeMap<ConnId, Link>,
    /// False once the page's `shutdown` came: the world takes nothing more.
    running: bool,
    /// False while the last write failed.
    kept: bool,
    /// The world's file whose write failed, while no change came after it:
    /// written again when the world closes.
    unsaved: Option<Vec<u8>>,
    /// Connections closed, their ports silent: what listened on them goes
    /// at the next tick, never from inside its own call.
    retired: Vec<Link>,
}

/// A connection of the page's game.
struct Link {
    port: MessagePort,
    _message: Closure<dyn FnMut(MessageEvent)>,
}

type Shared = Rc<RefCell<Serving>>;

/// Opens the world of the page's message and starts serving it.
async fn open(start: &JsValue) -> Result<()> {
    let name = js_sys::Reflect::get(start, &"name".into())
        .map_err(js)?
        .as_string()
        .context("the page named no world")?;
    let port: MessagePort = js_sys::Reflect::get(start, &"port".into())
        .map_err(js)?
        .dyn_into()
        .map_err(|_| anyhow!("the page gave no port for its game"))?;
    let (folder, save) = world_files::open(&name).await?;
    let files = WorldFiles::open(&folder, &name).await?;

    let import = stored::current().await?;
    if let Err(why) = import.content_current().await {
        bail!(
            "This browser's import has no server content for a world ({why}): ?import imports \
             your client again."
        );
    }
    let started = clock();
    let content = m2_server::content::load_files(import.content_files().await?)
        .map_err(|error| anyhow!("The import's server content doesn't load: {error}"))?;
    let loaded = clock();

    let owner = PublicKey::from_bytes(save.owner);
    let epoch = (js_sys::Date::now() / 1000.0) as u64;
    let content = Arc::new(content);
    let open = |file: Option<&[u8]>| -> Result<PageWorld> {
        PageWorld::open(Arc::clone(&content), file, owner, random_bytes()?, epoch)
            .map_err(|error| anyhow!("The world {name} can't be played: {error}"))
    };
    let world = match files.read()? {
        Saved::Newer(bytes) => {
            let world = open(Some(&bytes))?;
            // The write that was cut short, finished.
            files.write(&bytes)?;
            world
        }
        Saved::Kept(bytes) => open(Some(&bytes))?,
        Saved::None => open(None)?,
    };
    log(&format!(
        "the world {name}: its content loaded in {:.1} s, the world opened in {:.1} s",
        (loaded - started) / 1000.0,
        (clock() - loaded) / 1000.0
    ));

    let serving: Shared = Rc::new(RefCell::new(Serving {
        world,
        files,
        opened: clock(),
        conns: BTreeMap::new(),
        running: true,
        kept: true,
        unsaved: None,
        retired: Vec::new(),
    }));
    listen(&serving, &port);
    tick(&serving)?;
    control(&serving);
    Ok(())
}

/// Takes the page's game's connections from `port`, for as long as the
/// worker lives.
fn listen(serving: &Shared, port: &MessagePort) {
    let shared = Rc::clone(serving);
    let on_message = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
        let theirs = event.ports().get(0).dyn_into::<MessagePort>().ok();
        let listener = match event.data().as_string().as_deref() {
            Some(local::AUTH) => Some(Listener::Auth),
            Some(local::GAME) => Some(Listener::Game),
            _ => None,
        };
        match (listener, theirs) {
            (Some(listener), Some(theirs)) => accept(&shared, listener, theirs),
            (_, Some(theirs)) => theirs.close(),
            _ => {}
        }
    });
    port.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
    on_message.forget();
}

/// A connection of the page's game, on its own `port`.
fn accept(serving: &Shared, listener: Listener, port: MessagePort) {
    let mut state = serving.borrow_mut();
    if !state.running {
        port.close();
        return;
    }
    let now = state.now();
    let conn = state.world.accept(now, listener);
    let shared = Rc::clone(serving);
    let on_message = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
        let data = event.data();
        let mut state = shared.borrow_mut();
        let now = state.now();
        if let Some(buffer) = data.dyn_ref::<js_sys::ArrayBuffer>() {
            let bytes = js_sys::Uint8Array::new(buffer).to_vec();
            state.world.received(now, conn, &bytes);
        } else {
            // `close`, or something no game says: either way it ends.
            if data.as_string().as_deref() != Some(local::CLOSE) {
                state.say_close(conn);
            }
            state.retire(conn);
            state.world.closed(now, conn);
        }
        state.carry_out();
    });
    port.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
    // Said before anything the world sends it.
    let _ = port.post_message(&JsValue::from_str(local::OPEN));
    state.conns.insert(
        conn,
        Link {
            port,
            _message: on_message,
        },
    );
    state.carry_out();
}

/// Ticks the world every [`TICK`] milliseconds, for as long as it runs.
fn tick(serving: &Shared) -> Result<()> {
    let shared = Rc::clone(serving);
    let on_tick = Closure::<dyn FnMut()>::new(move || {
        let mut state = shared.borrow_mut();
        state.retired.clear();
        if state.running {
            let now = state.now();
            state.world.tick(now);
            state.carry_out();
        }
    });
    scope()
        .set_interval_with_callback_and_timeout_and_arguments_0(
            on_tick.as_ref().unchecked_ref(),
            TICK as i32,
        )
        .map_err(js)?;
    on_tick.forget();
    Ok(())
}

/// Listens for the page's `shutdown`: everyone in game is saved, the
/// world's files let go, and the page told.
fn control(serving: &Shared) {
    let shared = Rc::clone(serving);
    let on_message = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
        if event.data().as_string().as_deref() != Some(SHUTDOWN) {
            return;
        }
        let mut state = shared.borrow_mut();
        if !state.running {
            return;
        }
        let now = state.now();
        state.world.shutdown(now);
        if !state.carry_out()
            && let Some(bytes) = state.unsaved.take()
        {
            // No change at the end: the last one, whose write failed, is
            // tried once more.
            state.write(Ok(bytes));
        }
        state.running = false;
        let conns: Vec<ConnId> = state.conns.keys().copied().collect();
        for conn in conns {
            state.retire(conn);
        }
        state.files.close();
        if state.kept {
            tell("saved", "");
        } else {
            tell("failed", "The world's last changes couldn't be kept.");
        }
    });
    scope().set_onmessage(Some(on_message.as_ref().unchecked_ref()));
    on_message.forget();
}

impl Serving {
    /// The world's time: milliseconds since it opened.
    fn now(&self) -> Millis {
        Millis((clock() - self.opened).max(0.0) as u64)
    }

    /// Tells a connection it is closed.
    fn say_close(&self, conn: ConnId) {
        if let Some(link) = self.conns.get(&conn) {
            let _ = link.port.post_message(&JsValue::from_str(local::CLOSE));
        }
    }

    /// Forgets a connection: its port goes silent at once, and what
    /// listened on it at the next tick.
    fn retire(&mut self, conn: ConnId) {
        if let Some(link) = self.conns.remove(&conn) {
            link.port.set_onmessage(None);
            link.port.close();
            self.retired.push(link);
        }
    }

    /// Does what the world asked since the last step: sends, closes, notes
    /// and its file. True if the world changed (its file written, or tried).
    fn carry_out(&mut self) -> bool {
        for out in self.world.take_out() {
            match out {
                Out::Send(conn, bytes) => {
                    if let Some(link) = self.conns.get(&conn) {
                        let buffer = js_sys::Uint8Array::from(bytes.as_slice()).buffer();
                        let _ = link
                            .port
                            .post_message_with_transferable(&buffer, &js_sys::Array::of1(&buffer));
                    }
                }
                Out::Close(conn) => {
                    self.say_close(conn);
                    self.retire(conn);
                }
            }
        }
        for note in self.world.take_notes() {
            log(&note);
        }
        match self.world.take_world() {
            None => false,
            Some(file) => {
                self.write(file);
                true
            }
        }
    }

    /// Writes the world's file. One whose write failed is kept, to be
    /// written again when the world closes if no change came after it.
    fn write(&mut self, file: Result<Vec<u8>, String>) {
        let error = match file {
            Ok(bytes) => match self.files.write(&bytes) {
                Ok(()) => {
                    self.kept = true;
                    self.unsaved = None;
                    return;
                }
                Err(error) => {
                    self.unsaved = Some(bytes);
                    error
                }
            },
            Err(why) => anyhow!("{why}"),
        };
        self.kept = false;
        let text = format!(
            "The world couldn't be saved ({error:#}): it is tried again with its next change, or when it closes."
        );
        web_sys::console::error_1(&JsValue::from_str(&text));
        tell("said", &text);
    }
}

/// What a world's folder holds.
enum Saved {
    /// A whole world in the temporary file: a write cut short after it.
    Newer(Vec<u8>),
    /// `world.json`.
    Kept(Vec<u8>),
    /// Nothing yet: a new world.
    None,
}

/// The browser's handles on a world's `world.json` and `world.json.tmp`,
/// held while the world is served: no one else can open them meanwhile.
struct WorldFiles {
    world: FileSystemSyncAccessHandle,
    temp: FileSystemSyncAccessHandle,
}

impl WorldFiles {
    /// Holds the world `name`'s files in `folder`; a world held elsewhere
    /// is tried again for a moment, then refused in words for the player.
    async fn open(folder: &FileSystemDirectoryHandle, name: &str) -> Result<Self> {
        let started = clock();
        loop {
            match Self::try_open(folder).await {
                Ok(files) => return Ok(files),
                Err(Some(error)) => return Err(error),
                Err(None) if clock() - started < HELD_PATIENCE => wait(250).await?,
                Err(None) => bail!(
                    "The world {name} is being played in another tab or window: play it there, \
                     or close it first."
                ),
            }
        }
    }

    /// The handles; none (`Err(None)`) while another holds one.
    async fn try_open(folder: &FileSystemDirectoryHandle) -> Result<Self, Option<anyhow::Error>> {
        let world = hold(folder, WORLD_FILE).await?;
        match hold(folder, TEMP_FILE).await {
            Ok(temp) => Ok(Self { world, temp }),
            Err(error) => {
                world.close();
                Err(error)
            }
        }
    }

    /// What the folder holds: the temporary file when it holds a world that
    /// opens, else `world.json`.
    fn read(&self) -> Result<Saved> {
        let temp = read_whole(&self.temp, TEMP_FILE)?;
        if !temp.is_empty() {
            if check_file(&temp).is_ok() {
                log("the world's last write was cut short: its whole copy is taken");
                return Ok(Saved::Newer(temp));
            }
            log("the world's last write was cut short before its copy was whole: left out");
        }
        let world = read_whole(&self.world, WORLD_FILE)?;
        Ok(if world.is_empty() {
            Saved::None
        } else {
            Saved::Kept(world)
        })
    }

    /// Keeps `bytes` as the world: in the temporary file, then over
    /// `world.json`, then the temporary file emptied. Cut short anywhere,
    /// one of the two holds a whole world.
    fn write(&self, bytes: &[u8]) -> Result<()> {
        write_whole(&self.temp, bytes).context(TEMP_FILE)?;
        write_whole(&self.world, bytes).context(WORLD_FILE)?;
        self.temp
            .truncate_with_f64(0.0)
            .map_err(js)
            .context(TEMP_FILE)?;
        self.temp.flush().map_err(js).context(TEMP_FILE)?;
        Ok(())
    }

    /// Lets go of the files.
    fn close(&self) {
        self.world.close();
        self.temp.close();
    }
}

impl Drop for WorldFiles {
    /// A world that failed to open lets go of its files at once.
    fn drop(&mut self) {
        self.close();
    }
}

/// The browser's handle on the file `name` of `folder`, made if there is
/// none; none (`Err(None)`) while another holds it.
async fn hold(
    folder: &FileSystemDirectoryHandle,
    name: &str,
) -> Result<FileSystemSyncAccessHandle, Option<anyhow::Error>> {
    let fail = |error: JsValue| Some(anyhow!("{name}: {:#}", js(error)));
    let options = FileSystemGetFileOptions::new();
    options.set_create(true);
    let handle: FileSystemFileHandle =
        JsFuture::from(folder.get_file_handle_with_options(name, &options))
            .await
            .map_err(fail)?
            .dyn_into()
            .map_err(|_| Some(anyhow!("{name}: not a file")))?;
    match JsFuture::from(handle.create_sync_access_handle()).await {
        Ok(access) => access
            .dyn_into()
            .map_err(|_| Some(anyhow!("{name}: no handle"))),
        Err(error) if in_use(&error) => Err(None),
        Err(error) => Err(fail(error)),
    }
}

/// A held file's bytes, at most [`MAX_FILE`] of them.
fn read_whole(access: &FileSystemSyncAccessHandle, name: &str) -> Result<Vec<u8>> {
    let size = access.get_size().map_err(js).context(name.to_owned())?;
    if size > MAX_FILE as f64 {
        bail!("{name}: {}", OpenError::TooLarge);
    }
    let mut bytes = vec![0u8; size as usize];
    let options = FileSystemReadWriteOptions::new();
    options.set_at(0.0);
    let read = access
        .read_with_u8_array_and_options(&mut bytes, &options)
        .map_err(js)
        .context(name.to_owned())?;
    if read != size {
        bail!("{name}: {read} of its {size} bytes read");
    }
    Ok(bytes)
}

/// Writes a held file whole, as `bytes`, and flushes it.
fn write_whole(access: &FileSystemSyncAccessHandle, bytes: &[u8]) -> Result<()> {
    access.truncate_with_f64(0.0).map_err(js)?;
    let options = FileSystemReadWriteOptions::new();
    options.set_at(0.0);
    let written = access
        .write_with_u8_array_and_options(bytes, &options)
        .map_err(js)?;
    if written != bytes.len() as f64 {
        bail!("{written} of {} bytes written", bytes.len());
    }
    access.flush().map_err(js)?;
    Ok(())
}

/// Waits `milliseconds` on the worker's timer.
async fn wait(milliseconds: i32) -> Result<()> {
    let promise = js_sys::Promise::new(&mut |resolve, _| {
        if scope()
            .set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, milliseconds)
            .is_err()
        {
            let _ = resolve.call0(&JsValue::NULL);
        }
    });
    JsFuture::from(promise).await.map_err(js)?;
    Ok(())
}

fn log(text: &str) {
    web_sys::console::log_1(&JsValue::from_str(text));
}
