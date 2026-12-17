//! The import, in a worker of the page (`import.js`, started by the
//! launcher's page, `importing`): the client folder the player picked and
//! their keys come in a message. A worker can read the picked files
//! synchronously (`client`), so `m2_import` runs on them as on the
//! desktop's disk, a step at a time.
//! Its heavy work (the models, the textures, the maps' areas) goes to
//! helpers, workers of this one (`helpers`), as many as the computer can
//! spare; with fewer than two to spare, it runs on this worker's one
//! thread. The files it writes go back to back into bundles (`bundles`);
//! after each step, the bundles it filled go to the import's writer
//! (`write.js`), another worker of this one, which keeps them in the
//! browser's storage under `imported/` (`stored`) while the import goes
//! on. After the assets, the server's content is imported from the same
//! client (`m2_import::content`, as `openm2 content import` does), on this
//! worker's thread, into the same bundles under `content/`
//! (`stored::CONTENT`), for a world played in the page (`m2_server::page`).
//! The index of the bundles goes last, once the writer has kept every
//! bundle. The keys stay in this worker's memory and its helpers': never
//! kept, never sent elsewhere.
//!
//! The worker tells the page `{kind, text}`: `ready` once it listens,
//! `progress` (where the import is, with `share`, how far it has got from
//! 0 to 1), `said` (the lines `openm2 assets import` prints), then `done`
//! with the report, or `failed` with why.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Mutex, PoisonError};

use anyhow::{Context, Result, anyhow, bail};
use m2_assets::folder::{FOLDER_FILE, check_path};
use m2_assets::{AssetError, AssetSink, parse_keys};
use m2_import::{Client, Options, Step};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    DedicatedWorkerGlobalScope, ErrorEvent, FileSystemDirectoryHandle, MessageEvent, Worker,
};

use crate::bundles::{BUNDLE, Bundler, INDEX, Index, bundle_name};
use crate::client;
use crate::helpers::{Workers, memory};
use crate::page::js;
use crate::stored;

/// The most bytes of the picked files kept in blocks between reads.
const KEPT_BLOCKS: usize = 256 << 20;

/// The same with helpers, which read the files they convert themselves.
const KEPT_BLOCKS_HELPED: usize = 64 << 20;

/// The most bytes handed to the writer and not yet kept: past them, the
/// import waits for it after a step.
const UNWRITTEN: usize = 64 << 20;

/// The most helpers started unasked: past them, the import's own steps
/// between its jobs keep the rest waiting.
const MOST_HELPERS: usize = 8;

/// How far the import has got once the assets are in, and once the
/// server's content is too: a whole client's import in a page spends 88%
/// of its time on the assets (`m2_import::Run::share`), 11% on the
/// content and the rest keeping the last files.
const SHARE_ASSETS: f32 = 0.88;
const SHARE_CONTENT_DONE: f32 = 0.99;

/// The worker's start (`import.js`): it listens for the page's message,
/// imports, and says how it went.
#[wasm_bindgen]
pub fn import_worker() {
    let scope: DedicatedWorkerGlobalScope = js_sys::global().unchecked_into();
    let listen = Closure::<dyn FnMut(MessageEvent)>::new(|event: MessageEvent| {
        wasm_bindgen_futures::spawn_local(async move {
            match import(event.data()).await {
                Ok(report) => tell("done", &report),
                Err(error) => tell("failed", &format!("{error:#}")),
            }
        });
    });
    scope.set_onmessage(Some(listen.as_ref().unchecked_ref()));
    // It listens for as long as the worker lives.
    listen.forget();
    tell("ready", "");
}

/// Tells the page where the import is, and how far it has got:
/// `{kind: "progress", text, share}`.
fn progress(text: &str, share: f32) {
    let message = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&message, &"kind".into(), &"progress".into());
    let _ = js_sys::Reflect::set(&message, &"text".into(), &text.into());
    let _ = js_sys::Reflect::set(&message, &"share".into(), &f64::from(share).into());
    let scope: DedicatedWorkerGlobalScope = js_sys::global().unchecked_into();
    let _ = scope.post_message(&message);
}

