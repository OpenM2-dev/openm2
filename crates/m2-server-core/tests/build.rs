//! Build mode (`docs/specs/server/session.md`, "Build mode"): the game
//! masters of a world that lets them build place groups of monsters,
//! groups of packs and NPCs while it runs, change them and take them out;
//! storage keeps the list after every change, and a restart puts it back.
//! The content is made up: a map around Shinsoo's start, a monster, a
//! stone, an NPC and a pack of three.

mod support;

use std::collections::BTreeSet;

use m2_content::{Content, Sources, parse};
use m2_protocol::profile::openm2::{ClientMessage, Place, Placement, ServerMessage, Unplace};
use m2_server_core::{Config, ConnId, Effect, PlaceKind};
use support::{Harness, account_of};

/// Shinsoo's start, where the characters stand.
const START: (i32, i32) = (475_000, 966_100);

fn content() -> Content {
    let mut sources = Sources::new();
    sources
        .insert("content.toml", "format = 1\nname = \"build\"\n")
        .unwrap();
    sources
        .insert(
            "maps.toml",
            "format = 1\n\n[[map]]\nname = \"test_map\"\nbase = [4600, 9600]\nsize = [256, 256]\n",
        )
        .unwrap();
    sources
        .insert(
            "monsters.toml",
            r#"format = 1

[[monster]]
vnum = 101
name = "Grey Hopper"
kind = "monster"
hp = 1
run_speed = 3

[[monster]]
vnum = 8001
name = "Standing Stone"
kind = "stone"
level = 5
hp = 100
moves = false
calls = [7]

[[monster]]
vnum = 9001
name = "Trader"
kind = "npc"
"#,
        )
        .unwrap();
    sources
        .insert(
            "packs.toml",
            "format = 1\n\n[[pack]]\nnumber = 7\nleader = 101\nmembers = [{ monster = 101, count = 2 }]\n",
        )
        .unwrap();
    parse(&sources).unwrap()
}

/// A server whose game master is alice, building or not.
fn harness(building: bool) -> Harness {
    let config = Config {
        game_masters: BTreeSet::from([account_of("alice")]),
        building,
        max_placements: 3,
        ..Config::default()
    };
    let mut h = Harness::with_content(config, content());
    h.quiet_ticks = true;
    h
}

/// A placement Place sends: a new one (`id` 0) unless changed after.
fn placement(kind: u8, number: u32, at: (i32, i32)) -> Placement {
    Placement {
        id: 0,
        kind,
        number,
        x: at.0,
        y: at.1,
        rotation: Some(90),
        count: 2,
        radius: 500,
        respawn: 10,
    }
}

fn place(h: &mut Harness, conn: ConnId, placement: Placement) -> Vec<Effect> {
    h.send(conn, ClientMessage::Place(Place { placement }))
}

fn unplace(h: &mut Harness, conn: ConnId, id: u32) -> Vec<Effect> {
    h.send(conn, ClientMessage::Unplace(Unplace { id }))
}

/// The info lines `conn` was sent, in order.
fn lines(h: &Harness, conn: ConnId) -> Vec<String> {
    h.sent
        .iter()
        .filter(|(to, _)| *to == conn)
        .filter_map(|(_, message)| match message {
            ServerMessage::Chat(chat) if chat.kind == 1 => Some(chat.text.clone()),
            _ => None,
        })
        .collect()
}

/// The vids `conn` was shown with EntitySpawn of `race`, in order.
fn spawned(h: &Harness, conn: ConnId, race: u16) -> Vec<u32> {
    h.sent
        .iter()
        .filter(|(to, _)| *to == conn)
        .filter_map(|(_, message)| match message {
            ServerMessage::EntitySpawn(spawn) if spawn.race == race => Some(spawn.vid),
            _ => None,
        })
        .collect()
}

/// Whether the effects close `conn`.
fn closes(effects: &[Effect], conn: ConnId) -> bool {
    effects
        .iter()
        .any(|effect| matches!(effect, Effect::Close { conn: closed } if *closed == conn))
}

