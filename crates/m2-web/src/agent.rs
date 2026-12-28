//! The game in the page played by an agent (`?agent`, `docs/specs/agent.md`,
//! "In a page"): `window.openm2`, whose `look` and `do` are `openm2
//! agent`'s, for a program that drives the browser. Each gives a promise of
//! words, or fails with them. Asked before the game began, they wait for
//! it.
//!
//! Only on a page served from this machine and in a world the page serves
//! itself: this is for trying the game, not for playing on others' servers.
//! There is no `picture`, since whoever drives the browser has its own.

use std::cell::RefCell;
use std::collections::VecDeque;

use anyhow::{Result, bail};
use js_sys::{Array, Function, Object, Promise, Reflect};
use m2_client::agent::steps::Step;
use m2_client::agent::{Ask, Reply, Request, Requests};
use wasm_bindgen::prelude::*;
use web_sys::Window;

use crate::page::js;
use crate::query;

/// The object's name on the page's window.
const NAME: &str = "openm2";
/// The most steps of one `do`.
const MOST_STEPS: u32 = 100;

thread_local! {
    /// What the agent asked and the game did not take yet; none on a page
    /// without one. The page has one thread, and one game at a time.
    static ASKED: RefCell<Option<VecDeque<Request>>> = const { RefCell::new(None) };
}

/// Puts `openm2` on the page's window. Fails on a page from elsewhere.
pub(crate) fn offer(window: &Window) -> Result<()> {
    let host = window.location().hostname().map_err(js)?;
    if !query::this_machine(&host) {
        bail!("?agent works only on a page served from this machine, not from {host}");
    }
    let tools = Object::new();
    let look = Closure::<dyn Fn(JsValue) -> Promise>::new(|part: JsValue| {
        if part.is_undefined() || part.is_null() {
            return ask(Ok(Ask::Look(None)));
        }
        ask(part
            .as_string()
            .map(|part| Ask::Look(Some(part)))
            .ok_or_else(|| "look takes nothing, or one part's name".to_owned()))
    });
    let steps = Closure::<dyn Fn(JsValue) -> Promise>::new(|steps: JsValue| ask(read(&steps)));
    let set = |name: &str, tool: JsValue| {
        Reflect::set(&tools, &name.into(), &tool)
            .map(|_| ())
            .map_err(js)
    };
    // For as long as the page is open.
    set("look", look.into_js_value())?;
    set("do", steps.into_js_value())?;
    Reflect::set(window, &NAME.into(), &tools).map_err(js)?;
    ASKED.with_borrow_mut(|asked| *asked = Some(VecDeque::new()));
    Ok(())
}

/// What the agent asks, for the game that starts; none without an agent.
pub(crate) fn requests() -> Option<Requests> {
    offered().then(|| {
        Box::new(|| ASKED.with_borrow_mut(|asked| asked.as_mut()?.pop_front())) as Requests
    })
}

/// Whether an agent plays on this page.
pub(crate) fn offered() -> bool {
    ASKED.with_borrow(Option::is_some)
}

/// The game ended, or didn't start, for `why`: what was asked and not taken
/// fails.
pub(crate) fn over(why: &str) {
    let left = ASKED.with_borrow_mut(|asked| asked.as_mut().map(std::mem::take));
    for request in left.unwrap_or_default() {
        (request.answer)(Err(why.to_owned()));
    }
}

/// The steps of a `do`: a list of texts, all read before the first is done.
fn read(steps: &JsValue) -> Result<Ask, String> {
    let wrong = || format!("do takes a list of 1 to {MOST_STEPS} texts");
    let steps: &Array = steps.dyn_ref().ok_or_else(wrong)?;
    if steps.length() == 0 || steps.length() > MOST_STEPS {
        return Err(wrong());
    }
    let steps: Result<Vec<Step>, String> = steps
        .iter()
        .map(|step| Step::parse(&step.as_string().ok_or_else(wrong)?))
        .collect();
    Ok(Ask::Do(steps?))
}

/// A promise of the reply to `asked`.
fn ask(asked: Result<Ask, String>) -> Promise {
    let mut asked = Some(asked);
    Promise::new(&mut |resolve: Function, reject: Function| {
        let answer = Box::new(move |reply: Result<Reply, String>| {
            // A promise's own functions don't throw.
            let _ = match reply {
                Ok(Reply::Text(text) | Reply::Picture { text, .. }) => {
                    resolve.call1(&JsValue::NULL, &text.into())
                }
                Err(why) => reject.call1(&JsValue::NULL, &js_sys::Error::new(&why)),
            };
        });
        let asked = asked
            .take()
            .unwrap_or_else(|| Err("asked twice".to_owned()));
        match asked {
            Ok(ask) => ASKED.with_borrow_mut(|queue| {
                if let Some(queue) = queue {
                    // Nothing here takes one back by its number.
                    queue.push_back(Request { id: 0, ask, answer });
                }
            }),
            Err(why) => answer(Err(why)),
        }
    })
}