/// Tells the page `{kind, text}`.
fn tell(kind: &str, text: &str) {
    let message = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&message, &"kind".into(), &kind.into());
    let _ = js_sys::Reflect::set(&message, &"text".into(), &text.into());
    let scope: DedicatedWorkerGlobalScope = js_sys::global().unchecked_into();
    let _ = scope.post_message(&message);
}

/// The helpers to start: as many as the page's message says (`helpers`),
/// else one for each processor the computer has but one (two of two: this
/// worker mostly waits for them), at most [`MOST_HELPERS`], and no more
/// than two for each gigabyte of memory past the first two, when the
/// browser says how much there is (Chrome, up to 8 GB). None below two,
/// when the import is quicker on this worker's own thread.
fn helpers_for(message: &JsValue) -> usize {
    let asked = js_sys::Reflect::get(message, &"helpers".into())
        .ok()
        .and_then(|helpers| helpers.as_f64());
    let helpers = match asked {
        Some(helpers) => helpers as usize,
        None => {
            let scope: DedicatedWorkerGlobalScope = js_sys::global().unchecked_into();
            let navigator = scope.navigator();
            let processors = navigator.hardware_concurrency() as usize;
            let by_processors = processors.saturating_sub(1).max(processors.min(2));
            let by_memory = js_sys::Reflect::get(&navigator, &"deviceMemory".into())
                .ok()
                .and_then(|gigabytes| gigabytes.as_f64())
                .map_or(usize::MAX, |gigabytes| {
                    ((gigabytes - 2.0) * 2.0).max(0.0) as usize
                });
            by_processors.min(by_memory).min(MOST_HELPERS)
        }
    };
    if helpers < 2 { 0 } else { helpers }
}

/// Imports the client of the page's message `{files, keys}` (the picked
/// folder's files, the keys file's text, and `helpers`, how many, if the
/// page says) into the browser's storage; the import's report.
async fn import(message: JsValue) -> Result<String> {
    let helpers = helpers_for(&message);
    let kept = if helpers > 0 {
        KEPT_BLOCKS_HELPED
    } else {
        KEPT_BLOCKS
    };
    let client = client::open(&message, kept)?;
    let keys = parse_keys(&client::keys_text(&message)?)
        .map_err(|why| anyhow!("your keys file: {why}"))?;
    let Some(top) = stored::imported(true).await? else {
        bail!("the browser made no folder for the import");
    };
    let writer = Writer::start(&top)?;
    let out = Written::new();
    let read = Client {
        files: &client.files,
        folder: &client.root,
        vfs: &client.vfs,
        keys: &keys,
    };
    let (mut run, helper_memory) = if helpers > 0 {
        progress(&format!("starting {helpers} helpers"), 0.0);
        let workers = Workers::start(helpers, &message, &out).await?;
        let held = workers.memory_of();
        let run = m2_import::start_with(read, &out, Options::default(), Box::new(workers))?;
        (run, Some(held))
    } else {
        (m2_import::start(read, &out, Options::default())?, None)
    };
    loop {
        progress(&run.progress(), run.share() * SHARE_ASSETS);
        let step = run.next().await;
        for line in run.said() {
            tell("said", &line);
        }
        for (number, bundle) in out.take() {
            writer.send(&bundle_name(number), &bundle)?;
        }
        writer
            .wait(|unwritten| unwritten.bytes <= UNWRITTEN)
            .await?;
        if let Step::Done(summary) = step? {
            // Its helpers end here: the content needs none.
            drop(run);
            let content = import_content(read, &out)?;
            progress("keeping the last files", SHARE_CONTENT_DONE);
            let (last, index) = out.finish();
            if index.get(FOLDER_FILE).is_none() {
                bail!("the import wrote no assets.toml");
            }
            if let Some((number, bundle)) = last {
                writer.send(&bundle_name(number), &bundle)?;
            }
            // Kept last: a folder without it is an unfinished import.
            writer.wait(|unwritten| unwritten.files == 0).await?;
            writer.send(INDEX, index.text().as_bytes())?;
            writer.wait(|unwritten| unwritten.files == 0).await?;
            let mut lines = summary.lines("this browser's storage");
            let megabytes = |bytes: f64| (bytes / 1e6).round();
            lines.push(match helper_memory {
                Some(held) => format!(
                    "  converted by {helpers} helpers, each holding up to {} MB; the import held {} MB",
                    megabytes(held()),
                    megabytes(memory())
                ),
                None => format!(
                    "  converted on the import's own thread, which held {} MB",
                    megabytes(memory())
                ),
            });
            lines.extend(content);
            return Ok(lines.join("\n"));
        }
    }
}