#[test]
fn a_builder_places_changes_and_takes_out() {
    let mut h = harness(true);
    h.note("alice enters a world she may build: CanBuild, and no placements yet");
    let alice = h.play("alice", "Alice", 1);
    h.note("bob is no game master: he is told nothing of Build mode");
    let bob = h.play("bob", "Bob", 1);
    h.log.clear();
    h.note("alice places two hoppers near her: both see them, storage keeps the list");
    place(&mut h, alice, placement(0, 101, (476_000, 966_100)));
    h.note("she moves them and makes them three: the old two go, three come");
    place(
        &mut h,
        alice,
        Placement {
            id: 1,
            count: 3,
            ..placement(0, 101, (474_000, 966_100))
        },
    );
    h.note("an NPC: one, facing the way she asked, with no area or respawn");
    place(&mut h, alice, placement(2, 9001, (475_000, 965_000)));
    h.note("two packs of three, each a group of its own");
    place(&mut h, alice, placement(1, 7, (475_000, 968_000)));
    h.note("she takes the hoppers out");
    unplace(&mut h, alice, 1);
    insta::assert_snapshot!(h.log);
    assert_eq!(
        h.store
            .placements
            .iter()
            .map(|p| (p.id, p.kind, p.count))
            .collect::<Vec<_>>(),
        [(2, PlaceKind::Npc(9001), 1), (3, PlaceKind::Pack(7), 2)]
    );
    assert!(lines(&h, bob).is_empty());
}

#[test]
fn wrong_placements_are_answered_and_change_nothing() {
    let mut h = harness(true);
    let alice = h.play("alice", "Alice", 1);
    let near = (476_000, 966_100);
    for asked in [
        placement(0, 999, near),
        placement(0, 9001, near),
        placement(2, 101, near),
        placement(1, 99, near),
        placement(0, 101, (START.0 + 10_001, START.1)),
        placement(0, 101, (459_000, 966_100)),
        Placement {
            count: 0,
            ..placement(0, 101, near)
        },
        Placement {
            count: 51,
            ..placement(0, 101, near)
        },
        Placement {
            radius: 10_001,
            ..placement(0, 101, near)
        },
        Placement {
            respawn: 86_401,
            ..placement(0, 101, near)
        },
        Placement {
            id: 5,
            ..placement(0, 101, near)
        },
    ] {
        place(&mut h, alice, asked);
    }
    unplace(&mut h, alice, 5);
    for _ in 0..4 {
        place(&mut h, alice, placement(0, 8001, near));
    }
    assert_eq!(
        lines(&h, alice),
        [
            "No monster 999.",
            "No monster 9001.",
            "No NPC 101.",
            "No pack 99.",
            "That point is too far away.",
            "That point is on no map.",
            "Place 1 to 50 at a time.",
            "Place 1 to 50 at a time.",
            "An area's radius is 100 m at most.",
            "A group comes back 86400 seconds after at most.",
            "Nothing placed has number 5.",
            "Nothing placed has number 5.",
            "This world holds 3 placements at most.",
        ]
    );
    assert_eq!(h.store.placements.len(), 3, "the three stones");
}

#[test]
fn only_a_builder_may_build() {
    let mut h = harness(true);
    let _alice = h.play("alice", "Alice", 1);
    let bob = h.play("bob", "Bob", 1);
    let effects = place(&mut h, bob, placement(0, 101, (476_000, 966_100)));
    assert!(closes(&effects, bob), "bob may not build");

    let mut h = harness(false);
    let alice = h.play("alice", "Alice", 1);
    assert!(
        !h.sent
            .iter()
            .any(|(_, message)| matches!(message, ServerMessage::CanBuild(_))),
        "a world that lets nobody build"
    );
    let effects = place(&mut h, alice, placement(0, 101, (476_000, 966_100)));
    assert!(closes(&effects, alice), "not even its game masters");
    assert!(h.store.placements.is_empty());
}

