//! Spirit stones in sockets (`docs/specs/server/world.md`, "Spirit
//! stones"): a stone put into an item, what it adds worn, one that breaks,
//! the stones taken out, the broken ones cleared away, what an upgrade
//! keeps, and every refusal. The content is made up.

mod support;

use std::collections::{BTreeMap, BTreeSet};

use m2_content::{Content, FREE_SOCKET, Sources, parse};
use m2_protocol::profile::openm2::{ChangeSockets, ClientMessage, ServerMessage, SocketOffer};
use m2_server_core::store::StoredItem;
use m2_server_core::{Config, ConnId, Event};
use proptest::prelude::*;
use support::{Harness, account_of};

/// The items.
const BLADE: u32 = 2401;
const BLADE_1: u32 = 2402;
const COAT: u32 = 2403;
const CAP: u32 = 2404;
const KNIFE: u32 = 2405;
const DARTS: u32 = 2406;
const KEEN: u32 = 2411;
const KEENER: u32 = 2412;
const WAR: u32 = 2413;
const HIDE: u32 = 2414;
const EVEN: u32 = 2415;
const PIECE: u32 = 2419;
const CHISEL: u32 = 2421;
const BRUSH: u32 = 2422;
const SURE: u32 = 2431;
/// Where the weapon is worn, and the points looked at.
const HAND: u16 = 94;
const STRENGTH: u8 = 12;
const MAX_HEALTH: u8 = 6;

const ITEMS: &str = r#"format = 1

[[item]]
vnum = 2401
name = "Pale Blade+0"
kind = 1
wear_flags = 16
applies = [{ kind = 5, value = 1 }]
socket_percent = 2
upgrade = 2402
upgrade_set = 1

[[item]]
vnum = 2402
name = "Pale Blade+1"
kind = 1
wear_flags = 16
socket_percent = 3

[[item]]
vnum = 2403
name = "Grey Coat"
kind = 2
wear_flags = 1
socket_percent = 1

[[item]]
vnum = 2404
name = "Felt Cap"
kind = 2
subtype = 1
wear_flags = 2
socket_percent = 3

[[item]]
vnum = 2405
name = "Plain Knife"
kind = 1
wear_flags = 16

[[item]]
vnum = 2406
name = "Darts"
kind = 1
flags = 4
wear_flags = 16
socket_percent = 3

[[item]]
vnum = 2411
name = "Keen Stone+0"
kind = 10
wear_flags = 16
applies = [{ kind = 5, value = 9 }]
values = [0, 0, 0, 0, 0, 1]

[[item]]
vnum = 2412
name = "Keen Stone+1"
kind = 10
wear_flags = 16
applies = [{ kind = 5, value = 12 }]
values = [0, 0, 0, 0, 0, 1]

[[item]]
vnum = 2413
name = "War Stone+0"
kind = 10
flags = 4
wear_flags = 16
applies = [{ kind = 1, value = 50 }]
values = [0, 0, 0, 0, 0, 2]

[[item]]
vnum = 2414
name = "Hide Stone+0"
kind = 10
wear_flags = 1
applies = [{ kind = 1, value = 100 }]
values = [0, 0, 0, 0, 0, 3]

[[item]]
vnum = 2415
name = "Even Stone"
kind = 10
wear_flags = 17
applies = [{ kind = 1, value = 1 }]

[[item]]
vnum = 2419
name = "Stone Shards"
kind = 10

[[item]]
vnum = 2421
name = "Chisel"
kind = 3
subtype = 14
flags = 4

[[item]]
vnum = 2422
name = "Brush"
kind = 3
subtype = 17
flags = 4

[[item]]
vnum = 2431
name = "Sure Scroll"
kind = 3
subtype = 2
flags = 4
"#;

/// The content, stones going in whole `chance` percent of the time;
/// without one, as the content that says nothing of it.
fn content(chance: Option<u8>) -> Content {
    let mut sources = Sources::new();
    let sockets = chance.map_or(String::new(), |chance| {
        format!("\n[sockets]\nchance = {chance}\n")
    });
    for (path, text) in [
        (
            "content.toml",
            "format = 1\nname = \"sockets\"\n".to_owned(),
        ),
        (
            "maps.toml",
            "format = 1\n\n[[map]]\nname = \"test_map\"\nbase = [4600, 9600]\nsize = [256, 256]\n"
                .to_owned(),
        ),
        ("items.toml", ITEMS.to_owned()),
        (
            "upgrades.toml",
            format!(
                "format = 1\n{sockets}\n[[scroll]]\nitem = 2431\nsure = true\n\n[[set]]\nset = 1\nchance = 1\n"
            ),
        ),
    ] {
        sources.insert(path, text).unwrap();
    }
    parse(&sources).unwrap()
}

