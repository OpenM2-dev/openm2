//! The game's files as the page reads them from the browser's import: an
//! asset store (`m2_assets::AssetStore`) whose files come late. A page
//! can't wait for a file, so the store knows which files there are at once,
//! from the import's list, and answers a file it has not read yet "not
//! yet" (`AssetError::NotYet`) while it reads it in the background, up to
//! [`AT_ONCE`] at a time. The game asks again at a later frame, and gets
//! it then. The store keeps what it read for that (`kept`): up to
//! [`KEPT`] bytes, and the files read or used in the last [`FRESH`]
//! milliseconds whatever their bytes.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;

use anyhow::Result;
use m2_assets::folder::check_path;
use m2_assets::{AssetError, AssetStore};
use wasm_bindgen::JsValue;
use wasm_bindgen_futures::JsFuture;

use crate::kept::Kept;
use crate::stored::Reader;

/// Most files read at once.
const AT_ONCE: usize = 32;

/// The most bytes kept of the files read, beyond the fresh ones.
const KEPT: usize = 256 << 20;

/// Milliseconds a file read or used stays kept, whatever the bytes.
const FRESH: f64 = 30_000.0;

/// The import's files, read in the background. Its clones share them.
#[derive(Clone)]
pub(crate) struct LateStore(Rc<Shared>);

struct Shared {
    reader: Reader,
    /// Every file of the import, by its path.
    files: HashSet<String>,
    state: RefCell<State>,
}

struct State {
    kept: Kept,
    /// The files asked for and not read yet: being read, or waiting.
    asked: HashSet<String>,
    waiting: VecDeque<String>,
    reading: usize,
    /// Files whose read failed, said at the next read: why, or none when
    /// the import no longer has the file.
    failed: HashMap<String, Option<String>>,
    /// Reads answered "not yet".
    late: u64,
    /// The promises of [`LateStore::settled`], resolved once every read
    /// ended.
    settled: Vec<js_sys::Function>,
}

impl LateStore {
    /// The files of the import that `reader` reads, `files` their paths.
    pub(crate) fn new(reader: Reader, files: Vec<String>) -> Self {
        Self(Rc::new(Shared {
            reader,
            files: files.into_iter().collect(),
            state: RefCell::new(State {
                kept: Kept::new(KEPT, FRESH),
                asked: HashSet::new(),
                waiting: VecDeque::new(),
                reading: 0,
                failed: HashMap::new(),
                late: 0,
                settled: Vec::new(),
            }),
        }))
    }

    /// Done once every file asked for so far was read (or failed).
    pub(crate) fn settled(&self) -> impl Future<Output = ()> + 'static {
        let store = self.clone();
        async move {
            let promise = {
                let mut state = store.0.state.borrow_mut();
                if state.asked.is_empty() {
                    return;
                }
                let mut resolve = None;
                let promise = js_sys::Promise::new(&mut |done, _| resolve = Some(done));
                state.settled.extend(resolve);
                promise
            };
            // It resolves, never rejects.
            let _ = JsFuture::from(promise).await;
        }
    }

    /// Starts reading the files waiting, while fewer than [`AT_ONCE`] are
    /// being read.
    fn read_more(&self) {
        loop {
            let path = {
                let mut state = self.0.state.borrow_mut();
                if state.reading >= AT_ONCE {
                    return;
                }
                let Some(path) = state.waiting.pop_front() else {
                    return;
                };
                state.reading += 1;
                path
            };
            let store = self.clone();
            wasm_bindgen_futures::spawn_local(async move {
                let read = store.0.reader.read(&path).await;
                store.came(path, read);
            });
        }
    }

    /// The read of `path` ended.
    fn came(&self, path: String, read: Result<Option<Vec<u8>>>) {
        {
            let mut state = self.0.state.borrow_mut();
            state.reading -= 1;
            state.asked.remove(&path);
            match read {
                Ok(Some(bytes)) => state.kept.keep(path, bytes, now()),
                Ok(None) => {
                    state.failed.insert(path, None);
                }
                Err(error) => {
                    state.failed.insert(path, Some(format!("{error:#}")));
                }
            }
        }
        self.read_more();
        let settled = {
            let mut state = self.0.state.borrow_mut();
            match state.asked.is_empty() {
                true => std::mem::take(&mut state.settled),
                false => Vec::new(),
            }
        };
        for resolve in settled {
            let _ = resolve.call0(&JsValue::NULL);
        }
    }
}

impl AssetStore for LateStore {
    fn exists(&self, path: &str) -> bool {
        self.0.files.contains(path)
    }

    /// A file read is there; one not read yet is late, and read meanwhile.
    fn read(&self, path: &str) -> Result<Vec<u8>, AssetError> {
        check_path(path).map_err(|reason| AssetError::UnsafePath {
            name: path.into(),
            reason,
        })?;
        if !self.0.files.contains(path) {
            return Err(AssetError::NotFound(path.into()));
        }
        {
            let mut state = self.0.state.borrow_mut();
            if let Some(bytes) = state.kept.get(path, now()) {
                return Ok(bytes);
            }
            if let Some(failed) = state.failed.remove(path) {
                return Err(match failed {
                    None => AssetError::NotFound(path.into()),
                    Some(detail) => AssetError::Asset {
                        path: path.to_owned(),
                        detail,
                    },
                });
            }
            state.late += 1;
            if state.asked.insert(path.to_owned()) {
                state.waiting.push_back(path.to_owned());
            }
        }
        self.read_more();
        Err(AssetError::NotYet(path.to_owned()))
    }

    fn late(&self) -> u64 {
        self.0.state.borrow().late
    }
}

/// The time, in milliseconds.
fn now() -> f64 {
    js_sys::Date::now()
}
