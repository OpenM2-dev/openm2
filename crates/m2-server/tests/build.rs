//! Build mode on the running server (`docs/specs/server/session.md`,
//! "Build mode"): the owner of a save, signing in with its device's key,
//! places a monster from openm2's own client; the save keeps it, and a new
//! server on the same save puts it back in the world.

mod support;

use std::sync::Arc;

use m2_content::{Content, Sources, parse};
use m2_core::{
    CharacterChoice, CharacterClass, Command, Empire, Event, Millis, NewCharacter, PlaceKind,
    Placement, Point, Session, SessionConfig, Stage,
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

/// A map around Jinno's start, and a monster.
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
            "format = 1\n\n[[monster]]\nvnum = 101\nname = \"Grey Hopper\"\nkind = \"monster\"\nhp = 10\n",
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

fn play(harness: &Harness, key: &Arc<DeviceKey>, choice: CharacterChoice, builder: &mut Builder) {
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
