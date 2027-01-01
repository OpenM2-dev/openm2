//! The bonuses of one copy of an item (`docs/specs/server/world.md`,
//! "Bonuses of one copy"): one added, one that fails, the last one, all of
//! them changed, what they add worn, what gear found has, what keeps them,
//! and every refusal. The content is made up.

mod support;

use std::collections::{BTreeMap, BTreeSet};

use m2_content::{Content, Rolled, RolledBonus, Sources, parse};
use m2_protocol::profile::openm2::{BonusOffer, ChangeBonuses, ClientMessage, ServerMessage};
use m2_server_core::store::StoredItem;
use m2_server_core::{Config, ConnId, Event};
use proptest::prelude::*;
use support::{Harness, account_of};

/// The items.
const BLADE: u32 = 2401;
const BLADE_1: u32 = 2402;
const COAT: u32 = 2403;
const SHOES: u32 = 2404;
const DARTS: u32 = 2405;
const OLD_BLADE: u32 = 2406;
const LUCKY: u32 = 2407;
const RING: u32 = 2408;
const ADDS: u32 = 2421;
const ADDS_LAST: u32 = 2422;
const CHANGES: u32 = 2423;
const LOW_ADDS: u32 = 2424;
const SURE: u32 = 2431;
/// Where the weapon is worn, and the points looked at.
const HAND: u16 = 94;
const STRENGTH: u8 = 12;

const ITEMS: &str = r#"format = 1

[[item]]
vnum = 2401
name = "Pale Blade+0"
kind = 1
wear_flags = 16
applies = [{ kind = 7, value = 1 }]
limits = [{ kind = 1, value = 30 }]
upgrade = 2402
upgrade_set = 1

[[item]]
vnum = 2402
name = "Pale Blade+1"
kind = 1
wear_flags = 16

[[item]]
vnum = 2403
name = "Grey Coat"
kind = 2
wear_flags = 1

[[item]]
vnum = 2404
name = "Felt Shoes"
kind = 2
subtype = 4
wear_flags = 4

[[item]]
vnum = 2405
name = "Darts"
kind = 1
flags = 4
wear_flags = 16

[[item]]
vnum = 2406
name = "Old Blade"
kind = 1
wear_flags = 16
limits = [{ kind = 1, value = 31 }]

[[item]]
vnum = 2407
name = "Lucky Blade"
kind = 1
wear_flags = 16
magic_percent = 100

[[item]]
vnum = 2408
name = "Plain Ring"
kind = 2
subtype = 3
wear_flags = 8

[[item]]
vnum = 2421
name = "Bright Paint"
kind = 3
subtype = 19
flags = 4

[[item]]
vnum = 2422
name = "Gold Paint"
kind = 3
subtype = 22

[[item]]
vnum = 2423
name = "Odd Paint"
kind = 3
subtype = 18
flags = 4

[[item]]
vnum = 2424
name = "Thin Paint"
kind = 3
subtype = 19
gear_up_to = 30

[[item]]
vnum = 2431
name = "Sure Scroll"
kind = 3
subtype = 2
flags = 4
"#;

/// Strength always 7 on blades when it is the only one; five others beside
/// it. Shoes have one, the ring none.
const KINDS: &str = r#"
[[bonus]]
kind = 5
weight = 10
values = [7, 7, 7, 7, 7]
on = { weapon = 5, shoes = 1 }

[[bonus]]
kind = 1
weight = 10
values = [10, 20, 30, 40, 50]
on = { weapon = 5, body = 5 }

[[bonus]]
kind = 3
weight = 10
values = [1, 2, 3, 4, 5]
on = { weapon = 5, body = 5 }

[[bonus]]
kind = 4
weight = 10
values = [1, 2, 3, 4, 5]
on = { weapon = 5, body = 5 }

[[bonus]]
kind = 6
weight = 10
values = [1, 2, 3, 4, 5]
on = { weapon = 5, body = 5 }