/// A world with sockets, and alice, a game master, a warrior in it.
fn world(chance: Option<u8>) -> (Harness, ConnId) {
    let config = Config {
        game_masters: BTreeSet::from([account_of("alice")]),
        ..Config::default()
    };
    let mut h = Harness::with_content(config, content(chance));
    h.quiet_ticks = true;
    let game = h.join("alice");
    h.empire(game, 1);
    h.create(game, 0, "alice", 0);
    h.close(game);
    let game = enter(&mut h);
    (h, game)
}

fn enter(h: &mut Harness) -> ConnId {
    let game = h.join("alice");
    h.select(game, 0);
    h.enter(game);
    game
}

/// The info lines `conn` got since `h.sent` was last cleared.
fn lines(h: &Harness, conn: ConnId) -> Vec<String> {
    h.sent
        .iter()
        .filter_map(|(to, message)| match message {
            ServerMessage::Chat(chat) if *to == conn && chat.kind == 1 => Some(chat.text.clone()),
            _ => None,
        })
        .collect()
}

/// What lies at `slot` of `conn` with its sockets, from the last ItemSet
/// for it since `h.sent` was last cleared.
fn item_at(h: &Harness, conn: ConnId, slot: u16) -> Option<(u32, u8, [u32; 3])> {
    h.sent.iter().rev().find_map(|(to, message)| match message {
        ServerMessage::ItemSet(set) if *to == conn && set.slot == slot => {
            Some((set.vnum, set.count, set.sockets))
        }
        _ => None,
    })
}

/// Gives alice `count` of item `vnum` with `/item`, and says where it lies.
fn give(h: &mut Harness, conn: ConnId, vnum: u32, count: u8) -> u16 {
    h.say(conn, 0, &format!("/item {vnum} {count}"));
    h.sent
        .iter()
        .rev()
        .find_map(|(to, message)| match message {
            ServerMessage::ItemSet(set) if *to == conn && set.vnum == vnum => Some(set.slot),
            _ => None,
        })
        .expect("the item in the bag")
}

/// Puts the item at `slot` onto the one at `onto`: the offer, or the lines
/// that say why there is none.
fn ask(h: &mut Harness, conn: ConnId, slot: u16, onto: u16) -> Result<SocketOffer, Vec<String>> {
    h.sent.clear();
    h.use_item_on_item(conn, slot, onto);
    let offer = h.sent.iter().find_map(|(to, message)| match message {
        ServerMessage::SocketOffer(offer) if *to == conn => Some(offer.clone()),
        _ => None,
    });
    offer.ok_or_else(|| lines(h, conn))
}

/// Does what `offer` showed.
fn accept(h: &mut Harness, conn: ConnId, offer: &SocketOffer) {
    h.sent.clear();
    h.send(
        conn,
        ClientMessage::ChangeSockets(ChangeSockets {
            slot: offer.slot,
            used: offer.used,
            onto: offer.onto,
            vnum: offer.vnum,
        }),
    );
}

/// Asks and does it: the lines it said.
fn put(h: &mut Harness, conn: ConnId, slot: u16, onto: u16) -> Vec<String> {
    let offer = ask(h, conn, slot, onto).expect("an offer");
    accept(h, conn, &offer);
    lines(h, conn)
}

/// alice's items as stored, with their sockets.
fn stored(h: &Harness) -> Vec<StoredItem> {
    let (_, character) = h.store.characters.values().next().expect("alice");
    character.items.clone()
}

