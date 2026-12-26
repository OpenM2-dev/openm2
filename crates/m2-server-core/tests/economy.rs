//! Build mode's items (`docs/specs/server/session.md`, "Build mode"): the
//! game masters of a world that lets them build lay items on the ground,
//! and say what a shop sells, what a monster leaves and what new characters
//! start with; it holds at once, storage keeps it, and a restart puts it
//! back. The content is made up: a map around Shinsoo's start with a
//! hopper, a trader, a teacher, a sword, a robe and drops.

mod support;

use std::collections::BTreeSet;

use m2_content::{Content, Sources, parse};
use m2_protocol::profile::openm2::{
    AskEconomy, ClientMessage, LayItem, Loot, LootDrop, ServerMessage, SetLoot, SetShop, SetStart,
    ShopOffer, Start, StartItem,
};
use m2_server_core::{Config, ConnId, Economy, Effect};
use support::{Harness, account_of};

/// Shinsoo's start, where the characters stand.
const START: (i32, i32) = (475_000, 966_100);
/// The vids of the spawn file's hopper and trader: groups come first.
const HOPPER: u32 = 1;
const TRADER: u32 = 2;
/// Gold, as the client numbers points.
const GOLD: u8 = 11;

const MONSTERS: &str = r#"format = 1

[[monster]]
vnum = 101
name = "Grey Hopper"
kind = "monster"
hp = 1
gold = [5, 5]

[[monster]]
vnum = 9001
name = "Trader"
kind = "npc"

[[monster]]
vnum = 9002
name = "Teacher"
kind = "npc"
"#;

/// The sword is no shaman's (anti flag 32), the robe only a shaman's.
const ITEMS: &str = r#"format = 1

[[item]]
vnum = 10
name = "Sword"
size = 2
buy_price = 100
sell_price = 20
wear_flags = 16
anti_flags = 32

[[item]]
vnum = 11
name = "Robe"
size = 2
wear_flags = 1
anti_flags = 28

[[item]]
vnum = 12
name = "Old Sword"
size = 2
sell_price = 75

[[item]]
vnum = 27001
name = "Red Drops"
size = 1
flags = 4
buy_price = 7
sell_price = 1
"#;

const SPAWNS: &str = r#"format = 1

[[group]]
map = "test_map"
at = [150, 63]
monster = 101
respawn = 1

[[npc]]
map = "test_map"
at = [149, 61]
monster = 9001
rotation = 0
"#;

fn content_with(items: &str) -> Content {
    let mut sources = Sources::new();
    for (file, text) in [
        ("content.toml", "format = 1\nname = \"economy\"\n"),
        (
            "maps.toml",
            "format = 1\n\n[[map]]\nname = \"test_map\"\nbase = [4600, 9600]\nsize = [256, 256]\n",
        ),
        ("monsters.toml", MONSTERS),
        ("items.toml", items),
        (
            "teachers.toml",
            "format = 1\n\n[[teacher]]\nnpc = 9002\njob = \"warrior\"\ngroup = 1\n",
        ),
        (
            "shops.toml",
            "format = 1\n\n[[good]]\nnpc = 9001\nitem = 10\n",
        ),
        (
            "drops.toml",
            "format = 1\n\n[[drop]]\nmonster = 101\nitem = 27001\ncount = 2\nchance = 12.5\n",
        ),
        ("start.toml", "format = 1\ngold = 50\n"),
        ("spawns/field.toml", SPAWNS),
    ] {
        sources.insert(file, text).unwrap();
    }
    parse(&sources).unwrap()
}

fn content() -> Content {
    content_with(ITEMS)
}

/// A server whose game master is alice, building or not.
fn harness(building: bool) -> Harness {
    let config = Config {
        game_masters: BTreeSet::from([account_of("alice")]),
        building,
        max_economy: 1,
        wander_every: [1_000_000, 1_000_000],
        ..Config::default()
    };
    let mut h = Harness::with_content(config, content());
    h.quiet_ticks = true;
    h
}

fn offer(vnum: u32, count: u8, price: Option<u32>) -> ShopOffer {
    ShopOffer { vnum, count, price }
}

fn set_shop(h: &mut Harness, conn: ConnId, npc: u32, offers: Option<Vec<ShopOffer>>) {
    h.send(conn, ClientMessage::SetShop(SetShop { npc, offers }));
}

fn set_loot(h: &mut Harness, conn: ConnId, monster: u32, loot: Option<Loot>) {
    h.send(conn, ClientMessage::SetLoot(SetLoot { monster, loot }));
}

