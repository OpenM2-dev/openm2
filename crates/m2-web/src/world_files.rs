//! The page's Singleplayer worlds in this browser's own storage (the origin
//! private file system), under `worlds/` (`worlds`): each a folder named as
//! the world, with its `save.toml` and, once played, its `world.json`. The
//! Singleplayer page lists them, makes them and removes them; the world's
//! worker (`server_worker`) opens one.

use anyhow::{Context, Result, anyhow, bail};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    DomException, FileSystemDirectoryHandle, FileSystemFileHandle, FileSystemGetFileOptions,
    FileSystemRemoveOptions, FileSystemWritableFileStream, WorkerGlobalScope,
};

use crate::page::js;
use crate::stored::{self, file, folder, missing};
use crate::worlds::{self, Listed, SAVE_FILE, SaveFile, WORLDS};

/// The server's file in a world's folder (`m2_server::store::world`).
pub(crate) const WORLD_FILE: &str = "world.json";
/// Where a write goes first: while it holds a whole world, it is the newer
/// of the two (`server_worker`).
pub(crate) const TEMP_FILE: &str = "world.json.tmp";
/// The most entries of `worlds/` looked at.
const MAX_ENTRIES: usize = 4_096;
/// The largest `save.toml` read, in bytes.
const MAX_SAVE_FILE: f64 = 4_096.0;

/// The folder of the worlds, made when `create` is set; none if there is
/// none.
async fn worlds_folder(create: bool) -> Result<Option<FileSystemDirectoryHandle>> {
    folder(&stored::top().await?, WORLDS, create).await
}

/// True if `error` says another tab or worker has the file open.
pub(crate) fn in_use(error: &JsValue) -> bool {
    error.dyn_ref::<DomException>().is_some_and(|e| {
        matches!(
            e.name().as_str(),
            "NoModificationAllowedError" | "InvalidStateError"
        )
    })
}

/// The worlds this browser holds, in the list's order. A folder whose name
/// a world can't have, or without a `save.toml` that reads, is no world.
pub(crate) async fn list() -> Result<Vec<Listed>> {
    let Some(top) = worlds_folder(false).await? else {
        return Ok(Vec::new());
    };
    let entries = top.values();
    let mut worlds = Vec::new();
    for _ in 0..MAX_ENTRIES {
        let next = JsFuture::from(entries.next().map_err(js)?)
            .await
            .map_err(js)
            .context("listing the worlds")?;
        if js_sys::Reflect::get(&next, &"done".into())
            .map_err(js)?
            .is_truthy()
        {
            break;
        }
        let entry = js_sys::Reflect::get(&next, &"value".into()).map_err(js)?;
        let Ok(folder) = entry.dyn_into::<FileSystemDirectoryHandle>() else {
            continue;
        };
        let name = folder.name();
        if !worlds::is_name(&name) || save_file(&folder).await.is_err() {
            continue;
        }
        let played = match file(&folder, WORLD_FILE).await {
            Ok(Some(world)) if world.size() > 0.0 => Some(world.last_modified()),
            _ => None,
        };
        worlds.push(Listed { name, played });
    }
    worlds::sort(&mut worlds);
    Ok(worlds)
}

/// The folder of the world `name` and its `save.toml`; why not, in words
/// for the player, if this browser holds no such world.
pub(crate) async fn open(name: &str) -> Result<(FileSystemDirectoryHandle, SaveFile)> {
    let none = || anyhow!("This browser holds no world named {name}: ?singleplayer lists them.");
    if !worlds::is_name(name) {
        return Err(none());
    }
    let top = worlds_folder(false).await?.ok_or_else(none)?;
    let folder = folder(&top, name, false).await?.ok_or_else(none)?;
    let save = save_file(&folder)
        .await
        .with_context(|| format!("The world {name} can't be played: its {SAVE_FILE}"))?;
    Ok((folder, save))
}