#[test]
fn a_stone_put_into_a_blade_adds_to_who_wears_it() {
    let (mut h, game) = world(Some(100));
    let before = (h.point(game, STRENGTH), h.point(game, MAX_HEALTH));
    let blade = give(&mut h, game, BLADE, 1);
    assert_eq!(
        item_at(&h, game, blade),
        Some((BLADE, 1, [FREE_SOCKET, FREE_SOCKET, 0])),
        "two free sockets, no third"
    );
    let keen = give(&mut h, game, KEEN, 1);
    let war = give(&mut h, game, WAR, 3);

    let offer = ask(&mut h, game, keen, blade).expect("an offer");
    assert_eq!(
        offer,
        SocketOffer {
            work: 0,
            slot: keen,
            used: KEEN,
            onto: blade,
            vnum: BLADE,
            sockets: [KEEN, FREE_SOCKET, 0],
            chance: 100,
        }
    );
    assert_eq!(item_at(&h, game, blade), None, "nothing is done yet");
    accept(&mut h, game, &offer);
    assert_eq!(lines(&h, game), ["Keen Stone+0 is in Pale Blade+0 now."]);
    assert_eq!(
        item_at(&h, game, blade),
        Some((BLADE, 1, [KEEN, FREE_SOCKET, 0]))
    );
    assert_eq!(item_at(&h, game, keen), Some((0, 0, [0; 3])), "used up");
    let told = h.events.iter().any(|event| {
        matches!(
            event,
            Event::SocketsChanged {
                item: BLADE,
                used: KEEN,
                worked: true,
                ..
            }
        )
    });
    assert!(told);
    // One of a stack goes in.
    put(&mut h, game, war, blade);
    assert_eq!(item_at(&h, game, war), Some((WAR, 2, [0; 3])));
    assert_eq!(item_at(&h, game, blade), Some((BLADE, 1, [KEEN, WAR, 0])));

    // Worn, the blade's own bonus counts and both stones'.
    h.use_item(game, blade);
    assert_eq!(h.point(game, STRENGTH), before.0 + 1 + 9);
    assert_eq!(h.point(game, MAX_HEALTH), before.1 + 50);
    h.use_item(game, HAND);
    assert_eq!(h.point(game, STRENGTH), before.0);
    assert_eq!(h.point(game, MAX_HEALTH), before.1);

    // It is saved, the free sockets as empty ones, and comes back.
    h.use_item(game, blade);
    h.close(game);
    let worn = stored(&h).into_iter().find(|item| item.slot == HAND);
    assert_eq!(worn.map(|item| item.sockets), Some([KEEN, WAR, 0]));
    h.sent.clear();
    let game = enter(&mut h);
    assert_eq!(item_at(&h, game, HAND), Some((BLADE, 1, [KEEN, WAR, 0])));
    assert_eq!(h.point(game, STRENGTH), before.0 + 10);
}

#[test]
fn a_stone_that_breaks_blocks_its_socket_until_it_is_cleared() {
    // The chance is 1 in 100: this world's first rolls fail.
    let (mut h, game) = world(Some(1));
    let strength = h.point(game, STRENGTH);
    let blade = give(&mut h, game, BLADE, 1);
    let keen = give(&mut h, game, KEEN, 1);
    let war = give(&mut h, game, WAR, 2);
    let brush = give(&mut h, game, BRUSH, 2);
    assert_eq!(
        ask(&mut h, game, brush, blade),
        Err(vec!["There is no broken stone in Pale Blade+0.".to_owned()])
    );
    assert_eq!(
        put(&mut h, game, keen, blade),
        ["Keen Stone+0 broke, and its piece blocks the socket."]
    );
    assert_eq!(
        item_at(&h, game, blade),
        Some((BLADE, 1, [PIECE, FREE_SOCKET, 0]))
    );
    put(&mut h, game, war, blade);
    assert_eq!(
        ask(&mut h, game, war, blade),
        Err(vec!["Pale Blade+0 has no free socket.".to_owned()])
    );
    // A broken stone adds nothing.
    h.use_item(game, blade);
    assert_eq!(h.point(game, STRENGTH), strength + 1, "the blade's own");
    h.use_item(game, HAND);

    let offer = ask(&mut h, game, brush, blade).expect("an offer");
    assert_eq!((offer.work, offer.chance), (2, 100));
    assert_eq!(offer.sockets, [FREE_SOCKET, FREE_SOCKET, 0]);
    accept(&mut h, game, &offer);
    assert_eq!(
        lines(&h, game),
        ["The broken stones in Pale Blade+0 are gone."]
    );
    assert_eq!(
        item_at(&h, game, blade),
        Some((BLADE, 1, [FREE_SOCKET, FREE_SOCKET, 0]))
    );
    assert_eq!(item_at(&h, game, brush), Some((BRUSH, 1, [0; 3])));
}

