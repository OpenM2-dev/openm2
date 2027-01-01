//! Storerooms (`docs/specs/server/storerooms.md`): opening one at a keeper,
//! what goes in and comes out and what doesn't, one for all characters of an
//! account, and what closes it. Random sessions with saves that land late,
//! out of order or not at all never make or lose an item. The content is
//! made up, by Shinsoo's start.

mod support;

use std::collections::BTreeMap;

use m2_content::{Content, Rolled, RolledBonus, Sources, WalkMap, parse};
use m2_protocol::profile::openm2::{
    AcceptTrade, AnswerTrade, AskToTrade, Cast, ClientMessage, CloseStoreroom, CloseTrade,
    ItemBonus, LeaveGame, OfferItem, ServerMessage,
};
use m2_server_core::{Character, Config, ConnId, Event, StoreRequest, StoredItem};
use proptest::prelude::*;
use support::Harness;

/// Shinsoo's start.
const START: (i32, i32) = (475_000, 966_100);
/// The vids, in the order they are placed.
const KEEPER: u32 = 1;
const SELLER: u32 = 2;
const GOLD: u8 = 11;
/// The windows, and the first place of what is worn.
const BAG: u8 = 1;
const ROOM: u8 = 3;
const WORN: u16 = 90;
/// Items: a blade three places tall, a pebble that stacks to 200, and one
/// that may not be kept.
const BLADE: u32 = 3001;
const DROP: u32 = 3004;
const PEBBLE: u32 = 3005;
const SHAFT: u32 = 3006;
const TOKEN: u32 = 3008;

const MONSTERS: &str = r#"format = 1

[[monster]]
vnum = 1001
name = "Grey Hopper"
kind = "monster"
level = 50
hp = 100000
damage = [5000, 5000]
attack_range = 3
aggressive = true
aggressive_sight = 4

[[monster]]
vnum = 1002
name = "Seller Ilsa"
kind = "npc"
moves = false

[[monster]]
vnum = 1003
name = "Keeper Oda"
kind = "npc"
moves = false
"#;

const ITEMS: &str = r#"format = 1

[[item]]
vnum = 3001
name = "Iron Blade"
kind = 1
size = 3
wear_flags = 16
values = [0, 0, 0, 10, 12, 1]

[[item]]
vnum = 3004
name = "Red Drop"
kind = 3
flags = 4
buy_price = 5
sell_price = 2
values = [100, 0, 0, 0, 0, 0]

[[item]]
vnum = 3005
name = "Pebble"
flags = 4
sell_price = 1

[[item]]
vnum = 3006
name = "Pine Shaft"
kind = 1
subtype = 6
flags = 4
wear_flags = 512

[[item]]
vnum = 3008
name = "Guest Token"
anti_flags = 131072
"#;

const SHOPS: &str = "format = 1\n\n[[good]]\nnpc = 1002\nitem = 3004\ncount = 10\nprice = 40\n";

const FIELD: &str = "format = 1\n\n[[npc]]\nmap = \"test_map\"\nat = [152, 61]\nmonster = 1003\n\n[[npc]]\nmap = \"test_map\"\nat = [153, 61]\nmonster = 1002\n";

fn content(pages: u8, spawns: &str) -> Content {
    let mut sources = Sources::new();
    let storeroom =
        format!("format = 1\n\n[storeroom]\npages = {pages}\n\n[[keeper]]\nnpc = 1003\n");
    for (path, text) in [
        ("content.toml", "format = 1\nname = \"storerooms\"\n"),
        (
            "maps.toml",
            "format = 1\n\n[[map]]\nname = \"test_map\"\nbase = [4600, 9600]\nsize = [256, 256]\n",
        ),
        ("monsters.toml", MONSTERS),
        ("items.toml", ITEMS),
        ("shops.toml", SHOPS),
        ("storeroom.toml", storeroom.as_str()),
        ("spawns/field.toml", spawns),
    ] {
        sources.insert(path, text).unwrap();
    }
    parse(&sources).unwrap()
}

fn harness(pages: u8) -> Harness {
    let mut h = Harness::with_content(Config::default(), content(pages, FIELD));
    h.quiet_ticks = true;
    h
}

fn item(slot: u16, vnum: u32, count: u8) -> StoredItem {
    StoredItem {
        slot,
        vnum,
        count,
        sockets: [0; 3],
        bonuses: Default::default(),
    }
}

/// `subject`'s new character `name` in `slot` with `items`, in the list.
fn character(h: &mut Harness, subject: &str, slot: u8, name: &str, items: &[StoredItem]) {
    let game = h.join(subject);
    h.empire(game, 1);
    h.create(game, slot, name, 0);
    h.close(game);
    let character = stored_mut(h, name);
    character.items = items.to_vec();
    character.gold = 1_000;
}

fn stored_mut<'a>(h: &'a mut Harness, name: &str) -> &'a mut Character {
    let mut all = h.store.characters.values_mut();
    let (_, character) = all.find(|(_, c)| c.name == name).unwrap();
    character
}

