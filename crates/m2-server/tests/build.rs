//! Build mode on the running server (`docs/specs/server/session.md`,
//! "Build mode"): the owner of a save, signing in with its device's key,
//! places a monster from openm2's own client, or an NPC whose shop, a
//! monster's drops and the start it makes its own; the save keeps it, and a
//! new server on the same save puts it back in the world.

mod support;

use std::collections::VecDeque;
use std::sync::Arc;

use m2_content::{Content, Sources, parse};
use m2_core::{
    CharacterChoice, CharacterClass, Command, EconomyOf, Empire, Event, Loot, LootDrop, Millis,
    NewCharacter, PlaceKind, Placement, Point, Session, SessionConfig, ShopOffer, Stage, StartItem,
    StartKit,
};
use m2_net::{Controller, DeviceKey};
use m2_server::ServerConfig;
use m2_server::store::{FileStore, Store, WORLD_FILE, key_account_name};
use support::Harness;

/// Where Jinno's characters start.
const START: Point = Point {
    x: 963_400,
    y: 278_200,
};

/// A map around Jinno's start, a monster, a trader without goods and
/// drops to sell.
fn content() -> Content {
    let mut sources = Sources::new();
    sources
        .insert("content.toml", "format = 1\nname = \"build\"\n")
        .unwrap();
    sources
        .insert(
            "maps.toml",
            "format = 1\n\n[[map]]\nname = \"test_map\"\nbase = [9600, 2700]\nsize = [128, 128]\n",
        )
        .unwrap();
    sources
        .insert(
            "monsters.toml",
            "format = 1\n\n[[monster]]\nvnum = 101\nname = \"Grey Hopper\"\nkind = \"monster\"\nhp = 10\n\n[[monster]]\nvnum = 9001\nname = \"Trader\"\nkind = \"npc\"\n",
        )
        .unwrap();
    sources
        .insert(
            "items.toml",
            "format = 1\n\n[[item]]\nvnum = 27001\nname = \"Red Drops\"\nsize = 1\nflags = 4\nbuy_price = 7\n",
        )
        .unwrap();
    parse(&sources).unwrap()
}

/// Once allowed to build, places `placing` (if any), then logs out when
/// it is told of a placement or a line comes back; keeps what it heard.
struct Builder {
    placing: Option<Placement>,
    can_build: bool,
    placed: Vec<u32>,
    lines: Vec<String>,
    started: Option<Millis>,
}

impl Builder {
    fn new(placing: Option<Placement>) -> Self {
        Self {
            placing,
            can_build: false,
            placed: Vec::new(),
            lines: Vec::new(),
            started: None,
        }
    }
}

impl Controller for Builder {
    fn on_event(&mut self, _now: Millis, event: &Event) -> Vec<Command> {
        match event {
            Event::CanBuild => {
                self.can_build = true;
                match self.placing.take() {
                    Some(placement) => vec![Command::Place { placement }],
                    None => Vec::new(),
                }
            }
            Event::Placed { id } => {
                self.placed.push(*id);
                if self.placing.is_none() {
                    vec![Command::Logout]
                } else {
                    Vec::new()
                }
            }
            Event::Chat(line) => {
                self.lines.push(line.text.clone());
                vec![Command::Logout]
            }
            _ => Vec::new(),
        }
    }

    fn on_tick(&mut self, now: Millis) -> Vec<Command> {
        let started = *self.started.get_or_insert(now);
        if now.since(started) > 10_000 {
            vec![Command::Logout]
        } else {
            Vec::new()
        }
    }
}

/// A server on the save in `dir` that lets `owner` build it.
fn start(harness: &mut Harness, dir: &std::path::Path, owner: &DeviceKey) {
    let store = Store::File(FileStore::open(dir).unwrap());
    let config = ServerConfig {
        core: m2_server_core::Config {
            key_sign_in: true,
            building: true,
            game_masters: [key_account_name(&owner.public_key())].into(),
            ..m2_server_core::Config::default()
        },
        content: Arc::new(content()),
        ..Harness::config()
    };
    harness.start_config(store, config);
}

fn play(
    harness: &Harness,
    key: &Arc<DeviceKey>,
    choice: CharacterChoice,
    builder: &mut dyn Controller,
) {
    let mut config = SessionConfig::device_key();
    config.character = choice;
    let mut session = Session::new(config);
    let mut net = harness.net();
    net.device_key = Some(Arc::clone(key));
    m2_net::run(&mut session, &net, builder, None).unwrap();
    assert_eq!(session.stage(), Stage::LoggedOut, "{:?}", session.error());
}