/// Imports the server's content from `read` into `out`, under
/// [`stored::CONTENT`], with no packs (a fresh folder's): the report's
/// lines of it, its summary and what the client lacked. Its notes, which
/// speak of the operator's `packs.toml`, are left out: a page has none.
fn import_content(read: Client<'_>, out: &Written) -> Result<Vec<String>> {
    progress("importing the server's content", SHARE_ASSETS);
    let started = js_sys::Date::now();
    let imported = m2_import::content::import(read, "imported", Vec::new())
        .context("importing the server's content")?;
    for (path, bytes) in m2_import::content::files(&imported.content)? {
        out.write(&format!("{}/{path}", stored::CONTENT), &bytes)?;
    }
    let seconds = (js_sys::Date::now() - started) / 1000.0;
    let mut lines = vec![format!(
        "  the server's content, in {seconds:.1} s: {}",
        imported.summary
    )];
    lines.extend(imported.warnings.iter().map(|line| format!("  {line}")));
    Ok(lines)
}

/// The files the import writes, put into bundles as they come; a path
/// written twice is refused, as a fresh folder on disk would.
struct Written(Mutex<Bundling>);

struct Bundling {
    bundler: Bundler,
    /// The bundles filled and not yet taken ([`Written::take`]).
    full: Vec<(u32, Vec<u8>)>,
}

impl AssetSink for Written {
    fn write(&self, path: &str, data: &[u8]) -> Result<(), AssetError> {
        check_path(path).map_err(|reason| AssetError::UnsafePath {
            name: path.into(),
            reason,
        })?;
        let mut bundling = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let full = bundling
            .bundler
            .add(path, data)
            .map_err(|detail| AssetError::Asset {
                path: path.to_owned(),
                detail,
            })?;
        bundling.full.extend(full);
        Ok(())
    }
}

impl Written {
    fn new() -> Self {
        Self(Mutex::new(Bundling {
            bundler: Bundler::new(BUNDLE),
            full: Vec::new(),
        }))
    }

    /// The bundles filled since the last call, with their numbers, in
    /// order.
    fn take(&self) -> Vec<(u32, Vec<u8>)> {
        std::mem::take(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner).full)
    }

    /// The last bundle, if any file is in it, and the index of every file
    /// written, once the import is done.
    fn finish(&self) -> (Option<(u32, Vec<u8>)>, Index) {
        let mut bundling = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        std::mem::replace(&mut bundling.bundler, Bundler::new(BUNDLE)).finish()
    }
}

/// The import's writer (`write.js`), a worker of this one that keeps the
/// bundles and the index in the import's folder while the import goes on:
/// the browser's storage answers through promises, which this thread
/// would otherwise wait out between steps. Ended when dropped.
struct Writer {
    worker: Worker,
    unwritten: Rc<RefCell<Unwritten>>,
    _heard: Closure<dyn FnMut(MessageEvent)>,
    _crashed: Closure<dyn FnMut(ErrorEvent)>,
}

