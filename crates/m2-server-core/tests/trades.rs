//! Trades between two players (`docs/specs/server/trades.md`): asking for
//! one and why not, what each side puts in, accepting what one saw, both
//! sides changing hands at once and in storage too, and what ends a trade.
//! Random trades never make or lose an item or gold. The content is made
//! up, by Shinsoo's start.

mod support;

use std::collections::BTreeMap;

use m2_content::{Content, Rolled, RolledBonus, Sources, parse};
use m2_protocol::profile::openm2::{
    AcceptTrade, AnswerTrade, AskToTrade, ClientMessage, CloseTrade, ItemBonus, LeaveGame,
    OfferGold, OfferItem, ServerMessage, TakeBackItem, Trade,
};
use m2_server_core::{Character, Config, ConnId, Event, Input, StoreRequest, StoredItem};
use proptest::prelude::*;
use support::Harness;

/// Shinsoo's start.
const START: (i32, i32) = (475_000, 966_100);
/// The vids: the keeper of a shop, then a hopper that bites.
const KEEPER: u32 = 1;
const HOPPER: u32 = 2;
const GOLD: u8 = 11;
/// Items: a blade three places tall, a potion and a pebble that stack, and
/// one that may not be given.
const BLADE: u32 = 3001;
const DROP: u32 = 3004;
const PEBBLE: u32 = 3005;
const HEIRLOOM: u32 = 3007;
/// Notices.
const SENT: u8 = 1;
const NOT_FOUND: u8 = 2;
const TOO_FAR: u8 = 3;
const BUSY: u8 = 4;
const TOO_MANY: u8 = 5;
const DECLINED: u8 = 6;
const UNANSWERED: u8 = 7;
const ENDED: u8 = 8;
const NOT_THIS: u8 = 9;
const NO_ROOM: u8 = 10;
const NO_ROOM_THERE: u8 = 11;
const TOO_RICH: u8 = 12;
const TOO_RICH_THERE: u8 = 13;
const GONE: u8 = 14;
const GONE_THERE: u8 = 15;
/// Why a trade ended.
const DONE: u8 = 0;
const WE_CLOSED: u8 = 1;
const THEY_CLOSED: u8 = 2;
const APART: u8 = 3;
const DIED: u8 = 4;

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
name = "Keeper Ilsa"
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
buy_price = 400
sell_price = 40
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
vnum = 3007
name = "Heirloom"
anti_flags = 8192
"#;

const SHOPS: &str = "format = 1\n\n[[good]]\nnpc = 1002\nitem = 3004\ncount = 10\nprice = 40\n";

fn content(spawns: &str) -> Content {
    let mut sources = Sources::new();
    for (path, text) in [
        ("content.toml", "format = 1\nname = \"trades\"\n"),
        (
            "maps.toml",
            "format = 1\n\n[[map]]\nname = \"test_map\"\nbase = [4600, 9600]\nsize = [256, 256]\n",
        ),
        ("monsters.toml", MONSTERS),
        ("items.toml", ITEMS),
        ("shops.toml", SHOPS),
        ("spawns/field.toml", spawns),
    ] {
        sources.insert(path, text).unwrap();
    }
    parse(&sources).unwrap()
}

const FIELD: &str = "format = 1\n\n[[npc]]\nmap = \"test_map\"\nat = [152, 61]\nmonster = 1002\n";

fn harness(change: impl FnOnce(&mut Config)) -> Harness {
    harness_in(FIELD, change)
}

fn harness_in(spawns: &str, change: impl FnOnce(&mut Config)) -> Harness {
    let mut config = Config::default();
    change(&mut config);
    let mut h = Harness::with_content(config, content(spawns));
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

/// `name`'s character of Shinsoo with `items` and `gold`, in the game.
fn player(h: &mut Harness, name: &str, items: &[StoredItem], gold: u32) -> ConnId {
    let game = h.join(name);
    h.empire(game, 1);
    h.create(game, 0, name, 0);
    h.close(game);
    let character = stored_mut(h, name);
    character.items = items.to_vec();
    character.gold = gold;
    let game = h.join(name);
    h.select(game, 0);
    h.enter(game);
    game
}

fn stored_mut<'a>(h: &'a mut Harness, name: &str) -> &'a mut Character {
    let mut all = h.store.characters.values_mut();
    let (_, character) = all.find(|(_, c)| c.name == name).unwrap();
    character
}

/// What storage holds of `name`: its items by place, and its gold.
fn stored(h: &Harness, name: &str) -> (Vec<(u16, u32, u8)>, u32) {
    let mut all = h.store.characters.values();
    let (_, character) = all.find(|(_, c)| c.name == name).unwrap();
    let items = character.items.iter();
    (
        items.map(|i| (i.slot, i.vnum, i.count)).collect(),
        character.gold,
    )
}

/// What `conn` was told its bag holds, by place.
fn bag(h: &Harness, conn: ConnId) -> Vec<(u16, u32, u8)> {
    let mut bag = BTreeMap::new();
    for (_, message) in h.sent.iter().filter(|(to, _)| *to == conn) {
        match message {
            ServerMessage::Phase(p) if p.phase < 3 => bag.clear(),
            ServerMessage::ItemSet(i) if i.vnum == 0 => {
                bag.remove(&i.slot);
            }
            ServerMessage::ItemSet(i) => {
                bag.insert(i.slot, (i.vnum, i.count));
            }
            _ => {}
        }
    }
    let all = bag.into_iter();
    all.map(|(slot, (vnum, count))| (slot, vnum, count))
        .collect()
}

fn ask(h: &mut Harness, conn: ConnId, other: ConnId) {
    let vid = h.client(other).vid.unwrap();
    h.send(conn, ClientMessage::AskToTrade(AskToTrade { vid }));
}

