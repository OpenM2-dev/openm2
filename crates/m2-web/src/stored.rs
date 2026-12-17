//! The import in this browser's own storage (the origin private file
//! system), under `imported/`: its files in bundles, `bundle-0` and on, and
//! the index of where each is, by its path in the asset folder
//! (`bundles`). The import's worker writes it (`import_worker`), the
//! launcher's page says what it holds and removes it, the model and map pages
//! read it with `imported=1`, and the game reads it (`play_page`). A
//! folder without its index is an unfinished import: the import writes the
//! index last. The server's content, imported from the same client, is
//! among its files, under `content/` ([`CONTENT`]), for the worlds the page
//! serves itself (`server_worker`).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use anyhow::{Context, Result, anyhow, bail};
use m2_assets::AssetError;
use m2_assets::folder::{FOLDER_FILE, FolderFile};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    DomException, File, FileSystemDirectoryHandle, FileSystemFileHandle,
    FileSystemGetDirectoryOptions, FileSystemRemoveOptions, StorageManager, WorkerGlobalScope,
};

use crate::bundles::{INDEX, Index, bundle_name};
use crate::page::js;

/// The import's folder in the browser's storage.
pub(crate) const IMPORTED: &str = "imported";

/// Where the server's content is among the import's files: its content
/// folder's files by their paths there, after `content/`.
pub(crate) const CONTENT: &str = "content";

/// The browser's storage, in the page or in a worker.
pub(crate) fn storage() -> StorageManager {
    match web_sys::window() {
        Some(window) => window.navigator().storage(),
        None => js_sys::global()
            .unchecked_into::<WorkerGlobalScope>()
            .navigator()
            .storage(),
    }
}

/// The folder at the top of the page's own files.
pub(crate) async fn top() -> Result<FileSystemDirectoryHandle> {
    JsFuture::from(storage().get_directory())
        .await
        .map_err(|e| anyhow!("this browser keeps no files for the page: {:#}", js(e)))?
        .dyn_into()
        .map_err(|_| anyhow!("the browser's storage: not a folder"))
}

/// True if `error` says there is no such file or folder.
pub(crate) fn missing(error: &JsValue) -> bool {
    error
        .dyn_ref::<DomException>()
        .is_some_and(|e| matches!(e.name().as_str(), "NotFoundError" | "TypeMismatchError"))
}

/// The folder `name` of `parent`, made when `create` is set; none if
/// there is none.
pub(crate) async fn folder(
    parent: &FileSystemDirectoryHandle,
    name: &str,
    create: bool,
) -> Result<Option<FileSystemDirectoryHandle>> {
    let options = FileSystemGetDirectoryOptions::new();
    options.set_create(create);
    match JsFuture::from(parent.get_directory_handle_with_options(name, &options)).await {
        Ok(handle) => Ok(Some(
            handle
                .dyn_into()
                .map_err(|_| anyhow!("{name}: not a folder"))?,
        )),
        Err(error) if missing(&error) => Ok(None),
        Err(error) => Err(anyhow!("{name}: {:#}", js(error))),
    }
}

/// The import's folder, made when `create` is set; none if there is none.
pub(crate) async fn imported(create: bool) -> Result<Option<FileSystemDirectoryHandle>> {
    folder(&top().await?, IMPORTED, create).await
}

/// Removes the import, finished or not.
pub(crate) async fn remove() -> Result<()> {
    let options = FileSystemRemoveOptions::new();
    options.set_recursive(true);
    match JsFuture::from(top().await?.remove_entry_with_options(IMPORTED, &options)).await {
        Ok(_) => Ok(()),
        Err(error) if missing(&error) => Ok(()),
        Err(error) => Err(anyhow!("removing the import: {:#}", js(error))),
    }
}

/// What the browser holds.
pub(crate) enum Held {
    /// No import.
    Nothing,
    /// An import without its index: unfinished.
    Unfinished,
    /// An import this openm2 can't use: why.
    Unusable(String),
    /// This openm2's import, and its `assets.toml`.
    Current(Import, Box<FolderFile>),
}