#[test]
fn placements_come_back_after_a_restart() {
    let mut h = harness(true);
    let alice = h.play("alice", "Alice", 1);
    place(&mut h, alice, placement(0, 101, (476_000, 966_100)));
    place(&mut h, alice, placement(2, 9001, (475_000, 965_000)));
    let kept = h.store.placements.clone();
    h.restart_server(content(), support::EPOCH + 60);
    assert_eq!(h.server.placements(), kept);
    h.sent.clear();
    let alice = h.join("alice");
    h.select(alice, 0);
    h.enter(alice);
    let told: Vec<_> = h
        .sent
        .iter()
        .filter_map(|(_, message)| match message {
            ServerMessage::CanBuild(c) => Some(format!("can build {}", c.most)),
            ServerMessage::Placed(p) => Some(format!("placed {}", p.placement.id)),
            _ => None,
        })
        .collect();
    assert_eq!(told, ["can build 3", "placed 1", "placed 2"]);
    let placeables: Vec<String> = h
        .sent
        .iter()
        .filter_map(|(_, message)| match message {
            ServerMessage::Placeables(p) => Some(format!(
                "{}: {}",
                p.kind,
                p.entries
                    .iter()
                    .map(|e| format!("{}/{}/{}", e.number, e.look, e.count))
                    .collect::<Vec<_>>()
                    .join(" ")
            )),
            _ => None,
        })
        .collect();
    assert_eq!(
        placeables,
        [
            "0: 101/101/1",
            "1: 7/101/3",
            "2: 9001/9001/1",
            "3: 8001/8001/1"
        ],
        "monsters, packs, NPCs and stones, each kind by number"
    );
    assert_eq!(spawned(&h, alice, 101).len(), 2, "the hoppers");
    assert_eq!(spawned(&h, alice, 9001).len(), 1, "the trader");
}

/// Ticks every 100 ms for `ms` ms.
fn run_for(h: &mut Harness, ms: u64) {
    for _ in 0..ms / 100 {
        h.wait(100);
        h.tick();
    }
}

#[test]
fn what_a_stone_called_goes_with_it() {
    let mut h = harness(true);
    let alice = h.play("alice", "Alice", 1);
    let near = Placement {
        count: 1,
        radius: 0,
        ..placement(0, 8001, (475_000, 966_300))
    };
    place(&mut h, alice, near);
    let stone = spawned(&h, alice, 8001)[0];
    for _ in 0..100 {
        h.attack(alice, stone);
        run_for(&mut h, 200);
        if h.server.entities() > 1 {
            break;
        }
    }
    assert_eq!(h.server.entities(), 4, "the stone and the pack it called");
    unplace(&mut h, alice, 1);
    assert_eq!(h.server.entities(), 0, "nothing of it is left");
}

#[test]
fn a_group_by_the_edge_stays_on_its_map() {
    let mut h = harness(true);
    let alice = h.play("alice", "Alice", 1);
    // The map ends at 485,600; alice walks to 6 m from it.
    let mut at = (475_000, 966_100);
    while at.0 < 485_000 {
        let next = (at.0 + 1_000, at.1);
        h.go(alice, at, next);
        h.tick();
        at = next;
    }
    for _ in 0..3 {
        let group = Placement {
            count: 10,
            radius: 1_500,
            ..placement(0, 101, at)
        };
        place(&mut h, alice, group);
    }
    assert_eq!(h.server.entities(), 30);
    let hoppers = (1..100).filter_map(|vid| h.server.mob_at(vid));
    let east: Vec<i32> = hoppers.map(|(x, _)| x).collect();
    assert_eq!(east.len(), 30);
    assert!(east.iter().all(|x| *x < 485_600), "{east:?}");
}

#[test]
fn a_group_taken_out_never_comes_back() {
    let mut h = harness(true);
    let alice = h.play("alice", "Alice", 1);
    place(
        &mut h,
        alice,
        Placement {
            count: 1,
            radius: 0,
            ..placement(0, 101, (475_200, 966_100))
        },
    );
    let hopper = spawned(&h, alice, 101)[0];
    h.note("alice kills the hopper: once it is removed, its group waits to come back");
    h.attack(alice, hopper);
    run_for(&mut h, 8_000);
    let removed = h.sent.iter().any(|(to, message)| {
        *to == alice && matches!(message, ServerMessage::EntityRemove(gone) if gone.vid == hopper)
    });
    assert!(removed, "the hopper lay 5 s and is gone");
    assert_eq!(spawned(&h, alice, 101).len(), 1, "it is not back yet");
    unplace(&mut h, alice, 1);
    h.sent.clear();
    run_for(&mut h, 30_000);
    assert!(spawned(&h, alice, 101).is_empty(), "it never comes back");
    assert_eq!(h.server.entities(), 0, "nothing of it is left");
}