fn answer(h: &mut Harness, conn: ConnId, name: &str, accept: bool) {
    let name = name.to_owned();
    h.send(
        conn,
        ClientMessage::AnswerTrade(AnswerTrade { name, accept }),
    );
}

fn offer(h: &mut Harness, conn: ConnId, slot: u16, count: u8, place: u8) {
    let offer = OfferItem { slot, count, place };
    h.send(conn, ClientMessage::OfferItem(offer));
}

fn take_back(h: &mut Harness, conn: ConnId, place: u8) {
    h.send(conn, ClientMessage::TakeBackItem(TakeBackItem { place }));
}

fn offer_gold(h: &mut Harness, conn: ConnId, gold: u32) {
    h.send(conn, ClientMessage::OfferGold(OfferGold { gold }));
}

fn accept_turn(h: &mut Harness, conn: ConnId, turn: u32) {
    h.send(conn, ClientMessage::AcceptTrade(AcceptTrade { turn }));
}

/// `conn` accepts the trade as it was last told it.
fn accept(h: &mut Harness, conn: ConnId) {
    let turn = trade(h, conn).unwrap().turn;
    accept_turn(h, conn, turn);
}

fn close_trade(h: &mut Harness, conn: ConnId) {
    h.send(conn, ClientMessage::CloseTrade(CloseTrade));
}

/// The trade `conn` is in, as it was last told it.
fn trade(h: &Harness, conn: ConnId) -> Option<Trade> {
    let of_trade = h.sent.iter().rev().find_map(|(to, message)| match message {
        ServerMessage::Trade(trade) if *to == conn => Some(Some(trade.clone())),
        ServerMessage::TradeEnded(_) if *to == conn => Some(None),
        // Leaving the game, it hears no end.
        ServerMessage::Phase(p) if *to == conn && p.phase < 3 => Some(None),
        _ => None,
    });
    of_trade.flatten()
}

/// Why `conn`'s last trade ended.
fn ended(h: &Harness, conn: ConnId) -> Option<u8> {
    h.sent.iter().rev().find_map(|(to, message)| match message {
        ServerMessage::TradeEnded(ended) if *to == conn => Some(ended.reason),
        _ => None,
    })
}

/// The last TradeNotice `conn` got: who and what.
fn notice(h: &Harness, conn: ConnId) -> Option<(String, u8)> {
    h.sent.iter().rev().find_map(|(to, message)| match message {
        ServerMessage::TradeNotice(n) if *to == conn => Some((n.name.clone(), n.notice)),
        _ => None,
    })
}

fn said(name: &str, notice: u8) -> Option<(String, u8)> {
    Some((name.to_owned(), notice))
}

/// Who asked `conn` to trade, in order.
fn asked_by(h: &Harness, conn: ConnId) -> Vec<String> {
    let asked = h.sent.iter().filter_map(|(to, message)| match message {
        ServerMessage::TradeAsked(asked) if *to == conn => Some(asked.name.clone()),
        _ => None,
    });
    asked.collect()
}

fn last_line(h: &Harness, conn: ConnId) -> Option<&str> {
    h.sent.iter().rev().find_map(|(to, message)| match message {
        ServerMessage::Chat(chat) if *to == conn => Some(chat.text.as_str()),
        _ => None,
    })
}

/// Ann and Bob in a trade.
fn two(h: &mut Harness, anns: &[StoredItem], bobs: &[StoredItem]) -> (ConnId, ConnId) {
    let ann = player(h, "Ann", anns, 1_000);
    let bob = player(h, "Bob", bobs, 50);
    ask(h, ann, bob);
    answer(h, bob, "Ann", true);
    assert!(trade(h, ann).is_some() && trade(h, bob).is_some());
    (ann, bob)
}