#[test]
fn the_owner_places_a_monster_and_the_save_keeps_it() {
    let dir = std::env::temp_dir().join(format!("openm2-save-build-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let owner = Arc::new(DeviceKey::generate().unwrap());
    let mut harness = Harness::new();
    start(&mut harness, &dir, &owner);
    let hoppers = Placement {
        id: 0,
        kind: PlaceKind::Monster,
        number: 101,
        at: Point::new(START.x + 400, START.y),
        rotation: Some(180),
        count: 2,
        radius: 300,
        respawn: 30,
    };
    let mut builder = Builder::new(Some(hoppers));
    let hero = NewCharacter::new("Builder", CharacterClass::WarriorMale, Empire::Jinno).unwrap();
    play(
        &harness,
        &owner,
        CharacterChoice::Create(hero),
        &mut builder,
    );
    assert!(builder.can_build, "the owner may build");
    assert_eq!(builder.placed, [1], "{:?}", builder.lines);
    harness.stop();
    let text = std::fs::read_to_string(dir.join(WORLD_FILE)).unwrap();
    assert!(text.contains("\"placements\""), "{text}");

    // A new server on the same save: the hoppers are back, and told.
    start(&mut harness, &dir, &owner);
    let mut builder = Builder::new(None);
    play(&harness, &owner, CharacterChoice::Slot(0), &mut builder);
    assert_eq!(builder.placed, [1], "{:?}", builder.lines);
    harness.stop();
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Sends its commands one by one, the next once the server answered the
/// last, talks to the trader when it is through, then logs out; keeps what
/// it heard.
struct Economist {
    steps: VecDeque<Command>,
    can_build: bool,
    trader: Option<u32>,
    heard: Vec<String>,
    started: Option<Millis>,
}

impl Economist {
    fn new(steps: Vec<Command>) -> Self {
        Self {
            steps: steps.into(),
            can_build: false,
            trader: None,
            heard: Vec::new(),
            started: None,
        }
    }

    fn next(&mut self) -> Vec<Command> {
        let talk = || self.trader.map(|vid| Command::Talk { vid });
        vec![
            self.steps
                .pop_front()
                .or_else(talk)
                .unwrap_or(Command::Logout),
        ]
    }
}

impl Controller for Economist {
    fn on_event(&mut self, _now: Millis, event: &Event) -> Vec<Command> {
        let heard = match event {
            Event::Created(character) => {
                self.heard
                    .push(format!("made at level {}", character.level));
                return Vec::new();
            }
            Event::EntityAppeared {
                vid, race: 9001, ..
            } => {
                self.trader = Some(*vid);
                return Vec::new();
            }
            Event::CanBuild => {
                self.can_build = true;
                return self.next();
            }
            Event::Economy(of) => format!("{of:?}"),
            Event::GroundItemAppeared { vnum, .. } => format!("item {vnum} on the ground"),
            // Not what it is told as it enters.
            Event::Chat(line) if self.can_build => line.text.clone(),
            Event::ShopOpened { .. } => {
                self.heard.push("the shop is open".to_owned());
                return vec![Command::Logout];
            }
            _ => return Vec::new(),
        };
        self.heard.push(heard);
        self.next()
    }

    fn on_tick(&mut self, now: Millis) -> Vec<Command> {
        let started = *self.started.get_or_insert(now);
        if now.since(started) > 10_000 {
            vec![Command::Logout]
        } else {
            Vec::new()
        }
    }
}

#[test]
fn the_owner_makes_a_shop_drops_and_a_start_and_the_save_keeps_them() {
    let dir = std::env::temp_dir().join(format!("openm2-save-economy-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let owner = Arc::new(DeviceKey::generate().unwrap());
    let mut harness = Harness::new();
    start(&mut harness, &dir, &owner);
    let trader = Placement {
        id: 0,
        kind: PlaceKind::Npc,
        number: 9001,
        at: Point::new(START.x + 200, START.y),
        rotation: Some(0),
        count: 1,
        radius: 0,
        respawn: 0,
    };
    let mut builder = Builder::new(Some(trader));
    let hero = NewCharacter::new("Builder", CharacterClass::WarriorMale, Empire::Jinno).unwrap();
    let created = CharacterChoice::Create(hero);
    play(&harness, &owner, created, &mut builder);
    assert_eq!(builder.placed, [1], "{:?}", builder.lines);

    // Over the wire: a shop, drops, a start, and an item on the ground.
    let offers = vec![ShopOffer {
        vnum: 27_001,
        count: 5,
        price: None,
    }];
    let loot = Loot {
        gold: [1, 9],
        gold_chance: 500_000,
        drops: vec![LootDrop {
            vnum: 27_001,
            count: 1,
            chance: 250_000,
        }],
    };
    let kit = StartKit {
        level: 5,
        gold: 1_000,
        items: vec![StartItem {
            vnum: 27_001,
            count: 9,
            races: 0,
            worn: false,
        }],
    };
    let mut economist = Economist::new(vec![
        Command::SetShop {
            npc: 9001,
            offers: Some(offers),
        },
        Command::SetLoot {
            monster: 101,
            loot: Some(loot),
        },
        Command::SetStart { start: Some(kit) },
        Command::LayItem {
            vnum: 27_001,
            count: 3,
            at: Point::new(START.x + 300, START.y),
        },
    ]);
    let slot = CharacterChoice::Slot(0);
    play(&harness, &owner, slot, &mut economist);
    let shop = format!("{:?}", EconomyOf::Shop(9001));
    let drops = format!("{:?}", EconomyOf::Loot(101));
    let start_kit = format!("{:?}", EconomyOf::Start);
    let laid = "item 27001 on the ground".to_owned();
    let open = "the shop is open".to_owned();
    let told = [shop.clone(), drops, start_kit, laid, open.clone()];
    assert_eq!(economist.heard, told);
    harness.stop();
    let text = std::fs::read_to_string(dir.join(WORLD_FILE)).unwrap();
    for kept in ["\"shops\"", "\"loot\"", "\"start\""] {
        assert!(text.contains(kept), "{kept}: {text}");
    }

    // A new server on the same save: the shop opens, and a new character
    // starts as the owner said.
    start(&mut harness, &dir, &owner);
    let mut economist = Economist::new(vec![Command::AskEconomy(EconomyOf::Shop(9001))]);
    let second = NewCharacter::new("Second", CharacterClass::WarriorMale, Empire::Jinno).unwrap();
    let created = CharacterChoice::Create(second);
    play(&harness, &owner, created, &mut economist);
    assert_eq!(economist.heard, ["made at level 5".to_owned(), shop, open]);
    harness.stop();
    std::fs::remove_dir_all(&dir).unwrap();
}