[[bonus]]
kind = 7
weight = 10
values = [1, 2, 3, 4, 5]
on = { weapon = 5, body = 5 }
"#;

/// The content: a bonus is added `add` percent of the time, whatever there
/// is, and the last one too.
fn content(add: u8) -> Content {
    let mut sources = Sources::new();
    let bonuses = format!(
        "format = 1\n\n[rules]\nadd = [{add}, {add}, {add}, {add}]\nlast = {add}\nsecond = 100\nthird = 0\n{KINDS}"
    );
    for (path, text) in [
        ("content.toml", "format = 1\nname = \"bonuses\"\n"),
        (
            "maps.toml",
            "format = 1\n\n[[map]]\nname = \"test_map\"\nbase = [4600, 9600]\nsize = [256, 256]\n",
        ),
        ("items.toml", ITEMS),
        (
            "upgrades.toml",
            "format = 1\n\n[[scroll]]\nitem = 2431\nsure = true\n\n[[set]]\nset = 1\nchance = 1\n",
        ),
        ("bonuses.toml", &bonuses),
    ] {
        sources.insert(path, text).unwrap();
    }
    parse(&sources).unwrap()
}

/// A world with them, and alice, a game master, a warrior of level 50 in it.
fn world(add: u8) -> (Harness, ConnId) {
    let config = Config {
        game_masters: BTreeSet::from([account_of("alice")]),
        ..Config::default()
    };
    let mut h = Harness::with_content(config, content(add));
    h.quiet_ticks = true;
    let game = h.join("alice");
    h.empire(game, 1);
    h.create(game, 0, "alice", 0);
    h.close(game);
    for (_, character) in h.store.characters.values_mut() {
        character.level = 50;
    }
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

/// An item as an ItemSet says it: its number, how many, its bonuses.
type Shown = (u32, u8, Vec<(u8, u16)>);

/// The items `conn` holds, by place, from every ItemSet it got.
fn held(h: &Harness, conn: ConnId) -> BTreeMap<u16, Shown> {
    let mut held = BTreeMap::new();
    for (to, message) in &h.sent {
        if let ServerMessage::ItemSet(set) = message
            && *to == conn
        {
            let bonuses = set.bonuses.iter().map(|b| (b.kind, b.value)).collect();
            held.insert(set.slot, (set.vnum, set.count, bonuses));
        }
    }
    held.retain(|_, (vnum, ..)| *vnum != 0);
    held
}

/// What the last ItemSet for `slot` of `conn` said since `h.sent` was last
/// cleared.
fn item_at(h: &Harness, conn: ConnId, slot: u16) -> Option<Shown> {
    h.sent.iter().rev().find_map(|(to, message)| match message {
        ServerMessage::ItemSet(set) if *to == conn && set.slot == slot => {
            let bonuses = set.bonuses.iter().map(|b| (b.kind, b.value)).collect();
            Some((set.vnum, set.count, bonuses))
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

/// The last offer `conn` got since `h.sent` was last cleared.
fn offered(h: &Harness, conn: ConnId) -> Option<BonusOffer> {
    h.sent.iter().rev().find_map(|(to, message)| match message {
        ServerMessage::BonusOffer(offer) if *to == conn => Some(offer.clone()),
        _ => None,
    })
}

/// Puts the item at `slot` onto the one at `onto`: the offer, or the lines
/// that say why there is none.
fn ask(h: &mut Harness, conn: ConnId, slot: u16, onto: u16) -> Result<BonusOffer, Vec<String>> {
    h.sent.clear();
    h.use_item_on_item(conn, slot, onto);
    offered(h, conn).ok_or_else(|| lines(h, conn))
}

/// Does what `offer` showed; the next offer.
fn accept(h: &mut Harness, conn: ConnId, offer: &BonusOffer) -> Option<BonusOffer> {
    h.sent.clear();
    h.send(
        conn,
        ClientMessage::ChangeBonuses(ChangeBonuses {
            slot: offer.slot,
            used: offer.used,
            onto: offer.onto,
            vnum: offer.vnum,
        }),
    );
    offered(h, conn)
}

/// alice's items as stored.
fn stored(h: &Harness) -> Vec<StoredItem> {
    let (_, character) = h.store.characters.values().next().expect("alice");
    character.items.clone()
}

/// `kinds` and values as a copy's bonuses.
fn rolled(bonuses: &[(u8, u16)]) -> Rolled {
    let bonuses = bonuses.iter();
    Rolled::of(bonuses.map(|&(kind, value)| RolledBonus { kind, value }))
}

#[test]
fn a_bonus_added_to_a_blade_adds_to_who_wears_it() {
    let (mut h, game) = world(100);
    let before = h.point(game, STRENGTH);
    let paint = give(&mut h, game, ADDS, 3);
    let shoes = give(&mut h, game, SHOES, 1);
    let offer = ask(&mut h, game, paint, shoes).expect("an offer");
    assert_eq!(
        offer,
        BonusOffer {
            work: 0,
            slot: paint,
            used: ADDS,
            onto: shoes,
            vnum: SHOES,
            chance: 100,
            last: 0,
        }
    );
    assert_eq!(item_at(&h, game, shoes), None, "nothing is done yet");
    let next = accept(&mut h, game, &offer);
    assert_eq!(lines(&h, game), ["Felt Shoes has a new bonus."]);
    assert_eq!(item_at(&h, game, shoes), Some((SHOES, 1, vec![(5, 7)])));
    assert_eq!(item_at(&h, game, paint), Some((ADDS, 2, vec![])));
    // The list has no other for shoes: it can do no more, and says so.
    assert_eq!(
        next,
        Some(BonusOffer {
            chance: 0,
            last: 1,
            ..offer
        })
    );
    let told = h.events.iter().any(|event| {
        matches!(
            event,
            Event::BonusesChanged {
                item: SHOES,
                used: ADDS,
                worked: true,
                ..
            }
        )
    });
    assert!(told);

    // Worn, it counts; taken off, no more.
    h.use_item(game, shoes);
    assert_eq!(h.point(game, STRENGTH), before + 7);
    h.use_item(game, 92);
    assert_eq!(h.point(game, STRENGTH), before);

    // It is saved, and comes back.
    h.use_item(game, shoes);
    h.close(game);
    let worn = stored(&h).into_iter().find(|item| item.slot == 92);
    assert_eq!(worn.map(|item| item.bonuses), Some(rolled(&[(5, 7)])));
    h.sent.clear();
    let game = enter(&mut h);
    assert_eq!(item_at(&h, game, 92), Some((SHOES, 1, vec![(5, 7)])));
    assert_eq!(h.point(game, STRENGTH), before + 7);
}

#[test]
fn a_blade_takes_four_a_fifth_from_another_and_none_twice() {
    let (mut h, game) = world(100);
    let blade = give(&mut h, game, BLADE_1, 1);
    let paint = give(&mut h, game, ADDS, 9);
    let gold = give(&mut h, game, ADDS_LAST, 1);
    let other_gold = give(&mut h, game, ADDS_LAST, 1);
    let odd = give(&mut h, game, CHANGES, 12);
    let needs = "Pale Blade+1 needs 4 bonuses before it can take the last one.";
    assert_eq!(ask(&mut h, game, gold, blade), Err(vec![needs.to_owned()]));
    let none = "Pale Blade+1 has no bonuses to change.";
    assert_eq!(ask(&mut h, game, odd, blade), Err(vec![none.to_owned()]));

    // Each offer leads to the next, until it has four.
    let mut offer = ask(&mut h, game, paint, blade).expect("an offer");
    for n in 1..=4u8 {
        assert_eq!(offer.chance, 100);
        offer = accept(&mut h, game, &offer).expect("the next offer");
        let (_, _, bonuses) = item_at(&h, game, blade).expect("the blade");
        assert_eq!(bonuses.len(), usize::from(n));
    }
    assert_eq!((offer.chance, offer.last), (0, 1));
    // What can do no more does nothing.
    assert_eq!(accept(&mut h, game, &offer), None);
    let full = "Pale Blade+1 can't take another bonus from it.";
    assert_eq!(lines(&h, game), [full]);

    // The fifth, and no sixth. The gold paint is used up: none is left.
    let offer = ask(&mut h, game, gold, blade).expect("an offer");
    assert_eq!(offer.work, 1);
    let next = accept(&mut h, game, &offer).expect("the next offer");
    assert_eq!((next.chance, next.last), (0, 1));
    assert_eq!(item_at(&h, game, gold), Some((0, 0, vec![])));
    let (_, _, five) = item_at(&h, game, blade).expect("the blade");
    let kinds: BTreeSet<u8> = five.iter().map(|(kind, _)| *kind).collect();
    assert_eq!((five.len(), kinds.len()), (5, 5));
    assert_eq!(
        ask(&mut h, game, other_gold, blade),
        Err(vec![full.to_owned()])
    );

    // All five changed for five others.
    let offer = ask(&mut h, game, odd, blade).expect("an offer");
    assert_eq!((offer.work, offer.chance), (2, 100));
    let next = accept(&mut h, game, &offer).expect("the next offer");
    assert_eq!(lines(&h, game), ["Pale Blade+1 has other bonuses now."]);
    assert_eq!((next.chance, next.last), (100, 1));
    let (_, _, changed) = item_at(&h, game, blade).expect("the blade");
    assert_eq!(changed.len(), 5);
    assert_ne!(changed, five);
    assert_eq!(item_at(&h, game, odd), Some((CHANGES, 11, vec![])));

    // An item has never as a copy what it has by itself (attack speed).
    let keen = give(&mut h, game, BLADE, 1);
    let mut offer = ask(&mut h, game, paint, keen).expect("an offer");
    while offer.chance > 0 {
        offer = accept(&mut h, game, &offer).expect("the next offer");
    }
    for _ in 0..10 {
        let offer = ask(&mut h, game, odd, keen).expect("an offer");
        accept(&mut h, game, &offer);
        let (_, _, bonuses) = item_at(&h, game, keen).expect("the blade");
        assert_eq!(bonuses.len(), 4);
        assert!(bonuses.iter().all(|(kind, _)| *kind != 7), "{bonuses:?}");
    }
}

#[test]
fn one_that_fails_is_gone_and_the_gear_is_as_it_was() {
    let (mut h, game) = world(0);
    let blade = give(&mut h, game, BLADE, 1);
    let paint = give(&mut h, game, ADDS, 2);
    let offer = ask(&mut h, game, paint, blade).expect("an offer");
    let next = accept(&mut h, game, &offer).expect("the next offer");
    assert_eq!(
        lines(&h, game),
        ["It failed: Pale Blade+0 got no bonus, and the Bright Paint is gone."]
    );
    assert_eq!(item_at(&h, game, blade), None, "the blade is as it was");
    assert_eq!(item_at(&h, game, paint), Some((ADDS, 1, vec![])));
    assert_eq!((next.chance, next.last), (0, 2));
}

#[test]
fn gear_found_has_bonuses_and_keeps_them() {
    let (mut h, game) = world(100);
    // Each copy its own, two of them: the second always comes, the third
    // never.
    let first = give(&mut h, game, LUCKY, 1);
    let second = give(&mut h, game, LUCKY, 1);
    let held_at = |h: &Harness, slot| held(h, game).remove(&slot).expect("the blade");
    let (one, two) = (held_at(&h, first), held_at(&h, second));
    assert_eq!((one.2.len(), two.2.len()), (2, 2));
    assert_ne!(one.2, two.2);
    // Given none by the content, a blade has none.
    let plain = give(&mut h, game, BLADE, 1);
    assert_eq!(held_at(&h, plain), (BLADE, 1, vec![]));

    // Dropped and picked up, it is the same one.
    h.drop_item(game, first, 1);
    let vid = h
        .sent
        .iter()
        .rev()
        .find_map(|(_, message)| match message {
            ServerMessage::GroundItemAdd(add) => Some(add.vid),
            _ => None,
        })
        .expect("it on the ground");
    h.sent.clear();
    h.pick_up(game, vid);
    assert_eq!(item_at(&h, game, first), Some(one));

    // An upgrade keeps them.
    let paint = give(&mut h, game, ADDS, 1);
    let offer = ask(&mut h, game, paint, plain).expect("an offer");
    accept(&mut h, game, &offer);
    let (_, _, bonuses) = item_at(&h, game, plain).expect("the blade");
    let scroll = give(&mut h, game, SURE, 1);
    h.upgrade(game, None, Some(scroll), plain, BLADE);
    assert_eq!(item_at(&h, game, plain), Some((BLADE_1, 1, bonuses)));
}

#[test]
fn what_it_does_not_work_on_gets_a_line() {
    let (mut h, game) = world(100);
    let blade = give(&mut h, game, BLADE, 1);
    let old = give(&mut h, game, OLD_BLADE, 1);
    let shoes = give(&mut h, game, SHOES, 1);
    let darts = give(&mut h, game, DARTS, 1);
    let ring = give(&mut h, game, RING, 1);
    let adds = give(&mut h, game, ADDS, 1);
    let last = give(&mut h, game, ADDS_LAST, 1);
    let changes = give(&mut h, game, CHANGES, 1);
    let low = give(&mut h, game, LOW_ADDS, 1);
    let mut why = |slot, onto| {
        let lines = ask(&mut h, game, slot, onto).expect_err("no offer");
        lines.join(" | ")
    };
    let only = "Only weapons, armour and jewellery have bonuses of their own.";
    assert_eq!(why(adds, darts), only, "they stack");
    assert_eq!(why(adds, changes), only);
    assert_eq!(why(adds, ring), "There is no other bonus for Plain Ring.");
    let low_only = "It works only on weapons and body armour";
    assert_eq!(why(low, shoes), format!("{low_only}."));
    assert_eq!(why(low, old), format!("{low_only} up to level 30."));
    // Nothing there, or an item that does nothing on another.
    assert_eq!(why(adds, 60), "");
    assert_eq!(why(blade, old), "");
    assert!(ask(&mut h, game, low, blade).is_ok());
    // A worn item comes off first.
    h.use_item(game, blade);
    let worn = ask(&mut h, game, adds, HAND);
    assert_eq!(worn, Err(vec!["Take the item off first.".to_owned()]));

    // Used on its own, each says where it goes.
    h.sent.clear();
    for slot in [adds, last, changes, low] {
        h.use_item(game, slot);
    }
    assert_eq!(
        lines(&h, game),
        [
            "Put it onto the item you want to give a bonus.",
            "Put it onto an item with 4 bonuses to give it a fifth.",
            "Put it onto the item whose bonuses you want to change.",
            "Put it onto the item you want to give a bonus.",
        ]
    );
}

#[test]
fn a_change_is_checked_again_when_it_is_asked_for() {
    let (mut h, game) = world(100);
    let blade = give(&mut h, game, BLADE, 1);
    let paint = give(&mut h, game, ADDS, 1);
    let odd = give(&mut h, game, CHANGES, 1);
    let offer = ask(&mut h, game, paint, blade).expect("an offer");
    // Ignored: another item than the offer showed at either place, one item
    // onto itself, or places off the bag.
    let with = |change: fn(&mut BonusOffer, u16)| {
        let mut offer = offer.clone();
        change(&mut offer, odd);
        offer
    };
    for changed in [
        with(|offer, odd| offer.slot = odd),
        with(|offer, odd| offer.onto = odd),
        with(|offer, _| offer.used = CHANGES),
        with(|offer, _| offer.vnum = BLADE_1),
        with(|offer, _| (offer.onto, offer.vnum) = (offer.slot, offer.used)),
        with(|offer, _| offer.slot = 200),
        with(|offer, _| offer.onto = 200),
    ] {
        accept(&mut h, game, &changed);
        assert!(h.sent.is_empty(), "{changed:?}: {:?}", h.sent);
    }
    // Worn since: a line.
    h.use_item(game, blade);
    let worn = BonusOffer {
        onto: HAND,
        ..offer.clone()
    };
    accept(&mut h, game, &worn);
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
        8 => (place(), place()).prop_map(|(slot, onto)| Act::Put(slot, onto)),
        1 => place().prop_map(Act::Use),
        1 => (place(), place()).prop_map(|(from, to)| Act::Move(from, to)),
        1 => place().prop_map(Act::Upgrade),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(96))]

    /// Whatever is put onto what: an item has up to five bonuses, each of
    /// another kind and one of the list for it; only what one of its items
    /// did changes them, each time at the cost of one; and what is saved is
    /// what the player saw.
    #[test]
    fn bonuses_change_only_at_the_cost_of_an_item(
        acts in proptest::collection::vec(act(), 1..60),
    ) {
        let (mut h, game) = world(60);
        for (vnum, count) in [
            (BLADE, 1), (BLADE_1, 1), (COAT, 1), (SHOES, 1), (LUCKY, 1), (DARTS, 3),
            (ADDS, 30), (ADDS_LAST, 1), (ADDS_LAST, 1), (CHANGES, 9), (LOW_ADDS, 1), (SURE, 2),
        ] {
            give(&mut h, game, vnum, count);
        }
        let content = content(60);
        // Every copy's bonuses, sorted, and how many of its items are left.
        let all = |h: &Harness| {
            let (mut copies, mut paints) = (Vec::new(), 0);
            for (vnum, count, bonuses) in held(h, game).into_values() {
                let item = content.item(vnum).unwrap();
                let kinds: BTreeSet<u8> = bonuses.iter().map(|(kind, _)| *kind).collect();
                assert!(kinds.len() == bonuses.len() && kinds.len() <= 5, "{bonuses:?}");
                for (kind, value) in &bonuses {
                    let gear = item.gear_kind().expect("gear");
                    let listed = content.rolls().kinds().iter().any(|listed| {
                        listed.kind == *kind
                            && listed.on.on(gear) > 0
                            && listed.values.contains(value)
                    });
                    assert!(listed, "{kind} {value} on {vnum}");
                }
                if item.bonus_work().is_some() {
                    paints += u32::from(count);
                }
                if !bonuses.is_empty() {
                    copies.push(bonuses);
                }
            }
            copies.sort();
            (copies, paints)
        };
        let mut before = all(&h);
        for act in acts {
            match act {
                Act::Put(slot, onto) => {
                    let seen = h.sent.len();
                    h.use_item_on_item(game, slot, onto);
                    let offer = h.sent[seen..].iter().find_map(|(_, message)| match message {
                        ServerMessage::BonusOffer(offer) => Some(offer.clone()),
                        _ => None,
                    });
                    if let Some(offer) = offer {
                        h.send(game, ClientMessage::ChangeBonuses(ChangeBonuses {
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
            let after = all(&h);
            let used = before.1 - after.1;
            prop_assert!(used <= 1);
            if used == 0 {
                prop_assert_eq!(&after.0, &before.0);
            }
            before = after;
        }
        let seen = held(&h, game);
        h.close(game);
        let kept: BTreeMap<u16, Shown> = stored(&h)
            .into_iter()
            .map(|item| {
                let bonuses = item.bonuses.iter().map(|b| (b.kind, b.value)).collect();
                (item.slot, (item.vnum, item.count, bonuses))
            })
            .collect();
        prop_assert_eq!(seen, kept);
    }
}