/// Ann, who has `items`, in the game.
fn ann(h: &mut Harness, items: &[StoredItem]) -> ConnId {
    character(h, "ann", 0, "Ann", items);
    let game = h.join("ann");
    h.select(game, 0);
    h.enter(game);
    game
}

type Places = Vec<(u16, u32, u8)>;

fn places(items: &[StoredItem]) -> Places {
    items.iter().map(|i| (i.slot, i.vnum, i.count)).collect()
}

/// What storage holds of `name`'s bag.
fn stored(h: &Harness, name: &str) -> Places {
    let mut all = h.store.characters.values();
    let (_, character) = all.find(|(_, c)| c.name == name).unwrap();
    places(&character.items)
}

/// What storage holds of the storeroom of the account of `name`.
fn stored_room(h: &Harness, name: &str) -> Places {
    let mut all = h.store.characters.values();
    let (account, _) = all.find(|(_, c)| c.name == name).unwrap();
    h.store
        .storerooms
        .get(account)
        .map_or_else(Vec::new, |items| places(items))
}

/// What `conn` was told lies in `window`, by place.
fn told(h: &Harness, conn: ConnId, window: u8) -> Places {
    let mut all = BTreeMap::new();
    for (_, message) in h.sent.iter().filter(|(to, _)| *to == conn) {
        match message {
            ServerMessage::Phase(p) if p.phase < 3 => all.clear(),
            ServerMessage::StoreroomOpened(_) if window == ROOM => all.clear(),
            ServerMessage::ItemSet(i) if i.window == window && i.vnum == 0 => {
                all.remove(&i.slot);
            }
            ServerMessage::ItemSet(i) if i.window == window => {
                all.insert(i.slot, (i.vnum, i.count));
            }
            _ => {}
        }
    }
    let all = all.into_iter();
    all.map(|(slot, (vnum, count))| (slot, vnum, count))
        .collect()
}

/// The pages `conn`'s storeroom has, while it was told that it is open.
fn open(h: &Harness, conn: ConnId) -> Option<u8> {
    let last = h.sent.iter().rev().find_map(|(to, message)| match message {
        ServerMessage::StoreroomOpened(opened) if *to == conn => Some(Some(opened.pages)),
        ServerMessage::StoreroomClosed(_) if *to == conn => Some(None),
        ServerMessage::Phase(p) if *to == conn && p.phase < 3 => Some(None),
        _ => None,
    });
    last.flatten()
}

fn close(h: &mut Harness, conn: ConnId) {
    h.send(conn, ClientMessage::CloseStoreroom(CloseStoreroom));
}

fn last_line(h: &Harness, conn: ConnId) -> Option<&str> {
    h.sent.iter().rev().find_map(|(to, message)| match message {
        ServerMessage::Chat(chat) if *to == conn => Some(chat.text.as_str()),
        _ => None,
    })
}

/// How many of the saves under way that are held there are.
fn saves(h: &Harness) -> usize {
    let save = |what: &StoreRequest| {
        matches!(
            what,
            StoreRequest::SaveCharacter { .. } | StoreRequest::SaveTogether { .. }
        )
    };
    h.held.iter().filter(|(_, what)| save(what)).count()
}

#[test]
fn an_item_keeps_its_bonuses_in_it() {
    let mut h = harness(3);
    let keen = Rolled::of([RolledBonus { kind: 15, value: 7 }]);
    let blade = StoredItem {
        bonuses: keen,
        ..item(0, BLADE, 1)
    };
    let ann = ann(&mut h, &[blade]);
    let told = |h: &Harness, window: u8| {
        h.sent.iter().rev().find_map(|(_, message)| match message {
            ServerMessage::ItemSet(set) if set.window == window && set.vnum == BLADE => {
                Some(set.bonuses.clone())
            }
            _ => None,
        })
    };
    let bonus = Some(vec![ItemBonus { kind: 15, value: 7 }]);
    assert_eq!(told(&h, BAG), bonus);
    h.talk(ann, KEEPER);
    h.move_between(ann, (BAG, 0), (ROOM, 9), 1);
    assert_eq!(told(&h, ROOM), bonus);
    close(&mut h, ann);
    let room: Vec<Rolled> = h
        .store
        .storerooms
        .values()
        .flatten()
        .map(|item| item.bonuses)
        .collect();
    assert_eq!(room, [keen]);
    h.talk(ann, KEEPER);
    h.sent.clear();
    h.move_between(ann, (ROOM, 9), (BAG, 3), 1);
    assert_eq!(told(&h, BAG), bonus);
}

