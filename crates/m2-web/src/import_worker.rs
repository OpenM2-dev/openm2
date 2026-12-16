//! The import, in a worker of the page (`import.js`, started by the import
//! page): the client folder the player picked and their keys come in a
//! message. A worker can read the picked files synchronously
//! (`FileReaderSync`), a block at a time (`blocks`), so `m2_import` runs on
//! them as on the desktop's disk, on this one thread, a step at a time. After each step, the files
//! it wrote go to the import's writer (`write.js`), a worker of this one,
//! which keeps them in the browser's storage under `imported/` (`stored`)
//! while the import goes on; `assets.toml` goes last, once the writer has
//! kept every other file. The keys stay in this worker's memory: never
//! kept, never sent.
//!
//! The worker tells the page `{kind, text}`: `ready` once it listens,
//! `progress` (where the import is), `said` (the lines `openm2 assets
//! import` prints), then `done` with the report, or `failed` with why.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Mutex, PoisonError};

use anyhow::{Context, Result, anyhow, bail};
use m2_assets::folder::{FOLDER_FILE, check_path};
use m2_assets::{AssetError, AssetSink, ClientFile, ClientFiles, Vfs, parse_keys};
use m2_import::{Client, Options, Step};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    DedicatedWorkerGlobalScope, ErrorEvent, File, FileReaderSync, FileSystemDirectoryHandle,
    MessageEvent, Worker,
};

use crate::blocks::Blocks;
use crate::page::js;
use crate::picked::Picked;
use crate::stored;

thread_local! {
    /// The picked files, by number. The worker has one thread: the import's
    /// `ClientFiles` holds the numbers, which threads may share, and the
    /// files are read here.
    static PICKED: RefCell<Vec<File>> = const { RefCell::new(Vec::new()) };
    /// The blocks of the picked files read so far.
    static BLOCKS: RefCell<Blocks> = RefCell::new(Blocks::new(KEPT_BLOCKS));
}

/// The most bytes of the picked files kept in blocks between reads.
const KEPT_BLOCKS: usize = 256 << 20;

/// The most bytes handed to the writer and not yet kept: past them, the
/// import waits for it after a step.
const UNWRITTEN: usize = 64 << 20;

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

/// Tells the page `{kind, text}`.
fn tell(kind: &str, text: &str) {
    let message = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&message, &"kind".into(), &kind.into());
    let _ = js_sys::Reflect::set(&message, &"text".into(), &text.into());
    let scope: DedicatedWorkerGlobalScope = js_sys::global().unchecked_into();
    let _ = scope.post_message(&message);
}

/// Imports the client of the page's message `{files, keys}` (the picked
/// folder's files, the keys file's text) into the browser's storage; the
/// import's report.
async fn import(message: JsValue) -> Result<String> {
    let field = |name: &str| js_sys::Reflect::get(&message, &name.into()).map_err(js);
    let files: js_sys::Array = field("files")?
        .dyn_into()
        .map_err(|_| anyhow!("the page sent no files"))?;
    let keys = field("keys")?
        .as_string()
        .context("the page sent no keys")?;
    let keys = parse_keys(&keys).map_err(|why| anyhow!("your keys file: {why}"))?;

    let mut paths = Vec::new();
    let mut picked = Vec::new();
    for (number, file) in files.iter().enumerate() {
        let file: File = file
            .dyn_into()
            .map_err(|_| anyhow!("the page sent something else than a file"))?;
        let path = js_sys::Reflect::get(&file, &"webkitRelativePath".into())
            .ok()
            .and_then(|path| path.as_string())
            .filter(|path| !path.is_empty())
            .unwrap_or_else(|| file.name());
        paths.push((path, number));
        picked.push(file);
    }
    PICKED.with(|files| *files.borrow_mut() = picked);
    BLOCKS.with(|blocks| *blocks.borrow_mut() = Blocks::new(KEPT_BLOCKS));
    let client = PickedFiles(Picked::new(paths));
    let root = client
        .0
        .root()
        .context("the folder holds no files")?
        .to_owned();
    let vfs = Vfs::open_client_in(&client, &root, &keys)?;
    if vfs.archives().is_empty() {
        bail!(
            "no .eix archives in {}: is it your client's folder?",
            root.join("pack").display()
        );
    }

    let Some(top) = stored::imported(true).await? else {
        bail!("the browser made no folder for the import");
    };
    let writer = Writer::start(&top)?;
    let out = Written::default();
    let mut run = m2_import::start(
        Client {
            files: &client,
            folder: &root,
            vfs: &vfs,
            keys: &keys,
        },
        &out,
        Options::default(),
    )?;
    // Kept last: a folder without it is an unfinished import.
    let mut folder_file = None;
    loop {
        tell("progress", &run.progress());
        let step = run.step();
        for line in run.said() {
            tell("said", &line);
        }
        for (path, bytes) in out.take() {
            if path == FOLDER_FILE {
                folder_file = Some(bytes);
            } else {
                writer.send(&path, &bytes)?;
            }
        }
        writer
            .wait(|unwritten| unwritten.bytes <= UNWRITTEN)
            .await?;
        if let Step::Done(summary) = step? {
            tell("progress", "keeping the last files");
            writer.wait(|unwritten| unwritten.files == 0).await?;
            let folder_file = folder_file.context("the import wrote no assets.toml")?;
            writer.send(FOLDER_FILE, &folder_file)?;
            writer.wait(|unwritten| unwritten.files == 0).await?;
            return Ok(summary.lines("this browser's storage").join("\n"));
        }
    }
}

