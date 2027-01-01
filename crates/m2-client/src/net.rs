//! The game's side of the network, as the platform has it (`m2_net`): the
//! session that plays, the question to a server of how to sign in, and the
//! Servers board's checks. `play` calls only what is here, the same on
//! both, and looks each frame at what came:
//!
//! - **On the desktop** (`net/desktop.rs`) the session runs on a thread of
//!   its own, over TCP under TLS 1.3 (`m2_net::Net`), and each question and
//!   check on a thread of its own too, which waits for its answer.
//! - **In a browser's page** (`net/page.rs`) each runs on the page's one
//!   thread, over the server's WebSocket (`m2_net::web::PageNet`): the
//!   browser's events step it, and nothing waits. A provider's sign-in
//!   opens in a window of the page's own, which a page may open only for a
//!   short while after the player's click: the login starts in the frame
//!   after it. A page cannot sign with the device's key.
//!
//! [`ServerNet`] is where a server is and how it is trusted ([`Trust`]),
//! as the driver there takes it.

#[cfg(not(target_arch = "wasm32"))]
mod desktop;
#[cfg(target_arch = "wasm32")]
mod page;

use std::sync::{Arc, Mutex};

use anyhow::{Result, anyhow};
use m2_core::{Command, Event, Millis, Session, SessionError, SignInProvider, Stage, World};
use m2_net::Controller;
use web_time::Instant;

use crate::cli::{log_event, print_event};
use crate::screens::failure_text;
use crate::servers::{Answer, AskError};

#[cfg(not(target_arch = "wasm32"))]
pub(crate) use desktop::{Asking, Checking, Connection, Pings, Remote};
#[cfg(not(target_arch = "wasm32"))]
pub use desktop::{ServerNet, Trust};
#[cfg(target_arch = "wasm32")]
pub(crate) use page::{Asking, Checking, Connection, Pings, Remote};
#[cfg(target_arch = "wasm32")]
pub use page::{ServerNet, Trust};

/// How many of the Servers board's servers are asked at once how they
/// answer.
const PINGS_AT_ONCE: usize = 8;

/// What the session's driver last saw of it.
struct Shared {
    world: World,
    stage: Stage,
    /// The session's clock at the last update, and when that was.
    clock: Option<(Millis, Instant)>,
    /// True once the session ended.
    finished: bool,
    error: Option<String>,
    failure: Option<SessionError>,
    /// Events the screens react to, not yet taken.
    events: Vec<Event>,
    /// Every event, not yet taken, for the agent that plays; none without
    /// one.
    heard: Option<Vec<Event>>,
}

/// The most events kept for an agent that doesn't take them: the oldest
/// go.
const MOST_HEARD: usize = 10_000;

impl Shared {
    /// Nothing seen yet; every event is kept for an agent if `agent`.
    fn new(agent: bool) -> Self {
        Self {
            world: World::default(),
            stage: Stage::Idle,
            clock: None,
            finished: false,
            error: None,
            failure: None,
            events: Vec::new(),
            heard: agent.then(Vec::new),
        }
    }

    /// Why the session that ended failed, if it did, in words for the
    /// player.
    fn ended_why(&self) -> Option<String> {
        match (self.stage, &self.failure, &self.error) {
            (Stage::LoggedOut, _, _) => None,
            (_, Some(failure), _) => Some(failure_text(failure)),
            (_, None, Some(error)) => Some(error.clone()),
            (stage, None, None) => Some(format!("The session stopped while {stage}.")),
        }
    }
}

/// The session as the window sees it: a copy of what its driver last saw,
/// with the session's clock brought forward to now.
pub(crate) struct Snapshot {
    pub(crate) world: World,
    pub(crate) stage: Stage,
    pub(crate) now: Millis,
    pub(crate) finished: bool,
    pub(crate) events: Vec<Event>,
}

/// Every event since the last call, for the agent that plays.
fn heard(shared: &Mutex<Shared>) -> Vec<Event> {
    shared
        .lock()
        .ok()
        .and_then(|mut shared| shared.heard.as_mut().map(std::mem::take))
        .unwrap_or_default()
}

/// The session's state; takes the events not taken yet.
fn snapshot(shared: &Mutex<Shared>) -> Result<Snapshot> {
    let mut shared = shared
        .lock()
        .map_err(|_| anyhow!("the session's driver stopped"))?;
    let now = shared.clock.map_or(Millis(0), |(at, when)| {
        at.plus(u64::try_from(when.elapsed().as_millis()).unwrap_or(u64::MAX))
    });
    // Our path's corners turned on time, between the session's ticks.
    let mut world = shared.world.clone();
    world.follow_path(now);
    Ok(Snapshot {
        world,
        stage: shared.stage,
        now,
        finished: shared.finished,
        events: std::mem::take(&mut shared.events),
    })
}