fn set_start(h: &mut Harness, conn: ConnId, start: Option<Start>) {
    h.send(conn, ClientMessage::SetStart(SetStart { start }));
}

fn ask(h: &mut Harness, conn: ConnId, kind: u8, number: u32) -> Vec<Effect> {
    h.send(conn, ClientMessage::AskEconomy(AskEconomy { kind, number }))
}

fn loot(gold: [u32; 2], drops: &[(u32, u8, u32)]) -> Loot {
    Loot {
        gold_least: gold[0],
        gold_most: gold[1],
        gold_chance: 1_000_000,
        drops: drops
            .iter()
            .map(|(vnum, count, chance)| LootDrop {
                vnum: *vnum,
                count: *count,
                chance: *chance,
            })
            .collect(),
    }
}

/// An item for those that may use it.
fn start_item(vnum: u32, count: u8) -> StartItem {
    StartItem {
        vnum,
        count,
        races: 0,
        worn: false,
    }
}

/// What `conn` was told of the economy and in info lines, in order.
fn told(h: &Harness, conn: ConnId) -> Vec<String> {
    h.sent
        .iter()
        .filter(|(to, _)| *to == conn)
        .filter_map(|(_, message)| match message {
            ServerMessage::Chat(chat) if chat.kind == 1 => Some(chat.text.clone()),
            ServerMessage::ShopStock(stock) => Some(format!(
                "shop {}{}: {}",
                stock.npc,
                if stock.own { " own" } else { "" },
                stock
                    .goods
                    .iter()
                    .map(|g| format!("{}x{}@{}={}", g.vnum, g.count, g.position, g.price))
                    .collect::<Vec<_>>()
                    .join(" ")
            )),
            ServerMessage::MonsterLoot(told) => Some(format!(
                "loot {}{}: {}-{} at {} {}",
                told.monster,
                if told.own { " own" } else { "" },
                told.loot.gold_least,
                told.loot.gold_most,
                told.loot.gold_chance,
                told.loot
                    .drops
                    .iter()
                    .map(|d| format!("{}x{} at {}", d.vnum, d.count, d.chance))
                    .collect::<Vec<_>>()
                    .join(" ")
            )),
            ServerMessage::CharacterStart(told) => Some(format!(
                "start{}: level {} gold {} {}",
                if told.own { " own" } else { "" },
                told.start.level,
                told.start.gold,
                told.start
                    .items
                    .iter()
                    .map(|i| format!("{}x{} for {:08b} {}", i.vnum, i.count, i.races, i.worn))
                    .collect::<Vec<_>>()
                    .join(" ")
            )),
            _ => None,
        })
        .collect()
}

/// The last ShopOpened `conn` was sent: items and prices.
fn shop_shown(h: &Harness, conn: ConnId) -> Vec<(u32, u32)> {
    h.sent
        .iter()
        .rev()
        .find_map(|(to, message)| match message {
            ServerMessage::ShopOpened(opened) if *to == conn => {
                Some(opened.goods.iter().map(|g| (g.vnum, g.price)).collect())
            }
            _ => None,
        })
        .unwrap_or_default()
}

/// Whether the effects close `conn`.
fn closes(effects: &[Effect], conn: ConnId) -> bool {
    effects
        .iter()
        .any(|effect| matches!(effect, Effect::Close { conn: closed } if *closed == conn))
}

/// The items and gold (1) lying near `conn` that were not in `before`.
fn new_on_ground(h: &Harness, conn: ConnId, before: &[(u32, u32)]) -> Vec<u32> {
    h.ground_seen(conn)
        .into_iter()
        .filter(|seen| !before.contains(seen))
        .map(|(_, vnum)| vnum)
        .collect()
}