#[test]
fn an_item_goes_in_and_comes_out_in_one_write_with_the_bag() {
    let mut h = harness(3);
    let ann = ann(&mut h, &[item(0, BLADE, 1), item(1, PEBBLE, 50)]);
    h.talk(ann, KEEPER);
    assert_eq!(open(&h, ann), Some(3));
    assert_eq!(told(&h, ann, ROOM), []);

    h.move_between(ann, (BAG, 0), (ROOM, 134 - 10), 1);
    let effects = h.send(
        ann,
        ClientMessage::MoveItem(m2_protocol::profile::openm2::MoveItem {
            from_window: BAG,
            from_slot: 1,
            to_window: ROOM,
            to_slot: 0,
            count: 20,
        }),
    );
    let character = h.store.characters.values().next().unwrap().1.id;
    let noted = effects.iter().find_map(|effect| match effect {
        m2_server_core::Effect::Event(event) => Some(event.clone()),
        _ => None,
    });
    let kept = Event::StoreroomUsed {
        conn: ann,
        character,
        item: PEBBLE,
        count: 20,
        kept: true,
    };
    assert_eq!(noted, Some(kept));
    assert_eq!(told(&h, ann, BAG), [(1, PEBBLE, 30)]);
    assert_eq!(told(&h, ann, ROOM), [(0, PEBBLE, 20), (124, BLADE, 1)]);
    // Within the storeroom: some of a stack, onto another page, and back
    // onto the rest of it.
    h.move_between(ann, (ROOM, 0), (ROOM, 50), 5);
    assert_eq!(
        told(&h, ann, ROOM),
        [(0, PEBBLE, 15), (50, PEBBLE, 5), (124, BLADE, 1)]
    );
    h.move_between(ann, (ROOM, 50), (ROOM, 0), 0);
    // Out again, onto the stack in the bag and to a place of its own.
    h.move_between(ann, (ROOM, 0), (BAG, 1), 12);
    h.move_between(ann, (ROOM, 124), (BAG, 45), 1);
    assert_eq!(told(&h, ann, BAG), [(1, PEBBLE, 42), (45, BLADE, 1)]);
    assert_eq!(told(&h, ann, ROOM), [(0, PEBBLE, 8)]);

    // Nothing is stored yet, nor lost: closing it stores both at once.
    assert_eq!(stored(&h, "Ann"), [(0, BLADE, 1), (1, PEBBLE, 50)]);
    assert_eq!(stored_room(&h, "Ann"), []);
    close(&mut h, ann);
    assert_eq!(stored(&h, "Ann"), [(1, PEBBLE, 42), (45, BLADE, 1)]);
    assert_eq!(stored_room(&h, "Ann"), [(0, PEBBLE, 8)]);
    // It is closed: nothing goes in or comes out.
    h.move_between(ann, (ROOM, 0), (BAG, 0), 0);
    h.move_between(ann, (BAG, 1), (ROOM, 5), 0);
    assert_eq!(told(&h, ann, BAG), [(1, PEBBLE, 42), (45, BLADE, 1)]);
    // Opened and closed with nothing done, nothing is saved.
    h.hold_saves = true;
    h.talk(ann, KEEPER);
    assert_eq!(told(&h, ann, ROOM), [(0, PEBBLE, 8)]);
    close(&mut h, ann);
    assert_eq!(saves(&h), 0);
}

#[test]
fn what_stays_out() {
    let mut h = harness(1);
    let ann = ann(
        &mut h,
        &[
            item(0, TOKEN, 1),
            item(1, BLADE, 1),
            item(2, PEBBLE, 10),
            item(3, DROP, 5),
            item(4, SHAFT, 20),
            item(WORN + 4, BLADE, 1),
            item(WORN + 9, SHAFT, 30),
        ],
    );
    h.talk(ann, KEEPER);
    assert_eq!(open(&h, ann), Some(1));
    let before = told(&h, ann, BAG);
    // One that may not be kept, and one that is worn: a line says so.
    h.move_between(ann, (BAG, 0), (ROOM, 0), 0);
    assert_eq!(
        last_line(&h, ann),
        Some("You cannot keep that in the storeroom.")
    );
    h.move_between(ann, (BAG, WORN + 4), (ROOM, 0), 0);
    assert_eq!(last_line(&h, ann), Some("Take it off first."));
    // Off the pages, too low for a tall one, or of a window there isn't.
    for (from, to) in [
        ((BAG, 1), (ROOM, 45)),
        ((BAG, 1), (ROOM, 35)),
        ((BAG, 2), (ROOM, 134)),
        ((BAG, 2), (ROOM, 135)),
        ((BAG, 2), (2, 0)),
        ((BAG, 60), (ROOM, 0)),
        ((ROOM, 0), (BAG, 60)),
        ((ROOM, 0), (ROOM, 0)),
    ] {
        h.move_between(ann, from, to, 0);
    }
    assert_eq!(told(&h, ann, BAG), before);
    assert_eq!(told(&h, ann, ROOM), []);
    // Onto the places another covers, or onto another item.
    h.move_between(ann, (BAG, 1), (ROOM, 0), 0);
    let blade = [(0, BLADE, 1)];
    for to in [0, 5, 10] {
        h.move_between(ann, (BAG, 2), (ROOM, to), 0);
        h.move_between(ann, (BAG, 3), (ROOM, to), 2);
    }
    assert_eq!(told(&h, ann, ROOM), blade);
    // Nothing comes out onto what lies in the bag, or straight onto the
    // body.
    h.move_between(ann, (ROOM, 0), (BAG, 2), 0);
    h.move_between(ann, (ROOM, 0), (BAG, WORN), 0);
    h.move_between(ann, (ROOM, 0), (BAG, 85), 0);
    assert_eq!(told(&h, ann, ROOM), blade);
    // Nor onto the same item worn there, though the stack has room.
    h.move_between(ann, (BAG, 4), (ROOM, 40), 5);
    let shafts = |h: &Harness| -> Vec<_> {
        let all = told(h, ann, BAG).into_iter().chain(told(h, ann, ROOM));
        all.filter(|(_, vnum, _)| *vnum == SHAFT).collect()
    };
    let apart = [(4, SHAFT, 15), (WORN + 9, SHAFT, 30), (40, SHAFT, 5)];
    assert_eq!(shafts(&h), apart);
    h.move_between(ann, (ROOM, 40), (BAG, WORN + 9), 0);
    assert_eq!(shafts(&h), apart);
    h.move_between(ann, (ROOM, 40), (BAG, 4), 0);
    assert_eq!(shafts(&h), [(4, SHAFT, 20), (WORN + 9, SHAFT, 30)]);
    // One place down, though it covers that place itself.
    h.move_between(ann, (ROOM, 0), (ROOM, 5), 0);
    assert_eq!(told(&h, ann, ROOM), [(5, BLADE, 1)]);
}

