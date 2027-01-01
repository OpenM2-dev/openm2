//! Players' own shops (`docs/specs/server/stalls.md`): opening one with what
//! the player's bag holds, looking at it and buying from it, what its owner
//! may not do meanwhile, and what closes it. Random shops of three players,
//! whose saves land late, out of order or not at all, never make or lose an
//! item or gold. The content is made up, by Shinsoo's start.

mod support;

use std::collections::{BTreeMap, BTreeSet};

use m2_content::{Content, Rolled, RolledBonus, Sources, WalkMap, parse};
use m2_protocol::profile::openm2::{
    AcceptTrade, AnswerTrade, AskToTrade, BuyFromStall, Cast, ClientMessage, CloseStall,
    CloseTrade, Emote, GiveItem, InviteToParty, ItemBonus, LeaveGame, OfferItem, OpenStall,
    ServerMessage, StallGood, StallOffer, TrainMount, UseItemOnItem,
};
use m2_server_core::{
    Character, Config, ConnId, Event, Input, StoreRequest, StoredItem, StoredSkill,
};
use proptest::prelude::*;
use support::{Harness, account_of};

/// Shinsoo's start.
const START: (i32, i32) = (475_000, 966_100);
/// The vids of the NPCs that sell and keep the storerooms.
const SELLER: u32 = 1;
const KEEPER: u32 = 2;
const GOLD: u8 = 11;
/// Items: one that opens a shop, one that does and lasts, a blade three
/// places tall, a potion and a pebble that stack, one that may not be given,
/// one that may not be sold by players, a cloak that hides.
const BUNDLE: u32 = 2001;
const SILK: u32 = 2002;
const CLOAK: u32 = 2003;
const BLADE: u32 = 3001;
const DROP: u32 = 3004;
const PEBBLE: u32 = 3005;
const HEIRLOOM: u32 = 3007;
const MARKED: u32 = 3009;
/// What the shops look like.
const LOOK: u16 = 777;
/// ShopRefused's reasons.
const NOT_ENOUGH_GOLD: u8 = 1;
const BAG_FULL: u8 = 2;
const SOLD: u8 = 3;
const TOO_RICH: u8 = 4;

const MONSTERS: &str = r#"format = 1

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
vnum = 2001
name = "Market Bundle"
kind = 3
subtype = 10
flags = 4
stall = 777

[[item]]
vnum = 2002
name = "Silk Bundle"
kind = 16
stall = 777
stall_lasts = true

[[item]]
vnum = 2003
name = "Grey Cloak"
kind = 3
subtype = 13

[[item]]
vnum = 3001
name = "Iron Blade"
kind = 1
size = 3
wear_flags = 16
socket_percent = 2
values = [0, 0, 0, 10, 12, 1]

[[item]]
vnum = 3002
name = "Red Spirit Stone"
kind = 10
wear_flags = 16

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

[[item]]
vnum = 3009
name = "Marked Ware"
anti_flags = 65536
"#;

const SHOPS: &str = "format = 1\n\n[[good]]\nnpc = 1002\nitem = 3004\ncount = 10\nprice = 40\n";
const STOREROOM: &str = "format = 1\n\n[[keeper]]\nnpc = 1003\n";
const MAPS: &str =
    "format = 1\n\n[[map]]\nname = \"test_map\"\nbase = [4600, 9600]\nsize = [256, 256]\n";
const FIELD: &str = "format = 1\n\n[[npc]]\nmap = \"test_map\"\nat = [152, 61]\nmonster = 1002\n\n[[npc]]\nmap = \"test_map\"\nat = [153, 61]\nmonster = 1003\n";

fn content() -> Content {
    let mut sources = Sources::new();
    for (path, text) in [
        ("content.toml", "format = 1\nname = \"stalls\"\n"),
        ("maps.toml", MAPS),
        ("monsters.toml", MONSTERS),
        ("items.toml", ITEMS),
        ("shops.toml", SHOPS),
        ("storeroom.toml", STOREROOM),
        ("spawns/field.toml", FIELD),
    ] {
        sources.insert(path, text).unwrap();
    }
    parse(&sources).unwrap()
}

fn harness(change: impl FnOnce(&mut Config)) -> Harness {
    let mut config = Config::default();
    change(&mut config);
    let mut h = Harness::with_content(config, content());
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

/// `name`'s character of Shinsoo with `items` and `gold`, in the list.
fn character(h: &mut Harness, name: &str, items: &[StoredItem], gold: u32) {
    let game = h.join(&name.to_lowercase());
    h.empire(game, 1);
    h.create(game, 0, name, 0);
    h.close(game);
    let character = stored_mut(h, name);
    character.items = items.to_vec();
    character.gold = gold;
}

fn come_in(h: &mut Harness, name: &str) -> ConnId {
    let game = h.join(&name.to_lowercase());
    h.select(game, 0);
    h.enter(game);
    game
}

/// [`character`], in the game.
fn player(h: &mut Harness, name: &str, items: &[StoredItem], gold: u32) -> ConnId {
    character(h, name, items, gold);
    come_in(h, name)
}

fn stored_mut<'a>(h: &'a mut Harness, name: &str) -> &'a mut Character {
    let mut all = h.store.characters.values_mut();
    let (_, character) = all.find(|(_, c)| c.name == name).unwrap();
    character
}

type Places = Vec<(u16, u32, u8)>;

/// What storage holds of `name`: its items by place, and its gold.
fn stored(h: &Harness, name: &str) -> (Places, u32) {
    let mut all = h.store.characters.values();
    let (_, character) = all.find(|(_, c)| c.name == name).unwrap();
    let items = character.items.iter();
    (
        items.map(|i| (i.slot, i.vnum, i.count)).collect(),
        character.gold,
    )
}

