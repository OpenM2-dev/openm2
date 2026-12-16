//! A world played in a browser's page (`m2_server::page`,
//! `docs/specs/server/session.md`, "A world in a page"): openm2's own
//! client session against the world, through nothing but bytes, as the
//! page's game and its worker pass them.

use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::rc::Rc;
use std::sync::Arc;

use m2_core::{
    CharacterChoice, CharacterClass, ChatKind, Command, Effect, Empire, Event, Input, Millis,
    NewCharacter, ServerKind, Session, SessionConfig, Stage,
};
use m2_net::Controller;
use m2_net::web::{Sockets, WebAddress, WebConfig, WebDriver};
use m2_protocol::key_sign_in::PublicKey;
use m2_protocol::profile::openm2::{MAX_SERVER_FRAME, ServerMessage};
use m2_protocol::websocket::PROTOCOL;
use m2_protocol::{Deframer, wire};
use m2_server::page::{MAX_FILE, OpenError, Out, PageWorld, TICK, check_file};
use m2_server::store::key_account_name;
use m2_server_core::{ConnId as ServerConn, Listener, Millis as ServerMillis};

const OWNER: PublicKey = PublicKey::from_bytes([7; 32]);

fn world(file: Option<&[u8]>) -> PageWorld {
    PageWorld::open(
        Arc::new(m2_content::Content::default()),
        file,
        OWNER,
        [1; 32],
        1_700_000_000,
    )
    .unwrap()
}

/// The page's game and the world, joined by bytes cut `cut` at a time.
struct Page {
    world: PageWorld,
    session: Session,
    now: Millis,
    /// The session's connections and the world's numbers for them.
    links: BTreeMap<m2_core::ConnId, (ServerConn, Deframer)>,
    cut: usize,
    /// Lines the player heard, and what to say once in game.
    heard: Vec<String>,
    /// The characters the world listed.
    listed: Vec<m2_core::CharacterSummary>,
    say: Vec<&'static str>,
    until: &'static str,
}

impl Page {
    fn new(
        world: PageWorld,
        choice: CharacterChoice,
        say: Vec<&'static str>,
        until: &'static str,
        cut: usize,
    ) -> Self {
        let mut config = SessionConfig::device_key();
        config.character = choice;
        Self {
            world,
            session: Session::new(config),
            now: Millis(0),
            links: BTreeMap::new(),
            cut,
            heard: Vec::new(),
            listed: Vec::new(),
            say,
            until,
        }
    }

    /// Plays until the session ends, ticking both sides.
    fn play(&mut self) {
        self.feed(Input::Start);
        for _ in 0..2_000 {
            if self.session.is_finished() {
                return;
            }
            self.now = Millis(self.now.0 + TICK);
            self.world.tick(ServerMillis(self.now.0));
            self.carry();
            self.feed(Input::Tick);
        }
        panic!("the session did not end: {:?}", self.session.stage());
    }

    fn feed(&mut self, input: Input) {
        let mut queue = VecDeque::from([input]);
        while let Some(input) = queue.pop_front() {
            for effect in self.session.step(self.now, input) {
                match effect {
                    Effect::Connect { conn, server } => {
                        let listener = match server {
                            ServerKind::Auth => Listener::Auth,
                            ServerKind::Game => Listener::Game,
                        };
                        let theirs = self.world.accept(ServerMillis(self.now.0), listener);
                        self.links
                            .insert(conn, (theirs, Deframer::new(MAX_SERVER_FRAME)));
                        queue.push_back(Input::Connected(conn));
                    }
                    Effect::Send { conn, message } => {
                        let bytes = wire::frame(&message.to_bytes().unwrap(), u32::MAX).unwrap();
                        let theirs = self.links[&conn].0;
                        for piece in bytes.chunks(self.cut) {
                            self.world.received(ServerMillis(self.now.0), theirs, piece);
                        }
                    }
                    Effect::Disconnect { conn } => {
                        if let Some((theirs, _)) = self.links.remove(&conn) {
                            self.world.closed(ServerMillis(self.now.0), theirs);
                        }
                    }
                    // The page's game names no key of its own: the world
                    // takes it as its owner's, unsigned.
                    Effect::SignWithKey { conn, .. } => queue.push_back(Input::KeySigned {
                        conn,
                        public_key: [0; 32],
                        signature: [0; 64],
                    }),
                    Effect::SignIn { .. } => panic!("a world in a page offers no provider"),
                    Effect::Event(event) => {
                        queue.extend(self.on_event(&event).into_iter().map(Input::Command))
                    }
                }
            }
            queue.extend(self.carry_inputs());
        }
    }

    fn carry(&mut self) {
        let inputs = self.carry_inputs();
        for input in inputs {
            self.feed(input);
        }
    }