#[test]
fn both_sides_change_hands_at_once_and_in_storage_too() {
    let mut h = harness(|_| {});
    // The blade has a bonus of its own.
    let keen = [ItemBonus { kind: 15, value: 7 }];
    let blade = StoredItem {
        bonuses: Rolled::of([RolledBonus { kind: 15, value: 7 }]),
        ..item(0, BLADE, 1)
    };
    let anns = [blade, item(1, DROP, 20)];
    let (ann, bob) = two(&mut h, &anns, &[item(7, PEBBLE, 3), item(8, DROP, 190)]);
    assert_eq!(asked_by(&h, bob), ["Ann"]);
    let opened = trade(&h, bob).unwrap();
    assert_eq!((opened.name.as_str(), opened.turn), ("Ann", 1));
    assert_eq!(Some(opened.vid), h.client(ann).vid);

    offer(&mut h, ann, 0, 1, 2);
    offer(&mut h, ann, 1, 15, 0);
    offer_gold(&mut h, ann, 300);
    offer(&mut h, bob, 7, 3, 11);
    // Each sees both sides from its own, and only where its own items lie.
    let (hers, his) = (trade(&h, ann).unwrap(), trade(&h, bob).unwrap());
    assert_eq!((hers.turn, his.turn), (5, 5));
    let places = |side: &m2_protocol::profile::openm2::TradeSide| {
        let items = side.items.iter();
        items
            .map(|i| (i.place, i.slot, i.vnum, i.count))
            .collect::<Vec<_>>()
    };
    assert_eq!(places(&hers.ours), [(0, 1, DROP, 15), (2, 0, BLADE, 1)]);
    assert_eq!(places(&his.theirs), [(0, 0, DROP, 15), (2, 0, BLADE, 1)]);
    assert_eq!(places(&his.ours), [(11, 7, PEBBLE, 3)]);
    assert_eq!((hers.ours.gold, his.theirs.gold), (300, 300));
    assert_eq!(his.theirs.items[1].bonuses, keen);

    accept(&mut h, ann);
    assert!(trade(&h, ann).unwrap().ours.accepted);
    assert!(trade(&h, bob).unwrap().theirs.accepted);
    assert_eq!(bag(&h, ann).len(), 2);
    let before = h.sent.len();
    h.hold_saves = true;
    accept(&mut h, bob);

    // The potions went onto his stack first, then beside it.
    assert_eq!(bag(&h, ann), [(0, PEBBLE, 3), (1, DROP, 5)]);
    assert_eq!(bag(&h, bob), [(0, BLADE, 1), (1, DROP, 5), (8, DROP, 200)]);
    assert_eq!((h.point(ann, GOLD), h.point(bob, GOLD)), (700, 350));
    assert_eq!((ended(&h, ann), ended(&h, bob)), (Some(DONE), Some(DONE)));
    let his_blade = h.sent[before..]
        .iter()
        .find_map(|(to, message)| match message {
            ServerMessage::ItemSet(set) if *to == bob && set.vnum == BLADE => Some(&set.bonuses),
            _ => None,
        });
    assert_eq!(his_blade.unwrap(), &keen);
    // What changed hands comes before the trade's end.
    for conn in [ann, bob] {
        let told: Vec<&ServerMessage> = h.sent[before..]
            .iter()
            .filter(|(to, _)| *to == conn)
            .map(|(_, message)| message)
            .collect();
        assert!(matches!(told.last(), Some(ServerMessage::TradeEnded(_))));
    }
    // One write for both.
    assert_eq!(h.held.len(), 1);
    assert_eq!(stored(&h, "Ann").1, 1_000);
    h.release_saves();
    assert_eq!(stored(&h, "Ann"), (vec![(0, PEBBLE, 3), (1, DROP, 5)], 700));
    assert_eq!(
        stored(&h, "Bob"),
        (vec![(0, BLADE, 1), (1, DROP, 5), (8, DROP, 200)], 350)
    );
    let traded = h.events.iter().find_map(|event| match event {
        Event::Traded { .. } => Some(event.to_string()),
        _ => None,
    });
    assert_eq!(
        traded.unwrap(),
        "characters 1 and 2 traded: 1 gave 15 of item 3004, 1 of item 3001, 300 gold; \
         2 gave 3 of item 3005"
    );
    // Its items are free again.
    h.drop_item(ann, 0, 3);
    assert_eq!(bag(&h, ann), [(1, DROP, 5)]);
}

#[test]
fn a_change_takes_back_what_both_accepted() {
    let mut h = harness(|_| {});
    let (ann, bob) = two(&mut h, &[item(0, BLADE, 1)], &[item(0, PEBBLE, 9)]);
    offer(&mut h, ann, 0, 1, 0);
    accept(&mut h, bob);
    let seen = trade(&h, bob).unwrap();
    assert!(seen.ours.accepted);
    // She takes the blade out: he has not accepted that, and accepting what
    // he saw before is nothing.
    take_back(&mut h, ann, 0);
    let now = trade(&h, bob).unwrap();
    assert!(!now.ours.accepted && now.theirs.items.is_empty());
    accept_turn(&mut h, bob, seen.turn);
    accept(&mut h, ann);
    assert!(!trade(&h, bob).unwrap().ours.accepted);
    assert_eq!(ended(&h, bob), None);
    // His own change takes hers back too, gold as much as items.
    offer_gold(&mut h, bob, 10);
    assert!(!trade(&h, ann).unwrap().ours.accepted);
    accept(&mut h, ann);
    offer(&mut h, bob, 0, 2, 4);
    assert!(!trade(&h, ann).unwrap().ours.accepted);
    // The same again is no change.
    accept(&mut h, ann);
    let turn = trade(&h, ann).unwrap().turn;
    offer_gold(&mut h, bob, 10);
    take_back(&mut h, bob, 0);
    let same = trade(&h, ann).unwrap();
    assert!(same.ours.accepted && same.turn == turn);
}

#[test]
fn what_can_be_put_in_and_where() {
    let mut h = harness(|_| {});
    let anns = [
        item(0, BLADE, 1),
        item(1, BLADE, 1),
        item(2, HEIRLOOM, 1),
        item(3, PEBBLE, 9),
        item(94, BLADE, 1),
    ];
    let (ann, _) = two(&mut h, &anns, &[]);
    let places = |h: &Harness| {
        let side = trade(h, ann).unwrap().ours;
        let items = side.items.into_iter();
        items
            .map(|i| (i.place, i.vnum, i.count))
            .collect::<Vec<_>>()
    };
    // One that may not be given gets a line; the others nothing.
    offer(&mut h, ann, 2, 1, 0);
    assert_eq!(notice(&h, ann), said("Bob", NOT_THIS));
    for (slot, count, place) in [
        (94, 1, 0),  // worn
        (40, 1, 0),  // nothing there
        (300, 1, 0), // no such place in the bag
        (0, 1, 4),   // too tall to start on the second row
        (0, 1, 12),  // off the side
        (0, 1, 255),
        (3, 0, 0),  // none of it
        (3, 10, 0), // more than there are
    ] {
        offer(&mut h, ann, slot, count, place);
        assert_eq!(places(&h), [], "{slot} {count} {place}");
    }
    offer(&mut h, ann, 0, 1, 1);
    // Another onto its places, or the same item twice.
    offer(&mut h, ann, 3, 1, 9);
    offer(&mut h, ann, 1, 1, 1);
    offer(&mut h, ann, 0, 1, 2);
    offer(&mut h, ann, 3, 4, 0);
    offer(&mut h, ann, 3, 5, 2);
    assert_eq!(places(&h), [(0, PEBBLE, 4), (1, BLADE, 1)]);
    // No more gold than she has.
    offer_gold(&mut h, ann, 1_001);
    assert_eq!(trade(&h, ann).unwrap().ours.gold, 0);
    offer_gold(&mut h, ann, 1_000);
    assert_eq!(trade(&h, ann).unwrap().ours.gold, 1_000);
    take_back(&mut h, ann, 1);
    assert_eq!(places(&h), [(0, PEBBLE, 4)]);
    // Taken back, it may go elsewhere.
    offer(&mut h, ann, 0, 1, 3);
    assert_eq!(places(&h), [(0, PEBBLE, 4), (3, BLADE, 1)]);
}

