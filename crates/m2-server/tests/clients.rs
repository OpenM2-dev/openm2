//! The server on 127.0.0.1 with real clients: openm2's own session
//! (`m2-core`) and network driver (`m2-net`), as the bot and `play` use them,
//! signing in with the fake provider. Accounts and characters in memory;
//! `storage.rs` runs a client against Postgres.

mod support;

use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use m2_core::{
    CharacterChoice, CharacterClass, ChatKind, Command, DuelStage, Emote, EmoteNotice, Empire,
    EntityKind, Event, FriendChange, Guild, Millis, NewCharacter, Point, Refusals, Session, Stage,
    Trade, WhisperKind,
};
use m2_net::{Controller, NetConfig};
use m2_server::store::{FileStore, Store};
use support::{As, Harness};

fn server() -> (Harness, Store) {
    let mut harness = Harness::new();
    let store = harness.memory();
    harness.start(store.clone());
    (harness, store)
}

/// What a player does once in game: say a line when it sees the other, and
/// log out once it has heard its own line and the other's come back.
struct Player {
    line: &'static str,
    /// The lines to hear before logging out.
    expect: [&'static str; 2],
    walk: Option<Point>,
    saw: Vec<u32>,
    heard: Vec<String>,
    said: bool,
    me: Option<u32>,
    done: bool,
    seen_tx: Option<mpsc::Sender<()>>,
}

impl Player {
    fn new(line: &'static str, expect: [&'static str; 2], walk: Option<Point>) -> Self {
        Self {
            line,
            expect,
            walk,
            saw: Vec::new(),
            heard: Vec::new(),
            said: false,
            me: None,
            done: false,
            seen_tx: None,
        }
    }
}

impl Controller for Player {
    fn on_event(&mut self, _now: Millis, event: &Event) -> Vec<Command> {
        let mut commands = Vec::new();
        match event {
            Event::EnteredGame(me) => {
                self.me = me.as_ref().map(|me| me.vid);
                if let Some(to) = self.walk {
                    commands.push(Command::MoveTo { path: vec![to] });
                }
            }
            Event::EntityAppeared { vid, .. } if Some(*vid) != self.me => {
                self.saw.push(*vid);
                if let Some(tx) = &self.seen_tx {
                    let _ = tx.send(());
                }
                if !self.said {
                    self.said = true;
                    commands.push(Command::Chat {
                        kind: ChatKind::Talk,
                        text: self.line.to_owned(),
                    });
                }
            }
            Event::Chat(line) => {
                let text = line.text.clone();
                self.heard.push(text);
                let all = self
                    .expect
                    .iter()
                    .all(|e| self.heard.iter().any(|h| h == e));
                if all && !self.done {
                    self.done = true;
                    commands.push(Command::Logout);
                }
            }
            _ => {}
        }
        commands
    }

    fn on_tick(&mut self, _now: Millis) -> Vec<Command> {
        Vec::new()
    }
}

/// The provider's player `subject` signs in and plays `name`, made in
/// Jinno.
fn play(
    net: NetConfig,
    subject: &'static str,
    name: &'static str,
    player: Player,
) -> thread::JoinHandle<(Session, Player)> {
    thread::spawn(move || {
        let mut config = support::config();
        config.character = CharacterChoice::Create(
            NewCharacter::new(name, CharacterClass::WarriorMale, Empire::Jinno).unwrap(),
        );
        let mut session = Session::new(config);
        let mut player = As::new(subject, player);
        m2_net::run(&mut session, &net, &mut player, None).unwrap();
        (session, player.inner)
    })
}

#[test]
fn two_players_create_characters_see_each_other_walk_and_talk() {
    let (mut harness, store) = server();
    let (seen_tx, seen_rx) = mpsc::channel();
    let mut alice = Player::new("hi Bob", ["Alice: hi Bob", "Bob: hi Alice"], None);
    alice.seen_tx = Some(seen_tx);
    let alice = play(harness.net(), "alice", "Alice", alice);
    // Bob comes once Alice is in, walks 3 m east and greets her.
    thread::sleep(Duration::from_millis(500));
    let bob = play(
        harness.net(),
        "bob",
        "Bob",
        Player::new(
            "hi Alice",
            ["Bob: hi Alice", "Alice: hi Bob"],
            Some(Point {
                x: 963_700,
                y: 278_200,
            }),
        ),
    );
    seen_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("Alice sees Bob");
    let (alice_session, alice) = alice.join().unwrap();
    let (bob_session, bob) = bob.join().unwrap();

    for (session, player) in [(&alice_session, &alice), (&bob_session, &bob)] {
        assert_eq!(session.stage(), Stage::LoggedOut, "{:?}", session.error());
        assert!(player.done, "heard {:?}", player.heard);
        assert_eq!(player.saw.len(), 1);
    }

    // Both characters were stored, Jinno's start or Bob's walk saved.
    harness.stop();
    let Store::Memory(memory) = store else {
        unreachable!("a store in memory")
    };
    let mut names: Vec<String> = memory
        .characters()
        .into_iter()
        .map(|(_, character)| format!("{} {}", character.name, character.empire))
        .collect();
    names.sort();
    assert_eq!(names, ["Alice 3", "Bob 3"]);
}