/// Whether the driver hands `event` on to the window, which reacts to it;
/// the others are only printed: what they change is in the world the window
/// draws. Every event is named, so that a new one is not left out unseen.
pub(crate) fn handed_on(event: &Event) -> bool {
    match event {
        Event::Created(_)
        | Event::CreateRefused { .. }
        | Event::EnteredGame(_)
        | Event::LeftGame
        | Event::MoveRefused(_)
        | Event::Damaged { .. }
        | Event::Pushed { .. }
        | Event::Shot { .. }
        | Event::Flight { .. }
        | Event::Fishing { .. }
        | Event::EntityEffect { .. }
        | Event::GroundItemAppeared { .. }
        | Event::ShopRefused(_)
        | Event::StallSetUp { .. }
        | Event::StallClosed { .. }
        | Event::Duel { .. }
        | Event::DuelOver { .. }
        | Event::GuildOffered { .. }
        | Event::GuildJoined { .. }
        | Event::GuildMember { .. }
        | Event::GuildEnded { .. }
        | Event::GuildNotice { .. }
        | Event::UpgradeDone { .. }
        | Event::SkillGroupChanged { .. }
        | Event::WhisperRefused { .. }
        | Event::FriendNotice { .. }
        | Event::FriendChanged { .. }
        | Event::PartyJoined { .. }
        | Event::PartyMember { .. }
        | Event::PartyEnded(_)
        | Event::PartyShare(_)
        | Event::PartyNotice { .. }
        | Event::TradeNotice { .. }
        | Event::TradeOpened { .. }
        | Event::TradeChanged { .. }
        | Event::TradeEnded { .. }
        | Event::Emote { .. }
        | Event::EmoteNotice { .. } => true,
        Event::Welcomed { .. }
        | Event::Phase { .. }
        | Event::SignInOptions(_)
        | Event::LoggedIn
        | Event::CharacterList(_)
        | Event::Creating { .. }
        | Event::Selected { .. }
        | Event::EntityAppeared { .. }
        | Event::EntityLeft { .. }
        | Event::Arrived(_)
        | Event::Died { .. }
        | Event::GroundItemLeft { .. }
        | Event::ShopOpened { .. }
        | Event::ShopClosed
        | Event::StallShown { .. }
        | Event::StallSold { .. }
        | Event::TeacherOpened { .. }
        | Event::TeacherClosed
        | Event::SkillChoiceOpened { .. }
        | Event::SkillChoiceClosed
        | Event::StableOpened { .. }
        | Event::StableClosed
        | Event::StoreroomOpened { .. }
        | Event::StoreroomClosed
        | Event::UpgradeOffered { .. }
        | Event::UpgradeClosed
        | Event::SocketsOffered { .. }
        | Event::SocketsClosed
        | Event::BonusesOffered { .. }
        | Event::BonusesClosed
        | Event::MountChanged { .. }
        | Event::MountStateChanged
        | Event::RunSpeedChanged { .. }
        | Event::AffectsChanged
        | Event::CanBuild
        | Event::Placeables
        | Event::Wearables
        | Event::Placed { .. }
        | Event::Unplaced { .. }
        | Event::Economy(_)
        | Event::SkillChanged { .. }
        | Event::Chat(_)
        | Event::Whisper { .. }
        | Event::Friends
        | Event::FriendAsked { .. }
        | Event::PartyAsked { .. }
        | Event::GuildAsked { .. }
        | Event::TradeAsked { .. }
        | Event::EmoteAsked { .. }
        | Event::LoggedOut
        | Event::Failed(_)
        | Event::Ignored { .. } => false,
    }
}

/// The session's controller: prints events, publishes the world, and on
/// the desktop opens the system's browser for a sign-in (unless
/// `--no-browser`).
struct Publisher {
    shared: Arc<Mutex<Shared>>,
    /// What the window reacts to, until the world it changed is published:
    /// both show at once.
    events: Vec<Event>,
    /// Opens the system's browser for a sign-in.
    #[cfg(not(target_arch = "wasm32"))]
    browser: bool,
}

