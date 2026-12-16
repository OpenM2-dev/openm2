//! `?import`: the player's own client imported into this browser's own
//! storage, as the launcher imports it on the desktop. The page says what
//! the browser holds (no import, an unfinished one, one this openm2 can't
//! use, or a current one, with its maps), and asks for the client folder
//! and the keys file. Import asks the browser to keep the page's storage,
//! removes what it held, and starts the import's worker (`import_worker`)
//! with the picked files; the page shows how far it has got, then the
//! import's report. Stop ends the worker, leaving an unfinished import;
//! Remove takes the import away.

use std::cell::RefCell;
use std::rc::Rc;

use anyhow::{Context, Result, anyhow};
use m2_assets::folder::FolderFile;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    Document, ErrorEvent, HtmlButtonElement, HtmlInputElement, MessageEvent, StorageEstimate,
    Window, Worker, WorkerOptions, WorkerType,
};

use crate::page::{js, now, status};
use crate::stored::{self, Held};

/// What the page says of the import, under what the browser holds.
const ASK: &str = "Import your own client into this browser: pick its folder and your keys \
                   file (keys.toml), then Import. The page reads them on this computer and \
                   uploads nothing, whatever the browser's question says; the keys are not \
                   kept. The import stays in this browser's storage.";

/// The page's controls, and the import's worker while it runs.
struct Page {
    window: Window,
    folder: HtmlInputElement,
    keys: HtmlInputElement,
    import: HtmlButtonElement,
    stop: HtmlButtonElement,
    remove: HtmlButtonElement,
    /// The helpers the address asks for (`helpers=N`), if it does.
    helpers: Option<usize>,
    worker: RefCell<Option<Running>>,
}

/// An import under way.
struct Running {
    worker: Worker,
    /// The picked files and the keys' text, until the worker is ready for
    /// them.
    job: Option<js_sys::Object>,
    /// When it started, in the browser's milliseconds.
    started: f64,
    /// Where it is, and the last line it said.
    progress: String,
    said: String,
}

/// Shows what the browser holds and the import's controls; the import, by
/// `helpers` helpers if the address says how many.
pub(crate) async fn show(window: Window, helpers: Option<usize>) -> Result<()> {
    let document = window.document().context("no document")?;
    let page = Rc::new(Page {
        folder: input(&document, "Client folder ", true)?,
        keys: input(&document, "Keys file ", false)?,
        import: button(&document, "Import")?,
        stop: button(&document, "Stop")?,
        remove: button(&document, "Remove the import")?,
        window,
        helpers,
        worker: RefCell::new(None),
    });
    page.stop.set_disabled(true);
    on_click(&page.import, &page, |page| {
        wasm_bindgen_futures::spawn_local(async move {
            if let Err(error) = start(&page).await {
                page.idle();
                status(&format!("{error:#}\n\n{ASK}"));
            }
        });
    })?;
    on_click(&page.stop, &page, |page| {
        page.end();
        status(&format!(
            "Stopped. The import is unfinished: import again to use it.\n\n{ASK}"
        ));
    })?;
    on_click(&page.remove, &page, |_| {
        wasm_bindgen_futures::spawn_local(async move {
            let text = match stored::remove().await {
                Ok(()) => "The import is removed from this browser.".to_owned(),
                Err(error) => format!("{error:#}"),
            };
            status(&format!("{text}\n\n{ASK}"));
        });
    })?;
    status(&format!("{}\n\n{ASK}", held().await?));
    Ok(())
}

/// What the browser holds, in words.
async fn held() -> Result<String> {
    Ok(match stored::held().await? {
        Held::Nothing => "This browser holds no import of your client.".to_owned(),
        Held::Unfinished => "This browser holds an unfinished import: import again.".to_owned(),
        Held::Unusable(why) => {
            format!("This browser's import can't be used ({why}): import again.")
        }
        Held::Current(import, folder) => {
            let content = match import.content_current().await {
                Ok(()) => " It holds the server's content too.".to_owned(),
                Err(why) => format!(" Its server content: {why}, so import again for it."),
            };
            format!(
                "This browser holds an import of your client. Open a map of it with \
                 ?map=NAME&imported=1, or a model with ?model=PATH&imported=1. Its maps: {}.{content}",
                maps(&folder).join(", ")
            )
        }
    })
}