#[test]
fn a_sign_in_the_provider_does_not_vouch_for_is_refused() {
    let (harness, store) = server();
    // The provider's ID token names another audience.
    harness.issuer.with(|state| {
        state.tweak = Some(Box::new(|claims| claims["aud"] = "someone-else".into()));
    });
    let mut session = Session::new(support::config());
    harness.run(&mut session, "alice", Player::new("", ["", ""], None));
    let error = session.error().map(ToString::to_string).unwrap_or_default();
    assert_eq!(
        error,
        "the auth server refused the login: the provider did not confirm the sign-in"
    );
    let Store::Memory(memory) = store else {
        unreachable!("a store in memory")
    };
    assert!(memory.characters().is_empty());
}

#[test]
fn the_select_screen_stays_open_on_pings() {
    let (harness, _store) = server();
    let net = harness.net();
    let mut config = support::config();
    config.character = CharacterChoice::Ask;
    let mut session = Session::new(config);

    /// Waits on the character list for 12 s (two of the server's pings),
    /// then logs out.
    struct Waiter {
        listed: Option<Millis>,
    }
    impl Controller for Waiter {
        fn on_event(&mut self, now: Millis, event: &Event) -> Vec<Command> {
            if let Event::CharacterList(_) = event {
                self.listed = Some(now);
            }
            Vec::new()
        }
        fn on_tick(&mut self, now: Millis) -> Vec<Command> {
            match self.listed {
                Some(at) if now.since(at) > 12_000 => vec![Command::Logout],
                _ => Vec::new(),
            }
        }
    }
    let mut waiter = As::new("alice", Waiter { listed: None });
    m2_net::run(&mut session, &net, &mut waiter, None).unwrap();
    assert_eq!(session.stage(), Stage::LoggedOut, "{:?}", session.error());
    assert!(waiter.inner.listed.is_some());
}

/// A group of two monsters 13 m south of Jinno's start, and an NPC beside
/// it, in made-up content.
fn jinno_content() -> m2_content::Content {
    let mut sources = m2_content::Sources::new();
    let files = [
        ("content.toml", "format = 1\nname = \"jinno\"\n"),
        (
            "maps.toml",
            "format = 1\n[[map]]\nname = \"m\"\nbase = [9600, 2700]\nsize = [256, 256]\n",
        ),
        (
            "monsters.toml",
            "format = 1\n[[monster]]\nvnum = 1001\nname = \"Hopper\"\nkind = \"monster\"\nrun_speed = 3\n\
             [[monster]]\nvnum = 1002\nname = \"Keeper\"\nkind = \"npc\"\n",
        ),
        (
            "spawns/a.toml",
            "format = 1\n[[group]]\nmap = \"m\"\nat = [34, 95]\nradius = 8\nmonster = 1001\ncount = 2\n\
             [[npc]]\nmap = \"m\"\nat = [30, 82]\nmonster = 1002\n",
        ),
    ];
    for (path, text) in files {
        sources.insert(path, text).unwrap();
    }
    m2_content::parse(&sources).unwrap()
}

#[test]
fn a_player_sees_monsters_stroll_inside_their_circle() {
    let mut harness = Harness::new();
    let store = harness.memory();
    let core = m2_server_core::Config {
        wander_every: [300, 800],
        ..m2_server_core::Config::default()
    };
    harness.start_with(store, jinno_content(), core);

    /// Notes what appears, and logs out 5 s after the first monster.
    #[derive(Default)]
    struct Watcher {
        monsters: Vec<(u32, u16, Point)>,
        npcs: Vec<u16>,
        first: Option<Millis>,
        done: bool,
    }
    impl Controller for Watcher {
        fn on_event(&mut self, now: Millis, event: &Event) -> Vec<Command> {
            match event {
                Event::EntityAppeared {
                    vid,
                    kind: EntityKind::Monster,
                    race,
                    at,
                } => {
                    self.monsters.push((*vid, *race, *at));
                    self.first.get_or_insert(now);
                }
                Event::EntityAppeared {
                    kind: EntityKind::Npc,
                    race,
                    ..
                } => self.npcs.push(*race),
                _ => {}
            }
            Vec::new()
        }
        fn on_tick(&mut self, now: Millis) -> Vec<Command> {
            match self.first {
                Some(at) if now.since(at) > 5_000 && !self.done => {
                    self.done = true;
                    vec![Command::Logout]
                }
                _ => Vec::new(),
            }
        }
    }

    let mut config = support::config();
    config.character = CharacterChoice::Create(
        NewCharacter::new("Alice", CharacterClass::WarriorMale, Empire::Jinno).unwrap(),
    );
    let mut session = Session::new(config);
    let mut watcher = As::new("alice", Watcher::default());
    m2_net::run(&mut session, &harness.net(), &mut watcher, None).unwrap();
    let watcher = watcher.inner;
    assert_eq!(session.stage(), Stage::LoggedOut, "{:?}", session.error());
    assert_eq!(watcher.npcs, [1002]);
    assert_eq!(watcher.monsters.len(), 2);

    let centre = (963_400.0, 279_500.0);
    let inside = |p: Point| {
        let (dx, dy) = (f64::from(p.x) - centre.0, f64::from(p.y) - centre.1);
        (dx * dx + dy * dy).sqrt() <= 800.0
    };
    let mut strolled = 0;
    for (vid, race, at) in &watcher.monsters {
        assert_eq!(*race, 1001);
        assert!(inside(*at), "monster {vid} appeared at {at:?}");
        let entity = &session.world().entities[vid];
        assert!(
            inside(entity.track.to),
            "monster {vid} heads for {:?}",
            entity.track.to
        );
        if entity.track.to != *at {
            strolled += 1;
        }
    }
    assert_eq!(strolled, 2, "both monsters strolled in 5 s");
}

