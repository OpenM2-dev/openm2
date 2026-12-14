//! A server asked how to sign in, as the login screen asks it, but from the
//! page: over the server's WebSocket (`m2_net::web`), the session's Hello,
//! the server's Welcome and its ways in, then a logout. The answer goes to
//! the page's status line.

use std::cell::RefCell;
use std::fmt::Write as _;
use std::rc::Rc;

use anyhow::{Result, anyhow, bail};
use m2_core::{Command, Event, Millis, ServerKind, Session, SessionConfig, Stage};
use m2_net::Controller;
use m2_net::web::{PageNet, WebAddress, WebConfig};

use crate::page::status;

/// What the session heard.
#[derive(Default)]
struct Answer {
    /// The server's minor version and name.
    welcome: Option<(u16, String)>,
    /// The providers' names.
    providers: Vec<String>,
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
                answer.providers = offer.providers.iter().map(|p| p.name.clone()).collect();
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

/// Asks the server at `address` (`wss://HOST:PORT`, or `ws://` on this
/// machine) how to sign in, and shows its answer.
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
        let _ = write!(text, "Sign in with: {}.", answer.providers.join(", "));
    }
    if answer.key {
        text.push_str("\nIt takes devices' keys too, which a page cannot sign with.");
    }
    status(&text);
    Ok(())
}