/// The maps an import's `assets.toml` names, by their folders, each once.
fn maps(folder: &FolderFile) -> Vec<String> {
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

/// Starts importing the picked folder with the picked keys.
async fn start(page: &Rc<Page>) -> Result<()> {
    if page.worker.borrow().is_some() {
        return Ok(());
    }
    let files = page
        .folder
        .files()
        .filter(|files| files.length() > 0)
        .context("Pick your client folder first.")?;
    let keys = page
        .keys
        .files()
        .and_then(|files| files.get(0))
        .context("Pick your keys file (keys.toml) first.")?;
    page.busy();
    let keys = JsFuture::from(keys.text())
        .await
        .map_err(js)?
        .as_string()
        .context("the keys file is not text")?;
    let picked = js_sys::Array::new();
    let mut size = 0.0;
    for file in (0..files.length()).filter_map(|i| files.get(i)) {
        size += file.size();
        picked.push(&file);
    }

    // Kept until the player removes it, if the browser agrees; room for it.
    let storage = stored::storage();
    let kept = JsFuture::from(storage.persist().map_err(js)?)
        .await
        .ok()
        .and_then(|kept| kept.as_bool())
        .unwrap_or(false);
    let estimate: StorageEstimate = JsFuture::from(storage.estimate().map_err(js)?)
        .await
        .map_err(js)?
        .unchecked_into();
    let room = estimate.get_quota().unwrap_or(0.0) - estimate.get_usage().unwrap_or(0.0);
    stored::remove().await?;
    let gigabytes = |bytes: f64| bytes / 1e9;
    let mut storage_note = format!(
        "Your client: {} files, {:.1} GB. This browser lets the page keep {:.1} GB more, {}.",
        files.length(),
        gigabytes(size),
        gigabytes(room),
        if kept {
            "and keeps it until you remove it"
        } else {
            "but may clear it when the disk runs low"
        }
    );
    if room < size {
        storage_note.push_str(" The import may not fit.");
    }

    let options = WorkerOptions::new();
    options.set_type(WorkerType::Module);
    let worker = Worker::new_with_options("./import.js", &options).map_err(js)?;
    let job = js_sys::Object::new();
    js_sys::Reflect::set(&job, &"files".into(), &picked).map_err(js)?;
    js_sys::Reflect::set(&job, &"keys".into(), &keys.into()).map_err(js)?;
    if let Some(helpers) = page.helpers {
        js_sys::Reflect::set(&job, &"helpers".into(), &(helpers as f64).into()).map_err(js)?;
    }
    let heard = Rc::clone(page);
    let listen = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
        heard.heard(&event.data(), &storage_note);
    });
    worker.set_onmessage(Some(listen.as_ref().unchecked_ref()));
    listen.forget();
    let failed = Rc::clone(page);
    let crash = Closure::<dyn FnMut(ErrorEvent)>::new(move |event: ErrorEvent| {
        failed.end();
        status(&format!(
            "The import stopped: {}. It is unfinished: import again.\n\n{ASK}",
            event.message()
        ));
    });
    worker.set_onerror(Some(crash.as_ref().unchecked_ref()));
    crash.forget();
    *page.worker.borrow_mut() = Some(Running {
        worker,
        job: Some(job),
        started: now(&page.window),
        progress: "starting".to_owned(),
        said: String::new(),
    });
    status("Starting the import…");
    Ok(())
}