/// Creates or picks the character, logs out in game.
struct SignsIn {
    entered: Option<String>,
}

impl Controller for SignsIn {
    fn on_event(&mut self, _now: Millis, event: &Event) -> Vec<Command> {
        match event {
            Event::EnteredGame(me) => {
                self.entered = me.as_ref().map(|me| me.name.clone());
                vec![Command::Logout]
            }
            _ => Vec::new(),
        }
    }

    fn on_tick(&mut self, _now: Millis) -> Vec<Command> {
        Vec::new()
    }
}

#[test]
fn a_player_signs_in_with_a_provider_and_comes_back_to_the_same_account() {
    let (mut harness, store) = server();
    let play = |subject: &str, choice: CharacterChoice| {
        let mut config = support::config();
        config.character = choice;
        let mut session = Session::new(config);
        let mut player = As::new(subject, SignsIn { entered: None });
        m2_net::run(&mut session, &harness.net(), &mut player, None).unwrap();
        (session, player.inner)
    };
    let hero = NewCharacter::new("Hero", CharacterClass::WarriorMale, Empire::Jinno).unwrap();
    let (session, player) = play("player-1", CharacterChoice::Create(hero));
    assert_eq!(session.stage(), Stage::LoggedOut, "{:?}", session.error());
    assert_eq!(player.entered.as_deref(), Some("Hero"));

    // The second sign-in finds the account and its character.
    let (session, player) = play("player-1", CharacterChoice::First);
    assert_eq!(session.stage(), Stage::LoggedOut, "{:?}", session.error());
    assert_eq!(player.entered.as_deref(), Some("Hero"));
    let Store::Memory(memory) = &store else {
        unreachable!("a store in memory");
    };
    assert_eq!(memory.characters().len(), 1);

    // Another player of the provider gets an account of their own.
    let (session, _) = play("player-2", CharacterChoice::First);
    assert_eq!(
        session.error().map(ToString::to_string).as_deref(),
        Some("the account has no characters; create one first")
    );
    harness.stop();
}

/// One side of a friendship made over the wire: Alice whispers to Bob and
/// asks him to be her friend once she sees him; Bob accepts and whispers
/// back. Alice logs out once she has his whisper and the friendship, Bob
/// once he sees her go.
struct Friendly {
    /// Alice's side; else Bob's.
    asks: bool,
    me: Option<u32>,
    asked: bool,
    heard: Vec<String>,
    befriended: bool,
    gone: bool,
    done: bool,
}

impl Friendly {
    fn new(asks: bool) -> Self {
        Self {
            asks,
            me: None,
            asked: false,
            heard: Vec::new(),
            befriended: false,
            gone: false,
            done: false,
        }
    }

    fn other(&self) -> &'static str {
        if self.asks { "Bob" } else { "Alice" }
    }
}

impl Controller for Friendly {
    fn on_event(&mut self, _now: Millis, event: &Event) -> Vec<Command> {
        let mut commands = Vec::new();
        match event {
            Event::EnteredGame(me) => self.me = me.as_ref().map(|me| me.vid),
            Event::EntityAppeared { vid, .. }
                if Some(*vid) != self.me && self.asks && !self.asked =>
            {
                self.asked = true;
                commands.push(Command::Whisper {
                    name: "bob".to_owned(),
                    text: "psst, Bob".to_owned(),
                });
                commands.push(Command::AskFriend {
                    name: "BOB".to_owned(),
                });
            }
            Event::FriendAsked { name } if !self.asks => commands.push(Command::AnswerFriend {
                name: name.clone(),
                accept: true,
            }),
            Event::Whisper { name, line } if line.kind == WhisperKind::Received => {
                assert_eq!(name, self.other());
                self.heard.push(line.text.clone());
                if !self.asks {
                    commands.push(Command::Whisper {
                        name: name.clone(),
                        text: "hello, Alice".to_owned(),
                    });
                }
            }
            Event::FriendChanged { name, change } => {
                assert_eq!(name, self.other());
                match change {
                    FriendChange::Added { online: true } => self.befriended = true,
                    FriendChange::Offline => self.gone = true,
                    other => panic!("{other:?}"),
                }
            }
            _ => {}
        }
        let finished = if self.asks {
            self.befriended && !self.heard.is_empty()
        } else {
            self.befriended && self.gone
        };
        if finished && !self.done {
            self.done = true;
            commands.push(Command::Logout);
        }
        commands
    }

    fn on_tick(&mut self, _now: Millis) -> Vec<Command> {
        Vec::new()
    }
}