/// What the browser holds, from the import's index and its `assets.toml`.
pub(crate) async fn held() -> Result<Held> {
    let Some(folder) = imported(false).await? else {
        return Ok(Held::Nothing);
    };
    let Some(index) = file(&folder, INDEX).await? else {
        return Ok(Held::Unfinished);
    };
    let text = JsFuture::from(index.text())
        .await
        .map_err(js)
        .context(INDEX)?
        .as_string()
        .context("the import's index: not text")?;
    let index = match Index::parse(&text) {
        Ok(index) => index,
        Err(why) => return Ok(Held::Unusable(format!("its index: {why}"))),
    };
    let import = Import(Rc::new(Bundles {
        folder,
        index,
        found: RefCell::default(),
    }));
    let read = match import.read(FOLDER_FILE).await {
        Ok(read) => read.map(folder_file),
        Err(error) => return Ok(Held::Unusable(format!("{error:#}"))),
    };
    let folder = match read {
        Some(Ok(folder)) => folder,
        other => {
            let why = m2_import::current(other).err().unwrap_or_default();
            return Ok(Held::Unusable(why));
        }
    };
    Ok(match m2_import::current(Some(Ok(folder.clone()))) {
        Ok(()) => Held::Current(import, Box::new(folder)),
        Err(why) => Held::Unusable(why),
    })
}

/// An `assets.toml`, read.
fn folder_file(bytes: Vec<u8>) -> Result<FolderFile, AssetError> {
    let text = String::from_utf8(bytes).map_err(|_| AssetError::Asset {
        path: FOLDER_FILE.to_owned(),
        detail: "it is not UTF-8 text".to_owned(),
    })?;
    FolderFile::parse(&text).map_err(|detail| AssetError::Asset {
        path: FOLDER_FILE.to_owned(),
        detail,
    })
}

/// The import, when the browser holds a finished one that this openm2
/// reads; else why not, in words for the player.
pub(crate) async fn current() -> Result<Import> {
    let again = "?import imports your client again";
    match held().await? {
        Held::Nothing => bail!("This browser holds no import of your client: ?import imports it."),
        Held::Unfinished => bail!("This browser's import is unfinished: {again}."),
        Held::Unusable(why) => bail!("This browser's import can't be used ({why}): {again}."),
        Held::Current(import, _) => Ok(import),
    }
}

/// The file `name` of `folder`; none if there is none.
pub(crate) async fn file(folder: &FileSystemDirectoryHandle, name: &str) -> Result<Option<File>> {
    let handle: FileSystemFileHandle = match JsFuture::from(folder.get_file_handle(name)).await {
        Ok(handle) => handle
            .dyn_into()
            .map_err(|_| anyhow!("{name}: not a file"))?,
        Err(error) if missing(&error) => return Ok(None),
        Err(error) => return Err(anyhow!("{name}: {:#}", js(error))),
    };
    let file = JsFuture::from(handle.get_file())
        .await
        .map_err(js)
        .with_context(|| name.to_owned())?;
    Ok(Some(
        file.dyn_into().map_err(|_| anyhow!("{name}: not a file"))?,
    ))
}

/// A finished import's files, read from its bundles by their paths in the
/// asset folder. Its clones share the bundles found.
#[derive(Clone)]
pub(crate) struct Import(Rc<Bundles>);

struct Bundles {
    folder: FileSystemDirectoryHandle,
    index: Index,
    /// The bundles found so far, by number: a finished import's don't
    /// change.
    found: RefCell<HashMap<u32, File>>,
}

impl Import {
    /// How many files it holds.
    pub(crate) fn len(&self) -> usize {
        self.0.index.len()
    }

    /// True if it holds the file at `path`.
    pub(crate) fn contains(&self, path: &str) -> bool {
        self.0.index.get(path).is_some()
    }

