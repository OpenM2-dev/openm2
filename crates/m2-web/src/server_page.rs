//! A server asked how to sign in, and signed in to, from the page: over the
//! server's WebSocket (`m2_net::web`).
//!
//! - First, as the login screen asks: the session's Hello, the server's
//!   Welcome and its ways in, then a logout. The page shows them, with a
//!   button for each provider.
//! - A button signs in at that provider in a window of the page's own
//!   (opened by the click, as browsers want), logs in on the game server,
//!   shows the account's characters and logs out.
//!
//! The answers go to the page's status line.

use std::cell::{Cell, RefCell};
use std::fmt::Write as _;
use std::rc::Rc;

use anyhow::{Result, anyhow, bail};
use m2_core::{Command, Event, Millis, ServerKind, Session, SessionConfig, Stage};
use m2_net::Controller;
use m2_net::web::{PageNet, WebAddress, WebConfig};
use wasm_bindgen::JsCast as _;
use wasm_bindgen::prelude::*;

use crate::page::{js, status};

/// What asking the server heard.
#[derive(Default)]
struct Answer {
    /// The server's minor version and name.
    welcome: Option<(u16, String)>,
    /// The providers' ids and names.
    providers: Vec<(String, String)>,
    /// It takes devices' keys.
    key: bool,
    stage: Option<Stage>,
    error: Option<String>,
}

/// Keeps what the session hears.
struct Asker(Rc<RefCell<Answer>>);

impl Controller for Asker {
    fn on_event(&mut self, _now: Millis, event: &Event) -> Vec<Command> {
        let mut answer = self.0.borrow_mut();
        match event {
            Event::Welcomed {
                server: ServerKind::Auth,
                protocol,
                name,
            } => answer.welcome = Some((*protocol, name.clone())),
            Event::SignInOptions(offer) => {
                answer.providers = offer
                    .providers
                    .iter()
                    .map(|p| (p.id.clone(), p.name.clone()))
                    .collect();
                answer.key = offer.key;
            }
            _ => {}
        }
        Vec::new()
    }

    fn on_tick(&mut self, _now: Millis) -> Vec<Command> {
        Vec::new()
    }

    fn on_update(&mut self, _now: Millis, session: &Session) {
        let mut answer = self.0.borrow_mut();
        answer.stage = Some(session.stage());
        answer.error = session.error().map(ToString::to_string);
    }
}

/// What a sign-in got to.
#[derive(Default)]
struct Visit {
    /// The account's characters, by name and level, once the game server
    /// listed them.
    characters: Option<Vec<String>>,
    error: Option<String>,
}

/// Signs in, takes the character list, and logs out.
struct Player(Rc<RefCell<Visit>>);

impl Controller for Player {
    fn on_event(&mut self, _now: Millis, event: &Event) -> Vec<Command> {
        let Event::CharacterList(list) = event else {
            return Vec::new();
        };
        self.0.borrow_mut().characters = Some(
            list.iter()
                .map(|c| format!("{} (level {})", c.name, c.level))
                .collect(),
        );
        vec![Command::Logout]
    }

    fn on_tick(&mut self, _now: Millis) -> Vec<Command> {
        Vec::new()
    }

    fn on_update(&mut self, _now: Millis, session: &Session) {
        self.0.borrow_mut().error = session.error().map(ToString::to_string);
    }
}