#[test]
fn stones_come_out_and_leave_broken_ones() {
    let (mut h, game) = world(Some(100));
    let blade = give(&mut h, game, BLADE, 1);
    let keen = give(&mut h, game, KEEN, 1);
    let war = give(&mut h, game, WAR, 1);
    let chisel = give(&mut h, game, CHISEL, 1);
    assert_eq!(
        ask(&mut h, game, chisel, blade),
        Err(vec![
            "There is no stone to take out of Pale Blade+0.".to_owned()
        ])
    );
    put(&mut h, game, keen, blade);
    put(&mut h, game, war, blade);
    let offer = ask(&mut h, game, chisel, blade).expect("an offer");
    assert_eq!((offer.work, offer.chance), (1, 100));
    assert_eq!(offer.sockets, [PIECE, PIECE, 0]);
    accept(&mut h, game, &offer);
    assert_eq!(
        lines(&h, game),
        ["The stones of Pale Blade+0 are in your bag."]
    );
    assert_eq!(
        item_at(&h, game, blade),
        Some((BLADE, 1, [PIECE, PIECE, 0]))
    );
    h.close(game);
    let mut left: Vec<u32> = stored(&h).iter().map(|item| item.vnum).collect();
    left.sort_unstable();
    assert_eq!(left, [BLADE, KEEN, WAR], "the chisel is used up");
}

#[test]
fn stones_with_no_room_in_the_bag_stay_in() {
    let (mut h, game) = world(Some(100));
    let blade = give(&mut h, game, BLADE, 1);
    for vnum in [KEEN, WAR] {
        let stone = give(&mut h, game, vnum, 1);
        put(&mut h, game, stone, blade);
    }
    let chisels = give(&mut h, game, CHISEL, 2);
    // One place left: too few for two stones.
    for _ in 0..87 {
        give(&mut h, game, KNIFE, 1);
    }
    let offer = ask(&mut h, game, chisels, blade).expect("an offer");
    accept(&mut h, game, &offer);
    assert_eq!(
        lines(&h, game),
        ["There is no room in your bag for the stones."]
    );
    assert_eq!(item_at(&h, game, blade), None, "nothing changed");
    assert_eq!(item_at(&h, game, chisels), None);
}

#[test]
fn an_upgrade_keeps_the_stones_and_drops_the_broken_ones() {
    let (mut h, game) = world(Some(100));
    let blade = give(&mut h, game, BLADE, 1);
    let keen = give(&mut h, game, KEEN, 1);
    let chisel = give(&mut h, game, CHISEL, 1);
    let sure = give(&mut h, game, SURE, 2);
    put(&mut h, game, keen, blade);
    put(&mut h, game, chisel, blade);
    let war = give(&mut h, game, WAR, 1);
    put(&mut h, game, war, blade);
    assert_eq!(item_at(&h, game, blade), Some((BLADE, 1, [PIECE, WAR, 0])));
    h.sent.clear();
    h.upgrade(game, None, Some(sure), blade, BLADE);
    assert_eq!(lines(&h, game), ["The upgrade worked: Pale Blade+1."]);
    assert_eq!(
        item_at(&h, game, blade),
        Some((BLADE_1, 1, [WAR, FREE_SOCKET, FREE_SOCKET])),
        "the stone moved up, and the third socket is the new blade's"
    );
}