    /// Whether it holds the server's content as this openm2 imports it,
    /// by its `content.toml`'s import number (`m2_import::content::current`,
    /// as `openm2 content current` answers): why not, if it doesn't. An
    /// import from before the page imported the content has none.
    pub(crate) async fn content_current(&self) -> Result<(), String> {
        let read = self
            .read(&format!("{CONTENT}/content.toml"))
            .await
            .map_err(|error| format!("{error:#}"))?;
        let Some(bytes) = read else {
            return Err("there is none".to_owned());
        };
        let text = String::from_utf8(bytes).map_err(|_| "it doesn't read: not UTF-8 text")?;
        m2_import::content::current(Some(&text))
    }

    /// The server's content among its files ([`CONTENT`]): each file's
    /// path in the content folder, and its bytes, as
    /// `m2_server::content::load_files` takes them.
    pub(crate) async fn content_files(&self) -> Result<Vec<(String, Vec<u8>)>> {
        let prefix = format!("{CONTENT}/");
        let paths: Vec<&str> = self
            .0
            .index
            .paths()
            .filter(|path| path.starts_with(&prefix))
            .collect();
        let reads: js_sys::Array = paths
            .iter()
            .map(|path| {
                let (import, path) = (self.clone(), (*path).to_owned());
                wasm_bindgen_futures::future_to_promise(async move {
                    match import.buffer(&path).await {
                        Ok(Some(buffer)) => Ok(buffer),
                        Ok(None) => Ok(JsValue::NULL),
                        Err(error) => Err(JsValue::from_str(&format!("{error:#}"))),
                    }
                })
            })
            .collect();
        let buffers: js_sys::Array = JsFuture::from(js_sys::Promise::all(&reads))
            .await
            .map_err(js)
            .context("reading the server's content")?
            .dyn_into()
            .map_err(|_| anyhow!("reading the server's content: not a list"))?;
        paths
            .iter()
            .zip(buffers.iter())
            .map(|(path, buffer)| {
                let name = path.strip_prefix(&prefix).unwrap_or(path).to_owned();
                if buffer.is_null() {
                    bail!("{path}: no such file in the import");
                }
                Ok((name, js_sys::Uint8Array::new(&buffer).to_vec()))
            })
            .collect()
    }

    /// The file at `path`; none if there is none.
    pub(crate) async fn read(&self, path: &str) -> Result<Option<Vec<u8>>> {
        Ok(self
            .buffer(path)
            .await?
            .map(|buffer| js_sys::Uint8Array::new(&buffer).to_vec()))
    }

    /// The file at `path` as an `ArrayBuffer`; none if there is none.
    pub(crate) async fn buffer(&self, path: &str) -> Result<Option<JsValue>> {
        let Some(place) = self.0.index.get(path) else {
            return Ok(None);
        };
        let bundle = self.bundle(place.bundle).await?;
        // The index's places don't overflow.
        let end = place.offset + place.size;
        let part = bundle
            .slice_with_f64_and_f64(place.offset as f64, end as f64)
            .map_err(js)
            .with_context(|| path.to_owned())?;
        let buffer: js_sys::ArrayBuffer = JsFuture::from(part.array_buffer())
            .await
            .map_err(js)
            .with_context(|| path.to_owned())?
            .dyn_into()
            .map_err(|_| anyhow!("{path}: not bytes"))?;
        let size = u64::from(buffer.byte_length());
        if size != place.size {
            bail!(
                "{path}: the import holds {size} of its {} bytes: import again",
                place.size
            );
        }
        Ok(Some(buffer.into()))
    }

    /// Bundle `number`, found once.
    async fn bundle(&self, number: u32) -> Result<File> {
        if let Some(found) = self.0.found.borrow().get(&number) {
            return Ok(found.clone());
        }
        let name = bundle_name(number);
        let found = file(&self.0.folder, &name)
            .await?
            .with_context(|| format!("the import has no {name}: import again"))?;
        self.0.found.borrow_mut().insert(number, found.clone());
        Ok(found)
    }
}