#[test]
fn two_players_whisper_and_become_friends() {
    let (mut harness, store) = server();
    let net = harness.net();
    let player = |subject: &'static str, name: &'static str, friendly: Friendly| {
        let net = net.clone();
        thread::spawn(move || {
            let mut config = support::config();
            config.character = CharacterChoice::Create(
                NewCharacter::new(name, CharacterClass::WarriorMale, Empire::Jinno).unwrap(),
            );
            let mut session = Session::new(config);
            let mut friendly = As::new(subject, friendly);
            m2_net::run(&mut session, &net, &mut friendly, None).unwrap();
            (session, friendly.inner)
        })
    };
    let bob = player("bob", "Bob", Friendly::new(false));
    thread::sleep(Duration::from_millis(500));
    let alice = player("alice", "Alice", Friendly::new(true));
    let (alice_session, alice) = alice.join().unwrap();
    let (bob_session, bob) = bob.join().unwrap();
    for session in [&alice_session, &bob_session] {
        assert_eq!(session.stage(), Stage::LoggedOut, "{:?}", session.error());
    }
    assert_eq!(alice.heard, ["hello, Alice"]);
    assert_eq!(bob.heard, ["psst, Bob"]);
    assert!(alice.befriended && bob.befriended && bob.gone);
    // The friendship is stored, between the two characters.
    harness.stop();
    let Store::Memory(memory) = store else {
        unreachable!("a store in memory")
    };
    let ids: Vec<u32> = memory.characters().iter().map(|(_, c)| c.id).collect();
    assert_eq!(ids.len(), 2);
    let pair = (ids[0].min(ids[1]), ids[0].max(ids[1]));
    assert_eq!(memory.friendships(), [pair]);
}

/// Alice invites Bob, who accepts; each says a line to the party, and Alice
/// ends it once she hears his.
struct Fellow {
    leads: bool,
    me: Option<u32>,
    invited: bool,
    /// What happened to its party, in order.
    seen: Vec<String>,
}

impl Controller for Fellow {
    fn on_event(&mut self, _now: Millis, event: &Event) -> Vec<Command> {
        let say = |text: &str| Command::Chat {
            kind: ChatKind::Party,
            text: text.to_owned(),
        };
        match event {
            Event::EnteredGame(me) => self.me = me.as_ref().map(|me| me.vid),
            Event::EntityAppeared { vid, .. }
                if Some(*vid) != self.me && self.leads && !self.invited =>
            {
                self.invited = true;
                return vec![Command::InviteToParty { vid: *vid }];
            }
            Event::PartyAsked { name, join: false } => {
                self.seen.push(format!("asked by {name}"));
                return vec![Command::AnswerParty {
                    name: name.clone(),
                    accept: true,
                }];
            }
            Event::PartyJoined { .. } => {
                self.seen.push("in a party".to_owned());
                if !self.leads {
                    return vec![say("here I am")];
                }
            }
            Event::Chat(line) if line.kind == ChatKind::Party => {
                self.seen.push(line.text.clone());
                if self.leads {
                    return vec![Command::LeaveParty];
                }
            }
            Event::PartyEnded(why) => {
                self.seen.push(format!("{why:?}"));
                return vec![Command::Logout];
            }
            _ => {}
        }
        Vec::new()
    }

    fn on_tick(&mut self, _now: Millis) -> Vec<Command> {
        Vec::new()
    }
}

#[test]
fn two_players_make_a_party_and_end_it() {
    let (mut harness, _store) = server();
    let net = harness.net();
    let player = |subject: &'static str, name: &'static str, leads: bool| {
        let net = net.clone();
        thread::spawn(move || {
            let mut config = support::config();
            config.character = CharacterChoice::Create(
                NewCharacter::new(name, CharacterClass::WarriorMale, Empire::Jinno).unwrap(),
            );
            let mut session = Session::new(config);
            let fellow = Fellow {
                leads,
                me: None,
                invited: false,
                seen: Vec::new(),
            };
            let mut fellow = As::new(subject, fellow);
            m2_net::run(&mut session, &net, &mut fellow, None).unwrap();
            assert_eq!(session.stage(), Stage::LoggedOut, "{:?}", session.error());
            fellow.inner.seen
        })
    };
    let bob = player("bob", "Bob", false);
    thread::sleep(Duration::from_millis(500));
    let alice = player("alice", "Alice", true);
    let said = "Bob: here I am";
    assert_eq!(alice.join().unwrap(), ["in a party", said, "Left"]);
    let bob = bob.join().unwrap();
    assert_eq!(bob, ["asked by Alice", "in a party", said, "Ended"]);
    harness.stop();
}

/// Alice asks Bob for a duel, he agrees, and she hits him until he dies of
/// it. Each leaves once it knows who won.
struct Duellist {
    asks: bool,
    me: Option<u32>,
    /// The other, while they fight.
    rival: Option<u32>,
    asked: bool,
    /// What happened, in order.
    seen: Vec<String>,
}