#[test]
fn every_refusal_says_why() {
    let (mut h, game) = world(Some(100));
    let blade = give(&mut h, game, BLADE, 1);
    let coat = give(&mut h, game, COAT, 1);
    let cap = give(&mut h, game, CAP, 1);
    let knife = give(&mut h, game, KNIFE, 1);
    let darts = give(&mut h, game, DARTS, 5);
    let keen = give(&mut h, game, KEEN, 1);
    let keener = give(&mut h, game, KEENER, 1);
    let hide = give(&mut h, game, HIDE, 1);
    let even = give(&mut h, game, EVEN, 1);
    let piece = give(&mut h, game, PIECE, 1);
    let chisel = give(&mut h, game, CHISEL, 1);
    let brush = give(&mut h, game, BRUSH, 5);
    let mut why = |slot, onto| ask(&mut h, game, slot, onto).unwrap_err().join(" / ");
    assert_eq!(
        why(keen, cap),
        "Spirit stones go only into weapons and body armour."
    );
    assert_eq!(why(keen, coat), "Keen Stone+0 goes only into weapons.");
    assert_eq!(why(hide, blade), "Hide Stone+0 goes only into body armour.");
    assert_eq!(why(keen, knife), "Plain Knife has no sockets.");
    assert_eq!(why(keen, darts), "Darts has no sockets.", "they stack");
    let only = "Spirit stones go only into weapons and body armour.";
    assert_eq!(why(keen, brush), only, "a stack of them too");
    assert_eq!(
        why(chisel, cap),
        "There is no stone to take out of Felt Cap."
    );
    // A broken stone goes into nothing, and an item that is no stone does
    // nothing on another.
    assert_eq!(why(piece, blade), "");
    assert_eq!(why(knife, blade), "");

    // One of a sort in an item; a stone of no sort beside any.
    put(&mut h, game, keen, blade);
    assert_eq!(
        ask(&mut h, game, keener, blade),
        Err(vec![
            "Pale Blade+0 already holds a stone of that sort: Keen Stone+0.".to_owned()
        ])
    );
    assert_eq!(
        put(&mut h, game, even, blade),
        ["Even Stone is in Pale Blade+0 now."]
    );
    // A worn item comes off first.
    h.use_item(game, blade);
    assert_eq!(
        ask(&mut h, game, keener, HAND),
        Err(vec!["Take the item off first.".to_owned()])
    );

    // Used on its own, each says where it goes.
    h.sent.clear();
    for slot in [keener, hide, chisel, brush, piece] {
        h.use_item(game, slot);
    }
    assert_eq!(
        lines(&h, game),
        [
            "Put the stone onto a weapon in your bag.",
            "Put the stone onto a body armour in your bag.",
            "Put it onto the item whose stones you want to take out.",
            "Put it onto the item whose broken stones you want to clear.",
        ]
    );
}

#[test]
fn a_change_is_checked_again_when_it_is_asked_for() {
    let (mut h, game) = world(None);
    let blade = give(&mut h, game, BLADE, 1);
    let keen = give(&mut h, game, KEEN, 1);
    let war = give(&mut h, game, WAR, 1);
    let offer = ask(&mut h, game, keen, blade).expect("an offer");
    assert_eq!(offer.chance, 30, "the content says nothing of it");
    // Ignored: another item than the offer showed at either place, one item
    // onto itself, or places off the bag.
    let off = [
        SocketOffer {
            slot: war,
            ..offer.clone()
        },
        SocketOffer {
            onto: war,
            ..offer.clone()
        },
        SocketOffer {
            used: WAR,
            ..offer.clone()
        },
        SocketOffer {
            vnum: BLADE_1,
            ..offer.clone()
        },
        SocketOffer {
            onto: keen,
            vnum: KEEN,
            ..offer.clone()
        },
        SocketOffer {
            slot: 200,
            ..offer.clone()
        },
    ];
    for changed in &off {
        accept(&mut h, game, changed);
        assert!(h.sent.is_empty(), "{changed:?}: {:?}", h.sent);
    }
    // Worn since: a line.
    h.use_item(game, blade);
    accept(
        &mut h,
        game,
        &SocketOffer {
            onto: HAND,
            ..offer.clone()
        },
    );
    assert_eq!(lines(&h, game), ["Take the item off first."]);
    // Outside the game it closes the connection.
    let select = h.join("bob");
    accept(&mut h, select, &offer);
    assert!(h.client(select).closed);
}

/// One thing a client may do with the items of a full bag's first places.
#[derive(Debug, Clone)]
enum Act {
    /// Put the item at one place onto another's, and take the offer.
    Put(u16, u16),
    Use(u16),
    Move(u16, u16),
    /// Upgrade what lies there with the scroll.
    Upgrade(u16),
}