/// Asks the server at `address` (`wss://HOST:PORT`, or `ws://` on this
/// machine) how to sign in, shows its answer, and a button for each
/// provider.
pub(crate) async fn show(address: String) -> Result<()> {
    let address = WebAddress::parse(&address).map_err(|why| anyhow!("?server={why}"))?;
    status(&format!("Asking {address} how to sign in…"));
    let answer = Rc::new(RefCell::new(Answer::default()));
    let net = PageNet::start(
        Session::new(SessionConfig::sign_in_options()),
        WebConfig::new(address.clone()),
        Box::new(Asker(Rc::clone(&answer))),
    )
    .map_err(|why| anyhow!("starting the session: {why}"))?;
    net.ended().await;
    drop(net);
    let answer = answer.borrow();
    if let Some(error) = &answer.error {
        bail!("Asking {address}: {error}");
    }
    let (Some(Stage::LoggedOut), Some((protocol, name))) = (answer.stage, &answer.welcome) else {
        bail!("Asking {address}: the server did not say how to sign in");
    };
    let mut text = format!("{name} at {address}, protocol 1.{protocol}.\n");
    if answer.providers.is_empty() {
        text.push_str("It names no provider to sign in with.");
    } else {
        let names: Vec<&str> = answer.providers.iter().map(|(_, n)| n.as_str()).collect();
        let _ = write!(text, "Sign in with: {}.", names.join(", "));
    }
    if answer.key {
        text.push_str("\nIt takes devices' keys too, which a page cannot sign with.");
    }
    status(&text);
    let busy = Rc::new(Cell::new(false));
    for (id, name) in &answer.providers {
        add_button(&address, id, name, &busy)?;
    }
    Ok(())
}

/// A button that signs in at the provider `id` (its name `name`), unless a
/// sign-in is under way.
fn add_button(address: &WebAddress, id: &str, name: &str, busy: &Rc<Cell<bool>>) -> Result<()> {
    let document = web_sys::window()
        .and_then(|w| w.document())
        .ok_or_else(|| anyhow!("the page has no document"))?;
    let actions = document
        .get_element_by_id("actions")
        .ok_or_else(|| anyhow!("the page has no #actions"))?;
    let button = document.create_element("button").map_err(js)?;
    button.set_text_content(Some(name));
    let (address, id, name, busy) = (
        address.clone(),
        id.to_owned(),
        name.to_owned(),
        Rc::clone(busy),
    );
    let click = Closure::<dyn FnMut()>::new(move || {
        if !busy.replace(true) {
            sign_in(&address, &id, &name, &busy);
        }
    });
    button
        .add_event_listener_with_callback("click", click.as_ref().unchecked_ref())
        .map_err(js)?;
    // The button lasts as long as the page.
    click.forget();
    actions.append_child(&button).map_err(js)?;
    Ok(())
}

/// Signs in at the provider `id` from the player's click: its window opens
/// now, the session runs until it has listed the characters and logged
/// out, then the page says how it went. `busy` is set until then.
fn sign_in(address: &WebAddress, id: &str, name: &str, busy: &Rc<Cell<bool>>) {
    let visit = Rc::new(RefCell::new(Visit::default()));
    let started = SessionConfig::provider(id)
        .map_err(|why| why.to_string())
        .and_then(|config| {
            PageNet::start(
                Session::new(config),
                WebConfig::new(address.clone()),
                Box::new(Player(Rc::clone(&visit))),
            )
        });
    let net = match started {
        Ok(net) => net,
        Err(why) => {
            status(&format!("Signing in at {name}: {why}"));
            busy.set(false);
            return;
        }
    };
    status(&format!(
        "Signing in at {name}, in its window. The page goes on once you are back."
    ));
    let (address, name, busy) = (address.clone(), name.to_owned(), Rc::clone(busy));
    wasm_bindgen_futures::spawn_local(async move {
        net.ended().await;
        drop(net);
        let visit = visit.borrow();
        let text = match (&visit.error, &visit.characters) {
            (Some(error), _) => format!("Signing in at {name}: {error}"),
            (None, Some(characters)) if characters.is_empty() => {
                format!("Signed in at {name} on {address}: no characters yet. Logged out again.")
            }
            (None, Some(characters)) => format!(
                "Signed in at {name} on {address}. Characters: {}. Logged out again.",
                characters.join(", ")
            ),
            (None, None) => format!("Signing in at {name}: the session ended first"),
        };
        status(&text);
        busy.set(false);
    });
}