#[test]
fn nothing_else_touches_what_is_in_a_trade() {
    let mut h = harness(|_| {});
    let anns = [item(0, BLADE, 1), item(1, DROP, 20), item(2, DROP, 5)];
    let (ann, bob) = two(&mut h, &anns, &[item(0, DROP, 7)]);
    offer(&mut h, ann, 0, 1, 0);
    offer(&mut h, ann, 1, 4, 1);
    let before = bag(&h, ann);
    let bonuses = |h: &mut Harness, slot, onto| {
        let change = m2_protocol::profile::openm2::ChangeBonuses {
            slot,
            used: DROP,
            onto,
            vnum: BLADE,
        };
        h.send(ann, ClientMessage::ChangeBonuses(change));
    };
    let tries: [&dyn Fn(&mut Harness); 12] = [
        &|h| h.use_item(ann, 0),
        &|h| h.use_item(ann, 1),
        &|h| h.move_item(ann, 1, 30),
        &|h| h.move_item(ann, 2, 1),
        &|h| h.drop_item(ann, 1, 1),
        &|h| h.give_item(ann, KEEPER, 0),
        &|h| h.use_item_on_item(ann, 2, 0),
        &|h| h.sell(ann, 1, 1),
        &|h| h.upgrade(ann, Some(KEEPER), None, 0, BLADE),
        // An upgrade's scroll is used up as much as its item.
        &|h| h.upgrade(ann, None, Some(1), 2, DROP),
        // So is what would change the bonuses of one.
        &|h| bonuses(h, 2, 0),
        &|h| bonuses(h, 1, 2),
    ];
    for (n, touch) in tries.iter().enumerate() {
        h.say(ann, 0, "between");
        touch(&mut h);
        assert_eq!(last_line(&h, ann), Some("That is in your trade."), "{n}");
        assert_eq!(bag(&h, ann), before, "{n}");
    }
    // What is picked up goes onto her other stack.
    h.drop_item(bob, 0, 7);
    let (vid, _) = h.ground_seen(ann)[0];
    h.pick_up(ann, vid);
    assert_eq!(bag(&h, ann), [(0, BLADE, 1), (1, DROP, 20), (2, DROP, 12)]);
    // The rest of her bag is hers to use, and all of it once it is over.
    h.move_item(ann, 2, 30);
    assert_eq!(bag(&h, ann), [(0, BLADE, 1), (1, DROP, 20), (30, DROP, 12)]);
    close_trade(&mut h, ann);
    h.move_item(ann, 1, 31);
    assert_eq!(
        bag(&h, ann),
        [(0, BLADE, 1), (30, DROP, 12), (31, DROP, 20)]
    );
}

#[test]
fn a_full_bag_still_swaps_one_for_one() {
    let mut h = harness(|_| {});
    let full = |vnum| (0..90).map(|slot| item(slot, vnum, 1)).collect::<Vec<_>>();
    let (ann, bob) = two(&mut h, &full(HEIRLOOM), &[]);
    // Nothing of hers can go, and his pebble has no room: both hear so, and
    // the trade stays open for both to change it.
    close_trade(&mut h, ann);
    let cid = player(&mut h, "Cid", &full(PEBBLE), 0);
    let dee = player(&mut h, "Dee", &[item(0, BLADE, 1), item(1, DROP, 2)], 0);
    ask(&mut h, cid, dee);
    answer(&mut h, dee, "Cid", true);
    offer(&mut h, dee, 1, 2, 0);
    accept(&mut h, cid);
    accept(&mut h, dee);
    assert_eq!(notice(&h, cid), said("Dee", NO_ROOM));
    assert_eq!(notice(&h, dee), said("Cid", NO_ROOM_THERE));
    let open = trade(&h, cid).unwrap();
    assert!(!open.ours.accepted && !open.theirs.accepted);
    assert_eq!(bag(&h, dee).len(), 2);
    // With one of hers going there is.
    offer(&mut h, cid, 41, 1, 0);
    accept(&mut h, dee);
    accept(&mut h, cid);
    assert_eq!(ended(&h, cid), Some(DONE));
    assert!(bag(&h, cid).contains(&(41, DROP, 2)));
    assert_eq!(bag(&h, dee), [(0, BLADE, 1), (1, PEBBLE, 1)]);
    let _ = bob;
}

#[test]
fn the_tallest_items_find_room_first() {
    let mut h = harness(|_| {});
    // Free: a column of three from place 0, and place 1. A pebble put away
    // first would take the column's top.
    let taken = |slot: &u16| ![0, 5, 10, 1].contains(slot);
    let anns: Vec<_> = (0..90)
        .filter(taken)
        .map(|slot| item(slot, HEIRLOOM, 1))
        .collect();
    let bobs = [item(0, PEBBLE, 1), item(1, BLADE, 1)];
    let (ann, bob) = two(&mut h, &anns, &bobs);
    offer(&mut h, bob, 0, 1, 0);
    offer(&mut h, bob, 1, 1, 1);
    accept(&mut h, ann);
    accept(&mut h, bob);
    assert_eq!(ended(&h, ann), Some(DONE));
    let hers = bag(&h, ann);
    assert!(hers.contains(&(0, BLADE, 1)) && hers.contains(&(1, PEBBLE, 1)));
    assert_eq!(bag(&h, bob), []);
}