impl Controller for Duellist {
    fn on_event(&mut self, _now: Millis, event: &Event) -> Vec<Command> {
        match event {
            Event::EnteredGame(me) => self.me = me.as_ref().map(|me| me.vid),
            Event::EntityAppeared { vid, .. }
                if Some(*vid) != self.me && self.asks && !self.asked =>
            {
                self.asked = true;
                return vec![Command::AskToDuel { vid: *vid }];
            }
            Event::Duel { vid, name, stage } => {
                self.seen.push(format!("{stage:?} {name}"));
                self.rival = (*stage == DuelStage::Fight).then_some(*vid);
                match stage {
                    DuelStage::Asks => return vec![Command::AskToDuel { vid: *vid }],
                    DuelStage::Won | DuelStage::Lost => return vec![Command::Logout],
                    DuelStage::Asked | DuelStage::Fight => {}
                }
            }
            _ => {}
        }
        Vec::new()
    }

    fn on_tick(&mut self, _now: Millis) -> Vec<Command> {
        let rival = self.rival.filter(|_| self.asks);
        rival
            .map(|vid| Command::Hit { vid, skill: 0 })
            .into_iter()
            .collect()
    }
}

#[test]
fn two_players_duel() {
    let mut sources = m2_content::Sources::new();
    for (path, text) in [
        ("content.toml", "format = 1\nname = \"duel\"\n"),
        (
            "items.toml",
            "format = 1\n[[item]]\nvnum = 2001\nname = \"Blade\"\nkind = 1\nwear_flags = 16\n\
             values = [0, 0, 0, 100, 100, 0]\n",
        ),
        (
            "start.toml",
            "format = 1\n[[item]]\nitem = 2001\nwear = true\n",
        ),
    ] {
        sources.insert(path, text).unwrap();
    }
    let content = m2_content::parse(&sources).unwrap();
    let mut harness = Harness::new();
    let store = harness.memory();
    harness.start_with(store, content, m2_server_core::Config::default());
    let net = harness.net();
    let player = |subject: &'static str, name: &'static str, asks: bool| {
        let net = net.clone();
        thread::spawn(move || {
            let mut config = support::config();
            config.character = CharacterChoice::Create(
                NewCharacter::new(name, CharacterClass::WarriorMale, Empire::Jinno).unwrap(),
            );
            let mut session = Session::new(config);
            let duellist = Duellist {
                asks,
                me: None,
                rival: None,
                asked: false,
                seen: Vec::new(),
            };
            let mut duellist = As::new(subject, duellist);
            m2_net::run(&mut session, &net, &mut duellist, None).unwrap();
            duellist.inner.seen
        })
    };
    let bob = player("bob", "Bob", false);
    thread::sleep(Duration::from_millis(500));
    let alice = player("alice", "Alice", true);
    assert_eq!(alice.join().unwrap(), ["Asked Bob", "Fight Bob", "Won Bob"]);
    assert_eq!(
        bob.join().unwrap(),
        ["Asks Alice", "Fight Alice", "Lost Alice"]
    );
    harness.stop();
}

/// Alice asks Bob to trade, puts in three of her potions and some gold, and
/// accepts; Bob accepts once he sees all of it.
struct Trader {
    asks: bool,
    me: Option<u32>,
    asked: bool,
    /// The trade as the session has it, and the state of it accepted last.
    trade: Option<Trade>,
    accepted: Option<u32>,
    /// What happened, in order.
    seen: Vec<String>,
}

impl Controller for Trader {
    fn on_event(&mut self, _now: Millis, event: &Event) -> Vec<Command> {
        match event {
            Event::EnteredGame(me) => self.me = me.as_ref().map(|me| me.vid),
            Event::EntityAppeared { vid, .. }
                if Some(*vid) != self.me && self.asks && !self.asked =>
            {
                self.asked = true;
                return vec![Command::AskToTrade { vid: *vid }];
            }
            Event::TradeAsked { name } => {
                self.seen.push(format!("asked by {name}"));
                let name = name.clone();
                return vec![Command::AnswerTrade { name, accept: true }];
            }
            Event::TradeOpened { name } => {
                self.seen.push(format!("trades with {name}"));
                if self.asks {
                    let potions = Command::OfferItem {
                        slot: 0,
                        count: Some(3),
                        place: 5,
                    };
                    return vec![potions, Command::OfferGold { gold: 200 }];
                }
            }
            Event::TradeEnded { end, .. } => {
                self.seen.push(format!("{end:?}"));
                return vec![Command::Logout];
            }
            _ => {}
        }
        Vec::new()
    }

    fn on_tick(&mut self, _now: Millis) -> Vec<Command> {
        let Some(trade) = &self.trade else {
            return Vec::new();
        };
        let given = if self.asks {
            &trade.ours
        } else {
            &trade.theirs
        };
        let whole = given.gold == 200 && given.items.values().any(|item| item.count == 3);
        if !whole || self.accepted == Some(trade.turn) {
            return Vec::new();
        }
        self.accepted = Some(trade.turn);
        vec![Command::AcceptTrade { turn: trade.turn }]
    }

    fn on_update(&mut self, _now: Millis, session: &Session) {
        self.trade.clone_from(&session.world().trade);
    }
}