    /// What the world sent, as the session's inputs.
    fn carry_inputs(&mut self) -> Vec<Input> {
        let mut inputs = Vec::new();
        for out in self.world.take_out() {
            let (ours, link) = match &out {
                Out::Send(theirs, _) | Out::Close(theirs) => {
                    let Some((ours, _)) = self.links.iter().find(|(_, (t, _))| t == theirs) else {
                        continue;
                    };
                    (*ours, out)
                }
            };
            match link {
                Out::Send(_, bytes) => {
                    let deframer = &mut self.links.get_mut(&ours).unwrap().1;
                    for piece in bytes.chunks(self.cut) {
                        deframer.push(piece);
                    }
                    while let Some(frame) = deframer.next_frame().unwrap() {
                        inputs.push(Input::Message(ours, ServerMessage::decode(&frame).unwrap()));
                    }
                }
                Out::Close(_) => {
                    self.links.remove(&ours);
                    inputs.push(Input::Closed {
                        conn: ours,
                        reason: "closed by the world".to_owned(),
                    });
                }
            }
        }
        inputs
    }

    fn on_event(&mut self, event: &Event) -> Vec<Command> {
        match event {
            Event::EnteredGame(_) => {
                let mut commands: Vec<Command> = self
                    .say
                    .iter()
                    .map(|line| Command::Chat {
                        kind: ChatKind::Talk,
                        text: (*line).to_owned(),
                    })
                    .collect();
                if self.say.is_empty() {
                    commands.push(Command::Logout);
                }
                commands
            }
            Event::CharacterList(list) => {
                self.listed.clone_from(list);
                Vec::new()
            }
            Event::Chat(line) => {
                self.heard.push(line.text.clone());
                if !self.until.is_empty() && line.text.starts_with(self.until) {
                    vec![Command::Logout]
                } else {
                    Vec::new()
                }
            }
            _ => Vec::new(),
        }
    }
}

fn hero(name: &str) -> CharacterChoice {
    CharacterChoice::Create(
        NewCharacter::new(name, CharacterClass::WarriorMale, Empire::Jinno).unwrap(),
    )
}

#[test]
fn the_owner_plays_a_new_world_and_finds_it_again_in_its_file() {
    let mut page = Page::new(
        world(None),
        hero("Owner"),
        vec!["/level 5", "/account"],
        "Your account",
        4096,
    );
    page.play();
    assert_eq!(
        page.session.stage(),
        Stage::LoggedOut,
        "{:?}",
        page.session.error()
    );
    let name = key_account_name(&OWNER);
    assert!(
        page.heard.contains(&format!("Your account: {name}")),
        "{:?}",
        page.heard
    );
    assert!(
        !page
            .heard
            .iter()
            .any(|line| line.contains("Unknown command")),
        "the owner is the world's game master: {:?}",
        page.heard
    );
    let file = page.world.take_world().expect("the world changed").unwrap();
    assert!(page.world.take_world().is_none(), "only once per change");
    // A page that keeps a copy beside the file tells a whole one from one
    // cut short anywhere.
    assert_eq!(check_file(&file), Ok(()));
    for end in 0..file.len() {
        assert!(check_file(&file[..end]).is_err(), "cut at {end}");
    }

    // The world opened again from its file: the same account, its character
    // and the level it reached.
    let mut page = Page::new(
        world(Some(&file)),
        CharacterChoice::First,
        Vec::new(),
        "",
        4096,
    );
    page.play();
    assert_eq!(
        page.session.stage(),
        Stage::LoggedOut,
        "{:?}",
        page.session.error()
    );
    let characters = &page.listed;
    assert_eq!(characters.len(), 1, "{characters:?}");
    assert_eq!(characters[0].name, "Owner");
    assert_eq!(characters[0].level, 5);
}

#[test]
fn bytes_cut_anywhere_are_read_as_whole_messages() {
    let mut page = Page::new(world(None), hero("Bytes"), Vec::new(), "", 1);
    page.play();
    assert_eq!(
        page.session.stage(),
        Stage::LoggedOut,
        "{:?}",
        page.session.error()
    );
}

