//! The player's client, as the page's message hands it to a worker (the
//! import's, `import_worker`, and its helpers, `helpers`): the picked
//! folder's files and the keys file's text. A worker reads the picked
//! files synchronously (`FileReaderSync`), a block at a time (`blocks`),
//! so `m2_assets` opens the client's archives on them as on the desktop's
//! disk.

use std::cell::RefCell;
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, anyhow, bail};
use m2_assets::{ClientFile, ClientFiles, Vfs, parse_keys};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use web_sys::{File, FileReaderSync};

use crate::blocks::Blocks;
use crate::page::js;
use crate::picked::Picked;

thread_local! {
    /// The picked files, by number. A worker has one thread: the client's
    /// `ClientFiles` holds the numbers, which threads may share, and the
    /// files are read here.
    static PICKED: RefCell<Vec<File>> = const { RefCell::new(Vec::new()) };
    /// The blocks of the picked files read so far.
    static BLOCKS: RefCell<Blocks> = RefCell::new(Blocks::new(0));
}

/// The client of a message, open.
pub(crate) struct Client {
    pub(crate) files: PickedFiles,
    /// The picked folder, as `files` names it.
    pub(crate) root: PathBuf,
    /// Its archives, open.
    pub(crate) vfs: Vfs,
}

/// Opens the client of the page's message `{files, keys}` (the picked
/// folder's files, the keys file's text), keeping at most `kept` bytes of
/// the files' blocks between reads.
pub(crate) fn open(message: &JsValue, kept: usize) -> Result<Client> {
    let files: js_sys::Array = js_sys::Reflect::get(message, &"files".into())
        .map_err(js)?
        .dyn_into()
        .map_err(|_| anyhow!("the page sent no files"))?;
    let keys = parse_keys(&keys_text(message)?).map_err(|why| anyhow!("your keys file: {why}"))?;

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
    BLOCKS.with(|blocks| *blocks.borrow_mut() = Blocks::new(kept));
    let files = PickedFiles(Picked::new(paths));
    let root = files
        .0
        .root()
        .context("the folder holds no files")?
        .to_owned();
    let vfs = Vfs::open_client_in(&files, &root, &keys)?;
    if vfs.archives().is_empty() {
        bail!(
            "no .eix archives in {}: is it your client's folder?",
            root.join("pack").display()
        );
    }
    Ok(Client { files, root, vfs })
}

/// The keys file's text in the page's message.
pub(crate) fn keys_text(message: &JsValue) -> Result<String> {
    js_sys::Reflect::get(message, &"keys".into())
        .map_err(js)?
        .as_string()
        .context("the page sent no keys")
}

/// The picked folder's files, numbers into [`PICKED`].
pub(crate) struct PickedFiles(Picked<usize>);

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