/// The picked folder's files, numbers into [`PICKED`].
struct PickedFiles(Picked<usize>);

impl ClientFiles for PickedFiles {
    fn list(&self, dir: &Path) -> io::Result<Vec<PathBuf>> {
        self.0
            .list(dir)
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))
    }

    fn is_file(&self, path: &Path) -> bool {
        self.0.is_file(path)
    }

    fn open(&self, path: &Path) -> io::Result<Box<dyn ClientFile>> {
        let number = *self
            .0
            .get(path)
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        let size = PICKED
            .with(|files| files.borrow().get(number).map(|file| file.size()))
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        Ok(Box::new(PickedFile {
            number,
            size: size as u64,
        }))
    }
}

/// A picked file, read a block at a time ([`BLOCKS`]).
struct PickedFile {
    number: usize,
    size: u64,
}

impl ClientFile for PickedFile {
    fn size(&self) -> u64 {
        self.size
    }

    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> io::Result<()> {
        BLOCKS.with(|blocks| {
            blocks
                .borrow_mut()
                .read_at(self.number, self.size, offset, buffer, |range| {
                    read_picked(self.number, range)
                })
        })
    }
}

/// The bytes in `range` of the picked file `number`, read with
/// `FileReaderSync`.
fn read_picked(number: usize, range: Range<u64>) -> io::Result<Vec<u8>> {
    let part = PICKED
        .with(|files| {
            files
                .borrow()
                .get(number)
                .map(|file| file.slice_with_f64_and_f64(range.start as f64, range.end as f64))
        })
        .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?
        .map_err(js_io)?;
    let bytes = FileReaderSync::new()
        .and_then(|reader| reader.read_as_array_buffer(&part))
        .map_err(js_io)?;
    Ok(js_sys::Uint8Array::new(&bytes).to_vec())
}

/// A JavaScript exception as an I/O error.
fn js_io(value: JsValue) -> io::Error {
    io::Error::other(format!("{:#}", js(value)))
}

/// The files a step wrote, kept until the step is done ([`Written::take`]);
/// a path written twice is refused, as a fresh folder on disk would.
#[derive(Default)]
struct Written(Mutex<Pending>);

#[derive(Default)]
struct Pending {
    files: Vec<(String, Vec<u8>)>,
    paths: BTreeSet<String>,
}

impl AssetSink for Written {
    fn write(&self, path: &str, data: &[u8]) -> Result<(), AssetError> {
        check_path(path).map_err(|reason| AssetError::UnsafePath {
            name: path.into(),
            reason,
        })?;
        let mut pending = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if !pending.paths.insert(path.to_owned()) {
            return Err(AssetError::Asset {
                path: path.to_owned(),
                detail: "it exists already".to_owned(),
            });
        }
        pending.files.push((path.to_owned(), data.to_vec()));
        Ok(())
    }
}

impl Written {
    /// The files written since the last call, in the order they were.
    fn take(&self) -> Vec<(String, Vec<u8>)> {
        std::mem::take(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner).files)
    }
}

/// The import's writer (`write.js`), a worker of this one that keeps the
/// files in the import's folder while the import goes on: the browser's
/// storage answers through promises, and a file costs it about 4 to 10 ms
/// however small, which this thread would otherwise wait out between
/// steps. Ended when dropped.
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
                    let path = text("path").unwrap_or_default();
                    state
                        .failed
                        .get_or_insert_with(|| format!("keeping {path}: {why}"));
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

    /// Hands the file at `path` (checked by [`Written`]) to the writer.
    fn send(&self, path: &str, bytes: &[u8]) -> Result<()> {
        let buffer = js_sys::Uint8Array::from(bytes).buffer();
        let file = js_sys::Object::new();
        js_sys::Reflect::set(&file, &"path".into(), &path.into()).map_err(js)?;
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