#[test]
fn gold_no_purse_holds_or_no_longer_there() {
    let mut h = harness(|config| config.max_gold = 1_020);
    let (ann, bob) = two(&mut h, &[], &[]);
    offer_gold(&mut h, bob, 21);
    accept(&mut h, ann);
    accept(&mut h, bob);
    assert_eq!(notice(&h, ann), said("Bob", TOO_RICH));
    assert_eq!(notice(&h, bob), said("Ann", TOO_RICH_THERE));
    // Her own gold going makes room for it.
    offer_gold(&mut h, ann, 900);
    // She spends some of it meanwhile: both hear, and she offers what is
    // left.
    h.drop_gold(ann, 400);
    accept(&mut h, ann);
    accept(&mut h, bob);
    assert_eq!(notice(&h, ann), said("Bob", GONE));
    assert_eq!(notice(&h, bob), said("Ann", GONE_THERE));
    let left = trade(&h, bob).unwrap();
    assert_eq!((left.theirs.gold, left.theirs.accepted), (600, false));
    assert_eq!((h.point(ann, GOLD), h.point(bob, GOLD)), (600, 50));
    accept(&mut h, ann);
    accept(&mut h, bob);
    assert_eq!((h.point(ann, GOLD), h.point(bob, GOLD)), (21, 629));
}

#[test]
fn what_ends_a_trade() {
    let mut h = harness(|_| {});
    let (ann, bob) = two(&mut h, &[item(0, PEBBLE, 9)], &[]);
    offer(&mut h, ann, 0, 9, 0);
    offer_gold(&mut h, ann, 100);
    close_trade(&mut h, ann);
    assert_eq!(
        (ended(&h, ann), ended(&h, bob)),
        (Some(WE_CLOSED), Some(THEY_CLOSED))
    );
    assert_eq!(
        (bag(&h, ann), h.point(ann, GOLD)),
        (vec![(0, PEBBLE, 9)], 1_000)
    );
    // Without one, nothing about trades does anything.
    let before = h.sent.len();
    offer(&mut h, ann, 0, 9, 0);
    accept_turn(&mut h, ann, 1);
    close_trade(&mut h, ann);
    assert_eq!(h.sent.len(), before);

    // Walking more than 10 m apart.
    let open = |h: &mut Harness| {
        h.wait(20_000);
        ask(h, bob, ann);
        answer(h, ann, "Bob", true);
        assert!(trade(h, bob).is_some());
    };
    open(&mut h);
    h.go(bob, START, (START.0 + 900, START.1));
    h.tick();
    assert!(trade(&h, bob).is_some());
    h.go(bob, (START.0 + 900, START.1), (START.0 + 1_100, START.1));
    h.tick();
    assert_eq!((ended(&h, ann), ended(&h, bob)), (Some(APART), Some(APART)));
    h.go(bob, (START.0 + 1_100, START.1), START);

    // Leaving for the character list, and a lost connection.
    open(&mut h);
    let before = h.sent.len();
    h.send(bob, ClientMessage::LeaveGame(LeaveGame));
    assert_eq!(ended(&h, ann), Some(THEY_CLOSED));
    let to_bob = h.sent[before..].iter().filter(|(to, _)| *to == bob);
    assert!(
        !to_bob
            .into_iter()
            .any(|(_, m)| matches!(m, ServerMessage::TradeEnded(_)))
    );
    h.select(bob, 0);
    h.enter(bob);
    open(&mut h);
    h.close(ann);
    assert_eq!(ended(&h, bob), Some(THEY_CLOSED));
    assert!(trade(&h, bob).is_none());
}

#[test]
fn a_death_ends_a_trade() {
    let spawns = "format = 1\n\n[[npc]]\nmap = \"test_map\"\nat = [152, 61]\nmonster = 1002\n\n\
                  [[group]]\nmap = \"test_map\"\nat = [150, 64]\nmonster = 1001\n";
    let mut h = harness_in(spawns, |_| {});
    let (ann, bob) = two(&mut h, &[item(0, PEBBLE, 9)], &[]);
    offer(&mut h, ann, 0, 9, 0);
    for _ in 0..200 {
        if ended(&h, ann).is_some() {
            break;
        }
        h.attack(ann, HOPPER);
        h.wait(200);
        h.tick();
    }
    assert_eq!((ended(&h, ann), ended(&h, bob)), (Some(DIED), Some(DIED)));
    // With the death itself, not at a later look: a restart that comes at
    // once finds no trade.
    let told: Vec<&ServerMessage> = h.sent.iter().map(|(_, message)| message).collect();
    let end = told
        .iter()
        .position(|m| matches!(m, ServerMessage::TradeEnded(_)));
    let died = told
        .iter()
        .position(|m| matches!(m, ServerMessage::EntityDied(_)));
    assert!(end.unwrap() < died.unwrap());
}

/// Gives `a`'s pebbles from place 0 to `b`, for nothing.
fn give(h: &mut Harness, (a, a_name): (ConnId, &str), b: ConnId) {
    ask(h, a, b);
    answer(h, b, a_name, true);
    offer(h, a, 0, 9, 0);
    accept(h, a);
    accept(h, b);
    assert_eq!(ended(h, a), Some(DONE));
}

/// How each player's save under way that is held writes it, by name.
fn held(h: &Harness) -> Vec<Vec<&str>> {
    h.held
        .iter()
        .map(|(_, what)| match what {
            StoreRequest::SaveTogether { saves } => {
                saves.iter().map(|s| s.character.name.as_str()).collect()
            }
            StoreRequest::SaveCharacter { save } => vec![save.character.name.as_str()],
            other => panic!("held {other:?}"),
        })
        .collect()
}

