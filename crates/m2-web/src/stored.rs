//! The import in this browser's own storage (the origin private file
//! system): the asset folder under `imported/`, its files by their paths
//! there. The import's worker writes it (`import_worker`), the import page
//! says what it holds and removes it, and the model and map pages read it
//! with `imported=1`. A folder whose `assets.toml` is missing is an
//! unfinished import: the import writes that file last.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use anyhow::{Context, Result, anyhow};
use m2_assets::AssetError;
use m2_assets::folder::{FOLDER_FILE, FolderFile, check_path};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    DomException, File, FileSystemDirectoryHandle, FileSystemFileHandle,
    FileSystemGetDirectoryOptions, FileSystemRemoveOptions, StorageManager, WorkerGlobalScope,
};

use crate::page::js;

/// The import's folder in the browser's storage.
pub(crate) const IMPORTED: &str = "imported";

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
async fn top() -> Result<FileSystemDirectoryHandle> {
    JsFuture::from(storage().get_directory())
        .await
        .map_err(|e| anyhow!("this browser keeps no files for the page: {:#}", js(e)))?
        .dyn_into()
        .map_err(|_| anyhow!("the browser's storage: not a folder"))
}

/// True if `error` says there is no such file or folder.
fn missing(error: &JsValue) -> bool {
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

/// What the browser holds: none, or the import's `assets.toml` (`None`
/// when it is unfinished), read.
pub(crate) async fn held() -> Result<Option<Option<Result<FolderFile, AssetError>>>> {
    let Some(folder) = imported(false).await? else {
        return Ok(None);
    };
    let read = Reader::new(folder).read(FOLDER_FILE).await?;
    Ok(Some(read.map(|bytes| {
        let text = String::from_utf8(bytes).map_err(|_| AssetError::Asset {
            path: FOLDER_FILE.to_owned(),
            detail: "it is not UTF-8 text".to_owned(),
        })?;
        FolderFile::parse(&text).map_err(|detail| AssetError::Asset {
            path: FOLDER_FILE.to_owned(),
            detail,
        })
    })))
}

/// Reads the files of a folder of the browser's storage by their paths in
/// it, its folders found once.
#[derive(Clone)]
pub(crate) struct Reader {
    top: FileSystemDirectoryHandle,
    folders: Rc<RefCell<HashMap<String, FileSystemDirectoryHandle>>>,
}

impl Reader {
    /// Reads `top`'s files.
    pub(crate) fn new(top: FileSystemDirectoryHandle) -> Self {
        Self {
            top,
            folders: Rc::default(),
        }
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
        check_path(path).map_err(|why| anyhow!("{path}: {why}"))?;
        let (folders, name) = path.rsplit_once('/').unwrap_or(("", path));
        let Some(folder) = self.folder(folders).await? else {
            return Ok(None);
        };
        let file: FileSystemFileHandle = match JsFuture::from(folder.get_file_handle(name)).await {
            Ok(file) => file.dyn_into().map_err(|_| anyhow!("{path}: not a file"))?,
            Err(error) if missing(&error) => return Ok(None),
            Err(error) => return Err(anyhow!("{path}: {:#}", js(error))),
        };
        let file: File = JsFuture::from(file.get_file())
            .await
            .map_err(js)
            .and_then(|f| f.dyn_into().map_err(|_| anyhow!("not a file")))
            .with_context(|| path.to_owned())?;
        let buffer = JsFuture::from(file.array_buffer())
            .await
            .map_err(js)
            .with_context(|| path.to_owned())?;
        Ok(Some(buffer))
    }

    /// The folder at `path` (`a/b`); none if there is none.
    async fn folder(&self, path: &str) -> Result<Option<FileSystemDirectoryHandle>> {
        let mut handle = self.top.clone();
        let mut walked = String::new();
        for part in path.split('/').filter(|part| !part.is_empty()) {
            if !walked.is_empty() {
                walked.push('/');
            }
            walked.push_str(part);
            let known = self.folders.borrow().get(&walked).cloned();
            handle = match known {
                Some(known) => known,
                None => {
                    let Some(found) = folder(&handle, part, false).await? else {
                        return Ok(None);
                    };
                    self.folders
                        .borrow_mut()
                        .insert(walked.clone(), found.clone());
                    found
                }
            };
        }
        Ok(Some(handle))
    }
}