#[test]
fn a_full_stack_takes_no_more_and_a_nearly_full_one_what_fits() {
    let mut h = harness(3);
    let ann = ann(&mut h, &[item(0, PEBBLE, 195), item(1, PEBBLE, 9)]);
    h.talk(ann, KEEPER);
    h.move_between(ann, (BAG, 0), (ROOM, 7), 0);
    h.move_between(ann, (BAG, 1), (ROOM, 7), 0);
    assert_eq!(told(&h, ann, ROOM), [(7, PEBBLE, 200)]);
    assert_eq!(told(&h, ann, BAG), [(1, PEBBLE, 4)]);
    h.move_between(ann, (BAG, 1), (ROOM, 7), 0);
    assert_eq!(told(&h, ann, BAG), [(1, PEBBLE, 4)]);
    // More than there are is all of them.
    h.move_between(ann, (BAG, 1), (ROOM, 8), 77);
    assert_eq!(told(&h, ann, ROOM), [(7, PEBBLE, 200), (8, PEBBLE, 4)]);
}

#[test]
fn all_characters_of_an_account_share_it_and_nobody_elses() {
    let mut h = harness(3);
    character(&mut h, "bob", 0, "Bob", &[]);
    let ann = ann(&mut h, &[item(0, PEBBLE, 9)]);
    h.talk(ann, KEEPER);
    h.move_between(ann, (BAG, 0), (ROOM, 3), 0);
    // To the list with it open: that saves too. A character made there has
    // the same storeroom from the start.
    h.send(ann, ClientMessage::LeaveGame(LeaveGame));
    h.create(ann, 1, "Amy", 0);
    h.select(ann, 1);
    h.enter(ann);
    assert_eq!(open(&h, ann), None);
    h.talk(ann, KEEPER);
    assert_eq!(told(&h, ann, ROOM), [(3, PEBBLE, 9)]);
    h.move_between(ann, (ROOM, 3), (BAG, 0), 4);
    close(&mut h, ann);
    assert_eq!(stored_room(&h, "Ann"), [(3, PEBBLE, 5)]);
    assert_eq!(stored(&h, "Amy"), [(0, PEBBLE, 4)]);
    assert_eq!(stored(&h, "Ann"), []);

    let bob = h.join("bob");
    h.select(bob, 0);
    h.enter(bob);
    h.talk(bob, KEEPER);
    assert_eq!(told(&h, bob, ROOM), []);
    assert_eq!(stored_room(&h, "Bob"), []);
}

#[test]
fn a_new_character_never_empties_the_storeroom() {
    let mut h = harness(3);
    character(&mut h, "ann", 0, "Ann", &[]);
    h.store.storerooms.insert(1, vec![item(3, PEBBLE, 9)]);
    // Made and played in one go, without the list being loaded again.
    let ann = h.join("ann");
    h.create(ann, 1, "Amy", 0);
    h.select(ann, 1);
    h.enter(ann);
    h.close(ann);
    assert_eq!(stored_room(&h, "Ann"), [(3, PEBBLE, 9)]);
    let ann = h.join("ann");
    h.create(ann, 2, "Ada", 0);
    h.select(ann, 2);
    h.enter(ann);
    h.talk(ann, KEEPER);
    h.move_between(ann, (ROOM, 3), (ROOM, 4), 0);
    h.close(ann);
    assert_eq!(stored_room(&h, "Ann"), [(4, PEBBLE, 9)]);
}