#[test]
fn two_players_trade() {
    let mut sources = m2_content::Sources::new();
    for (path, text) in [
        ("content.toml", "format = 1\nname = \"trade\"\n"),
        (
            "items.toml",
            "format = 1\n[[item]]\nvnum = 3004\nname = \"Red Drop\"\nkind = 3\nflags = 4\n\
             values = [100, 0, 0, 0, 0, 0]\n",
        ),
        (
            "start.toml",
            "format = 1\ngold = 500\n[[item]]\nitem = 3004\ncount = 10\n",
        ),
    ] {
        sources.insert(path, text).unwrap();
    }
    let content = m2_content::parse(&sources).unwrap();
    let mut harness = Harness::new();
    let store = harness.memory();
    harness.start_with(store.clone(), content, m2_server_core::Config::default());
    let net = harness.net();
    let player = |subject: &'static str, name: &'static str, asks: bool| {
        let net = net.clone();
        thread::spawn(move || {
            let mut config = support::config();
            config.character = CharacterChoice::Create(
                NewCharacter::new(name, CharacterClass::WarriorMale, Empire::Jinno).unwrap(),
            );
            let mut session = Session::new(config);
            let trader = Trader {
                asks,
                me: None,
                asked: false,
                trade: None,
                accepted: None,
                seen: Vec::new(),
            };
            let mut trader = As::new(subject, trader);
            m2_net::run(&mut session, &net, &mut trader, None).unwrap();
            assert_eq!(session.stage(), Stage::LoggedOut, "{:?}", session.error());
            trader.inner.seen
        })
    };
    let bob = player("bob", "Bob", false);
    thread::sleep(Duration::from_millis(500));
    let alice = player("alice", "Alice", true);
    assert_eq!(alice.join().unwrap(), ["trades with Bob", "Done"]);
    let bob = bob.join().unwrap();
    assert_eq!(bob, ["asked by Alice", "trades with Alice", "Done"]);
    // What changed hands is stored with both.
    harness.stop();
    let Store::Memory(memory) = store else {
        unreachable!("a store in memory")
    };
    let mut holds: Vec<(String, u32, u8)> = memory
        .characters()
        .into_iter()
        .map(|(_, c)| (c.name, c.gold, c.items.iter().map(|i| i.count).sum()))
        .collect();
    holds.sort();
    let expected = [("Alice", 300, 7), ("Bob", 700, 13)];
    assert_eq!(holds, expected.map(|(name, g, n)| (name.to_owned(), g, n)));
}

/// Alice asks Bob for a kiss once she sees him; he first refuses emotes
/// together, then takes them again and says yes.
struct Kisser {
    asks: bool,
    me: Option<u32>,
    other: Option<u32>,
    /// What happened, in order.
    seen: Vec<String>,
}

impl Kisser {
    fn ask(&self) -> Vec<Command> {
        let emote = Emote::Kiss;
        let vid = self.other;
        vec![Command::Emote { emote, vid }]
    }
}

impl Controller for Kisser {
    fn on_event(&mut self, _now: Millis, event: &Event) -> Vec<Command> {
        match event {
            Event::EnteredGame(me) => {
                self.me = me.as_ref().map(|me| me.vid);
                if !self.asks {
                    let refusals = Refusals {
                        emotes: true,
                        ..Refusals::default()
                    };
                    return vec![Command::SetRefusals(refusals)];
                }
            }
            Event::EntityAppeared { vid, .. } if Some(*vid) != self.me && self.other.is_none() => {
                self.other = Some(*vid);
                if self.asks {
                    return self.ask();
                }
            }
            Event::EmoteNotice { name, notice } => {
                self.seen.push(format!("{name}: {notice:?}"));
                // Refused: a line tells Bob to take them again.
                if *notice == EmoteNotice::Refused {
                    let text = "please".to_owned();
                    let kind = ChatKind::Talk;
                    return vec![Command::Chat { kind, text }];
                }
            }
            Event::Chat(line) if line.text.contains("please") => {
                return match self.asks {
                    true => Vec::new(),
                    false => vec![
                        Command::SetRefusals(Refusals::default()),
                        Command::Chat {
                            kind: ChatKind::Talk,
                            text: "now".to_owned(),
                        },
                    ],
                };
            }
            Event::Chat(line) if self.asks && line.text.contains("now") => return self.ask(),
            Event::EmoteAsked { name, emote } => {
                self.seen.push(format!("{name} asks: {emote:?}"));
                let (name, emote) = (name.clone(), *emote);
                return vec![Command::AnswerEmote {
                    name,
                    emote,
                    accept: true,
                }];
            }
            Event::Emote { vid, emote, with } => {
                let we = |vid: u32| if Some(vid) == self.me { "me" } else { "them" };
                let with = with.map_or("nobody", we);
                let did = format!("{} with {with}: {emote:?}", we(*vid));
                self.seen.push(did);
                return vec![Command::Logout];
            }
            _ => {}
        }
        Vec::new()
    }

    fn on_tick(&mut self, _now: Millis) -> Vec<Command> {
        Vec::new()
    }
}

