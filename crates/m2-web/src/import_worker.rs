//! The import, in a worker of the page (`import.js`, started by the import
//! page): the client folder the player picked and their keys come in a
//! message. A worker can read the picked files synchronously
//! (`FileReaderSync`), a block at a time (`blocks`), so `m2_import` runs on
//! them as on the desktop's disk, on this one thread, a step at a time. After each step, the files
//! it wrote go into the browser's storage under `imported/`, `assets.toml`
//! last (`stored`). The keys stay in this worker's memory: never kept,
//! never sent.
//!
//! The worker tells the page `{kind, text}`: `ready` once it listens,
//! `progress` (where the import is), `said` (the lines `openm2 assets
//! import` prints), then `done` with the report, or `failed` with why.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use anyhow::{Context, Result, anyhow, bail};
use m2_assets::folder::check_path;
use m2_assets::{AssetError, AssetSink, ClientFile, ClientFiles, Vfs, parse_keys};
use m2_import::{Client, Options, Step};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    DedicatedWorkerGlobalScope, File, FileReaderSync, FileSystemDirectoryHandle,
    FileSystemFileHandle, FileSystemGetFileOptions, FileSystemSyncAccessHandle, MessageEvent,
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
    let mut store = Store {
        top,
        folders: HashMap::new(),
    };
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
    loop {
        tell("progress", &run.progress());
        let step = run.step();
        for line in run.said() {
            tell("said", &line);
        }
        for (path, bytes) in out.take() {
            store
                .write(&path, &bytes)
                .await
                .with_context(|| format!("keeping {path}"))?;
        }
        if let Step::Done(summary) = step? {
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

/// The import's folder in the browser's storage, written a file at a time,
/// its folders made once.
struct Store {
    top: FileSystemDirectoryHandle,
    folders: HashMap<String, FileSystemDirectoryHandle>,
}

impl Store {
    /// Writes `bytes` to the file at `path` (checked by [`Written`]). It
    /// isn't flushed to the disk by itself, as `openm2 assets import`
    /// doesn't flush its files: closing the file is enough for the browser
    /// to read it, and a flush a file costs about 1 ms each.
    async fn write(&mut self, path: &str, bytes: &[u8]) -> Result<()> {
        let (folders, name) = path.rsplit_once('/').unwrap_or(("", path));
        let folder = self.folder(folders).await?;
        let options = FileSystemGetFileOptions::new();
        options.set_create(true);
        let file: FileSystemFileHandle =
            JsFuture::from(folder.get_file_handle_with_options(name, &options))
                .await
                .map_err(js)?
                .dyn_into()
                .map_err(|_| anyhow!("not a file"))?;
        let access: FileSystemSyncAccessHandle = JsFuture::from(file.create_sync_access_handle())
            .await
            .map_err(js)?
            .dyn_into()
            .map_err(|_| anyhow!("not a file to write"))?;
        let written = access.write_with_u8_array(bytes).map_err(js);
        access.close();
        let written = written?;
        if written as usize != bytes.len() {
            bail!("{written} of {} bytes written", bytes.len());
        }
        Ok(())
    }

    /// The folder at `path` (`a/b`), made with the folders on the way.
    async fn folder(&mut self, path: &str) -> Result<FileSystemDirectoryHandle> {
        let mut handle = self.top.clone();
        let mut walked = String::new();
        for part in path.split('/').filter(|part| !part.is_empty()) {
            if !walked.is_empty() {
                walked.push('/');
            }
            walked.push_str(part);
            if let Some(known) = self.folders.get(&walked) {
                handle = known.clone();
                continue;
            }
            handle = stored::folder(&handle, part, true)
                .await?
                .with_context(|| format!("making {walked}"))?;
            self.folders.insert(walked.clone(), handle.clone());
        }
        Ok(handle)
    }
}