#[test]
fn what_lies_on_pages_the_operator_took_away_still_comes_out() {
    let mut h = harness(1);
    character(&mut h, "ann", 0, "Ann", &[item(0, PEBBLE, 9)]);
    h.store
        .storerooms
        .insert(1, vec![item(0, PEBBLE, 1), item(50, DROP, 9)]);
    let ann = h.join("ann");
    h.select(ann, 0);
    h.enter(ann);
    h.talk(ann, KEEPER);
    assert_eq!(open(&h, ann), Some(2));
    let takes = |h: &Harness| {
        let opened = h.sent.iter().rev().find_map(|(_, message)| match message {
            ServerMessage::StoreroomOpened(opened) => Some(opened.takes),
            _ => None,
        });
        opened.unwrap()
    };
    assert_eq!(takes(&h), 1);
    // Nothing more goes there, not even onto what lies there.
    h.move_between(ann, (BAG, 0), (ROOM, 51), 0);
    h.move_between(ann, (ROOM, 0), (ROOM, 51), 0);
    h.move_between(ann, (ROOM, 50), (ROOM, 51), 0);
    assert_eq!(told(&h, ann, ROOM), [(0, PEBBLE, 1), (50, DROP, 9)]);
    h.move_between(ann, (ROOM, 50), (BAG, 1), 4);
    h.move_between(ann, (ROOM, 50), (ROOM, 1), 0);
    assert_eq!(told(&h, ann, ROOM), [(0, PEBBLE, 1), (1, DROP, 5)]);
    h.talk(ann, KEEPER);
    assert_eq!(open(&h, ann), Some(1));
}

#[test]
fn what_closes_it() {
    // The player does: told once, and nothing when none is open.
    let mut h = harness(3);
    let closes = ann(&mut h, &[]);
    let told_closed = |h: &Harness| {
        let closed = |(_, message): &&(ConnId, ServerMessage)| {
            matches!(message, ServerMessage::StoreroomClosed(_))
        };
        h.sent.iter().filter(closed).count()
    };
    close(&mut h, closes);
    assert_eq!(told_closed(&h), 0);
    h.talk(closes, KEEPER);
    close(&mut h, closes);
    assert_eq!((open(&h, closes), told_closed(&h)), (None, 1));
    close(&mut h, closes);
    assert_eq!(told_closed(&h), 1);

    // Too far from the keeper.
    let mut h = harness(3);
    let far = ann(&mut h, &[item(0, PEBBLE, 9)]);
    h.talk(far, KEEPER);
    h.move_between(far, (BAG, 0), (ROOM, 0), 4);
    h.go(far, START, (START.0 + 1_600, START.1));
    h.move_between(far, (BAG, 0), (ROOM, 0), 0);
    assert_eq!(open(&h, far), None);
    assert_eq!(told(&h, far, BAG), [(0, PEBBLE, 5)]);
    // It was saved as it closed.
    assert_eq!(stored_room(&h, "Ann"), [(0, PEBBLE, 4)]);

    // Another NPC's shop, in place of it, and the storeroom in place of a
    // shop.
    let mut h = harness(3);
    let busy = ann(&mut h, &[item(0, PEBBLE, 9)]);
    h.talk(busy, KEEPER);
    h.talk(busy, SELLER);
    assert_eq!(open(&h, busy), None);
    h.move_between(busy, (BAG, 0), (ROOM, 0), 0);
    assert_eq!(told(&h, busy, BAG), [(0, PEBBLE, 9)]);
    h.buy(busy, 0);
    assert_eq!(h.point(busy, GOLD), 960);
    h.talk(busy, KEEPER);
    h.buy(busy, 0);
    h.sell(busy, 0, 1);
    assert_eq!(h.point(busy, GOLD), 960);
    // A cast isn't one: this one has no pole. Nor is a second talk.
    h.talk(busy, KEEPER);
    assert_eq!(open(&h, busy), Some(3));

    // Death. Monsters are placed first: a hopper, then the keeper.
    let (hopper_vid, keeper) = (1, 2);
    let hopper = "\n[[group]]\nmap = \"test_map\"\nat = [150, 64]\nmonster = 1001\n";
    let spawns = format!("{FIELD}{hopper}");
    let mut h = Harness::with_content(Config::default(), content(3, &spawns));
    h.quiet_ticks = true;
    let dead = ann(&mut h, &[item(0, PEBBLE, 9)]);
    h.talk(dead, keeper);
    assert_eq!(open(&h, dead), Some(3));
    for _ in 0..200 {
        if open(&h, dead).is_none() {
            break;
        }
        h.attack(dead, hopper_vid);
        h.wait(200);
        h.tick();
    }
    assert_eq!(open(&h, dead), None);
    h.move_between(dead, (BAG, 0), (ROOM, 0), 0);
    h.talk(dead, keeper);
    assert_eq!(open(&h, dead), None);
    assert_eq!(told(&h, dead, BAG), [(0, PEBBLE, 9)]);
}