/// A world folder's `save.toml`, read.
async fn save_file(folder: &FileSystemDirectoryHandle) -> Result<SaveFile> {
    let found = file(folder, SAVE_FILE)
        .await?
        .with_context(|| format!("it has no {SAVE_FILE}"))?;
    if found.size() > MAX_SAVE_FILE {
        bail!("it is larger than {MAX_SAVE_FILE} bytes");
    }
    let text = JsFuture::from(found.text())
        .await
        .map_err(js)?
        .as_string()
        .context("it is not text")?;
    SaveFile::parse(&text).map_err(anyhow::Error::msg)
}

/// Makes a new world named `typed`, unless `listed` has one of that name
/// in any case: its folder, and its `save.toml` with a new owner's key.
/// The world's worker makes its world the first time it serves it. Its
/// name, trimmed; else why not, in words for the player.
pub(crate) async fn create(typed: &str, listed: &[Listed]) -> Result<String> {
    let others: Vec<&str> = listed.iter().map(|world| world.name.as_str()).collect();
    let name = worlds::check_name(typed, &others).map_err(anyhow::Error::msg)?;
    let top = worlds_folder(true)
        .await?
        .context("the browser's storage made no worlds folder")?;
    if folder(&top, &name, false).await?.is_some() {
        bail!("There is a folder named {name} among this browser's worlds already");
    }
    let made = folder(&top, &name, true)
        .await?
        .context("the browser's storage made no folder")?;
    let save = SaveFile {
        owner: random_bytes()?,
    };
    if let Err(error) = write_text(&made, SAVE_FILE, &save.text()).await {
        // A folder without its save.toml is no world: taken away again.
        let _ = remove(&name).await;
        return Err(error.context(format!("making the world {name}")));
    }
    Ok(name)
}

/// Writes the file `name` of `folder` whole, as `text`.
async fn write_text(folder: &FileSystemDirectoryHandle, name: &str, text: &str) -> Result<()> {
    let options = FileSystemGetFileOptions::new();
    options.set_create(true);
    let handle: FileSystemFileHandle =
        JsFuture::from(folder.get_file_handle_with_options(name, &options))
            .await
            .map_err(js)
            .with_context(|| name.to_owned())?
            .dyn_into()
            .map_err(|_| anyhow!("{name}: not a file"))?;
    let stream: FileSystemWritableFileStream = JsFuture::from(handle.create_writable())
        .await
        .map_err(js)
        .with_context(|| name.to_owned())?
        .dyn_into()
        .map_err(|_| anyhow!("{name}: not a stream"))?;
    JsFuture::from(stream.write_with_str(text).map_err(js)?)
        .await
        .map_err(js)
        .with_context(|| name.to_owned())?;
    JsFuture::from(stream.close())
        .await
        .map_err(js)
        .with_context(|| name.to_owned())?;
    Ok(())
}

/// Removes the world `name` for good; why not, in words for the player.
pub(crate) async fn remove(name: &str) -> Result<()> {
    let Some(top) = worlds_folder(false).await? else {
        return Ok(());
    };
    let options = FileSystemRemoveOptions::new();
    options.set_recursive(true);
    match JsFuture::from(top.remove_entry_with_options(name, &options)).await {
        Ok(_) => Ok(()),
        Err(error) if missing(&error) => Ok(()),
        Err(error) if in_use(&error) => {
            bail!("The world {name} is being played in another tab: close it there first.")
        }
        Err(error) => Err(anyhow!("removing the world {name}: {:#}", js(error))),
    }
}

/// `N` bytes from the browser's random numbers for cryptography, in the
/// page or in a worker.
pub(crate) fn random_bytes<const N: usize>() -> Result<[u8; N]> {
    let crypto = match web_sys::window() {
        Some(window) => window.crypto(),
        None => js_sys::global()
            .unchecked_into::<WorkerGlobalScope>()
            .crypto(),
    }
    .map_err(js)
    .context("the browser has no random numbers for the page")?;
    let mut bytes = [0u8; N];
    crypto
        .get_random_values_with_u8_array(&mut bytes)
        .map_err(js)
        .context("the browser's random numbers")?;
    Ok(bytes)
}