#[test]
fn players_are_saved_together_until_their_trade_is_stored() {
    let mut h = harness(|_| {});
    let (ann, bob) = two(&mut h, &[item(0, PEBBLE, 9)], &[]);
    close_trade(&mut h, ann);
    h.hold_saves = true;
    give(&mut h, (ann, "Ann"), bob);
    // Bob leaves before that save lands: his own would have the pebbles
    // twice in storage, were it alone and the first to land.
    h.send(bob, ClientMessage::LeaveGame(LeaveGame));
    assert_eq!(held(&h), [["Ann", "Bob"], ["Ann", "Bob"]]);
    // The later one lands: both have what they have, and the earlier one is
    // nothing new. Only then is he told his characters.
    h.land(1, true);
    assert_eq!(stored(&h, "Ann").0, []);
    assert_eq!(stored(&h, "Bob").0, [(0, PEBBLE, 9)]);
    h.land(0, true);
    assert_eq!(stored(&h, "Bob").0, [(0, PEBBLE, 9)]);
    h.select(bob, 0);
    h.enter(bob);
    assert_eq!(bag(&h, bob), [(0, PEBBLE, 9)]);
    // From then on each is saved alone.
    h.send(ann, ClientMessage::LeaveGame(LeaveGame));
    assert_eq!(held(&h), [["Ann"]]);
}

#[test]
fn a_trade_that_could_not_be_saved_is_saved_again() {
    let mut h = harness(|_| {});
    let (ann, bob) = two(&mut h, &[item(0, PEBBLE, 9)], &[]);
    let cid = player(&mut h, "Cid", &[], 0);
    close_trade(&mut h, ann);
    h.fail_saves = true;
    give(&mut h, (ann, "Ann"), bob);
    // Ann goes, and Bob gives them on: all three belong together, she as
    // she left.
    h.close(ann);
    give(&mut h, (bob, "Bob"), cid);
    let kept = |h: &Harness| ["Ann", "Bob", "Cid"].map(|name| stored(h, name).0.len());
    assert_eq!(kept(&h), [1, 0, 0]);
    // Not at once, and all in one write.
    h.fail_saves = false;
    h.hold_saves = true;
    h.wait(4_900);
    h.tick();
    assert_eq!(held(&h), Vec::<Vec<&str>>::new());
    h.wait(200);
    h.tick();
    assert_eq!(held(&h), [["Ann", "Bob", "Cid"]]);
    // Once, while it is under way.
    h.wait(10_000);
    h.tick();
    assert_eq!(h.held.len(), 1);
    h.land(0, true);
    assert_eq!(kept(&h), [0, 0, 1]);
    h.wait(10_000);
    h.tick();
    assert_eq!(h.held.len(), 0);
}

#[test]
fn a_player_comes_back_to_what_the_trade_left_it() {
    // To the character list, or signing in again.
    for leaves in [true, false] {
        let mut h = harness(|_| {});
        let (mut ann, bob) = two(&mut h, &[item(0, PEBBLE, 9)], &[]);
        close_trade(&mut h, ann);
        h.fail_saves = true;
        give(&mut h, (ann, "Ann"), bob);
        let lists = |h: &Harness, conn| {
            h.sent
                .iter()
                .filter(|(to, m)| *to == conn && matches!(m, ServerMessage::CharacterList(_)))
                .count()
        };
        let before = if leaves { lists(&h, ann) } else { 0 };
        if leaves {
            h.send(ann, ClientMessage::LeaveGame(LeaveGame));
        } else {
            h.close(ann);
            ann = h.join("Ann");
        }
        h.fail_saves = false;
        // Storage still has the pebbles as hers: she waits until it doesn't.
        assert_eq!(lists(&h, ann), before);
        h.wait(5_000);
        h.tick();
        assert_eq!(lists(&h, ann), before + 1);
        h.select(ann, 0);
        h.enter(ann);
        assert_eq!((bag(&h, ann), bag(&h, bob)), (vec![], vec![(0, PEBBLE, 9)]));
    }
}

#[test]
fn a_server_that_stops_saves_a_trade_that_could_not_be() {
    let mut h = harness(|_| {});
    let (ann, bob) = two(&mut h, &[item(0, PEBBLE, 9)], &[]);
    close_trade(&mut h, ann);
    h.fail_saves = true;
    give(&mut h, (ann, "Ann"), bob);
    h.close(ann);
    h.close(bob);
    assert_eq!(stored(&h, "Ann").0, [(0, PEBBLE, 9)]);
    h.fail_saves = false;
    h.step(Input::Shutdown);
    assert_eq!(stored(&h, "Ann").0, []);
    assert_eq!(stored(&h, "Bob").0, [(0, PEBBLE, 9)]);
}