/// The world of [`FIELD`] with more to do in it: a teacher, a stable with a
/// mount to train, a pond north of the start and a warp to another map
/// between them.
fn busy_harness() -> Harness {
    let more_monsters = r#"
[[monster]]
vnum = 1004
name = "Teacher Oren"
kind = "npc"
moves = false

[[monster]]
vnum = 1005
name = "Groom Tavi"
kind = "npc"
moves = false

[[monster]]
vnum = 1201
name = "Dun Pony"
kind = "npc"
run_speed = 8.0

[[monster]]
vnum = 10001
name = "Away_Gate 5100 9700"
kind = "warp"
to = [5100, 9700]
"#;
    let more_items = r#"
[[item]]
vnum = 2001
name = "Bell Cord"
kind = 18

[[item]]
vnum = 2401
name = "Reed Pole+1"
kind = 13
size = 3
wear_flags = 16
values = [10, 1, 2, 100, 2401, 0]

[[item]]
vnum = 2411
name = "Dough"
kind = 3
subtype = 6
flags = 4
values = [10, 0, 0, 0, 0, 0]

[[item]]
vnum = 2421
name = "Pond Carp"
kind = 12
"#;
    let more_spawns = r#"
[[npc]]
map = "test_map"
at = [151, 62]
monster = 1004

[[npc]]
map = "test_map"
at = [149, 62]
monster = 1005

[[group]]
map = "test_map"
at = [150, 56]
monster = 10001
"#;
    let mut water = WalkMap::open(256, 256).unwrap();
    for x in 140..=160 {
        for y in 50..=55 {
            water.set_blocked(x, y, true);
        }
    }
    let mut sources = Sources::new();
    for (path, text) in [
        ("content.toml", "format = 1\nname = \"busy\"\n"),
        (
            "maps.toml",
            "format = 1\n\n[[map]]\nname = \"test_map\"\nbase = [4600, 9600]\nsize = [256, 256]\nwater = \"walk/pond.png\"\n\n[[map]]\nname = \"away\"\nbase = [5000, 9600]\nsize = [256, 256]\n",
        ),
        ("monsters.toml", &format!("{MONSTERS}{more_monsters}")),
        ("items.toml", &format!("{ITEMS}{more_items}")),
        (
            "teachers.toml",
            "format = 1\n\n[[teacher]]\nnpc = 1004\njob = \"warrior\"\ngroup = 1\n",
        ),
        (
            "mounts.toml",
            "format = 1\n\n[mount]\nsummon = 2001\n\n[[grade]]\ngrade = 1\nlook = 1201\n\n[[level]]\nlevel = 1\ngrade = 1\nmove_speed = 180\nstamina = 30\n\n[[stable]]\nnpc = 1005\n",
        ),
        (
            "fishing.toml",
            "format = 1\n\n[[timing]]\nname = \"always\"\npoints = [[0.0, 100.0]]\n\n[[fish]]\nitem = 2421\ndifficulty = 1\ntiming = \"always\"\n\n[[water]]\nmaps = [\"test_map\"]\ncatch = [{ item = 2421, weight = 1 }]\n",
        ),
        ("storeroom.toml", "format = 1\n\n[[keeper]]\nnpc = 1003\n"),
        ("spawns/field.toml", &format!("{FIELD}{more_spawns}")),
    ] {
        sources.insert(path, text).unwrap();
    }
    sources
        .insert_walk("walk/pond.png", water.to_png(None).unwrap())
        .unwrap();
    let mut h = Harness::with_content(Config::default(), parse(&sources).unwrap());
    h.quiet_ticks = true;
    h
}

/// The vids of [`busy_harness`]: the warp comes first, then the NPCs.
const BUSY_KEEPER: u32 = 2;
const TEACHER: u32 = 4;
const STABLE: u32 = 5;

#[test]
fn a_teacher_a_stable_and_a_cast_close_it() {
    let mut h = busy_harness();
    let pole = StoredItem {
        sockets: [0, 0, 2411],
        ..item(WORN + 4, 2401, 1)
    };
    let ann = ann(&mut h, &[item(0, PEBBLE, 9), pole]);
    for vid in [TEACHER, STABLE] {
        h.talk(ann, BUSY_KEEPER);
        assert_eq!(open(&h, ann), Some(3));
        h.talk(ann, vid);
        assert_eq!(open(&h, ann), None);
        let answered = h.sent.iter().rev().any(|(to, message)| match message {
            ServerMessage::TeacherOpened(opened) => *to == ann && opened.vid == vid,
            ServerMessage::StableOpened(opened) => *to == ann && opened.vid == vid,
            _ => false,
        });
        assert!(answered, "{vid} opened something else");
    }
    h.talk(ann, BUSY_KEEPER);
    h.send(ann, ClientMessage::Cast(Cast { angle: 180 }));
    let cast = |(_, message): &(ConnId, ServerMessage)| matches!(message, ServerMessage::Fishing(fishing) if fishing.step == 0);
    assert!(h.sent.iter().any(cast), "{:?}", last_line(&h, ann));
    assert_eq!(open(&h, ann), None);
}