#[test]
fn two_players_kiss_once_both_want_to() {
    let (mut harness, _store) = server();
    let net = harness.net();
    let player = |subject: &'static str, name: &'static str, class, asks: bool| {
        let net = net.clone();
        thread::spawn(move || {
            let mut config = support::config();
            config.character =
                CharacterChoice::Create(NewCharacter::new(name, class, Empire::Jinno).unwrap());
            let mut session = Session::new(config);
            let kisser = Kisser {
                asks,
                me: None,
                other: None,
                seen: Vec::new(),
            };
            let mut kisser = As::new(subject, kisser);
            m2_net::run(&mut session, &net, &mut kisser, None).unwrap();
            assert_eq!(session.stage(), Stage::LoggedOut, "{:?}", session.error());
            kisser.inner.seen
        })
    };
    let bob = player("bob", "Bob", CharacterClass::WarriorMale, false);
    thread::sleep(Duration::from_millis(500));
    let alice = player("alice", "Alice", CharacterClass::ShamanFemale, true);
    let alice = alice.join().unwrap();
    assert_eq!(alice, ["Bob: Refused", "Bob: Sent", "me with them: Kiss"]);
    let bob = bob.join().unwrap();
    assert_eq!(bob, ["Alice asks: Kiss", "them with me: Kiss"]);
    harness.stop();
}

/// Alice founds a guild at the NPC beside her, with a mark and a message on
/// its board, and invites Bob, who joins and says so to the guild; she
/// disbands it once she hears him.
struct Founder {
    founds: bool,
    me: Option<u32>,
    bob: Option<u32>,
    /// The guild as the session last had it, and its mark.
    guild: Option<Guild>,
    mark: Option<Vec<u8>>,
    invited: bool,
    /// What happened, in order.
    seen: Vec<String>,
}

const MARK: [u8; 768] = [200; 768];

impl Controller for Founder {
    fn on_event(&mut self, _now: Millis, event: &Event) -> Vec<Command> {
        match event {
            Event::EnteredGame(me) => self.me = me.as_ref().map(|me| me.vid),
            Event::EntityAppeared { vid, kind, .. } if self.founds && Some(*vid) != self.me => {
                match kind {
                    EntityKind::Npc => return vec![Command::Talk { vid: *vid }],
                    _ => self.bob = Some(*vid),
                }
            }
            Event::GuildOffered { vid, level, gold } => {
                self.seen.push(format!("from level {level} for {gold}"));
                let name = "Wolves".to_owned();
                return vec![Command::FoundGuild { vid: *vid, name }];
            }
            Event::GuildAsked { name, guild } => {
                self.seen.push(format!("{name} invites to {guild}"));
                let name = name.clone();
                return vec![Command::AnswerGuild { name, accept: true }];
            }
            Event::GuildJoined { name } => {
                self.seen.push(format!("in {name}"));
                if self.founds {
                    let text = "welcome".to_owned();
                    let announcement = true;
                    return vec![
                        Command::SetGuildMark {
                            mark: MARK.to_vec(),
                        },
                        Command::PostToGuild { text, announcement },
                    ];
                }
                let text = "here I am".to_owned();
                let kind = ChatKind::Guild;
                return vec![Command::Chat { kind, text }];
            }
            Event::GuildMember { name, change } => self.seen.push(format!("{name}: {change:?}")),
            Event::Chat(line) if line.kind == ChatKind::Guild => {
                self.seen.push(line.text.clone());
                if self.founds {
                    return vec![Command::DisbandGuild];
                }
            }
            Event::GuildEnded { name, end } => {
                self.seen.push(format!("{name}: {end:?}"));
                return vec![Command::Logout];
            }
            _ => {}
        }
        Vec::new()
    }

    fn on_tick(&mut self, _now: Millis) -> Vec<Command> {
        // Bob is there and the guild is: he is invited, once.
        let founded = self.founds && self.guild.is_some() && !self.invited;
        let Some(vid) = self.bob.filter(|_| founded) else {
            return Vec::new();
        };
        self.invited = true;
        vec![Command::InviteToGuild { vid }]
    }

    fn on_update(&mut self, _now: Millis, session: &Session) {
        let world = session.world();
        if let Some(guild) = &world.guild {
            let known = world.guilds.get(&guild.id);
            let mark = known.and_then(|known| known.mark.as_ref());
            self.mark = mark.map(|mark| mark.to_vec());
            self.guild = Some(guild.clone());
        }
    }
}

/// A world where a guild costs 300 at the NPC beside Jinno's start, from
/// level 1, and new characters have 500.
fn guild_content() -> m2_content::Content {
    let mut sources = m2_content::Sources::new();
    for (path, text) in [
        ("content.toml", "format = 1\nname = \"guilds\"\n"),
        (
            "maps.toml",
            "format = 1\n[[map]]\nname = \"m\"\nbase = [9600, 2700]\nsize = [256, 256]\n",
        ),
        (
            "monsters.toml",
            "format = 1\n[[monster]]\nvnum = 1002\nname = \"Keeper\"\nkind = \"npc\"\n",
        ),
        ("start.toml", "format = 1\ngold = 500\n"),
        (
            "guild.toml",
            "format = 1\n[guild]\nlevel = 1\ngold = 300\n[[registrar]]\nnpc = 1002\n",
        ),
        (
            "spawns/a.toml",
            "format = 1\n[[npc]]\nmap = \"m\"\nat = [32, 82]\nmonster = 1002\n",
        ),
    ] {
        sources.insert(path, text).unwrap();
    }
    m2_content::parse(&sources).unwrap()
}