impl Controller for Publisher {
    fn on_event(&mut self, now: Millis, event: &Event) -> Vec<Command> {
        let mut agent = false;
        if let Ok(mut shared) = self.shared.lock()
            && let Some(heard) = &mut shared.heard
        {
            agent = true;
            if heard.len() >= MOST_HEARD {
                heard.drain(..MOST_HEARD / 2);
            }
            heard.push(event.clone());
        }
        // An agent's replies go to stdout.
        if agent {
            log_event(now, event);
        } else {
            print_event(now, event);
        }
        // The screens react to these (whispers refused, friends' news and the
        // party's and a trade's become chat lines), the world's actors flinch at damage, walks end
        // where the server put us back, monsters' shots and the experience
        // of kills fly.
        if handed_on(event) {
            self.events.push(event.clone());
        }
        Vec::new()
    }

    fn on_tick(&mut self, _now: Millis) -> Vec<Command> {
        Vec::new()
    }

    fn on_update(&mut self, now: Millis, session: &Session) {
        if let Ok(mut shared) = self.shared.lock() {
            shared.world.clone_from(session.world());
            shared.events.append(&mut self.events);
            shared.stage = session.stage();
            shared.clock = Some((now, Instant::now()));
            shared.error = session.error().map(ToString::to_string);
            shared.failure = session.error().cloned();
            // A page's driver steps the session until it ends; the
            // desktop's thread says so itself once it returns.
            if matches!(shared.stage, Stage::LoggedOut | Stage::Failed) {
                shared.finished = true;
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn sign_in(&mut self, provider: &str, url: &str) -> bool {
        let line = format!("to sign in ({}), open: {url}", crate::cli::shown(provider));
        // An agent's replies go to stdout.
        if self
            .shared
            .lock()
            .is_ok_and(|shared| shared.heard.is_some())
        {
            say!("{line}");
        } else {
            println!("{line}");
        }
        if self.browser
            && let Err(error) = desktop::open_browser(url)
        {
            say!("note: cannot open the browser ({error}); open the address above");
        }
        true
    }
}

/// The login board's buttons: the server's providers and, when it takes
/// devices' keys, This device, which signs in with this device's key; it
/// takes the last button there is room for.
pub(crate) fn with_device(
    mut providers: Vec<SignInProvider>,
    key_sign_in: bool,
) -> Vec<SignInProvider> {
    if key_sign_in {
        let at = providers
            .len()
            .min(crate::interface::ids::PROVIDER_BUTTONS.len() - 1);
        providers.insert(
            at,
            SignInProvider {
                id: m2_protocol::key_sign_in::PROVIDER.to_owned(),
                name: "This device".to_owned(),
                authorize: String::new(),
                client_id: String::new(),
            },
        );
    }
    providers
}

/// The login board's buttons from what asking the server got, or why there
/// are none, in words for the player. `with_key`: This device among them
/// when the server takes devices' keys (never in a page, which cannot sign
/// with one).
fn providers_of(
    asked: Result<Answer, AskError>,
    with_key: bool,
) -> Result<Vec<SignInProvider>, String> {
    let result = match asked {
        Ok(answer) => Ok(with_device(
            answer.providers,
            with_key && answer.key_sign_in,
        )),
        Err(AskError::Session(error)) => Err(failure_text(&error)),
        Err(AskError::Silent) => Err("The server did not say how to sign in.".to_owned()),
        Err(AskError::Net(words)) => Err(crate::screens::sentence(&words)),
    };
    if let Err(why) = &result {
        tracing::debug!("asking for the providers: {why}");
    }
    result
}

#[cfg(test)]
mod tests {
    use m2_core::{EntityEffectKind, FlightKind, Point, SessionConfig};

    use super::*;

    #[test]
    fn a_server_that_takes_devices_keys_has_a_this_device_button() {
        let provider = |id: &str| SignInProvider {
            id: id.to_owned(),
            name: id.to_owned(),
            authorize: "https://id.example/authorize".to_owned(),
            client_id: "openm2".to_owned(),
        };
        let ids = |list: Vec<SignInProvider>| -> Vec<String> {
            list.into_iter().map(|provider| provider.id).collect()
        };
        assert_eq!(ids(with_device(vec![provider("a")], false)), ["a"]);
        assert_eq!(ids(with_device(Vec::new(), true)), ["key"]);
        assert_eq!(ids(with_device(vec![provider("a")], true)), ["a", "key"]);
        let four = ["a", "b", "c", "d"].map(provider).to_vec();
        assert_eq!(
            ids(with_device(four, true)),
            ["a", "b", "c", "key", "d"],
            "on the last button there is"
        );
        let device = with_device(Vec::new(), true).remove(0);
        assert_eq!(device.name, "This device");
        assert!(
            SessionConfig::provider(&device.id)
                .unwrap()
                .signs_with_key()
        );
        // Not where the client cannot sign with the device's key.
        let answer = Answer {
            protocol: 0,
            name: String::new(),
            providers: vec![provider("a")],
            key_sign_in: true,
        };
        assert_eq!(
            ids(providers_of(Ok(answer.clone()), true).unwrap()),
            ["a", "key"]
        );
        assert_eq!(ids(providers_of(Ok(answer), false).unwrap()), ["a"]);
    }

    #[test]
    fn an_event_shows_with_the_world_it_changed() {
        let shared = Arc::new(Mutex::new(Shared::new(false)));
        let mut publisher = Publisher {
            shared: Arc::clone(&shared),
            events: Vec::new(),
            #[cfg(not(target_arch = "wasm32"))]
            browser: false,
        };
        let session = Session::new(SessionConfig::provider("a").unwrap());
        let set_up = Event::StallSetUp { slot: 2 };
        publisher.on_event(Millis(1), &set_up);
        assert_eq!(snapshot(&shared).unwrap().events, []);
        publisher.on_update(Millis(1), &session);
        assert_eq!(snapshot(&shared).unwrap().events, [set_up]);
        publisher.on_update(Millis(2), &session);
        assert_eq!(snapshot(&shared).unwrap().events, [], "once");
    }

    #[test]
    fn what_flies_is_handed_on_to_the_window() {
        // The window flies them, the experience's flight among them.
        let flight = Event::Flight {
            kind: FlightKind::Experience,
            from: 7,
            to: 1,
        };
        let shot = Event::Shot {
            shooter: 7,
            target: 1,
            at: Point::new(0, 0),
        };
        // So are what entities show.
        let levelled = Event::EntityEffect {
            kind: EntityEffectKind::LevelUp,
            vid: 1,
        };
        assert!(handed_on(&flight) && handed_on(&shot) && handed_on(&levelled));
        assert!(!handed_on(&Event::Died { vid: 7 }));
    }

    #[test]
    fn what_the_screens_say_and_play_is_handed_on_to_them() {
        let named = |notice| Event::PartyNotice {
            name: "Bob".to_owned(),
            notice,
        };
        for event in [
            named(m2_core::PartyNotice::Invited),
            Event::PartyJoined {
                members: vec!["Ann".to_owned(), "Bob".to_owned()],
            },
            Event::PartyMember {
                name: "Bob".to_owned(),
                change: m2_core::PartyChange::Joined,
            },
            Event::PartyShare(m2_core::PartyShare::Even),
            Event::PartyEnded(m2_core::PartyEnd::Ended),
            Event::GuildOffered {
                vid: 9,
                level: 40,
                gold: 1,
            },
            Event::GuildJoined {
                name: "Wolves".to_owned(),
            },
            Event::GuildMember {
                name: "Bob".to_owned(),
                change: m2_core::GuildChange::Joined,
            },
            Event::GuildEnded {
                name: "Wolves".to_owned(),
                end: m2_core::GuildEnd::Disbanded,
            },
            Event::GuildNotice {
                name: "Bob".to_owned(),
                notice: m2_core::GuildNotice::Invited,
            },
            Event::FriendNotice {
                name: "Bob".to_owned(),
                notice: m2_core::FriendNotice::Sent,
            },
            Event::TradeNotice {
                name: "Bob".to_owned(),
                notice: m2_core::TradeNotice::Sent,
            },
            Event::TradeOpened {
                name: "Bob".to_owned(),
            },
            Event::TradeChanged { taken_back: true },
            Event::TradeEnded {
                name: "Bob".to_owned(),
                end: m2_core::TradeEnd::Done,
            },
            // A sound, a window opened, and items that land.
            Event::UpgradeDone {
                slot: 1,
                worked: true,
            },
            Event::SkillGroupChanged { group: 1 },
            Event::EnteredGame(None),
            Event::GroundItemAppeared {
                vid: 9,
                vnum: 1,
                at: Point::new(0, 0),
            },
        ] {
            assert!(handed_on(&event), "{event:?}");
        }
    }

    #[test]
    fn a_session_that_ended_says_why_in_words() {
        let mut shared = Shared::new(false);
        shared.stage = Stage::LoggedOut;
        assert_eq!(shared.ended_why(), None);
        shared.stage = Stage::Leaving;
        assert_eq!(
            shared.ended_why().as_deref(),
            Some("The session stopped while leaving the game.")
        );
        shared.error = Some("the connection closed".to_owned());
        assert_eq!(shared.ended_why().as_deref(), Some("the connection closed"));
    }
}