/// The files handed to the writer that it hasn't kept yet.
#[derive(Default)]
struct Unwritten {
    files: usize,
    bytes: usize,
    /// Why the writer stopped, if it did.
    failed: Option<String>,
    /// Called at the writer's next answer.
    wake: Option<js_sys::Function>,
}

impl Writer {
    /// Starts the writer on the import's folder `top`.
    fn start(top: &FileSystemDirectoryHandle) -> Result<Self> {
        let worker = Worker::new("./write.js").map_err(js)?;
        let unwritten = Rc::new(RefCell::new(Unwritten::default()));
        let heard = {
            let unwritten = Rc::clone(&unwritten);
            Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
                let answer = event.data();
                let field = |name: &str| js_sys::Reflect::get(&answer, &name.into()).ok();
                let mut state = unwritten.borrow_mut();
                if let Some(size) = field("written").and_then(|size| size.as_f64()) {
                    state.files = state.files.saturating_sub(1);
                    state.bytes = state.bytes.saturating_sub(size as usize);
                } else {
                    let text = |name| field(name).and_then(|text| text.as_string());
                    let why = text("failed").unwrap_or_else(|| "it said something else".into());
                    let name = text("name").unwrap_or_default();
                    state
                        .failed
                        .get_or_insert_with(|| format!("keeping {name}: {why}"));
                }
                let wake = state.wake.take();
                drop(state);
                if let Some(wake) = wake {
                    let _ = wake.call0(&JsValue::UNDEFINED);
                }
            })
        };
        let crashed = {
            let unwritten = Rc::clone(&unwritten);
            Closure::<dyn FnMut(ErrorEvent)>::new(move |event: ErrorEvent| {
                // Told here, not passed up as this worker's own error.
                event.prevent_default();
                let mut state = unwritten.borrow_mut();
                state
                    .failed
                    .get_or_insert_with(|| format!("the writer stopped: {}", event.message()));
                let wake = state.wake.take();
                drop(state);
                if let Some(wake) = wake {
                    let _ = wake.call0(&JsValue::UNDEFINED);
                }
            })
        };
        worker.set_onmessage(Some(heard.as_ref().unchecked_ref()));
        worker.set_onerror(Some(crashed.as_ref().unchecked_ref()));
        worker.post_message(top).map_err(js)?;
        Ok(Self {
            worker,
            unwritten,
            _heard: heard,
            _crashed: crashed,
        })
    }

    /// Hands the file `name` of the import's folder to the writer.
    fn send(&self, name: &str, bytes: &[u8]) -> Result<()> {
        let buffer = js_sys::Uint8Array::from(bytes).buffer();
        let file = js_sys::Object::new();
        js_sys::Reflect::set(&file, &"name".into(), &name.into()).map_err(js)?;
        js_sys::Reflect::set(&file, &"bytes".into(), &buffer).map_err(js)?;
        self.worker
            .post_message_with_transfer(&file, &js_sys::Array::of1(&buffer))
            .map_err(js)?;
        let mut state = self.unwritten.borrow_mut();
        state.files += 1;
        state.bytes += bytes.len();
        Ok(())
    }

    /// Waits for the writer until `done` holds of what it hasn't kept yet;
    /// why it stopped, if it did.
    async fn wait(&self, done: impl Fn(&Unwritten) -> bool) -> Result<()> {
        loop {
            {
                let state = self.unwritten.borrow();
                if let Some(why) = &state.failed {
                    bail!("{why}");
                }
                if done(&state) {
                    return Ok(());
                }
            }
            let unwritten = Rc::clone(&self.unwritten);
            let answer = js_sys::Promise::new(&mut |wake, _| {
                unwritten.borrow_mut().wake = Some(wake);
            });
            JsFuture::from(answer).await.map_err(js)?;
        }
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.worker.set_onmessage(None);
        self.worker.set_onerror(None);
        self.worker.terminate();
    }
}