impl Page {
    /// What the worker told: `{kind, text}`.
    fn heard(self: &Rc<Self>, message: &JsValue, storage_note: &str) {
        let field = |name: &str| {
            js_sys::Reflect::get(message, &name.into())
                .ok()
                .and_then(|value| value.as_string())
                .unwrap_or_default()
        };
        let (kind, text) = (field("kind"), field("text"));
        let mut worker = self.worker.borrow_mut();
        let Some(running) = worker.as_mut() else {
            return;
        };
        let seconds = (now(&self.window) - running.started) / 1000.0;
        match kind.as_str() {
            "ready" => {
                // Handed over once: the page keeps neither the keys nor the files.
                let Some(job) = running.job.take() else {
                    return;
                };
                if let Err(error) = running.worker.post_message(&job) {
                    drop(worker);
                    self.end();
                    status(&format!("Starting the import: {:#}\n\n{ASK}", js(error)));
                }
                return;
            }
            "progress" => running.progress = text,
            "said" => running.said = text,
            "done" | "failed" => {
                drop(worker);
                self.end();
                if kind == "failed" {
                    status(&format!(
                        "The import failed after {seconds:.0} s: {text}\nIt is unfinished: import again.\n\n{ASK}"
                    ));
                    return;
                }
                status(&format!("Imported in {seconds:.0} s.\n{text}"));
                wasm_bindgen_futures::spawn_local(async move {
                    if let Ok(held) = held().await {
                        status(&format!("Imported in {seconds:.0} s.\n{text}\n\n{held}"));
                    }
                });
                return;
            }
            _ => return,
        }
        status(&format!(
            "{storage_note}\nImporting your client, on this computer: {}, {seconds:.0} s so far.\n{}",
            running.progress, running.said
        ));
    }

    /// The import's controls while it runs.
    fn busy(&self) {
        self.import.set_disabled(true);
        self.remove.set_disabled(true);
        self.stop.set_disabled(false);
    }

    /// The import's controls while none runs.
    fn idle(&self) {
        self.import.set_disabled(false);
        self.remove.set_disabled(false);
        self.stop.set_disabled(true);
    }

    /// Ends the worker, if one runs.
    fn end(&self) {
        if let Some(running) = self.worker.borrow_mut().take() {
            running.worker.terminate();
        }
        self.idle();
    }
}

/// A file input in the page's actions, labelled `label`: a folder's with
/// `folder`, else a keys file's.
fn input(document: &Document, label: &str, folder: bool) -> Result<HtmlInputElement> {
    let input: HtmlInputElement = document
        .create_element("input")
        .map_err(js)?
        .dyn_into()
        .map_err(|_| anyhow!("not an input"))?;
    input.set_type("file");
    if folder {
        input.set_webkitdirectory(true);
    } else {
        input.set_accept(".toml");
    }
    let wrapper = document.create_element("label").map_err(js)?;
    wrapper.set_text_content(Some(label));
    wrapper.append_child(&input).map_err(js)?;
    actions(document)?.append_child(&wrapper).map_err(js)?;
    Ok(input)
}

/// A button in the page's actions.
fn button(document: &Document, text: &str) -> Result<HtmlButtonElement> {
    let button: HtmlButtonElement = document
        .create_element("button")
        .map_err(js)?
        .dyn_into()
        .map_err(|_| anyhow!("not a button"))?;
    button.set_text_content(Some(text));
    actions(document)?.append_child(&button).map_err(js)?;
    Ok(button)
}

/// The page's actions, where its controls go.
fn actions(document: &Document) -> Result<web_sys::Element> {
    document
        .get_element_by_id("actions")
        .ok_or_else(|| anyhow!("the page has no #actions"))
}

/// Calls `click` with the page when `button` is clicked, for as long as
/// the page is open.
fn on_click(
    button: &HtmlButtonElement,
    page: &Rc<Page>,
    click: impl Fn(Rc<Page>) + 'static,
) -> Result<()> {
    let page = Rc::clone(page);
    let closure = Closure::<dyn FnMut()>::new(move || click(Rc::clone(&page)));
    button
        .add_event_listener_with_callback("click", closure.as_ref().unchecked_ref())
        .map_err(js)?;
    closure.forget();
    Ok(())
}