#[test]
fn why_a_request_comes_to_nothing() {
    let mut h = harness(|config| config.max_trade_asks = 1);
    let ann = player(&mut h, "Ann", &[], 0);
    let bob = player(&mut h, "Bob", &[], 0);
    let cid = player(&mut h, "Cid", &[], 0);

    // Nobody we see, an NPC, or ourselves.
    for vid in [9_999, KEEPER, h.client(ann).vid.unwrap()] {
        h.send(ann, ClientMessage::AskToTrade(AskToTrade { vid }));
        assert_eq!(notice(&h, ann), said("", NOT_FOUND));
    }
    // Declined.
    h.wait(20_000);
    ask(&mut h, ann, bob);
    assert_eq!(notice(&h, ann), said("Bob", SENT));
    answer(&mut h, bob, "Ann", false);
    assert_eq!(notice(&h, ann), said("Bob", DECLINED));
    assert_eq!(notice(&h, bob), None);
    // Asked twice, he is asked once.
    ask(&mut h, ann, bob);
    ask(&mut h, ann, bob);
    assert_eq!(notice(&h, ann), said("Bob", SENT));
    assert_eq!(asked_by(&h, bob), ["Ann", "Ann"]);
    // One waits for him already.
    ask(&mut h, cid, bob);
    assert_eq!(notice(&h, cid), said("Bob", TOO_MANY));
    // Unanswered.
    h.wait(30_000);
    h.tick();
    assert_eq!(notice(&h, ann), said("Bob", UNANSWERED));
    assert_eq!(notice(&h, bob), said("Ann", ENDED));
    answer(&mut h, bob, "Ann", true);
    assert_eq!(notice(&h, bob), said("Ann", ENDED));
    assert!(trade(&h, bob).is_none());
    // Too often.
    for _ in 0..5 {
        ask(&mut h, ann, bob);
        answer(&mut h, bob, "Ann", false);
    }
    ask(&mut h, ann, bob);
    assert_eq!(notice(&h, ann), said("", TOO_MANY));
    // Too far away: as it is asked, and as it is accepted.
    h.wait(20_000);
    ask(&mut h, ann, bob);
    h.go(bob, START, (START.0 + 1_100, START.1));
    answer(&mut h, bob, "Ann", true);
    assert_eq!(notice(&h, ann), said("Bob", TOO_FAR));
    assert_eq!(notice(&h, bob), said("Ann", TOO_FAR));
    h.wait(20_000);
    ask(&mut h, bob, ann);
    assert_eq!(notice(&h, bob), said("Ann", TOO_FAR));
    assert!(trade(&h, ann).is_none() && trade(&h, bob).is_none());
}

#[test]
fn a_player_trades_with_one_at_a_time() {
    let mut h = harness(|_| {});
    let ann = player(&mut h, "Ann", &[], 0);
    let bob = player(&mut h, "Bob", &[], 0);
    let cid = player(&mut h, "Cid", &[], 0);
    ask(&mut h, cid, ann);
    ask(&mut h, bob, ann);
    // Asking back accepts, and who else asked hears that it is over.
    ask(&mut h, ann, bob);
    assert!(trade(&h, ann).is_some() && trade(&h, bob).is_some());
    assert_eq!(notice(&h, cid), said("Ann", UNANSWERED));
    assert_eq!(notice(&h, ann), said("Cid", ENDED));
    ask(&mut h, cid, ann);
    assert_eq!(notice(&h, cid), said("Ann", BUSY));
    // Neither of them asks another.
    ask(&mut h, ann, cid);
    assert_eq!(asked_by(&h, cid), Vec::<String>::new());
    // Nothing of a third player's reaches the trade.
    let before = trade(&h, ann);
    accept_turn(&mut h, cid, 1);
    close_trade(&mut h, cid);
    assert_eq!(trade(&h, ann), before);
}

#[test]
fn a_shop_and_a_trade_are_not_open_together() {
    let mut h = harness(|_| {});
    let ann = player(&mut h, "Ann", &[item(0, PEBBLE, 9)], 1_000);
    let bob = player(&mut h, "Bob", &[], 0);
    h.talk(ann, KEEPER);
    h.buy(ann, 0);
    assert_eq!(h.point(ann, GOLD), 960);
    ask(&mut h, bob, ann);
    answer(&mut h, ann, "Bob", true);
    // The shop is forgotten, and none opens meanwhile.
    h.buy(ann, 0);
    h.talk(ann, KEEPER);
    assert_eq!(
        last_line(&h, ann),
        Some("Finish or close your trade first.")
    );
    h.buy(ann, 0);
    h.sell(ann, 0, 1);
    assert_eq!(h.point(ann, GOLD), 960);
    close_trade(&mut h, ann);
    h.talk(ann, KEEPER);
    h.buy(ann, 0);
    assert_eq!(h.point(ann, GOLD), 920);
}

#[test]
fn outside_the_game_a_trade_message_closes_the_connection() {
    for message in [
        ClientMessage::AskToTrade(AskToTrade { vid: 1 }),
        ClientMessage::AnswerTrade(AnswerTrade {
            name: "Bob".to_owned(),
            accept: true,
        }),
        ClientMessage::OfferItem(OfferItem {
            slot: 0,
            count: 1,
            place: 0,
        }),
        ClientMessage::TakeBackItem(TakeBackItem { place: 0 }),
        ClientMessage::OfferGold(OfferGold { gold: 1 }),
        ClientMessage::AcceptTrade(AcceptTrade { turn: 1 }),
        ClientMessage::CloseTrade(CloseTrade),
    ] {
        let mut h = harness(|_| {});
        let conn = h.join("ann");
        let name = format!("{message:?}");
        h.send(conn, message);
        assert!(h.client(conn).closed, "{name}");
    }
}

/// Something one of three players does about a trade.
#[derive(Debug, Clone)]
enum Act {
    Ask(usize, usize),
    Answer(usize, usize, bool),
    /// The two of them trade, if they can.
    Open(usize, usize),
    Offer(usize, u16, u8, u8),
    TakeBack(usize, u8),
    Gold(usize, u32),
    /// AcceptTrade of the state it was last told, or of the one before.
    Accept(usize, bool),
    /// Both sides of the player's trade accept it.
    BothAccept(usize),
    Close(usize),
    MoveItem(usize, u16, u16, u8),
    /// The player goes to the character list and comes back.
    Rejoin(usize),
    /// Saves are held from now on, or answered at once again.
    HoldSaves(bool),
    /// One of the saves held lands, or fails.
    Land(usize, bool),
    Wait(u16),
}