#[test]
fn a_file_that_is_not_a_world_is_refused() {
    let open = |bytes: &[u8]| {
        PageWorld::open(
            Arc::new(m2_content::Content::default()),
            Some(bytes),
            OWNER,
            [1; 32],
            0,
        )
        .err()
    };
    assert!(matches!(open(b"not json"), Some(OpenError::Damaged(_))));
    assert_eq!(open(br#"{"format": 9}"#), Some(OpenError::Newer(9)));
    let large = vec![b' '; MAX_FILE as usize + 1];
    assert_eq!(open(&large), Some(OpenError::TooLarge));
    // Checked without opening, by the same rules.
    for bytes in [&b"not json"[..], br#"{"format": 9}"#, &large] {
        assert_eq!(check_file(bytes).err(), open(bytes));
    }
}

/// What a world's connection said, which reaches the page's driver at its
/// next turn, as a channel's messages do.
enum Said {
    Opened(m2_core::ConnId),
    Bytes(m2_core::ConnId, Vec<u8>),
    Closed(m2_core::ConnId),
}

/// The page's driver's sockets at a world of the page's
/// (`m2_net::web::WebAddress::local`): each connection is one of the
/// world's, as the page's channels to its worker make them.
struct WorldSockets {
    world: PageWorld,
    now: u64,
    /// The driver's connections and the world's numbers for them.
    links: BTreeMap<m2_core::ConnId, ServerConn>,
    said: VecDeque<Said>,
}

impl WorldSockets {
    /// What the world sent, for the driver.
    fn carry(&mut self) {
        for out in self.world.take_out() {
            let (Out::Send(theirs, _) | Out::Close(theirs)) = &out;
            let Some(ours) = self
                .links
                .iter()
                .find(|(_, t)| *t == theirs)
                .map(|(ours, _)| *ours)
            else {
                continue;
            };
            match out {
                Out::Send(_, bytes) => self.said.push_back(Said::Bytes(ours, bytes)),
                Out::Close(_) => {
                    self.links.remove(&ours);
                    self.said.push_back(Said::Closed(ours));
                }
            }
        }
    }
}

impl Sockets for WorldSockets {
    fn open(&mut self, conn: m2_core::ConnId, server: ServerKind, url: &str) -> Result<(), String> {
        assert!(url.starts_with("local:"), "{url}");
        let listener = match server {
            ServerKind::Auth => Listener::Auth,
            ServerKind::Game => Listener::Game,
        };
        let theirs = self.world.accept(ServerMillis(self.now), listener);
        self.links.insert(conn, theirs);
        self.said.push_back(Said::Opened(conn));
        self.carry();
        Ok(())
    }

    fn send(&mut self, conn: m2_core::ConnId, bytes: &[u8]) -> Result<(), String> {
        let theirs = *self.links.get(&conn).ok_or("the connection is closed")?;
        self.world.received(ServerMillis(self.now), theirs, bytes);
        self.carry();
        Ok(())
    }

    fn buffered(&self, _conn: m2_core::ConnId) -> u64 {
        0
    }

    fn close(&mut self, conn: m2_core::ConnId) {
        if let Some(theirs) = self.links.remove(&conn) {
            self.world.closed(ServerMillis(self.now), theirs);
            self.carry();
        }
    }
}

/// Asks for its account once in the game, then logs out; keeps what it
/// heard.
#[derive(Clone, Default)]
struct Player {
    heard: Rc<RefCell<Vec<String>>>,
}

impl Controller for Player {
    fn on_event(&mut self, _now: Millis, event: &Event) -> Vec<Command> {
        match event {
            Event::EnteredGame(_) => vec![Command::Chat {
                kind: ChatKind::Talk,
                text: "/account".to_owned(),
            }],
            Event::Chat(line) => {
                self.heard.borrow_mut().push(line.text.clone());
                if line.text.starts_with("Your account") {
                    vec![Command::Logout]
                } else {
                    Vec::new()
                }
            }
            _ => Vec::new(),
        }
    }

    fn on_tick(&mut self, _now: Millis) -> Vec<Command> {
        Vec::new()
    }
}

#[test]
fn the_pages_driver_plays_a_world_of_the_pages_as_its_owner() {
    let sockets = WorldSockets {
        world: world(None),
        now: 0,
        links: BTreeMap::new(),
        said: VecDeque::new(),
    };
    let mut config = SessionConfig::device_key();
    config.character = hero("Owner");
    let player = Player::default();
    let mut driver = WebDriver::new(
        Session::new(config),
        WebConfig::new(WebAddress::local("My world", ())),
        Box::new(player.clone()),
        sockets,
    );
    driver.start();
    for _ in 0..2_000 {
        if driver.is_finished() {
            break;
        }
        while let Some(said) = driver.sockets_mut().said.pop_front() {
            match said {
                Said::Opened(conn) => driver.opened(conn, PROTOCOL),
                Said::Bytes(conn, bytes) => driver.received(conn, &bytes),
                Said::Closed(conn) => driver.closed(conn, true, ""),
            }
        }
        let sockets = driver.sockets_mut();
        sockets.now += TICK;
        sockets.world.tick(ServerMillis(sockets.now));
        sockets.carry();
        driver.tick();
    }
    assert_eq!(
        driver.session().stage(),
        Stage::LoggedOut,
        "{:?}",
        driver.session().error()
    );
    // The driver named no key (zeros), and the world took it as its owner's.
    let name = key_account_name(&OWNER);
    let heard = player.heard.borrow();
    assert!(
        heard.contains(&format!("Your account: {name}")),
        "{heard:?}"
    );
}