#[test]
fn a_shop_sells_what_a_builder_says_at_once() {
    let mut h = harness(true);
    let alice = h.play("alice", "Alice", 1);
    ask(&mut h, alice, 0, 9001);
    h.talk(alice, TRADER);
    assert_eq!(shop_shown(&h, alice), [(10, 100)], "the content's");
    let offers = vec![offer(27_001, 5, None), offer(10, 1, Some(20))];
    set_shop(&mut h, alice, 9001, Some(offers));
    assert_eq!(
        shop_shown(&h, alice),
        [(27_001, 35), (10, 20)],
        "the open shop is shown anew"
    );
    // She buys at the new price.
    let gold = h.point(alice, GOLD);
    h.buy(alice, 0);
    assert_eq!(gold - h.point(alice, GOLD), 35);
    // An empty shop is none; none at all is the content's again.
    set_shop(&mut h, alice, 9001, Some(Vec::new()));
    h.close_shop(alice);
    h.sent.clear();
    h.talk(alice, TRADER);
    assert_eq!(shop_shown(&h, alice), [], "no shop opens");
    set_shop(&mut h, alice, 9001, None);
    h.talk(alice, TRADER);
    assert_eq!(shop_shown(&h, alice), [(10, 100)]);
    assert_eq!(told(&h, alice), ["shop 9001: 10x1@0=100"]);
    assert_eq!(h.store.economy, Economy::default());
}

#[test]
fn a_builder_is_told_what_the_items_that_are_worn_need() {
    let shoes = "\n[[item]]\nvnum = 13\nname = \"Shoes\"\nwear_flags = 4\nlimits = [{ kind = 1, value = 20 }]\n";
    let config = |building| Config {
        game_masters: BTreeSet::from([account_of("alice")]),
        building,
        ..Config::default()
    };
    let told = |building: bool, who: &str, name: &str| -> Vec<(u32, u8, u8)> {
        let content = content_with(&format!("{ITEMS}{shoes}"));
        let mut h = Harness::with_content(config(building), content);
        let conn = h.play(who, name, 1);
        h.sent
            .iter()
            .filter(|(to, _)| *to == conn)
            .filter_map(|(_, message)| match message {
                ServerMessage::Wearables(w) => Some(&w.entries),
                _ => None,
            })
            .flatten()
            .map(|entry| (entry.vnum, entry.races, entry.level))
            .collect()
    };
    // The sword for all but shamans, the robe for them, the shoes from
    // level 20; neither the old sword nor the drops are worn.
    assert_eq!(
        told(true, "alice", "Alice"),
        [
            (10, 0b0111_0111, 0),
            (11, 0b1000_1000, 0),
            (13, 0b1111_1111, 20)
        ]
    );
    assert_eq!(told(true, "bob", "Bob"), [], "not a builder");
    assert_eq!(told(false, "alice", "Alice"), [], "not a world to build");
}

#[test]
fn an_item_without_a_price_of_its_own_costs_what_it_sells_back_for() {
    let mut h = harness(true);
    let alice = h.play("alice", "Alice", 1);
    let offers = vec![offer(12, 1, None), offer(10, 1, None)];
    set_shop(&mut h, alice, 9001, Some(offers));
    h.talk(alice, TRADER);
    assert_eq!(shop_shown(&h, alice), [(12, 75), (10, 100)]);
}

#[test]
fn a_monster_leaves_what_a_builder_says() {
    let mut h = harness(true);
    let alice = h.play("alice", "Alice", 1);
    h.sent.clear();
    ask(&mut h, alice, 1, 101);
    set_loot(
        &mut h,
        alice,
        101,
        Some(loot([0, 0], &[(10, 1, 1_000_000), (27_001, 3, 1)])),
    );
    let before = h.ground_seen(alice);
    h.attack(alice, HOPPER);
    assert_eq!(
        new_on_ground(&h, alice, &before),
        [10],
        "the sword for certain, no gold, the drops one in a million"
    );
    set_loot(&mut h, alice, 101, None);
    assert_eq!(
        told(&h, alice),
        [
            "loot 101: 5-5 at 1000000 27001x2 at 125000",
            "loot 101 own: 0-0 at 1000000 10x1 at 1000000 27001x3 at 1",
            "loot 101: 5-5 at 1000000 27001x2 at 125000",
        ]
    );
}

#[test]
fn new_characters_start_with_what_a_builder_says() {
    let mut h = harness(true);
    let alice = h.play("alice", "Alice", 1);
    ask(&mut h, alice, 2, 0);
    let items = vec![start_item(10, 1), start_item(11, 1), start_item(27_001, 9)];
    let start = Start {
        level: 5,
        gold: 1_000,
        items,
    };
    set_start(&mut h, alice, Some(start));
    assert_eq!(
        told(&h, alice),
        [
            "start: level 1 gold 50 ",
            "start own: level 5 gold 1000 10x1 for 01110111 true 11x1 for 10001000 true \
             27001x9 for 11111111 false"
        ],
        "each for those that may use it, worn where it is worn"
    );
    let bob = h.join("bob");
    h.empire(bob, 1);
    h.create(bob, 0, "Bob", 0);
    let made = h
        .store
        .characters
        .values()
        .map(|(_, c)| c)
        .find(|c| c.name == "Bob")
        .unwrap()
        .clone();
    assert_eq!((made.level, made.gold, made.stat_points), (5, 1_000, 12));
    let items: Vec<_> = made
        .items
        .iter()
        .map(|i| (i.slot, i.vnum, i.count))
        .collect();
    assert_eq!(items, [(0, 27_001, 9), (94, 10, 1)], "a warrior, no robe");
    // Alice, who was there, keeps what she has.
    assert_eq!(h.point(alice, GOLD), 50);
}