fn act() -> impl Strategy<Value = Act> {
    let place = || prop_oneof![9 => 0..12u16, 1 => Just(HAND), 1 => Just(HAND - 4)];
    prop_oneof![
        6 => (place(), place()).prop_map(|(slot, onto)| Act::Put(slot, onto)),
        1 => place().prop_map(Act::Use),
        1 => (place(), place()).prop_map(|(from, to)| Act::Move(from, to)),
        1 => place().prop_map(Act::Upgrade),
    ]
}

/// The items `conn` holds, by place, from every ItemSet it got.
fn held(h: &Harness, conn: ConnId) -> BTreeMap<u16, (u32, u8, [u32; 3])> {
    let mut held = BTreeMap::new();
    for (to, message) in &h.sent {
        if let ServerMessage::ItemSet(set) = message
            && *to == conn
        {
            held.insert(set.slot, (set.vnum, set.count, set.sockets));
        }
    }
    held.retain(|_, (vnum, ..)| *vnum != 0);
    held
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(96))]

    /// Whatever is put onto what: no stone comes from nowhere, stones are
    /// only in the sockets an item has, and what is saved is what the
    /// player saw.
    #[test]
    fn no_stone_comes_from_nowhere(acts in proptest::collection::vec(act(), 1..60)) {
        let (mut h, game) = world(Some(60));
        for (vnum, count) in [
            (BLADE, 1), (BLADE, 1), (COAT, 1), (KEEN, 1), (KEENER, 1), (HIDE, 1),
            (WAR, 5), (EVEN, 1), (CHISEL, 5), (BRUSH, 5), (SURE, 2), (PIECE, 1),
        ] {
            give(&mut h, game, vnum, count);
        }
        let content = content(Some(60));
        let whole = |h: &Harness| {
            let mut stones = BTreeMap::new();
            for (vnum, count, sockets) in held(h, game).into_values() {
                let item = content.item(vnum).unwrap();
                let has = usize::from(item.stone_sockets());
                for (n, there) in sockets.into_iter().enumerate() {
                    let stone = content.item(there).is_some_and(|item| item.is_spirit_stone());
                    let fits = if n < has { stone || there == FREE_SOCKET } else { there == 0 };
                    assert!(fits, "{there} in socket {n} of {vnum}");
                    if stone && there != PIECE {
                        *stones.entry(there).or_insert(0) += 1;
                    }
                }
                if item.is_spirit_stone() {
                    *stones.entry(vnum).or_insert(0) += u32::from(count);
                }
            }
            stones
        };
        let mut before = whole(&h);
        for act in acts {
            match act {
                Act::Put(slot, onto) => {
                    let seen = h.sent.len();
                    h.use_item_on_item(game, slot, onto);
                    let offer = h.sent[seen..].iter().find_map(|(_, message)| match message {
                        ServerMessage::SocketOffer(offer) => Some(offer.clone()),
                        _ => None,
                    });
                    if let Some(offer) = offer {
                        h.send(game, ClientMessage::ChangeSockets(ChangeSockets {
                            slot: offer.slot,
                            used: offer.used,
                            onto: offer.onto,
                            vnum: offer.vnum,
                        }));
                    }
                }
                Act::Use(slot) => h.use_item(game, slot),
                Act::Move(from, to) => h.move_item(game, from, to),
                Act::Upgrade(slot) => {
                    let scroll = held(&h, game)
                        .into_iter()
                        .find_map(|(place, (vnum, ..))| (vnum == SURE).then_some(place));
                    h.upgrade(game, None, scroll, slot, BLADE);
                }
            }
            let after = whole(&h);
            for (stone, count) in &after {
                prop_assert!(before.get(stone) >= Some(count), "{stone}: {before:?} {after:?}");
            }
            before = after;
        }
        let seen: Vec<(u16, u32, u8)> = held(&h, game)
            .into_iter()
            .map(|(slot, (vnum, count, _))| (slot, vnum, count))
            .collect();
        let sockets: Vec<[u32; 3]> = held(&h, game)
            .into_values()
            .map(|(.., sockets)| sockets.map(|n| if n == FREE_SOCKET { 0 } else { n }))
            .collect();
        h.close(game);
        let kept = stored(&h);
        let saved: Vec<(u16, u32, u8)> = kept.iter().map(|i| (i.slot, i.vnum, i.count)).collect();
        prop_assert_eq!(seen, saved);
        prop_assert_eq!(sockets, kept.iter().map(|i| i.sockets).collect::<Vec<_>>());
    }
}
