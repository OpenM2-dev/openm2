//! The import's helpers: workers of the import's worker (`help.js`), each
//! the page's module again, with the module the import's worker compiled,
//! and the player's client of the page's message, its archives open. The
//! import hands its heavy work to them as jobs (`m2_import::work`): the
//! models, the textures, the maps' areas. A helper does the jobs it gets,
//! a few at once, and sends back what each did with the files it wrote;
//! those go into the import's bundles in the jobs' order, so the import
//! writes the same files with any number of helpers. A model's writing
//! goes to the helper that read it, which kept it.
//!
//! A helper tells the import's worker `{ready}` once its client is open,
//! `{done}` (the answers' bytes) for each batch of jobs, or `{failed}`
//! with why; each says how much memory its module holds (`memory`).

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

use anyhow::{Context, Result, anyhow, bail};
use m2_assets::AssetSink;
use m2_import::work::{Answer, Helpers, Job, Kept, Waiting, answer, decode_answers, encode_jobs};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    DedicatedWorkerGlobalScope, ErrorEvent, MessageEvent, Worker, WorkerOptions, WorkerType,
};

use crate::client::{self, Client};
use crate::page::js;

/// The most bytes of the picked files a helper keeps in blocks between
/// reads: its jobs read a few files at a time.
const HELPER_BLOCKS: usize = 32 << 20;

/// The most jobs a helper gets at once: fewer messages, and neighbouring
/// files of the same archive read together; fewer when few are left, so
/// the helpers finish together.
const MOST_AT_ONCE: usize = 8;

thread_local! {
    /// This helper's client, and what it keeps from job to job.
    static HELPER: RefCell<Option<(Client, Kept)>> = const { RefCell::new(None) };
}

/// A helper's start (`help.js`), with the import's worker's first message
/// `{files, keys}`: it opens the client, says it is ready, and does the
/// jobs it is sent.
#[wasm_bindgen]
pub fn import_helper(start: JsValue) {
    let scope: DedicatedWorkerGlobalScope = js_sys::global().unchecked_into();
    match client::open(&start, HELPER_BLOCKS) {
        Ok(client) => HELPER.with(|helper| *helper.borrow_mut() = Some((client, Kept::default()))),
        Err(error) => return tell_failed(&format!("{error:#}")),
    }
    let listen = Closure::<dyn FnMut(MessageEvent)>::new(|event: MessageEvent| {
        let jobs = js_sys::Uint8Array::new(&event.data()).to_vec();
        let answered = HELPER.with(|helper| match &*helper.borrow() {
            Some((client, kept)) => answer(&client.vfs, kept, &jobs),
            None => Err(anyhow!("the helper has no client")),
        });
        match answered {
            Ok(bytes) => tell_done(&bytes),
            Err(error) => tell_failed(&format!("{error:#}")),
        }
    });
    scope.set_onmessage(Some(listen.as_ref().unchecked_ref()));
    // It listens for as long as the worker lives.
    listen.forget();
    let message = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&message, &"ready".into(), &true.into());
    tell(&message, None);
}

/// Sends the answers' bytes to the import's worker.
fn tell_done(bytes: &[u8]) {
    let buffer = js_sys::Uint8Array::from(bytes).buffer();
    let message = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&message, &"done".into(), &buffer);
    tell(&message, Some(&buffer));
}

/// Tells the import's worker why this helper can't go on.
fn tell_failed(why: &str) {
    let message = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&message, &"failed".into(), &why.into());
    tell(&message, None);
}

/// Posts `message` with this helper's memory, handing over `buffer`.
fn tell(message: &js_sys::Object, buffer: Option<&js_sys::ArrayBuffer>) {
    let _ = js_sys::Reflect::set(message, &"memory".into(), &memory().into());
    let scope: DedicatedWorkerGlobalScope = js_sys::global().unchecked_into();
    let _ = match buffer {
        Some(buffer) => scope.post_message_with_transfer(message, &js_sys::Array::of1(buffer)),
        None => scope.post_message(message),
    };
}

/// The bytes of this module's memory, in the worker it runs in.
pub(crate) fn memory() -> f64 {
    js_sys::Reflect::get(&wasm_bindgen::memory(), &"buffer".into())
        .ok()
        .and_then(|buffer| js_sys::Reflect::get(&buffer, &"byteLength".into()).ok())
        .and_then(|bytes| bytes.as_f64())
        .unwrap_or_default()
}