#[test]
fn new_characters_wear_what_their_level_may() {
    let items = format!(
        "{ITEMS}\n[[item]]\nvnum = 13\nname = \"Shoes\"\nwear_flags = 4\nlimits = [{{ kind = 1, value = 5 }}]\n"
    );
    let shoes = |level: u8| -> Vec<u16> {
        let config = Config {
            game_masters: BTreeSet::from([account_of("alice")]),
            building: true,
            ..Config::default()
        };
        let mut h = Harness::with_content(config, content_with(&items));
        let alice = h.play("alice", "Alice", 1);
        let start = Start {
            level,
            gold: 0,
            items: vec![start_item(13, 1)],
        };
        set_start(&mut h, alice, Some(start));
        let bob = h.join("bob");
        h.empire(bob, 1);
        h.create(bob, 0, "Bob", 0);
        let made = h.store.characters.values().find(|(_, c)| c.name == "Bob");
        made.unwrap().1.items.iter().map(|i| i.slot).collect()
    };
    assert_eq!(shoes(4), [0], "in the bag: they are for level 5");
    assert!(shoes(5)[0] >= 90, "worn");
}

#[test]
fn an_item_is_laid_on_the_ground_for_anyone() {
    let mut h = harness(true);
    let alice = h.play("alice", "Alice", 1);
    let bob = h.play("bob", "Bob", 1);
    let before = h.ground_seen(bob);
    let lay = |vnum, count, at: (i32, i32)| {
        ClientMessage::LayItem(LayItem {
            vnum,
            count,
            x: at.0,
            y: at.1,
        })
    };
    let near = (START.0 + 100, START.1);
    h.send(alice, lay(27_001, 5, near));
    assert_eq!(new_on_ground(&h, bob, &before), [27_001]);
    let vid = h.ground_seen(bob)[0].0;
    h.pick_up(bob, vid);
    assert!(told(&h, bob).contains(&"You picked up Red Drops (5).".to_owned()));
    h.sent.clear();
    for wrong in [
        lay(5, 1, near),
        lay(1, 1, near),
        lay(10, 2, near),
        lay(27_001, 0, near),
        lay(10, 1, (START.0 + 10_001, START.1)),
        lay(10, 1, (459_000, 966_100)),
    ] {
        h.send(alice, wrong);
    }
    assert_eq!(
        told(&h, alice),
        [
            "No item 5.",
            "No item 1.",
            "Sword comes 1 to 1 at a time.",
            "Red Drops comes 1 to 200 at a time.",
            "That point is too far away.",
            "That point is on no map.",
        ]
    );
}