#[test]
fn while_it_is_open_no_warp_takes_the_player_and_it_does_not_ride() {
    let mut h = busy_harness();
    character(&mut h, "ann", 0, "Ann", &[item(0, 2001, 1)]);
    let mounted = stored_mut(&mut h, "Ann");
    (mounted.mount_level, mounted.mount_stamina) = (1, 30);
    // Within 3 m of the warp, and within reach of the keeper.
    (mounted.x, mounted.y) = (475_000, 965_800);
    let ann = h.join("ann");
    h.select(ann, 0);
    h.enter(ann);
    h.talk(ann, BUSY_KEEPER);
    assert_eq!(open(&h, ann), Some(3));
    h.ride(ann, true);
    assert_eq!(last_line(&h, ann), Some("Close the storeroom first."));
    let warped = |h: &Harness| {
        let taken = |event: &Event| matches!(event, Event::Warped { .. });
        h.events.iter().any(taken)
    };
    for _ in 0..3 {
        h.wait(600);
        h.tick();
    }
    assert!(!warped(&h));
    close(&mut h, ann);
    h.wait(600);
    h.tick();
    assert!(warped(&h));
}

#[test]
fn a_storeroom_and_a_trade_are_not_open_together() {
    let mut h = harness(3);
    character(&mut h, "bob", 0, "Bob", &[]);
    let bob = h.join("bob");
    h.select(bob, 0);
    h.enter(bob);
    let ann = ann(&mut h, &[item(0, PEBBLE, 9)]);
    h.talk(ann, KEEPER);
    trade(&mut h, ann, bob);
    assert_eq!(open(&h, ann), None);
    h.talk(ann, KEEPER);
    assert_eq!(open(&h, ann), None);
    assert_eq!(
        last_line(&h, ann),
        Some("Finish or close your trade first.")
    );
    h.send(ann, ClientMessage::CloseTrade(CloseTrade));
    h.talk(ann, KEEPER);
    assert_eq!(open(&h, ann), Some(3));
}

#[test]
fn a_save_that_failed_is_made_up_for_by_the_next() {
    let mut h = harness(3);
    let ann = ann(&mut h, &[item(0, PEBBLE, 9)]);
    h.talk(ann, KEEPER);
    h.move_between(ann, (BAG, 0), (ROOM, 0), 0);
    h.fail_saves = true;
    close(&mut h, ann);
    assert_eq!(stored(&h, "Ann"), [(0, PEBBLE, 9)]);
    assert_eq!(stored_room(&h, "Ann"), []);
    // The next save, whatever it is for, has the storeroom in it.
    h.fail_saves = false;
    h.close(ann);
    assert_eq!(stored(&h, "Ann"), []);
    assert_eq!(stored_room(&h, "Ann"), [(0, PEBBLE, 9)]);
}

#[test]
fn without_a_keeper_nobody_opens_one_and_outside_the_game_nobody_closes_one() {
    let mut h = harness(3);
    let ann = ann(&mut h, &[item(0, PEBBLE, 9)]);
    h.talk(ann, SELLER);
    h.move_between(ann, (BAG, 0), (ROOM, 0), 0);
    assert_eq!(open(&h, ann), None);
    assert_eq!(told(&h, ann, BAG), [(0, PEBBLE, 9)]);
    // Closing none is nothing.
    close(&mut h, ann);
    assert!(!h.client(ann).closed);
    let list = h.join("eve");
    close(&mut h, list);
    assert!(h.client(list).closed);
}

/// `a` and `b` trade, if they can.
fn trade(h: &mut Harness, a: ConnId, b: ConnId) {
    let vid = h.client(b).vid.unwrap();
    h.send(a, ClientMessage::AskToTrade(AskToTrade { vid }));
    let name = h.sent.iter().rev().find_map(|(to, message)| match message {
        ServerMessage::TradeAsked(asked) if *to == b => Some(asked.name.clone()),
        _ => None,
    });
    let answer = AnswerTrade {
        name: name.unwrap_or_default(),
        accept: true,
    };
    h.send(b, ClientMessage::AnswerTrade(answer));
}

/// `a` gives `b` the item at `slot` of its bag, all of it, for nothing.
fn give(h: &mut Harness, a: ConnId, b: ConnId, slot: u16) {
    let mine = told(h, a, BAG);
    let Some((_, _, count)) = mine.into_iter().find(|(at, _, _)| *at == slot) else {
        return;
    };
    trade(h, a, b);
    let place = 0;
    h.send(
        a,
        ClientMessage::OfferItem(OfferItem { slot, count, place }),
    );
    let turn = h.sent.iter().rev().find_map(|(to, message)| match message {
        ServerMessage::Trade(trade) if *to == a => Some(trade.turn),
        _ => None,
    });
    let turn = turn.unwrap_or_default();
    for conn in [a, b] {
        h.send(conn, ClientMessage::AcceptTrade(AcceptTrade { turn }));
    }
    h.send(a, ClientMessage::CloseTrade(CloseTrade));
}

/// Something one of two accounts does.
#[derive(Debug, Clone)]
enum Act {
    /// MoveItem: from and to are the bag (`false`) or the storeroom.
    Move(usize, (bool, u16), (bool, u16), u8),
    /// It gives the other what lies in this slot of its bag, in a trade.
    Give(usize, u16),
    Talk(usize),
    Close(usize),
    /// It goes to the list and comes back with this one of its characters;
    /// the saves under way land first, the last one first, or fail.
    Change(usize, u8, bool),
    /// Saves are held from now on, or answered at once again.
    HoldSaves(bool),
    /// One of the saves held lands, or fails.
    Land(usize, bool),
    Wait(u16),
}