/// What `conn` was told its bag holds, by place.
fn bag(h: &Harness, conn: ConnId) -> Places {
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

fn vid(h: &Harness, conn: ConnId) -> u32 {
    h.client(conn).vid.unwrap()
}

fn offer(place: u8, slot: u16, vnum: u32, count: u8, price: u32) -> StallOffer {
    StallOffer {
        place,
        slot,
        vnum,
        count,
        price,
    }
}

/// Opens a shop named `Wares` with the item in `slot`.
fn open(h: &mut Harness, conn: ConnId, slot: u16, goods: &[StallOffer]) {
    open_named(h, conn, slot, "Wares", goods);
}

fn open_named(h: &mut Harness, conn: ConnId, slot: u16, name: &str, goods: &[StallOffer]) {
    let open = OpenStall {
        slot,
        name: name.to_owned(),
        goods: goods.to_vec(),
    };
    h.send(conn, ClientMessage::OpenStall(open));
}

fn close(h: &mut Harness, conn: ConnId) {
    h.send(conn, ClientMessage::CloseStall(CloseStall));
}

/// The look and the sign of `of`'s shop as `conn` knows it, while it is
/// open: a spawn after it takes it away.
fn sign(h: &Harness, conn: ConnId, of: u32) -> Option<(u16, String)> {
    let last = h.sent.iter().rev().find_map(|(to, message)| match message {
        ServerMessage::EntityStall(stall) if *to == conn && stall.vid == of => {
            Some((!stall.name.is_empty()).then(|| (stall.look, stall.name.clone())))
        }
        ServerMessage::EntitySpawn(spawn) if *to == conn && spawn.vid == of => Some(None),
        ServerMessage::EntityRemove(gone) if *to == conn && gone.vid == of => Some(None),
        _ => None,
    });
    last.flatten()
}

fn wares() -> Option<(u16, String)> {
    Some((LOOK, "Wares".to_owned()))
}

/// The number and the goods of the shop `conn` looks at.
fn looks_at(h: &Harness, conn: ConnId) -> Option<(u32, Vec<StallGood>)> {
    let mut seen: Option<(u32, Vec<StallGood>)> = None;
    for (_, message) in h.sent.iter().filter(|(to, _)| *to == conn) {
        match message {
            ServerMessage::StallOpened(opened) => {
                seen = Some((opened.stall, opened.goods.clone()));
            }
            ServerMessage::StallSold(sold) => {
                if let Some((stall, goods)) = &mut seen
                    && *stall == sold.stall
                {
                    goods.retain(|good| good.place != sold.place);
                }
            }
            ServerMessage::StallClosed(closed) => {
                seen.take_if(|(stall, _)| *stall == closed.stall);
            }
            // A trade or its own shop opens in its place.
            ServerMessage::Trade(_) => seen = None,
            ServerMessage::EntityStall(s) if s.vid == vid(h, conn) && !s.name.is_empty() => {
                seen = None;
            }
            ServerMessage::Phase(p) if p.phase < 3 => seen = None,
            _ => {}
        }
    }
    seen
}

/// The vid of whose shop `conn` looked at last.
fn seller(h: &Harness, conn: ConnId) -> Option<u32> {
    h.sent.iter().rev().find_map(|(to, message)| match message {
        ServerMessage::StallOpened(opened) if *to == conn => Some(opened.vid),
        _ => None,
    })
}

/// The places and prices of what the shop `conn` looks at still sells.
fn prices(h: &Harness, conn: ConnId) -> Vec<(u8, u32)> {
    let goods = looks_at(h, conn).map(|(_, goods)| goods);
    let goods = goods.unwrap_or_default().into_iter();
    goods.map(|good| (good.place, good.price)).collect()
}

/// `conn` buys what lies at `place` of the shop it looks at.
fn buy(h: &mut Harness, conn: ConnId, place: u8) {
    let stall = looks_at(h, conn).map_or(0, |(stall, _)| stall);
    buy_from(h, conn, stall, place);
}

fn buy_from(h: &mut Harness, conn: ConnId, stall: u32, place: u8) {
    h.send(
        conn,
        ClientMessage::BuyFromStall(BuyFromStall { stall, place }),
    );
}

/// Why `conn`'s last purchase was refused, after message `from`.
fn refused(h: &Harness, from: usize, conn: ConnId) -> Option<u8> {
    h.sent[from..]
        .iter()
        .rev()
        .find_map(|(to, message)| match message {
            ServerMessage::ShopRefused(refused) if *to == conn => Some(refused.reason),
            _ => None,
        })
}

fn last_line(h: &Harness, conn: ConnId) -> Option<&str> {
    h.sent.iter().rev().find_map(|(to, message)| match message {
        ServerMessage::Chat(chat) if *to == conn => Some(chat.text.as_str()),
        _ => None,
    })
}

const OPEN: &str = "Your shop is open. Click it to see what is left in it, or to close it.";

/// Ann, who sells a blade with a stone in it and a bonus of its own for 300
/// at place 2, and 20
/// potions for 50 at place 0, and Bob with 400 gold.
fn two(h: &mut Harness) -> (ConnId, ConnId) {
    let blade = StoredItem {
        sockets: [3002, 1, 0],
        bonuses: Rolled::of([RolledBonus { kind: 15, value: 7 }]),
        ..item(0, BLADE, 1)
    };
    let anns = [blade, item(1, DROP, 20), item(2, BUNDLE, 2)];
    let ann = player(h, "Ann", &anns, 100);
    let bob = player(h, "Bob", &[item(0, DROP, 190)], 400);
    let goods = [offer(2, 0, BLADE, 1, 300), offer(0, 1, DROP, 20, 50)];
    open(h, ann, 2, &goods);
    (ann, bob)
}

#[test]
fn an_item_that_opens_a_shop_sets_it_up_and_is_used_up() {
    let mut h = harness(|_| {});
    let anns = [item(0, PEBBLE, 9), item(5, BUNDLE, 2), item(6, SILK, 1)];
    let ann = player(&mut h, "Ann", &anns, 0);
    let bob = player(&mut h, "Bob", &[], 0);
    h.use_item(ann, 5);
    let asked = |h: &Harness| match h.sent.last() {
        Some((to, ServerMessage::StallSetUp(set_up))) if *to == ann => Some(set_up.slot),
        _ => None,
    };
    assert_eq!(asked(&h), Some(5));
    // Nothing is used until it opens.
    assert_eq!(bag(&h, ann).len(), 3);
    let goods = [offer(7, 0, PEBBLE, 9, 10)];
    open_named(&mut h, ann, 5, "  Stones  ", &goods);
    let me = vid(&h, ann);
    let stones = Some((LOOK, "Stones".to_owned()));
    assert_eq!(
        (sign(&h, ann, me), sign(&h, bob, me)),
        (stones.clone(), stones)
    );
    assert_eq!(last_line(&h, ann), Some(OPEN));
    assert_eq!(bag(&h, ann), [(0, PEBBLE, 9), (5, BUNDLE, 1), (6, SILK, 1)]);
    let opened = Event::StallOpened {
        conn: ann,
        character: 1,
        goods: 1,
    };
    assert!(h.events.contains(&opened), "{:?}", h.events);

    // Closed, she stands there again, and the last bundle goes too.
    close(&mut h, ann);
    assert_eq!((sign(&h, ann, me), sign(&h, bob, me)), (None, None));
    open(&mut h, ann, 5, &goods);
    assert_eq!(bag(&h, ann), [(0, PEBBLE, 9), (6, SILK, 1)]);
    close(&mut h, ann);
    // The other lasts.
    h.use_item(ann, 6);
    assert_eq!(asked(&h), Some(6));
    open(&mut h, ann, 6, &goods);
    assert_eq!(sign(&h, bob, me), wares());
    assert_eq!(bag(&h, ann), [(0, PEBBLE, 9), (6, SILK, 1)]);

    // Who comes later sees it too, and only once it sees her.
    let cid = player(&mut h, "Cid", &[], 0);
    assert_eq!(sign(&h, cid, me), wares());
    assert_eq!(sign(&h, bob, vid(&h, cid)), None);
}

#[test]
fn buying_changes_both_bags_and_purses_and_storage_at_once() {
    let mut h = harness(|_| {});
    let (ann, bob) = two(&mut h);
    let cid = player(&mut h, "Cid", &[], 0);
    let me = vid(&h, ann);
    for conn in [bob, cid] {
        h.talk(conn, me);
    }
    let (stall, goods) = looks_at(&h, bob).unwrap();
    let blade = StallGood {
        place: 2,
        vnum: BLADE,
        count: 1,
        price: 300,
        sockets: [3002, 1, 0],
        bonuses: vec![ItemBonus { kind: 15, value: 7 }],
    };
    assert_eq!(goods.len(), 2);
    assert_eq!(goods[1], blade);
    assert_eq!(looks_at(&h, cid), Some((stall, goods)));

    let before = h.sent.len();
    buy(&mut h, bob, 2);
    assert_eq!(bag(&h, bob), [(0, DROP, 190), (1, BLADE, 1)]);
    assert_eq!(bag(&h, ann), [(1, DROP, 20), (2, BUNDLE, 1)]);
    assert_eq!((h.point(ann, GOLD), h.point(bob, GOLD)), (400, 100));
    // The stone and the bonus went with it.
    let set = h.sent[before..].iter().find_map(|(to, m)| match m {
        ServerMessage::ItemSet(set) if *to == bob => Some((set.sockets, set.bonuses.clone())),
        _ => None,
    });
    assert_eq!(set, Some((blade.sockets, blade.bonuses)));
    // Everyone that looks sees it gone, and she hears of it.
    assert_eq!(
        (prices(&h, bob), prices(&h, cid)),
        (vec![(0, 50)], vec![(0, 50)])
    );
    assert_eq!(
        last_line(&h, ann),
        Some("Bob bought Iron Blade for 300 gold.")
    );
    let sold = Event::StallSold {
        characters: [1, 2],
        item: BLADE,
        count: 1,
        gold: 300,
    };
    assert!(h.events.contains(&sold), "{:?}", h.events);
    // Both are stored as they are, without either leaving.
    assert_eq!(stored(&h, "Ann"), (bag(&h, ann), 400));
    assert_eq!(stored(&h, "Bob"), (bag(&h, bob), 100));

    // It is there once.
    let before = h.sent.len();
    buy(&mut h, cid, 2);
    assert_eq!(refused(&h, before, cid), Some(SOLD));
    // The potions go onto his stack, and the rest beside it.
    buy(&mut h, bob, 0);
    assert_eq!(bag(&h, bob), [(0, DROP, 200), (1, BLADE, 1), (2, DROP, 10)]);
    assert_eq!((h.point(ann, GOLD), h.point(bob, GOLD)), (450, 50));
    let lines: Vec<&str> = h
        .sent
        .iter()
        .filter_map(|(to, message)| match message {
            ServerMessage::Chat(chat) if *to == ann => Some(chat.text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        lines[lines.len() - 2..],
        [
            "Bob bought 20 Red Drop for 50 gold.",
            "Your shop has sold everything."
        ]
    );
    // Empty, it stays until she closes it.
    assert_eq!(sign(&h, cid, me), wares());
    assert_eq!(prices(&h, cid), []);
    assert!(looks_at(&h, cid).is_some());
}

#[test]
fn why_a_purchase_comes_to_nothing() {
    let mut h = harness(|config| {
        config.max_gold = 1_000;
        config.game_masters = BTreeSet::from([account_of("ann")]);
    });
    let (ann, bob) = two(&mut h);
    let me = vid(&h, ann);
    let nothing = |h: &mut Harness, conn, place, why| {
        let before = h.sent.len();
        let had = (
            bag(h, conn),
            h.point(conn, GOLD),
            bag(h, ann),
            h.point(ann, GOLD),
        );
        buy(h, conn, place);
        let has = (
            bag(h, conn),
            h.point(conn, GOLD),
            bag(h, ann),
            h.point(ann, GOLD),
        );
        assert_eq!(had, has);
        assert_eq!(refused(h, before, conn), why);
    };
    // Not looking at it, he buys nothing, whatever number he names.
    buy_from(&mut h, bob, 1, 2);
    assert_eq!(h.point(bob, GOLD), 400);
    let cid = player(&mut h, "Cid", &[], 49);
    h.talk(cid, me);
    nothing(&mut h, cid, 0, Some(NOT_ENOUGH_GOLD));
    // A place that sells nothing, and one below a tall item.
    nothing(&mut h, cid, 1, Some(SOLD));
    nothing(&mut h, cid, 7, Some(SOLD));
    // No room: the bag is full but for two places one below the other.
    let full: Vec<StoredItem> = (0..90)
        .filter(|slot| *slot != 40 && *slot != 35)
        .map(|slot| item(slot, PEBBLE, 200))
        .collect();
    let dan = player(&mut h, "Dan", &full, 500);
    h.talk(dan, me);
    nothing(&mut h, dan, 2, Some(BAG_FULL));
    // She came to more gold meanwhile, and would carry too much.
    h.say(ann, 0, "/gold 900");
    assert_eq!(h.point(ann, GOLD), 1_000);
    h.talk(bob, me);
    nothing(&mut h, bob, 0, Some(TOO_RICH));
    assert_eq!(
        last_line(&h, ann),
        Some("You can carry no more gold: nobody can buy that.")
    );
    // She buys nothing of her own.
    h.talk(ann, me);
    assert_eq!(prices(&h, ann), [(0, 50), (2, 300)]);
    nothing(&mut h, ann, 0, None);
}

#[test]
fn what_cannot_be_sold() {
    let mut h = harness(|config| config.max_gold = 1_000);
    let anns = [
        item(0, BLADE, 1),
        item(1, BLADE, 1),
        item(2, PEBBLE, 9),
        item(3, HEIRLOOM, 1),
        item(4, MARKED, 1),
        item(20, BUNDLE, 1),
        item(21, BUNDLE, 1),
        item(94, BLADE, 1),
    ];
    let ann = player(&mut h, "Ann", &anns, 100);
    let me = vid(&h, ann);
    let pebbles = offer(0, 2, PEBBLE, 9, 10);
    let blade = |place, slot| offer(place, slot, BLADE, 1, 10);
    let refused = |h: &mut Harness, slot, goods: &[StallOffer], why: Option<&str>| {
        let before = h.sent.len();
        open(h, ann, slot, goods);
        assert_eq!(sign(h, ann, me), None, "{goods:?}");
        assert_eq!(bag(h, ann).len(), anns.len());
        let line = h.sent[before..].iter().find_map(|(_, m)| match m {
            ServerMessage::Chat(chat) => Some(chat.text.as_str()),
            _ => None,
        });
        assert_eq!(line, why, "{goods:?}");
    };
    // With what opens none, or nothing there, or one that is worn.
    let gone = Some("You no longer have what opens your shop.");
    for slot in [0, 50, 94, 500] {
        refused(&mut h, slot, std::slice::from_ref(&pebbles), gone);
    }
    // What may not be given, or sold by players.
    let never = Some("You cannot sell this item in your own shop.");
    refused(&mut h, 20, &[offer(1, 3, HEIRLOOM, 1, 10)], never);
    refused(
        &mut h,
        20,
        &[pebbles.clone(), offer(1, 4, MARKED, 1, 10)],
        never,
    );
    // What opens it; but another like it may be sold.
    let opener = Some("What opens your shop cannot be sold in it.");
    refused(&mut h, 20, &[offer(1, 20, BUNDLE, 1, 10)], opener);
    // Not as the player saw it.
    let changed = Some("Your bag has changed: put your goods in again.");
    for wrong in [
        offer(0, 2, PEBBLE, 8, 10),
        offer(0, 2, DROP, 9, 10),
        offer(0, 60, PEBBLE, 9, 10),
    ] {
        refused(&mut h, 20, &[wrong], changed);
    }
    // More gold than she could carry, with what she has.
    let rich = Some("Your prices come to more gold than you can carry.");
    refused(&mut h, 20, &[offer(0, 2, PEBBLE, 9, 901)], rich);
    let most = [
        offer(0, 2, PEBBLE, 9, u32::MAX),
        offer(1, 0, BLADE, 1, u32::MAX),
    ];
    refused(&mut h, 20, &most, rich);
    // What no client of ours asks for: nothing, no price, one item twice,
    // two in one place or overlapping, off the shop, or worn.
    for wrong in [
        vec![],
        vec![offer(0, 2, PEBBLE, 9, 0)],
        vec![pebbles.clone(), offer(1, 2, PEBBLE, 9, 10)],
        vec![pebbles.clone(), blade(0, 0)],
        vec![blade(0, 0), blade(10, 1)],
        vec![blade(30, 0)],
        vec![offer(40, 2, PEBBLE, 9, 10)],
        vec![blade(0, 94)],
    ] {
        refused(&mut h, 20, &wrong, None);
    }
    for name in ["", "   ", "two\nlines", &"a".repeat(26)] {
        open_named(&mut h, ann, 20, name, std::slice::from_ref(&pebbles));
        assert_eq!(sign(&h, ann, me), None, "{name:?}");
    }
    // All she can carry, side by side to the last place.
    let goods = [
        blade(0, 0),
        blade(29, 1),
        offer(15, 21, BUNDLE, 1, 10),
        offer(1, 2, PEBBLE, 9, 870),
    ];
    open(&mut h, ann, 20, &goods);
    assert_eq!(sign(&h, ann, me), wares());
    assert_eq!(bag(&h, ann).len(), anns.len() - 1);
}

#[test]
fn its_owner_does_nothing_else_while_it_is_open() {
    let mut h = harness(|_| {});
    let (ann, bob) = two(&mut h);
    let (me, him) = (vid(&h, ann), vid(&h, bob));
    let had = (bag(&h, ann), h.point(ann, GOLD));
    let slots = |slot, onto| UseItemOnItem { slot, onto };
    let forbidden = [
        ClientMessage::UseItem(m2_protocol::profile::openm2::UseItem { window: 1, slot: 1 }),
        ClientMessage::MoveItem(m2_protocol::profile::openm2::MoveItem {
            from_window: 1,
            from_slot: 2,
            to_window: 1,
            to_slot: 40,
            count: 0,
        }),
        ClientMessage::PickUp(m2_protocol::profile::openm2::PickUp { vid: 99 }),
        ClientMessage::DropItem(m2_protocol::profile::openm2::DropItem {
            window: 1,
            slot: 2,
            count: 1,
        }),
        ClientMessage::DropGold(m2_protocol::profile::openm2::DropGold { amount: 5 }),
        ClientMessage::GiveItem(GiveItem { vid: 1, slot: 2 }),
        ClientMessage::UseItemOnItem(slots(2, 0)),
        ClientMessage::ChangeSockets(m2_protocol::profile::openm2::ChangeSockets {
            slot: 2,
            used: BUNDLE,
            onto: 0,
            vnum: BLADE,
        }),
        ClientMessage::ChangeBonuses(m2_protocol::profile::openm2::ChangeBonuses {
            slot: 2,
            used: BUNDLE,
            onto: 0,
            vnum: BLADE,
        }),
        ClientMessage::Upgrade(m2_protocol::profile::openm2::Upgrade {
            smith: None,
            scroll: Some(2),
            slot: 0,
            vnum: BLADE,
        }),
        ClientMessage::UseItemOnSkill(m2_protocol::profile::openm2::UseItemOnSkill {
            slot: 2,
            skill: 1,
        }),
        ClientMessage::ShopBuy(m2_protocol::profile::openm2::ShopBuy { position: 0 }),
        ClientMessage::ShopSell(m2_protocol::profile::openm2::ShopSell { slot: 1, count: 1 }),
        ClientMessage::BuyFromStall(BuyFromStall { stall: 1, place: 0 }),
        ClientMessage::Hit(m2_protocol::profile::openm2::Hit { vid: 1, skill: 0 }),
        ClientMessage::UseSkill(m2_protocol::profile::openm2::UseSkill {
            skill: 1,
            target: None,
        }),
        ClientMessage::Cast(Cast { angle: 0 }),
        ClientMessage::RideMount(m2_protocol::profile::openm2::RideMount { ride: true }),
        ClientMessage::TrainMount(TrainMount { vid: 1 }),
        ClientMessage::LearnSkillGroup(m2_protocol::profile::openm2::LearnSkillGroup { vid: 1 }),
        ClientMessage::AskToTrade(AskToTrade { vid: him }),
        ClientMessage::Emote(Emote { emote: 1, vid: 0 }),
        // Another one, an NPC's, and another player's.
        ClientMessage::OpenStall(OpenStall {
            slot: 2,
            name: "More".to_owned(),
            goods: vec![offer(0, 1, DROP, 20, 50)],
        }),
        ClientMessage::Talk(m2_protocol::profile::openm2::Talk { vid: SELLER }),
        ClientMessage::Talk(m2_protocol::profile::openm2::Talk { vid: KEEPER }),
    ];
    for message in forbidden {
        let name = format!("{message:?}");
        let before = h.sent.len();
        h.send(ann, message);
        let told = &h.sent[before..];
        let only_that = matches!(
            told,
            [(to, ServerMessage::Chat(line))] if *to == ann && line.text == "Close your shop first."
        );
        assert!(only_that, "{name}: {told:?}");
    }
    assert_eq!((bag(&h, ann), h.point(ann, GOLD)), had);

    // She walks nowhere: her client is told where she stands.
    for kind in [1, 2, 3] {
        let before = h.sent.len();
        h.walk(ann, kind, START.0 + 300, START.1);
        let refused = h.sent[before..].iter().any(|(to, message)| {
            matches!(message, ServerMessage::MoveRefused(at) if *to == ann && (at.x, at.y) == START)
        });
        assert!(refused, "{kind}");
    }
    let before = h.sent.len();
    h.walk(ann, 0, START.0, START.1);
    assert_eq!(h.sent.len(), before);

    // Others are told that she is busy, but may ask her into a party; and
    // she can talk.
    h.send(bob, ClientMessage::AskToTrade(AskToTrade { vid: me }));
    let busy = |(to, m): &(ConnId, ServerMessage)| matches!(m, ServerMessage::TradeNotice(n) if *to == bob && n.notice == 4);
    assert!(h.sent.iter().any(busy));
    h.send(bob, ClientMessage::Emote(Emote { emote: 51, vid: me }));
    let busy = |(to, m): &(ConnId, ServerMessage)| matches!(m, ServerMessage::EmoteNotice(n) if *to == bob && n.notice == 4);
    assert!(h.sent.iter().any(busy));
    h.send(bob, ClientMessage::InviteToParty(InviteToParty { vid: me }));
    let asked =
        |(to, m): &(ConnId, ServerMessage)| matches!(m, ServerMessage::PartyAsked(_) if *to == ann);
    assert!(h.sent.iter().any(asked));
    h.say(ann, 0, "Buy something!");
    assert_eq!(last_line(&h, bob), Some("Ann: Buy something!"));

    // Cid opens his: she can look at her own meanwhile, not at his. Her own
    // sells her nothing.
    let cid = player(&mut h, "Cid", &[item(0, BLADE, 1), item(1, SILK, 1)], 0);
    open(&mut h, cid, 1, &[offer(0, 0, BLADE, 1, 70)]);
    let his = vid(&h, cid);
    assert_eq!(sign(&h, ann, his), wares());
    h.talk(ann, his);
    assert_eq!(last_line(&h, ann), Some("Close your shop first."));
    h.talk(ann, me);
    // The first shop opened, so the first number.
    assert_eq!(looks_at(&h, ann).unwrap().0, 1);
    buy(&mut h, ann, 0);
    assert_eq!(last_line(&h, ann), Some("Close your shop first."));
    assert_eq!((bag(&h, ann), h.point(ann, GOLD)), had);

    // Closed, all of it is hers to use again.
    close(&mut h, ann);
    h.move_item(ann, 0, 30);
    assert_eq!(
        bag(&h, ann),
        [(1, DROP, 20), (2, BUNDLE, 1), (30, BLADE, 1)]
    );
    h.go(ann, START, (START.0 + 300, START.1));
    h.talk(ann, SELLER);
    assert!(h.sent.iter().any(
        |(to, m)| matches!(m, ServerMessage::ShopOpened(opened) if *to == ann && opened.vid == SELLER)
    ));
}

#[test]
fn a_shop_that_closed_sells_nothing_to_who_looked_at_it() {
    let mut h = harness(|_| {});
    let (ann, bob) = two(&mut h);
    let me = vid(&h, ann);
    h.talk(bob, me);
    let (stall, _) = looks_at(&h, bob).unwrap();
    close(&mut h, ann);
    assert_eq!(looks_at(&h, bob), None);
    buy_from(&mut h, bob, stall, 0);
    // She opens it again, dearer: a purchase meant for the first one, that
    // was on its way, buys nothing at the new price.
    open(&mut h, ann, 2, &[offer(0, 1, DROP, 20, 399)]);
    buy_from(&mut h, bob, stall, 0);
    h.talk(bob, me);
    let (again, _) = looks_at(&h, bob).unwrap();
    assert_ne!(stall, again);
    buy_from(&mut h, bob, stall, 0);
    assert_eq!((h.point(bob, GOLD), h.point(ann, GOLD)), (400, 100));
    buy(&mut h, bob, 0);
    assert_eq!((h.point(bob, GOLD), h.point(ann, GOLD)), (1, 499));

    // Closing none is nothing.
    close(&mut h, bob);
    assert!(!h.client(bob).closed);
    // She looks at her own, and it closes for her too.
    h.talk(ann, me);
    assert!(looks_at(&h, ann).is_some());
    close(&mut h, ann);
    assert_eq!((looks_at(&h, ann), looks_at(&h, bob)), (None, None));
}

#[test]
fn leaving_the_game_closes_it() {
    for leaves in [true, false] {
        let mut h = harness(|_| {});
        let (ann, bob) = two(&mut h);
        let me = vid(&h, ann);
        h.talk(bob, me);
        if leaves {
            h.send(ann, ClientMessage::LeaveGame(LeaveGame));
        } else {
            h.close(ann);
        }
        assert_eq!((looks_at(&h, bob), sign(&h, bob, me)), (None, None));
        assert_eq!(h.server.players(), 1);
        // She comes back with all of it, and without a shop.
        let ann = if leaves { ann } else { h.join("ann") };
        h.select(ann, 0);
        h.enter(ann);
        assert_eq!(bag(&h, ann), [(0, BLADE, 1), (1, DROP, 20), (2, BUNDLE, 1)]);
        assert_eq!(sign(&h, bob, vid(&h, ann)), None);
        h.move_item(ann, 0, 30);
        assert_eq!(bag(&h, ann)[2], (30, BLADE, 1));
    }
    // Who looks leaves: a later sale tells it nothing.
    let mut h = harness(|_| {});
    let (ann, bob) = two(&mut h);
    let cid = player(&mut h, "Cid", &[], 400);
    let me = vid(&h, ann);
    h.talk(bob, me);
    h.talk(cid, me);
    h.send(bob, ClientMessage::LeaveGame(LeaveGame));
    let before = h.sent.len();
    buy(&mut h, cid, 0);
    assert!(h.sent[before..].iter().all(|(to, _)| *to != bob));
}

#[test]
fn it_is_looked_at_from_near() {
    let mut h = harness(|_| {});
    let (ann, bob) = two(&mut h);
    let me = vid(&h, ann);
    // Farther than 5 m he can't talk to her; as near as that he can.
    let far = (START.0 + 600, START.1);
    h.go(bob, START, far);
    h.talk(bob, me);
    assert_eq!(looks_at(&h, bob), None);
    let near = (START.0 + 480, START.1);
    h.go(bob, far, near);
    h.talk(bob, me);
    assert!(looks_at(&h, bob).is_some());
    // He may walk 12 m away and still buy; past that it is closed to him.
    let still = (START.0 + 1_150, START.1);
    h.go(bob, near, still);
    buy(&mut h, bob, 0);
    assert_eq!(h.point(bob, GOLD), 350);
    h.go(bob, still, (START.0 + 1_250, START.1));
    buy(&mut h, bob, 2);
    assert_eq!((h.point(bob, GOLD), looks_at(&h, bob)), (350, None));
    // Nor does a player without one show any, or somebody out of sight.
    let cid = player(&mut h, "Cid", &[], 0);
    h.talk(ann, vid(&h, cid));
    h.talk(cid, 9_999);
    assert_eq!(looks_at(&h, cid), None);
}

#[test]
fn a_player_looks_at_one_shop_at_a_time() {
    let mut h = harness(|_| {});
    let ann = player(&mut h, "Ann", &[item(1, DROP, 20), item(2, BUNDLE, 1)], 100);
    let bobs = [item(0, DROP, 190), item(5, BUNDLE, 1)];
    let bob = player(&mut h, "Bob", &bobs, 400);
    open(&mut h, ann, 2, &[offer(0, 1, DROP, 20, 50)]);
    let me = vid(&h, ann);
    let sees = |h: &mut Harness| {
        h.talk(bob, me);
        assert!(looks_at(h, bob).is_some());
    };
    let gold = |h: &mut Harness, place| {
        buy(h, bob, place);
        h.point(bob, GOLD)
    };
    // Closed by him, for an NPC's shop, or for the storeroom.
    sees(&mut h);
    h.close_shop(bob);
    assert_eq!(gold(&mut h, 0), 400);
    for vid in [SELLER, KEEPER] {
        sees(&mut h);
        h.talk(bob, vid);
        assert_eq!(gold(&mut h, 0), 400);
    }
    // Looking at hers closes the storeroom, and the NPC's shop: a sale to
    // that one is none.
    sees(&mut h);
    let shut = |(to, m): &(ConnId, ServerMessage)| {
        *to == bob && matches!(m, ServerMessage::StoreroomClosed(_))
    };
    assert_eq!(h.sent.iter().filter(|sent| shut(sent)).count(), 1);
    h.talk(bob, SELLER);
    sees(&mut h);
    h.sell(bob, 0, 10);
    assert_eq!(h.point(bob, GOLD), 400);
    // So does setting up his own, which closes the storeroom too.
    h.use_item(bob, 5);
    assert_eq!(gold(&mut h, 0), 400);
    h.talk(bob, KEEPER);
    h.use_item(bob, 5);
    assert_eq!(h.sent.iter().filter(|sent| shut(sent)).count(), 2);
    assert!(matches!(
        h.sent.last(),
        Some((to, ServerMessage::StallSetUp(_))) if *to == bob
    ));
    // A trade closes it, and none opens while he trades.
    let cid = player(&mut h, "Cid", &[], 0);
    trade(&mut h, cid, bob);
    assert_eq!(gold(&mut h, 0), 400);
    h.talk(bob, me);
    assert_eq!(
        last_line(&h, bob),
        Some("Finish or close your trade first.")
    );
    h.send(bob, ClientMessage::CloseTrade(CloseTrade));
    sees(&mut h);
    assert_eq!(gold(&mut h, 0), 350);
}

/// `a` and `b` trade, if they can.
fn trade(h: &mut Harness, a: ConnId, b: ConnId) {
    let other = vid(h, b);
    h.send(a, ClientMessage::AskToTrade(AskToTrade { vid: other }));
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

#[test]
fn a_shop_and_a_trade_are_not_open_together() {
    let mut h = harness(|_| {});
    let ann = player(&mut h, "Ann", &[item(0, PEBBLE, 9), item(2, BUNDLE, 9)], 0);
    let bob = player(&mut h, "Bob", &[], 0);
    // He asked before she opened it: her answer finds her busy.
    h.send(
        bob,
        ClientMessage::AskToTrade(AskToTrade { vid: vid(&h, ann) }),
    );
    let goods = [offer(0, 0, PEBBLE, 9, 10)];
    open(&mut h, ann, 2, &goods);
    let yes = |name: &str| {
        let name = name.to_owned();
        ClientMessage::AnswerTrade(AnswerTrade { name, accept: true })
    };
    h.send(ann, yes("Bob"));
    let traded = |h: &Harness| {
        h.sent
            .iter()
            .any(|(_, m)| matches!(m, ServerMessage::Trade(_)))
    };
    assert!(!traded(&h));
    close(&mut h, ann);
    // While she trades she sets up none, and opens none.
    trade(&mut h, bob, ann);
    assert!(traded(&h));
    for opens in [true, false] {
        let before = h.sent.len();
        if opens {
            open(&mut h, ann, 2, &goods);
        } else {
            h.use_item(ann, 2);
        }
        assert_eq!(h.sent.len(), before + 1);
        assert_eq!(
            last_line(&h, ann),
            Some("Finish or close your trade first.")
        );
    }
    assert_eq!(sign(&h, bob, vid(&h, ann)), None);
}

#[test]
fn outside_the_game_its_messages_close_the_connection() {
    for message in [
        ClientMessage::OpenStall(OpenStall {
            slot: 0,
            name: "Wares".to_owned(),
            goods: Vec::new(),
        }),
        ClientMessage::CloseStall(CloseStall),
        ClientMessage::BuyFromStall(BuyFromStall { stall: 1, place: 0 }),
    ] {
        let mut h = harness(|_| {});
        let conn = h.join("ann");
        let name = format!("{message:?}");
        h.send(conn, message);
        assert!(h.client(conn).closed, "{name}");
    }
}

#[test]
fn what_it_sells_is_held_until_it_is_sold_or_the_shop_closes() {
    let mut h = harness(|config| {
        config.game_masters = BTreeSet::from([account_of("ann")]);
    });
    let anns = [item(1, DROP, 20), item(2, SILK, 1), item(3, PEBBLE, 5)];
    let ann = player(&mut h, "Ann", &anns, 100);
    let bob = player(&mut h, "Bob", &[], 400);
    let goods = [offer(0, 1, DROP, 20, 50), offer(1, 3, PEBBLE, 5, 7)];
    open(&mut h, ann, 2, &goods);
    h.talk(bob, vid(&h, ann));
    // More of the same that comes to her goes beside what she sells.
    h.say(ann, 0, "/item 3004 10");
    h.say(ann, 0, "/item 3005 3");
    let beside = [
        (0, DROP, 10),
        (1, DROP, 20),
        (2, SILK, 1),
        (3, PEBBLE, 5),
        (4, PEBBLE, 3),
    ];
    assert_eq!(bag(&h, ann), beside);
    buy(&mut h, bob, 0);
    assert_eq!(bag(&h, bob), [(0, DROP, 20)]);
    // A place whose good was sold is any place again: what goes there is
    // added to, the shop still open or closed.
    h.say(ann, 0, "/item 2002");
    assert_eq!(bag(&h, ann)[1], (1, SILK, 1));
    close(&mut h, ann);
    h.move_item(ann, 1, 40);
    h.move_item(ann, 0, 1);
    h.say(ann, 0, "/item 3004 10");
    // And what was not sold is as it was before.
    h.say(ann, 0, "/item 3005 2");
    let after = [
        (1, DROP, 20),
        (2, SILK, 1),
        (3, PEBBLE, 7),
        (4, PEBBLE, 3),
        (40, SILK, 1),
    ];
    assert_eq!(bag(&h, ann), after);
}

/// The world of [`FIELD`] with more in it: a mount to ride, a pond north of
/// the start, a warp by it, and with `foe` a monster beside it that bites.
fn busy_harness(foe: Option<&str>) -> Harness {
    let more_monsters = format!(
        r#"
[[monster]]
vnum = 1001
name = "Grey Hopper"
kind = "monster"
level = 50
hp = 100000
attack_range = 3
aggressive = true
aggressive_sight = 4
{}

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
"#,
        foe.unwrap_or_default()
    );
    let more_items = r#"
[[item]]
vnum = 2011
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
    let warp = "\n[[group]]\nmap = \"test_map\"\nat = [150, 56]\nmonster = 10001\n";
    let hopper = "\n[[group]]\nmap = \"test_map\"\nat = [150, 64]\nmonster = 1001\n";
    let more_spawns = foe.map_or(warp, |_| hopper);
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
            "races.toml",
            "format = 1\n\n[[race]]\nrace = 0\nrun_speed = 4.5\nfalls = { front = [1, 1.5], back = [0.7, 0.5] }\n",
        ),
        (
            "mounts.toml",
            "format = 1\n\n[mount]\nsummon = 2011\n\n[[grade]]\ngrade = 1\nlook = 1201\n\n[[level]]\nlevel = 1\ngrade = 1\nmove_speed = 180\nstamina = 30\n",
        ),
        (
            "fishing.toml",
            "format = 1\n\n[[timing]]\nname = \"always\"\npoints = [[0.0, 100.0]]\n\n[[fish]]\nitem = 2421\ndifficulty = 1\ntiming = \"always\"\n\n[[water]]\nmaps = [\"test_map\"]\ncatch = [{ item = 2421, weight = 1 }]\n",
        ),
        ("storeroom.toml", STOREROOM),
        ("shops.toml", SHOPS),
        ("skills.toml", SKILLS),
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

const SKILLS: &str = r#"format = 1

[[skill]]
vnum = 1
name = "Wide Swing"
job = "warrior"
kind = "melee"
flags = ["attack", "splash"]
point = "hp"
amount = "-(2*atk+10*k)"
sp_cost = "1"
cooldown = "5"
max_hit = 2
splash_range = 3

[[skill]]
vnum = 2
name = "Fire Spirit"
job = "warrior"
kind = "magic"
flags = ["attack", "toggle"]
point = "hp"
amount = "-100"
sp_cost = "1"
cooldown = "1"
target_range = 5

[[skill]]
vnum = 3
name = "Burst"
job = "warrior"
kind = "magic"
flags = ["attack", "selfonly", "splash"]
point = "hp"
amount = "-100"
sp_cost = "1"
cooldown = "1"
max_hit = 1
splash_range = 5
lands = 1
"#;

const GOODS: [StallOffer; 1] = [StallOffer {
    place: 0,
    slot: 0,
    vnum: PEBBLE,
    count: 9,
    price: 10,
}];

#[test]
fn as_it_opens_its_owner_stands_there_on_foot_and_in_sight() {
    let mut h = busy_harness(None);
    let pole = StoredItem {
        sockets: [0, 0, 2411],
        ..item(94, 2401, 1)
    };
    let anns = [
        item(0, PEBBLE, 9),
        item(1, SILK, 1),
        item(2, 2011, 1),
        item(3, CLOAK, 1),
        pole,
    ];
    character(&mut h, "Ann", &anns, 0);
    let mounted = stored_mut(&mut h, "Ann");
    (mounted.mount_level, mounted.mount_stamina) = (1, 30);
    let ann = come_in(&mut h, "Ann");
    let bob = player(&mut h, "Bob", &[], 0);
    let me = vid(&h, ann);
    let shown = |h: &Harness, from: usize, what: &dyn Fn(&ServerMessage) -> bool| {
        h.sent[from..].iter().any(|(to, m)| *to == bob && what(m))
    };
    // Fishing: the line comes in.
    h.send(ann, ClientMessage::Cast(Cast { angle: 180 }));
    let before = h.sent.len();
    open(&mut h, ann, 1, &GOODS);
    assert_eq!(sign(&h, bob, me), wares());
    assert!(shown(
        &h,
        before,
        &|m| matches!(m, ServerMessage::Fishing(f) if f.step != 0)
    ));
    close(&mut h, ann);
    // Riding: she gets off, and the mount is gone.
    h.ride(ann, true);
    let before = h.sent.len();
    open(&mut h, ann, 1, &GOODS);
    assert!(shown(&h, before, &|m| {
        matches!(m, ServerMessage::EntityMount(mount) if mount.look == 0)
    }));
    let summoned = h.sent.iter().rev().find_map(|(to, m)| match m {
        ServerMessage::MountState(state) if *to == ann => Some(state.summoned),
        _ => None,
    });
    assert_eq!(summoned, Some(None));
    close(&mut h, ann);
    // With the mount beside her, that goes too.
    h.use_item(ann, 2);
    let pony = h.sent.iter().rev().find_map(|(to, m)| match m {
        ServerMessage::EntitySpawn(spawn) if *to == bob && spawn.race == 1201 => Some(spawn.vid),
        _ => None,
    });
    let before = h.sent.len();
    open(&mut h, ann, 1, &GOODS);
    assert!(shown(&h, before, &|m| {
        matches!(m, ServerMessage::EntityRemove(gone) if Some(gone.vid) == pony)
    }));
    close(&mut h, ann);
    // Hidden: she shows.
    h.use_item(ann, 3);
    let affects = |h: &Harness| {
        h.sent.iter().rev().find_map(|(to, m)| match m {
            ServerMessage::EntityUpdate(update) if *to == bob && update.vid == me => {
                Some(update.affects)
            }
            _ => None,
        })
    };
    assert_ne!(affects(&h), Some(0));
    open(&mut h, ann, 1, &GOODS);
    assert_eq!(affects(&h), Some(0));
    close(&mut h, ann);
    // Walking: she stops where she is, for all to see.
    h.walk(ann, 1, START.0 + 1_000, START.1);
    h.wait(1_000);
    let before = h.sent.len();
    open(&mut h, ann, 1, &GOODS);
    let stopped = |m: &ServerMessage| {
        matches!(m, ServerMessage::EntityMove(to) if to.vid == me && to.kind == 0
            && to.x > START.0 && to.x < START.0 + 900)
    };
    assert!(shown(&h, before, &stopped));
}

#[test]
fn no_warp_takes_who_keeps_a_shop_or_looks_at_one() {
    let mut h = busy_harness(None);
    character(&mut h, "Ann", &[item(0, PEBBLE, 9), item(1, SILK, 1)], 0);
    character(&mut h, "Bob", &[], 0);
    // Within 3 m of the warp.
    for name in ["Ann", "Bob"] {
        let stored = stored_mut(&mut h, name);
        (stored.x, stored.y) = (475_000, 965_800);
    }
    let ann = come_in(&mut h, "Ann");
    open(&mut h, ann, 1, &GOODS);
    let bob = come_in(&mut h, "Bob");
    h.talk(bob, vid(&h, ann));
    assert!(looks_at(&h, bob).is_some());
    let warped = |h: &mut Harness| {
        for _ in 0..3 {
            h.wait(600);
            h.tick();
        }
        let warped = h.events.iter().filter_map(|event| match event {
            Event::Warped { conn, .. } => Some(*conn),
            _ => None,
        });
        warped.collect::<Vec<_>>()
    };
    assert_eq!(warped(&mut h), []);
    h.close_shop(bob);
    assert_eq!(warped(&mut h), [bob]);
    close(&mut h, ann);
    assert_eq!(warped(&mut h), [bob, ann]);
}

/// Ticks until `done`, a minute at most.
fn until(h: &mut Harness, mut done: impl FnMut(&Harness) -> bool) {
    for _ in 0..600 {
        if done(h) {
            return;
        }
        h.wait(100);
        h.tick();
    }
    panic!("never");
}

#[test]
fn a_death_closes_it() {
    let mut h = busy_harness(Some("damage = [400, 400]"));
    let ann = player(&mut h, "Ann", &[item(0, PEBBLE, 9), item(1, SILK, 1)], 0);
    open(&mut h, ann, 1, &GOODS);
    let me = vid(&h, ann);
    let bob = player(&mut h, "Bob", &[], 100);
    h.talk(bob, me);
    assert!(looks_at(&h, bob).is_some());
    let died = |h: &Harness| {
        h.sent
            .iter()
            .position(|(_, m)| matches!(m, ServerMessage::EntityDied(d) if d.vid == me))
    };
    until(&mut h, |h| died(h).is_some());
    assert_eq!((looks_at(&h, bob), sign(&h, bob, me)), (None, None));
    // With the death, not after it.
    let closed = h.sent.iter().position(
        |(_, m)| matches!(m, ServerMessage::EntityStall(s) if s.vid == me && s.name.is_empty()),
    );
    assert!(closed.unwrap() < died(&h).unwrap());
    // The dead open none, look at none and buy nothing.
    let cid = player(&mut h, "Cid", &[item(0, PEBBLE, 9), item(1, SILK, 1)], 0);
    let his = vid(&h, cid);
    open(&mut h, cid, 1, &GOODS);
    assert_eq!(sign(&h, ann, his), wares());
    let before = h.sent.len();
    open(&mut h, ann, 1, &GOODS);
    h.talk(ann, his);
    buy_from(&mut h, ann, 2, 0);
    assert_eq!(h.sent.len(), before);
    assert_eq!(bag(&h, ann), [(0, PEBBLE, 9), (1, SILK, 1)]);
}

#[test]
fn none_opens_while_an_attack_skill_runs() {
    let mut h = busy_harness(None);
    character(&mut h, "Ann", &[item(0, PEBBLE, 9), item(1, SILK, 1)], 0);
    let warrior = stored_mut(&mut h, "Ann");
    warrior.level = 5;
    warrior.skill_group = 1;
    warrior.skills = vec![StoredSkill {
        skill: 1,
        level: 1,
        next_read: 0,
    }];
    let ann = come_in(&mut h, "Ann");
    let me = vid(&h, ann);
    h.use_skill(ann, 1, None);
    let not_now = Some("You cannot open your shop now.");
    h.use_item(ann, 1);
    assert_eq!(last_line(&h, ann), not_now);
    open(&mut h, ann, 1, &GOODS);
    assert_eq!((sign(&h, ann, me), last_line(&h, ann)), (None, not_now));
    h.wait(3_100);
    open(&mut h, ann, 1, &GOODS);
    assert_eq!(sign(&h, ann, me), wares());
}

#[test]
fn what_its_owner_started_hits_nothing_while_it_is_open() {
    // The monster comes before the two NPCs there.
    const FOE: u32 = 1;
    const SPIRIT: u8 = 2;
    const BURST: u8 = 3;
    let fighter = |h: &mut Harness| {
        character(h, "Ann", &[item(0, PEBBLE, 9), item(1, SILK, 1)], 0);
        let ann = stored_mut(h, "Ann");
        ann.level = 5;
        ann.skill_group = 1;
        ann.skills = [SPIRIT, BURST]
            .map(|skill| StoredSkill {
                skill,
                level: 1,
                next_read: 0,
            })
            .to_vec();
        come_in(h, "Ann")
    };
    let run = |h: &mut Harness, ms: u64| {
        for _ in 0..ms / 100 {
            h.wait(100);
            h.tick();
        }
    };
    let health = |h: &Harness| h.server.mob_hp(FOE, h.now).unwrap();

    // A skill that stays on rests, and goes on once the shop closes.
    let mut h = busy_harness(Some(""));
    let ann = fighter(&mut h);
    h.set_target(ann, FOE);
    h.use_skill(ann, SPIRIT, None);
    run(&mut h, 4_100);
    let left = health(&h);
    assert!(left < 100_000, "it hits by itself");
    open(&mut h, ann, 1, &GOODS);
    assert_eq!(sign(&h, ann, vid(&h, ann)), wares());
    run(&mut h, 6_100);
    assert_eq!(health(&h), left);
    close(&mut h, ann);
    run(&mut h, 2_100);
    assert!(health(&h) < left);

    // A burst that is due and not done yet as the shop opens: a tick came
    // late.
    for opens in [false, true] {
        let mut h = busy_harness(Some(""));
        let ann = fighter(&mut h);
        h.use_skill(ann, BURST, None);
        h.wait(4_000);
        if opens {
            open(&mut h, ann, 1, &GOODS);
            assert_eq!(sign(&h, ann, vid(&h, ann)), wares());
        }
        run(&mut h, 1_000);
        assert_eq!(health(&h) < 100_000, !opens);
    }
}

#[test]
fn nothing_throws_a_shop_over_but_who_lies_or_is_stunned_opens_none() {
    let thrower = "damage = [1, 1]\nattacks = [{ weight = 1, lands = 0.5, throws = true }]\n";
    let mut h = busy_harness(Some(thrower));
    let ann = player(&mut h, "Ann", &[item(0, PEBBLE, 9), item(1, SILK, 1)], 0);
    let me = vid(&h, ann);
    let thrown = |h: &Harness| {
        let pushed = |(_, m): &&(ConnId, ServerMessage)| matches!(m, ServerMessage::EntityPushed(p) if p.vid == me);
        h.sent.iter().filter(pushed).count()
    };
    let hurt = |h: &Harness| {
        let hit = |(_, m): &&(ConnId, ServerMessage)| matches!(m, ServerMessage::Damage(d) if d.vid == me);
        h.sent.iter().filter(hit).count()
    };
    until(&mut h, |h| thrown(h) == 1);
    let not_now = Some("You cannot open your shop now.");
    open(&mut h, ann, 1, &GOODS);
    assert_eq!((sign(&h, ann, me), last_line(&h, ann)), (None, not_now));
    h.use_item(ann, 1);
    assert_eq!(last_line(&h, ann), not_now);
    // Up again, she opens it, and no blow throws her any more.
    until(&mut h, |h| {
        let since = h.sent.iter().rev().find_map(|(_, m)| match m {
            ServerMessage::EntityPushed(p) if p.vid == me => Some(p.lies),
            _ => None,
        });
        since.is_some() && thrown(h) == 1
    });
    h.wait(1_100);
    open(&mut h, ann, 1, &GOODS);
    assert_eq!(sign(&h, ann, me), wares());
    let (falls, hits) = (thrown(&h), hurt(&h));
    until(&mut h, |h| hurt(h) >= hits + 4);
    assert_eq!(thrown(&h), falls);

    let mut h = busy_harness(Some("damage = [1, 1]\nstun = 100\n"));
    let ann = player(&mut h, "Ann", &[item(0, PEBBLE, 9), item(1, SILK, 1)], 0);
    let me = vid(&h, ann);
    let stunned = |h: &Harness| {
        let last = h.sent.iter().rev().find_map(|(_, m)| match m {
            ServerMessage::EntityUpdate(update) if update.vid == me => Some(update.affects),
            _ => None,
        });
        last.is_some_and(|affects| affects & 8 != 0)
    };
    until(&mut h, stunned);
    open(&mut h, ann, 1, &GOODS);
    assert_eq!((sign(&h, ann, me), last_line(&h, ann)), (None, not_now));
}

#[test]
fn a_sale_is_stored_for_both_or_neither() {
    let mut h = harness(|_| {});
    let (ann, bob) = two(&mut h);
    h.hold_saves = true;
    h.talk(bob, vid(&h, ann));
    buy(&mut h, bob, 2);
    let names: Vec<Vec<&str>> = h
        .held
        .iter()
        .map(|(_, what)| match what {
            StoreRequest::SaveTogether { saves } => {
                saves.iter().map(|s| s.character.name.as_str()).collect()
            }
            other => panic!("held {other:?}"),
        })
        .collect();
    assert_eq!(names, [["Ann", "Bob"]]);
    // It fails; the server stops: both are saved once more, together.
    h.land(0, false);
    h.hold_saves = false;
    h.step(Input::Shutdown);
    assert_eq!(stored(&h, "Ann").1, 400);
    assert_eq!(
        stored(&h, "Bob"),
        (vec![(0, DROP, 190), (1, BLADE, 1)], 100)
    );
}

/// Something one of three players does.
#[derive(Debug, Clone)]
enum Act {
    /// It opens a shop with what lies in these slots of its bag.
    Open(usize, Vec<(u8, u16, u32)>),
    Close(usize),
    /// It looks at the shop of the other.
    Look(usize, usize),
    /// It buys what lies in the n-th place of the one it looks at that sells
    /// something, or, `false`, at that place of the one before.
    Buy(usize, u8, bool),
    MoveItem(usize, u16, u16, u8),
    /// It gives the other what lies in this slot, in a trade.
    Give(usize, usize, u16),
    /// It goes to the character list and comes back.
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
    let good = (0..41u8, slot.clone(), 0..250u32);
    prop_oneof![
        8 => (who.clone(), proptest::collection::vec(good, 1..4)).prop_map(|(a, g)| Act::Open(a, g)),
        2 => who.clone().prop_map(Act::Close),
        8 => (who.clone(), who.clone()).prop_map(|(a, b)| Act::Look(a, b)),
        14 => (who.clone(), 0..4u8, prop::bool::weighted(0.9)).prop_map(|(a, n, now)| Act::Buy(a, n, now)),
        6 => (who.clone(), slot.clone(), slot.clone(), 0..12u8)
            .prop_map(|(a, f, t, c)| Act::MoveItem(a, f, t, c)),
        2 => (who.clone(), who.clone(), slot).prop_map(|(a, b, s)| Act::Give(a, b, s)),
        1 => who.prop_map(Act::Rejoin),
        2 => any::<bool>().prop_map(Act::HoldSaves),
        5 => (0..8usize, any::<bool>()).prop_map(|(n, well)| Act::Land(n, well)),
        1 => (0..20_000u16).prop_map(Act::Wait),
    ]
}

/// How many of each item, and how much gold under 0; what opens shops is
/// used up and doesn't count.
fn total(bags: impl Iterator<Item = (Places, u32)>) -> BTreeMap<u32, u32> {
    let mut all = BTreeMap::new();
    for (items, gold) in bags {
        *all.entry(0).or_default() += gold;
        for (_, vnum, count) in items {
            if vnum != BUNDLE {
                *all.entry(vnum).or_default() += u32::from(count);
            }
        }
    }
    all
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(200))]

    /// Whatever three players sell each other, all their items and gold are
    /// there after every step: in their bags as they were told, and in
    /// storage; and a shop only ever sells what its owner has.
    #[test]
    fn random_shops_make_and_lose_nothing(acts in proptest::collection::vec(act(), 1..120)) {
        let mut h = harness(|config| {
            config.trade_ask_burst = 1_000;
            config.max_gold = 1_500;
        });
        let names = ["Ann", "Bob", "Cid"];
        let fill = |n: u8| {
            let mut items = vec![item(89, BUNDLE, 200), item(3 + u16::from(n), BLADE, 1)];
            items.extend((0..3).map(|k| item(k, PEBBLE, 30 + n)));
            // Little room, for refusals.
            items.extend((45..89).map(|slot| item(slot, DROP, 199 - n)));
            items
        };
        let conns = [0u8, 1, 2].map(|n| {
            player(&mut h, names[usize::from(n)], &fill(n), 500 * u32::from(n))
        });
        let known = |h: &Harness| {
            total(conns.iter().map(|conn| (bag(h, *conn), h.point(*conn, GOLD))))
        };
        let kept = |h: &Harness| total(names.iter().map(|name| stored(h, name)));
        let start = known(&h);
        prop_assert_eq!(&kept(&h), &start);
        for act in acts {
            match act {
                Act::Open(a, goods) => {
                    let has = bag(&h, conns[a]);
                    let goods: Vec<StallOffer> = goods
                        .into_iter()
                        .filter_map(|(place, slot, price)| {
                            let (_, vnum, count) = has.iter().find(|(at, _, _)| *at == slot)?;
                            Some(offer(place, slot, *vnum, *count, price))
                        })
                        .collect();
                    open(&mut h, conns[a], 89, &goods);
                }
                Act::Close(a) => close(&mut h, conns[a]),
                Act::Look(a, b) => h.talk(conns[a], vid(&h, conns[b])),
                Act::Buy(a, n, now) => {
                    let (stall, goods) = looks_at(&h, conns[a]).unwrap_or_default();
                    let place = goods.get(usize::from(n)).map_or(n, |good| good.place);
                    buy_from(&mut h, conns[a], stall.saturating_sub(u32::from(!now)), place);
                }
                Act::MoveItem(a, from, to, count) => h.move_some(conns[a], from, to, count),
                Act::Give(a, b, slot) => {
                    let has = bag(&h, conns[a]);
                    if let Some((_, _, count)) = has.into_iter().find(|(at, _, _)| *at == slot) {
                        trade(&mut h, conns[a], conns[b]);
                        let given = OfferItem { slot, count, place: 0 };
                        h.send(conns[a], ClientMessage::OfferItem(given));
                        let turn = h.sent.iter().rev().find_map(|(to, m)| match m {
                            ServerMessage::Trade(trade) if *to == conns[a] => Some(trade.turn),
                            _ => None,
                        });
                        let turn = turn.unwrap_or_default();
                        for conn in [conns[a], conns[b]] {
                            h.send(conn, ClientMessage::AcceptTrade(AcceptTrade { turn }));
                        }
                        h.send(conns[a], ClientMessage::CloseTrade(CloseTrade));
                    }
                }
                Act::Rejoin(a) => {
                    h.send(conns[a], ClientMessage::LeaveGame(LeaveGame));
                    // It gets its characters once what it sold is stored.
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
            // What each is told is on sale, its owner has.
            for conn in conns {
                let Some((_, goods)) = looks_at(&h, conn) else { continue };
                let owner = conns.into_iter().find(|owner| Some(vid(&h, *owner)) == seller(&h, conn));
                let Some(owner) = owner else {
                    return Err(TestCaseError::fail("a shop of nobody's"));
                };
                let mut has: Vec<(u32, u8)> =
                    bag(&h, owner).into_iter().map(|(_, vnum, count)| (vnum, count)).collect();
                for good in goods {
                    let stack = has.iter().position(|has| *has == (good.vnum, good.count));
                    prop_assert!(stack.is_some(), "{good:?} is not its owner's");
                    has.swap_remove(stack.unwrap_or_default());
                }
            }
        }
    }
}