#[test]
fn what_breaks_a_rule_is_answered_with_why_and_how_it_is() {
    let mut h = harness(true);
    let alice = h.play("alice", "Alice", 1);
    h.sent.clear();
    set_shop(&mut h, alice, 101, Some(Vec::new()));
    set_shop(&mut h, alice, 9001, Some(vec![offer(5, 1, None)]));
    set_shop(&mut h, alice, 9001, Some(vec![offer(10, 1, Some(19))]));
    set_shop(&mut h, alice, 9002, Some(vec![offer(10, 1, None)]));
    set_loot(&mut h, alice, 9001, None);
    set_loot(&mut h, alice, 101, Some(loot([0, 0], &[(10, 1, 0)])));
    set_loot(&mut h, alice, 101, Some(loot([7, 5], &[])));
    let start = |level, items| {
        Some(Start {
            level,
            gold: 0,
            items,
        })
    };
    set_start(&mut h, alice, start(0, Vec::new()));
    set_start(&mut h, alice, start(1, vec![start_item(10, 2)]));
    let content_shop = "shop 9001: 10x1@0=100";
    let content_loot = "loot 101: 5-5 at 1000000 27001x2 at 125000";
    let content_start = "start: level 1 gold 50 ";
    assert_eq!(
        told(&h, alice),
        [
            "No NPC 101.",
            "shop 101: ",
            "No item 5 in items.toml.",
            content_shop,
            "Price 19 is below the 20 it sells back for: players could make gold buying and \
             selling it.",
            content_shop,
            "Npc 9002 teaches skills: it has no shop.",
            "shop 9002: ",
            "No monster 9001.",
            "loot 9001: 0-0 at 1000000 ",
            "Chance 0: a percent above 0 and at most 100.",
            content_loot,
            "Amount [7, 5]: least above most.",
            content_loot,
            "Level 0: it must be from 1 to 254.",
            content_start,
            "Count 2: it must be from 1 to 1 (item 10 does not stack).",
            content_start,
        ]
    );
    // One shop is all this world changes; the one changed may change again.
    h.sent.clear();
    set_shop(&mut h, alice, 9001, Some(Vec::new()));
    set_shop(&mut h, alice, 9002, Some(Vec::new()));
    set_shop(&mut h, alice, 9001, Some(vec![offer(10, 1, None)]));
    assert_eq!(
        told(&h, alice),
        [
            "shop 9001 own: ",
            "This world changes 1 shops at most.",
            "shop 9002: ",
            "shop 9001 own: 10x1@0=100",
        ]
    );
}

#[test]
fn only_a_builder_may_change_it() {
    let start = || ClientMessage::SetStart(SetStart { start: None });
    for (building, subject) in [(true, "bob"), (false, "alice")] {
        let mut h = harness(building);
        let conn = h.play(subject, "Someone", 1);
        let effects = h.send(conn, start());
        assert!(closes(&effects, conn), "{subject}, building {building}");
        assert_eq!(h.store.economy, Economy::default());
    }
    let mut h = harness(true);
    let alice = h.play("alice", "Alice", 1);
    let effects = ask(&mut h, alice, 3, 0);
    assert!(closes(&effects, alice), "a kind that is none");
    // Before the game it is out of turn.
    let mut h = harness(true);
    let alice = h.join("alice");
    let effects = h.send(alice, start());
    assert!(closes(&effects, alice));
}

#[test]
fn it_comes_back_after_a_restart_without_what_the_content_lost() {
    let mut h = harness(true);
    let alice = h.play("alice", "Alice", 1);
    let offers = vec![offer(27_001, 5, None), offer(10, 1, None)];
    set_shop(&mut h, alice, 9001, Some(offers));
    let drops = [(27_001, 1, 1_000_000), (10, 1, 500)];
    set_loot(&mut h, alice, 101, Some(loot([1, 2], &drops)));
    let items = vec![start_item(27_001, 1), start_item(10, 1)];
    let start = Start {
        level: 2,
        gold: 3,
        items,
    };
    set_start(&mut h, alice, Some(start));
    let kept = h.store.economy.clone();
    let asked = |h: &mut Harness| {
        h.sent.clear();
        let alice = h.join("alice");
        h.select(alice, 0);
        h.enter(alice);
        h.sent.clear();
        ask(h, alice, 0, 9001);
        ask(h, alice, 1, 101);
        ask(h, alice, 2, 0);
        told(h, alice)
    };
    h.restart_server(content(), support::EPOCH + 60);
    assert_eq!(
        asked(&mut h),
        [
            "shop 9001 own: 27001x5@0=35 10x1@1=100",
            "loot 101 own: 1-2 at 1000000 27001x1 at 1000000 10x1 at 500",
            "start own: level 2 gold 3 27001x1 for 11111111 false 10x1 for 01110111 true",
        ]
    );
    // The content was imported again, without the drops.
    let without = ITEMS.split("[[item]]\nvnum = 27001").next().unwrap();
    let mut lost = Sources::new();
    for (file, text) in [
        ("content.toml", "format = 1\nname = \"economy\"\n"),
        ("monsters.toml", MONSTERS),
        ("items.toml", without),
    ] {
        lost.insert(file, text).unwrap();
    }
    h.restart_server(parse(&lost).unwrap(), support::EPOCH + 120);
    assert_eq!(
        asked(&mut h),
        [
            "shop 9001 own: 10x1@0=100",
            "loot 101 own: 1-2 at 1000000 10x1 at 500",
            "start own: level 2 gold 3 10x1 for 01110111 true",
        ]
    );
    assert_eq!(h.server.economy(), &kept, "the save keeps it whole");
}