fn act() -> impl Strategy<Value = Act> {
    let who = 0..3usize;
    let slot = 0..14u16;
    prop_oneof![
        2 => (who.clone(), who.clone()).prop_map(|(a, b)| Act::Ask(a, b)),
        2 => (who.clone(), who.clone(), any::<bool>()).prop_map(|(a, b, y)| Act::Answer(a, b, y)),
        6 => (who.clone(), who.clone()).prop_map(|(a, b)| Act::Open(a, b)),
        20 => (who.clone(), slot.clone(), 1..12u8, 0..13u8)
            .prop_map(|(a, s, c, p)| Act::Offer(a, s, c, p)),
        3 => (who.clone(), 0..12u8).prop_map(|(a, p)| Act::TakeBack(a, p)),
        4 => (who.clone(), 0..700u32).prop_map(|(a, g)| Act::Gold(a, g)),
        4 => (who.clone(), any::<bool>()).prop_map(|(a, stale)| Act::Accept(a, stale)),
        8 => who.clone().prop_map(Act::BothAccept),
        1 => who.clone().prop_map(Act::Close),
        6 => (who.clone(), slot.clone(), slot, 0..12u8)
            .prop_map(|(a, f, t, c)| Act::MoveItem(a, f, t, c)),
        1 => who.prop_map(Act::Rejoin),
        2 => any::<bool>().prop_map(Act::HoldSaves),
        5 => (0..8usize, any::<bool>()).prop_map(|(n, well)| Act::Land(n, well)),
        1 => (0..20_000u16).prop_map(Act::Wait),
    ]
}

/// How many of each item, and how much gold under 0.
fn total(bags: impl Iterator<Item = (Vec<(u16, u32, u8)>, u32)>) -> BTreeMap<u32, u32> {
    let mut all = BTreeMap::new();
    for (items, gold) in bags {
        *all.entry(0).or_default() += gold;
        for (_, vnum, count) in items {
            *all.entry(vnum).or_default() += u32::from(count);
        }
    }
    all
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(200))]

    /// Whatever three players put in, take back, accept and move about, all
    /// their items and gold are there after every step: in their bags as
    /// they were told, and in storage.
    #[test]
    fn random_trades_make_and_lose_nothing(acts in proptest::collection::vec(act(), 1..120)) {
        let mut h = harness(|config| {
            config.trade_ask_burst = 1_000;
            config.max_gold = 1_500;
        });
        let names = ["Ann", "Bob", "Cid"];
        let fill = |n: u8| {
            (0..90u16)
                .filter(|slot| slot % 45 > 14 || slot % 5 == u16::from(n))
                .filter(|slot| *slot < 80 || n != 1)
                .map(|slot| match slot {
                    0..3 => item(slot, BLADE, 1),
                    3..45 => item(slot, PEBBLE, 100 + n),
                    _ => item(slot, DROP, 199),
                })
                .collect::<Vec<_>>()
        };
        let conns = [0u8, 1, 2].map(|n| {
            player(&mut h, names[usize::from(n)], &fill(n), 500 * u32::from(n))
        });
        let known = |h: &Harness| {
            total(conns.iter().map(|conn| (bag(h, *conn), h.point(*conn, GOLD))))
        };
        let kept = |h: &Harness| total(names.iter().map(|name| stored(h, name)));
        let (start, stored_at_start) = (known(&h), kept(&h));
        prop_assert_eq!(&start, &stored_at_start);
        for act in acts {
            match act {
                Act::Ask(a, b) => ask(&mut h, conns[a], conns[b]),
                Act::Answer(a, b, accept) => answer(&mut h, conns[a], names[b], accept),
                Act::Open(a, b) => {
                    ask(&mut h, conns[a], conns[b]);
                    answer(&mut h, conns[b], names[a], true);
                }
                Act::Offer(a, slot, count, place) => offer(&mut h, conns[a], slot, count, place),
                Act::TakeBack(a, place) => take_back(&mut h, conns[a], place),
                Act::Gold(a, gold) => offer_gold(&mut h, conns[a], gold),
                Act::Accept(a, stale) => {
                    let turn = trade(&h, conns[a]).map_or(1, |trade| trade.turn);
                    accept_turn(&mut h, conns[a], turn - u32::from(stale));
                }
                Act::BothAccept(a) => {
                    for conn in conns {
                        let with = trade(&h, conn).filter(|trade| {
                            conn == conns[a] || Some(trade.vid) == h.client(conns[a]).vid
                        });
                        if let Some(trade) = with {
                            accept_turn(&mut h, conn, trade.turn);
                        }
                    }
                }
                Act::Close(a) => close_trade(&mut h, conns[a]),
                Act::MoveItem(a, from, to, count) => h.move_some(conns[a], from, to, count),
                Act::Rejoin(a) => {
                    h.send(conns[a], ClientMessage::LeaveGame(LeaveGame));
                    // It gets its characters once its trades are stored.
                    h.hold_saves = false;
                    while !h.held.is_empty() {
                        h.land(h.held.len() - 1, true);
                        prop_assert_eq!(&kept(&h), &start);
                    }
                    h.wait(5_000);
                    h.tick();
                    h.select(conns[a], 0);
                    h.enter(conns[a]);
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
            prop_assert_eq!(&known(&h), &start);
            prop_assert_eq!(&kept(&h), &start);
            // Both sides of a trade are told the same.
            for conn in conns {
                let Some(ours) = trade(&h, conn) else { continue };
                let other = conns.into_iter().find(|c| h.client(*c).vid == Some(ours.vid));
                let theirs = trade(&h, other.unwrap()).unwrap();
                prop_assert_eq!(Some(theirs.vid), h.client(conn).vid);
                prop_assert_eq!(ours.turn, theirs.turn);
                prop_assert_eq!(ours.ours.gold, theirs.theirs.gold);
                prop_assert_eq!(ours.ours.accepted, theirs.theirs.accepted);
                let items = |side: &m2_protocol::profile::openm2::TradeSide| {
                    let items = side.items.iter();
                    items.map(|i| (i.place, i.vnum, i.count, i.sockets)).collect::<Vec<_>>()
                };
                prop_assert_eq!(items(&ours.ours), items(&theirs.theirs));
            }
        }
    }
}