/// The import's helpers, as the import's worker runs them: the import's
/// [`Helpers`]. Ended when dropped.
pub(crate) struct Workers<'a> {
    workers: Vec<Worker>,
    heard: Rc<RefCell<Heard>>,
    /// The import's sink, for the files the jobs wrote.
    out: &'a dyn AssetSink,
    /// Which helper read each GR2 file not yet written.
    models: RefCell<HashMap<Vec<u8>, usize>>,
    _listening: Vec<Listening>,
}

/// What a helper's messages and its failure call, held as long as it runs.
type Listening = (
    Closure<dyn FnMut(MessageEvent)>,
    Closure<dyn FnMut(ErrorEvent)>,
);

/// What the helpers told, not yet taken.
#[derive(Default)]
struct Heard {
    /// Each answer: the helper, and its bytes (none for `ready`).
    answers: VecDeque<(usize, Option<Vec<u8>>)>,
    /// Why a helper stopped, if one did.
    failed: Option<String>,
    /// The most memory a helper's module held, in bytes.
    memory: f64,
    /// Called at a helper's next answer.
    wake: Option<js_sys::Function>,
}

impl<'a> Workers<'a> {
    /// Starts `count` helpers on the client of the page's message `start`
    /// (`{files, keys}`), their jobs' files going into `out`; ready once
    /// each has the client's archives open.
    pub(crate) async fn start(
        count: usize,
        start: &JsValue,
        out: &'a dyn AssetSink,
    ) -> Result<Self> {
        let message = js_sys::Object::new();
        for field in ["files", "keys"] {
            let value = js_sys::Reflect::get(start, &field.into()).map_err(js)?;
            js_sys::Reflect::set(&message, &field.into(), &value).map_err(js)?;
        }
        js_sys::Reflect::set(&message, &"module".into(), &wasm_bindgen::module()).map_err(js)?;
        let options = WorkerOptions::new();
        options.set_type(WorkerType::Module);
        let heard = Rc::new(RefCell::new(Heard::default()));
        let mut workers = Vec::with_capacity(count);
        let mut listening = Vec::with_capacity(count);
        for helper in 0..count {
            let worker = Worker::new_with_options("./help.js", &options).map_err(js)?;
            let told = {
                let heard = Rc::clone(&heard);
                Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
                    let message = event.data();
                    let field = |name: &str| js_sys::Reflect::get(&message, &name.into()).ok();
                    let mut state = heard.borrow_mut();
                    if let Some(memory) = field("memory").and_then(|memory| memory.as_f64()) {
                        state.memory = state.memory.max(memory);
                    }
                    if let Some(done) = field("done").filter(|done| done.is_object()) {
                        let bytes = js_sys::Uint8Array::new(&done).to_vec();
                        state.answers.push_back((helper, Some(bytes)));
                    } else if field("ready").is_some_and(|ready| ready.is_truthy()) {
                        state.answers.push_back((helper, None));
                    } else {
                        let why = field("failed")
                            .and_then(|why| why.as_string())
                            .unwrap_or_else(|| "it said something else".to_owned());
                        state
                            .failed
                            .get_or_insert_with(|| format!("a helper of the import: {why}"));
                    }
                    let wake = state.wake.take();
                    drop(state);
                    if let Some(wake) = wake {
                        let _ = wake.call0(&JsValue::UNDEFINED);
                    }
                })
            };
            let crashed = {
                let heard = Rc::clone(&heard);
                Closure::<dyn FnMut(ErrorEvent)>::new(move |event: ErrorEvent| {
                    // Told here, not passed up as this worker's own error.
                    event.prevent_default();
                    let mut state = heard.borrow_mut();
                    state.failed.get_or_insert_with(|| {
                        format!("a helper of the import stopped: {}", event.message())
                    });
                    let wake = state.wake.take();
                    drop(state);
                    if let Some(wake) = wake {
                        let _ = wake.call0(&JsValue::UNDEFINED);
                    }
                })
            };
            worker.set_onmessage(Some(told.as_ref().unchecked_ref()));
            worker.set_onerror(Some(crashed.as_ref().unchecked_ref()));
            worker.post_message(&message).map_err(js)?;
            workers.push(worker);
            listening.push((told, crashed));
        }
        let workers = Self {
            workers,
            heard,
            out,
            models: RefCell::new(HashMap::new()),
            _listening: listening,
        };
        for _ in 0..count {
            if workers.answer().await?.1.is_some() {
                bail!("a helper of the import answered before it was asked");
            }
        }
        Ok(workers)
    }

    /// The most memory a helper's module has held, in bytes, whenever
    /// asked.
    pub(crate) fn memory_of(&self) -> impl Fn() -> f64 + use<> {
        let heard = Rc::clone(&self.heard);
        move || heard.borrow().memory
    }

    /// The next answer of a helper; why one stopped, if one did.
    async fn answer(&self) -> Result<(usize, Option<Vec<u8>>)> {
        loop {
            {
                let mut heard = self.heard.borrow_mut();
                if let Some(why) = &heard.failed {
                    bail!("{why}");
                }
                if let Some(answer) = heard.answers.pop_front() {
                    return Ok(answer);
                }
            }
            let heard = Rc::clone(&self.heard);
            let answered = js_sys::Promise::new(&mut |wake, _| {
                heard.borrow_mut().wake = Some(wake);
            });
            JsFuture::from(answered).await.map_err(js)?;
        }
    }

    /// Hands `jobs` to the helper `helper`.
    fn send<'j>(&self, helper: usize, jobs: impl ExactSizeIterator<Item = &'j Job>) -> Result<()> {
        let worker = self
            .workers
            .get(helper)
            .context("the import has no such helper")?;
        let buffer = js_sys::Uint8Array::from(encode_jobs(jobs).as_slice()).buffer();
        worker
            .post_message_with_transfer(&buffer, &js_sys::Array::of1(&buffer))
            .map_err(js)
    }

    /// The helper a model's writing goes to: the one that read it.
    fn reader_of(&self, gr2: &[u8]) -> Result<usize> {
        self.models
            .borrow_mut()
            .remove(gr2)
            .with_context(|| format!("{} was never read", gr2.escape_ascii()))
    }
}