fn act() -> impl Strategy<Value = Act> {
    let who = 0..2usize;
    let spot = (any::<bool>(), prop_oneof![4 => 0..14u16, 1 => 0..140u16]);
    prop_oneof![
        20 => (who.clone(), spot.clone(), spot, 0..12u8)
            .prop_map(|(a, f, t, c)| Act::Move(a, f, t, c)),
        3 => (who.clone(), 0..14u16).prop_map(|(a, s)| Act::Give(a, s)),
        4 => who.clone().prop_map(Act::Talk),
        2 => who.clone().prop_map(Act::Close),
        3 => (who, 0..2u8, any::<bool>()).prop_map(|(a, c, w)| Act::Change(a, c, w)),
        2 => any::<bool>().prop_map(Act::HoldSaves),
        5 => (0..8usize, any::<bool>()).prop_map(|(n, well)| Act::Land(n, well)),
        1 => (0..20_000u16).prop_map(Act::Wait),
    ]
}

/// How many of each item there are.
fn total(all: impl Iterator<Item = Places>) -> BTreeMap<u32, u32> {
    let mut sums = BTreeMap::new();
    for (_, vnum, count) in all.flatten() {
        *sums.entry(vnum).or_default() += u32::from(count);
    }
    sums
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(200))]

    /// Whatever two accounts put in, take out, give each other and change
    /// characters over, every item is in storage once after every step,
    /// whatever became of the saves.
    #[test]
    fn random_storerooms_make_and_lose_nothing(
        acts in proptest::collection::vec(act(), 1..100),
    ) {
        let mut h = harness(3);
        let names = [["Ann", "Amy"], ["Bob", "Ben"]];
        let mut conns = Vec::new();
        for (subject, [first, second]) in ["ann", "bob"].into_iter().zip(names) {
            let items = [item(0, BLADE, 1), item(1, PEBBLE, 60), item(2, DROP, 190)];
            character(&mut h, subject, 0, first, &items);
            character(&mut h, subject, 1, second, &[item(4, PEBBLE, 150)]);
            let conn = h.join(subject);
            h.select(conn, 0);
            h.enter(conn);
            h.talk(conn, KEEPER);
            conns.push(conn);
        }
        let mut playing = [0u8, 0];
        let kept = |h: &Harness| {
            let bags = names.iter().flatten().map(|name| stored(h, name));
            total(bags.chain(names.iter().map(|[first, _]| stored_room(h, first))))
        };
        let start = kept(&h);
        prop_assert_eq!(start.get(&PEBBLE), Some(&420));
        for act in acts {
            match act {
                Act::Move(a, from, to, count) => {
                    let spot = |(room, slot): (bool, u16)| (if room { ROOM } else { BAG }, slot);
                    h.move_between(conns[a], spot(from), spot(to), count);
                }
                Act::Give(a, slot) => give(&mut h, conns[a], conns[1 - a], slot),
                Act::Talk(a) => h.talk(conns[a], KEEPER),
                Act::Close(a) => close(&mut h, conns[a]),
                Act::Change(a, to, well) => {
                    h.send(conns[a], ClientMessage::LeaveGame(LeaveGame));
                    h.hold_saves = false;
                    while !h.held.is_empty() {
                        h.land(h.held.len() - 1, well);
                        prop_assert_eq!(&kept(&h), &start);
                    }
                    // What a trade bound is saved again, if it failed.
                    h.wait(5_000);
                    h.tick();
                    h.select(conns[a], to);
                    h.enter(conns[a]);
                    h.talk(conns[a], KEEPER);
                    playing[a] = to;
                    // It has what storage has.
                    let name = names[a][usize::from(to)];
                    prop_assert_eq!(told(&h, conns[a], BAG), stored(&h, name));
                    prop_assert_eq!(told(&h, conns[a], ROOM), stored_room(&h, name));
                }
                Act::HoldSaves(hold) => h.hold_saves = hold,
                Act::Land(n, well) => {
                    if !h.held.is_empty() {
                        h.land(n % h.held.len(), well);
                    }
                }
                Act::Wait(ms) => {
                    h.wait(u64::from(ms));
                    h.tick();
                }
            }
            prop_assert_eq!(&kept(&h), &start);
        }
        // The server stops: all it had is stored, once.
        h.hold_saves = false;
        while !h.held.is_empty() {
            h.land(h.held.len() - 1, true);
        }
        let known = |h: &Harness, a: usize| {
            let there = [told(h, conns[a], BAG), told(h, conns[a], ROOM)];
            let other = names[a][1 - usize::from(playing[a])];
            total(there.into_iter().chain([stored(h, other)]))
        };
        let had = [known(&h, 0), known(&h, 1)];
        for conn in &conns {
            h.close(*conn);
        }
        prop_assert_eq!(&kept(&h), &start);
        for (a, [first, second]) in names.iter().enumerate() {
            let all = [stored(&h, first), stored(&h, second), stored_room(&h, first)];
            prop_assert_eq!(&total(all.into_iter()), &had[a]);
        }
    }
}