#[test]
fn two_players_found_a_guild_join_it_and_end_it() {
    let content = guild_content();
    let mut harness = Harness::new();
    let store = harness.memory();
    harness.start_with(store.clone(), content, m2_server_core::Config::default());
    let net = harness.net();
    let player = |subject: &'static str, name: &'static str, founds: bool| {
        let net = net.clone();
        thread::spawn(move || {
            let mut config = support::config();
            config.character = CharacterChoice::Create(
                NewCharacter::new(name, CharacterClass::WarriorMale, Empire::Jinno).unwrap(),
            );
            let mut session = Session::new(config);
            let founder = Founder {
                founds,
                me: None,
                bob: None,
                guild: None,
                mark: None,
                invited: false,
                seen: Vec::new(),
            };
            let mut founder = As::new(subject, founder);
            m2_net::run(&mut session, &net, &mut founder, None).unwrap();
            assert_eq!(session.stage(), Stage::LoggedOut, "{:?}", session.error());
            founder.inner
        })
    };
    let bob = player("bob", "Bob", false);
    thread::sleep(Duration::from_millis(500));
    let alice = player("alice", "Alice", true).join().unwrap();
    let said = "Bob: here I am";
    assert_eq!(
        alice.seen,
        [
            "from level 1 for 300",
            "in Wolves",
            "Bob: Joined",
            said,
            "Wolves: Disbanded"
        ]
    );
    let bob = bob.join().unwrap();
    assert_eq!(
        bob.seen,
        [
            "Alice invites to Wolves",
            "in Wolves",
            said,
            "Wolves: Disbanded"
        ]
    );
    // He had it whole: the members, the board and the mark.
    let guild = bob.guild.unwrap();
    let names: Vec<&str> = guild.members.values().map(|m| m.name.as_str()).collect();
    assert_eq!(names, ["Alice", "Bob"]);
    assert_eq!(guild.board[0].text, "welcome");
    assert_eq!(bob.mark.as_deref(), Some(MARK.as_slice()));
    // Nothing of it is left but the gold it cost.
    harness.stop();
    let Store::Memory(memory) = store else {
        unreachable!("a store in memory")
    };
    let mut gold: Vec<(String, u32)> = memory
        .characters()
        .iter()
        .map(|(_, c)| (c.name.clone(), c.gold))
        .collect();
    gold.sort();
    assert_eq!(gold, [("Alice".to_owned(), 200), ("Bob".to_owned(), 500)]);
    assert!(memory.guilds().is_empty());
}

/// Alice founds a guild, as the save's folder stops taking writes, and
/// leaves.
struct Hasty {
    blocked: std::path::PathBuf,
}

impl Controller for Hasty {
    fn on_event(&mut self, _now: Millis, event: &Event) -> Vec<Command> {
        match event {
            Event::EntityAppeared {
                vid,
                kind: EntityKind::Npc,
                ..
            } => vec![Command::Talk { vid: *vid }],
            Event::GuildOffered { vid, .. } => {
                // The save is written through a file of this name.
                std::fs::create_dir(&self.blocked).unwrap();
                let name = "Wolves".to_owned();
                vec![Command::FoundGuild { vid: *vid, name }]
            }
            Event::GuildJoined { .. } => vec![Command::Logout],
            _ => Vec::new(),
        }
    }

    fn on_tick(&mut self, _now: Millis) -> Vec<Command> {
        Vec::new()
    }
}

#[test]
fn what_a_save_missed_is_written_as_the_server_stops() {
    let dir = std::env::temp_dir().join(format!("openm2-save-late-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let store = Store::File(FileStore::open(&dir).unwrap());
    // Later than any stop lasts: it doesn't wait for that.
    let core = m2_server_core::Config {
        save_again: 60_000,
        ..m2_server_core::Config::default()
    };
    let mut harness = Harness::new();
    harness.start_with(store, guild_content(), core);
    let blocked = dir.join("world.json.tmp");
    let mut config = support::config();
    config.character = CharacterChoice::Create(
        NewCharacter::new("Alice", CharacterClass::WarriorMale, Empire::Jinno).unwrap(),
    );
    let mut session = Session::new(config);
    let hasty = Hasty {
        blocked: blocked.clone(),
    };
    harness.run(&mut session, "alice", hasty);
    assert_eq!(session.stage(), Stage::LoggedOut, "{:?}", session.error());
    let world = || std::fs::read_to_string(dir.join("world.json")).unwrap();
    assert!(!world().contains("Wolves"), "nothing could be written");
    // The folder takes writes again only once the server is stopping.
    let free = thread::spawn(move || {
        thread::sleep(Duration::from_millis(1_500));
        std::fs::remove_dir(&blocked).unwrap();
    });
    harness.stop();
    free.join().unwrap();
    let store = FileStore::open(&dir).unwrap();
    let guilds = harness.runtime.block_on(store.guilds());
    assert_eq!(guilds.len(), 1);
    assert_eq!(guilds[0].name, "Wolves");
    let characters = harness.runtime.block_on(store.characters());
    assert_eq!(characters[0].1.gold, 200);
    drop(store);
    std::fs::remove_dir_all(&dir).unwrap();
}