impl Helpers for Workers<'_> {
    fn run<'h>(&'h self, jobs: Vec<Job>) -> Waiting<'h> {
        Box::pin(async move {
            let count = jobs.len();
            // Each helper's own jobs (the writing of models it read), then
            // the rest for any.
            let mut own: Vec<VecDeque<usize>> =
                self.workers.iter().map(|_| VecDeque::new()).collect();
            let mut any = VecDeque::new();
            for (index, job) in jobs.iter().enumerate() {
                match job {
                    Job::WriteModel { gr2, .. } => own
                        .get_mut(self.reader_of(gr2)?)
                        .context("the import has no such helper")?
                        .push_back(index),
                    _ => any.push_back(index),
                }
            }
            // The jobs each helper is doing; none when it waits.
            let mut doing: Vec<Vec<usize>> = self.workers.iter().map(|_| Vec::new()).collect();
            let mut answers: Vec<Option<Answer>> = (0..count).map(|_| None).collect();
            let mut left = count;
            while left > 0 {
                let waiting = any.len() + own.iter().map(VecDeque::len).sum::<usize>();
                let size = (waiting / (2 * self.workers.len())).clamp(1, MOST_AT_ONCE);
                for (helper, (doing, own)) in doing.iter_mut().zip(&mut own).enumerate() {
                    if !doing.is_empty() {
                        continue;
                    }
                    while doing.len() < size {
                        let Some(index) = own.pop_front().or_else(|| any.pop_front()) else {
                            break;
                        };
                        doing.push(index);
                    }
                    if doing.is_empty() {
                        continue;
                    }
                    for index in doing.iter() {
                        if let Some(Job::ReadModel { gr2 }) = jobs.get(*index) {
                            self.models.borrow_mut().insert(gr2.clone(), helper);
                        }
                    }
                    let sent: Vec<&Job> =
                        doing.iter().filter_map(|index| jobs.get(*index)).collect();
                    self.send(helper, sent.into_iter())?;
                }
                let (helper, bytes) = self.answer().await?;
                let bytes = bytes.context("a helper of the import said it was ready again")?;
                let done = std::mem::take(doing.get_mut(helper).context("no such helper")?);
                let answered = decode_answers(&bytes)?;
                if answered.len() != done.len() {
                    bail!(
                        "a helper of the import answered {} of {} jobs",
                        answered.len(),
                        done.len()
                    );
                }
                for (index, answer) in done.into_iter().zip(answered) {
                    if let Some(slot) = answers.get_mut(index) {
                        *slot = Some(answer);
                        left -= 1;
                    }
                }
            }
            // Their files, into the import's bundles in the jobs' order.
            let mut done = Vec::with_capacity(count);
            for answer in answers {
                let answer = answer.context("a job of the import went unanswered")?;
                for (path, bytes) in &answer.files {
                    self.out.write(path, bytes)?;
                }
                done.push(answer.done);
            }
            Ok(done)
        })
    }
}

impl Drop for Workers<'_> {
    fn drop(&mut self) {
        for worker in &self.workers {
            worker.set_onmessage(None);
            worker.set_onerror(None);
            worker.terminate();
        }
    }
}
