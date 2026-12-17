//! The import's worker for the launcher's page (`launcher_page`): the
//! client folder and keys file the player picked, imported by `m2_import`
//! in a worker (`import.js`, `import_worker`) into this browser's own
//! storage (`stored`), as the launcher imports the client on the desktop.
//! The page asks the browser to keep its storage first ([`make_room`]) and
//! removes what it held; the worker tells how far it has got ([`Heard`]).
//! Stopping it ends the worker, leaving an unfinished import.

use std::cell::RefCell;
use std::rc::Rc;

use anyhow::Result;
use m2_assets::folder::FolderFile;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    ErrorEvent, FileList, MessageEvent, StorageEstimate, Worker, WorkerOptions, WorkerType,
};

use crate::page::js;
use crate::stored;

/// What the import's worker said.
pub(crate) enum Heard {
    /// Where the import is, and how far it has got, from 0 to 1.
    Progress { text: String, share: f32 },
    /// A line the import printed (`openm2 assets import`'s).
    Said(String),
    /// Done, with its report.
    Done(String),
    /// Failed, with why: the import is unfinished.
    Failed(String),
}

/// An import under way: its worker, ended when this is dropped.
pub(crate) struct Importing {
    worker: Worker,
}

impl Importing {
    /// Starts importing `files`, the picked folder's, with `keys`, the keys
    /// file's text, by `helpers` helpers if the address says how many;
    /// `heard` hears the worker. The page keeps neither the files nor the
    /// keys: they go to the worker once it listens.
    pub(crate) fn start(
        files: &FileList,
        keys: String,
        helpers: Option<usize>,
        heard: impl Fn(Heard) + 'static,
    ) -> Result<Self> {
        let picked = js_sys::Array::new();
        for file in (0..files.length()).filter_map(|i| files.get(i)) {
            picked.push(&file);
        }
        let options = WorkerOptions::new();
        options.set_type(WorkerType::Module);
        let worker = Worker::new_with_options("./import.js", &options).map_err(js)?;
        let job = js_sys::Object::new();
        js_sys::Reflect::set(&job, &"files".into(), &picked).map_err(js)?;
        js_sys::Reflect::set(&job, &"keys".into(), &keys.into()).map_err(js)?;
        if let Some(helpers) = helpers {
            js_sys::Reflect::set(&job, &"helpers".into(), &(helpers as f64).into()).map_err(js)?;
        }
        let job = RefCell::new(Some(job));
        let heard = Rc::new(heard);
        let told = Rc::clone(&heard);
        let to = worker.clone();
        let listen = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
            let message = event.data();
            let field = |name: &str| {
                js_sys::Reflect::get(&message, &name.into())
                    .ok()
                    .and_then(|value| value.as_string())
                    .unwrap_or_default()
            };
            let text = field("text");
            match field("kind").as_str() {
                // Handed over once.
                "ready" => {
                    let job = job.borrow_mut().take();
                    if let Some(job) = job
                        && let Err(error) = to.post_message(&job)
                    {
                        told(Heard::Failed(format!(
                            "starting the import: {:#}",
                            js(error)
                        )));
                    }
                }
                "progress" => {
                    let share = js_sys::Reflect::get(&message, &"share".into())
                        .ok()
                        .and_then(|share| share.as_f64())
                        .unwrap_or(0.0);
                    told(Heard::Progress {
                        text,
                        share: share.clamp(0.0, 1.0) as f32,
                    });
                }
                "said" => told(Heard::Said(text)),
                "done" => told(Heard::Done(text)),
                "failed" => told(Heard::Failed(text)),
                _ => {}
            }
        });
        worker.set_onmessage(Some(listen.as_ref().unchecked_ref()));
        // The worker may speak until it is ended.
        listen.forget();
        let crash = Closure::<dyn FnMut(ErrorEvent)>::new(move |event: ErrorEvent| {
            heard(Heard::Failed(format!("it stopped: {}", event.message())));
        });
        worker.set_onerror(Some(crash.as_ref().unchecked_ref()));
        crash.forget();
        Ok(Self { worker })
    }
}

impl Drop for Importing {
    fn drop(&mut self) {
        self.worker.set_onmessage(None);
        self.worker.set_onerror(None);
        self.worker.terminate();
    }
}

/// Asks the browser to keep the page's storage until the player removes
/// it, then removes what it held; how it went in words, for the console,
/// and whether `size` bytes may not fit in the room it gives the page.
pub(crate) async fn make_room(count: u32, size: f64) -> Result<(String, bool)> {
    let storage = stored::storage();
    let kept = JsFuture::from(storage.persist().map_err(js)?)
        .await
        .ok()
        .and_then(|kept| kept.as_bool())
        .unwrap_or(false);
    stored::remove().await?;
    let estimate: StorageEstimate = JsFuture::from(storage.estimate().map_err(js)?)
        .await
        .map_err(js)?
        .unchecked_into();
    let room = estimate.get_quota().unwrap_or(0.0) - estimate.get_usage().unwrap_or(0.0);
    let gigabytes = |bytes: f64| bytes / 1e9;
    let note = format!(
        "the client picked: {count} files, {:.1} GB. This browser lets the page keep {:.1} GB more, {}.",
        gigabytes(size),
        gigabytes(room),
        if kept {
            "and keeps it until the player removes it"
        } else {
            "but may clear it when the disk runs low"
        }
    );
    Ok((note, room < size))
}

/// The maps an import's `assets.toml` names, by their folders, each once.
pub(crate) fn maps(folder: &FolderFile) -> Vec<String> {
    let mut names: Vec<String> = folder
        .maps
        .iter()
        .map(|entry| {
            entry
                .map
                .strip_suffix("/map.toml")
                .unwrap_or(&entry.map)
                .to_owned()
        })
        .collect();
    names.sort();
    names.dedup();
    names
}
