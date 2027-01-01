//! Duels between two players (`docs/specs/server/duels.md`): asking,
//! agreeing, revenge and what ends one; who may hit whom and where; what a
//! hit, a shot and a skill do to another player; and dying of it, which
//! costs nothing. The content is made up: warriors of level 50 whose blade
//! always rolls 100, 2 m apart.

mod support;

use std::collections::BTreeMap;

use m2_content::{Content, Sources, WalkMap, bonus, parse};
use m2_protocol::profile::openm2::{
    AnswerParty, AskToDuel, CharacterMove, ClientMessage, Damage, EntityPushed, InviteToParty,
    LeaveGame, ServerMessage,
};
use m2_server_core::{Character, Config, ConnId, Event, StateRule, StoredItem, StoredSkill};
use proptest::prelude::*;
use support::Harness;

/// The map's corner, Shinsoo's start on it, and where nobody fights.
const BASE: (i32, i32) = (460_000, 960_000);
const START: (i32, i32) = (475_000, 966_100);
const SQUARE: (i32, i32) = (476_050, 966_150);
/// Move kinds.
const WALK: u8 = 1;
const COMBO: u8 = 3;
/// Points.
const EXP: u8 = 3;
const HP: u8 = 5;
const MAX_HP: u8 = 6;
const SP: u8 = 7;
/// Duel's stages, and why there is none any more.
const NONE: u8 = 0;
const ASKED: u8 = 1;
const ASKS: u8 = 2;
const FIGHT: u8 = 3;
const LOST: u8 = 4;
const WON: u8 = 5;
const IDLE: u8 = 1;
const LEFT: u8 = 2;
const PARTY: u8 = 3;
/// Damage's flags.
const NORMAL: u8 = 1;
const DODGED: u8 = 4;
const BLOCKED: u8 = 8;
const PIERCING: u8 = 16;
const CRITICAL: u8 = 32;
const BURNING: u8 = 128;
/// EntityUpdate's `affects`.
const POISONED: u64 = 1;
const BURNS: u64 = 1 << 1;
const SLOWED: u64 = 1 << 2;
const STUNNED: u64 = 1 << 3;
/// Items.
const BLADE: u32 = 2001;
const BOW: u32 = 2002;
const ARROWS: u32 = 2003;
const MAIL: u32 = 2004;
const BUNDLE: u32 = 2005;
const PEBBLE: u32 = 2006;
/// Where the blade, the mail and the arrows are worn.
const HAND: u16 = 94;
const BODY: u16 = 90;
const QUIVER: u16 = 99;
/// What a swing does without anything that raises or lowers it: 294 of
/// attack less 90 of defence.
const HIT: i32 = 204;

const SKILLS: &str = r#"format = 1

[[skill]]
vnum = 1
name = "Cut"
job = "warrior"
kind = "melee"
flags = ["attack"]
point = "hp"
amount = "-200"

[[skill]]
vnum = 2
name = "Spell"
job = "warrior"
kind = "magic"
flags = ["attack", "fire"]
point = "hp"
amount = "-200"

[[skill]]
vnum = 3
name = "Blaze"
job = "warrior"
kind = "magic"
flags = ["attack", "attack_fire_cont"]
point = "hp"
amount = "-10"

[[skill]]
vnum = 4
name = "Ghosts"
job = "warrior"
kind = "magic"
flags = ["attack", "toggle"]
point = "hp"
amount = "-50"
target_range = 8

[[skill]]
vnum = 5
name = "Burst"
job = "warrior"
kind = "melee"
flags = ["attack", "selfonly", "splash"]
point = "hp"
amount = "-200"
splash_range = 5
lands = 1.0

[[skill]]
vnum = 6
name = "Shield"
job = "warrior"
flags = ["selfonly", "toggle"]
point = "manashield"
amount = "100"
"#;

/// What a shop looks like, and a monster whose first bite kills.
const MONSTERS: &str = r#"format = 1

[[monster]]
vnum = 30000
name = "A stall"
kind = "npc"

[[monster]]
vnum = 1001
name = "Crusher"
kind = "monster"
level = 50
hp = 100000
damage = [50000, 50000]
attack_range = 3
aggressive = true
aggressive_sight = 4
moves = false
"#;

/// The blade's combo: three light swings and one that throws 4 m.
const RACES: &str = r#"format = 1

[[race]]
race = 0
run_speed = 4.5
falls = { front = [1, 1.5], back = [0.7, 0.5] }

[[race.swings]]
weapon = 0
steps = [{ push = 1 }, { push = 0.4 }, {}, { push = 4, throws = true }]
"#;

/// The world: what the blade (and the bow) adds, and what the mail does.
fn content(blade: &[(u8, i32)], mail: &[(u8, i32)]) -> Content {
    let applies = |bonuses: &[(u8, i32)]| {
        let all: Vec<String> = bonuses
            .iter()
            .map(|(kind, value)| format!("{{ kind = {kind}, value = {value} }}"))
            .collect();
        all.join(", ")
    };
    let (blade, mail) = (applies(blade), applies(mail));
    let items = format!(
        r#"format = 1

[[item]]
vnum = {BLADE}
name = "Blade"
kind = 1
wear_flags = 16
values = [0, 0, 0, 100, 100, 0]
applies = [{blade}]

[[item]]
vnum = {BOW}
name = "Bow"
kind = 1
subtype = 2
wear_flags = 16
values = [0, 0, 0, 100, 100, 0]
applies = [{blade}]

[[item]]
vnum = {ARROWS}
name = "Arrows"
kind = 1
subtype = 6
flags = 4
wear_flags = 512

[[item]]
vnum = {MAIL}
name = "Mail"
kind = 2
wear_flags = 1
applies = [{mail}]

[[item]]
vnum = {BUNDLE}
name = "Bundle"
stall = 30000

[[item]]
vnum = {PEBBLE}
name = "Pebble"
flags = 4
"#
    );
    let mut safe = WalkMap::open(256, 256).unwrap();
    let square = (SQUARE.0 - BASE.0) / 100;
    for x in square..square + 3 {
        for y in 55..65 {
            safe.set_blocked(x as u32, y, true);
        }
    }
    let mut sources = Sources::new();
    for (path, text) in [
        ("content.toml", "format = 1\nname = \"duels\"\n"),
        (
            "maps.toml",
            "format = 1\n\n[[map]]\nname = \"test_map\"\nbase = [4600, 9600]\nsize = [256, 256]\nsafe = \"walk/test_map.safe.png\"\n",
        ),
        ("monsters.toml", MONSTERS),
        // Sixty metres east of the start, out of everyone's way.
        (
            "spawns/field.toml",
            "format = 1\n\n[[group]]\nmap = \"test_map\"\nat = [210, 61]\nmonster = 1001\n",
        ),
        ("items.toml", &items),
        ("races.toml", RACES),
        ("skills.toml", SKILLS),
    ] {
        sources.insert(path, text).unwrap();
    }
    sources
        .insert_walk("walk/test_map.safe.png", safe.to_png(None).unwrap())
        .unwrap();
    parse(&sources).unwrap()
}

fn sure(rule: StateRule) -> StateRule {
    StateRule {
        chance: 100,
        ..rule
    }
}

fn harness(blade: &[(u8, i32)], mail: &[(u8, i32)]) -> Harness {
    let config = Config::default();
    let config = Config {
        burning: sure(config.burning),
        duel_ask_burst: 100,
        ..config
    };
    let mut h = Harness::with_content(config, content(blade, mail));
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

/// `name`'s warrior of level 50 in the world, `east` metres east of the
/// start, changed in storage by `change` before it enters.
fn warrior(h: &mut Harness, name: &str, east: i32, change: impl FnOnce(&mut Character)) -> ConnId {
    let first = h.join(name);
    h.empire(first, 1);
    h.create(first, 0, name, 0);
    h.close(first);
    let mut all = h.store.characters.values_mut();
    let (_, character) = all.find(|(_, c)| c.name == name).unwrap();
    character.x = START.0 + 100 * east;
    character.y = START.1;
    character.level = 50;
    (character.st, character.dx, character.ht, character.iq) = (50, 50, 50, 50);
    character.hp = 100_000;
    character.sp = 100_000;
    character.exp = 1_000;
    character.items = vec![item(HAND, BLADE, 1), item(BODY, MAIL, 1)];
    character.skill_group = 1;
    character.skills = (1..=6)
        .map(|skill| StoredSkill {
            skill,
            level: 40,
            next_read: 0,
        })
        .collect();
    change(character);
    let game = h.join(name);
    h.select(game, 0);
    h.enter(game);
    game
}

/// Ann wears the blade and Bob the mail of a world made so, 2 m apart.
fn pair(blade: &[(u8, i32)], mail: &[(u8, i32)]) -> (Harness, ConnId, ConnId) {
    let mut h = harness(blade, mail);
    // Each only what the test gave it.
    let ann = warrior(&mut h, "Ann", 0, |c| c.items.truncate(1));
    let bob = warrior(&mut h, "Bob", 2, |c| {
        c.items.remove(0);
    });
    (h, ann, bob)
}

/// The two, fighting.
fn fighting(blade: &[(u8, i32)], mail: &[(u8, i32)]) -> (Harness, ConnId, ConnId) {
    let (mut h, ann, bob) = pair(blade, mail);
    begin(&mut h, ann, bob);
    (h, ann, bob)
}

fn vid(h: &Harness, conn: ConnId) -> u32 {
    h.client(conn).vid.unwrap()
}

fn ask(h: &mut Harness, conn: ConnId, other: ConnId) {
    let vid = vid(h, other);
    h.send(conn, ClientMessage::AskToDuel(AskToDuel { vid }));
}

/// `a` asks and `b` agrees.
fn begin(h: &mut Harness, a: ConnId, b: ConnId) {
    ask(h, a, b);
    ask(h, b, a);
    assert_eq!(stands(h, a, b), (FIGHT, 0));
}

/// What `conn` was last told of its duel with `other`: the stage and why.
fn stands(h: &Harness, conn: ConnId, other: ConnId) -> (u8, u8) {
    let other = vid(h, other);
    h.sent
        .iter()
        .rev()
        .find_map(|(to, message)| match message {
            ServerMessage::Duel(d) if *to == conn && d.vid == other => Some((d.stage, d.why)),
            _ => None,
        })
        .unwrap_or((NONE, 0))
}

/// How many times `conn` was told of a duel.
fn told(h: &Harness, conn: ConnId) -> usize {
    let duels = h
        .sent
        .iter()
        .filter(|(to, message)| *to == conn && matches!(message, ServerMessage::Duel(_)));
    duels.count()
}

fn last_line(h: &Harness, conn: ConnId) -> &str {
    h.sent
        .iter()
        .rev()
        .find_map(|(to, message)| match message {
            ServerMessage::Chat(chat) if *to == conn => Some(chat.text.as_str()),
            _ => None,
        })
        .unwrap_or_default()
}

fn run_for(h: &mut Harness, ms: u64) {
    for _ in 0..ms / 100 {
        h.wait(100);
        h.tick();
    }
}

/// The Damage `conn` was told of since message `from`: on whom, its flags
/// and how much.
fn damage(h: &Harness, from: usize, conn: ConnId) -> Vec<(u32, u8, i32)> {
    let all = h.sent[from..]
        .iter()
        .filter_map(|(to, message)| match message {
            ServerMessage::Damage(Damage { vid, flags, amount }) if *to == conn => {
                Some((*vid, *flags, *amount))
            }
            _ => None,
        });
    all.collect()
}

/// A swing of `conn` at `other`, half a second after the last, and the
/// damage `conn` was told of.
fn hit(h: &mut Harness, conn: ConnId, other: ConnId) -> Vec<(u8, i32)> {
    let (from, on) = (h.sent.len(), vid(h, other));
    h.wait(500);
    h.attack(conn, on);
    let took = damage(h, from, conn).into_iter();
    took.filter(|(vid, ..)| *vid == on)
        .map(|(_, flags, amount)| (flags, amount))
        .collect()
}

/// What one swing of Ann's does to Bob, with the blade's and the mail's
/// bonuses.
fn swing(blade: &[(u8, i32)], mail: &[(u8, i32)]) -> Vec<(u8, i32)> {
    let (mut h, ann, bob) = fighting(blade, mail);
    hit(&mut h, ann, bob)
}

/// What one hit of `skill` of Ann's does to Bob.
fn cast(blade: &[(u8, i32)], mail: &[(u8, i32)], skill: u8) -> Vec<(u8, i32)> {
    let (mut h, ann, bob) = fighting(blade, mail);
    skill_on(&mut h, ann, bob, skill)
}

fn skill_on(h: &mut Harness, conn: ConnId, other: ConnId, skill: u8) -> Vec<(u8, i32)> {
    let (from, on) = (h.sent.len(), vid(h, other));
    h.wait(500);
    h.use_skill(conn, skill, None);
    h.skill_hit(conn, skill, on);
    let took = damage(h, from, conn).into_iter();
    took.filter(|(vid, ..)| *vid == on)
        .map(|(_, flags, amount)| (flags, amount))
        .collect()
}

/// `a` hits `b` until their duel is won. Returns how many hits it took.
fn beat(h: &mut Harness, a: ConnId, b: ConnId) -> usize {
    (1..100)
        .find(|_| {
            hit(h, a, b);
            stands(h, a, b) == (WON, 0)
        })
        .expect("a hundred hits are enough")
}

/// The last `affects` `to` was told of the character on `of`.
fn affects(h: &Harness, of: ConnId, to: ConnId) -> u64 {
    let of = vid(h, of);
    h.sent
        .iter()
        .rev()
        .find_map(|(conn, message)| match message {
            ServerMessage::EntityUpdate(u) if *conn == to && u.vid == of => Some(u.affects),
            _ => None,
        })
        .unwrap_or(0)
}

fn died(h: &Harness, from: usize, conn: ConnId, to: ConnId) -> bool {
    let who = vid(h, conn);
    h.sent[from..].iter().any(|(conn, message)| {
        *conn == to && matches!(message, ServerMessage::EntityDied(d) if d.vid == who)
    })
}

#[test]
fn one_asks_the_other_agrees_and_they_may_hit_each_other() {
    let (mut h, ann, bob) = pair(&[], &[]);
    let cid = warrior(&mut h, "Cid", 1, |_| {});
    // Nobody hits anyone before.
    assert_eq!(hit(&mut h, ann, bob), []);
    ask(&mut h, ann, bob);
    assert_eq!(
        (stands(&h, ann, bob), stands(&h, bob, ann)),
        ((ASKED, 0), (ASKS, 0))
    );
    assert_eq!(
        (hit(&mut h, ann, bob), hit(&mut h, bob, ann)),
        (vec![], vec![])
    );
    // Asking again is nothing new.
    ask(&mut h, ann, bob);
    assert_eq!((told(&h, ann), told(&h, bob)), (1, 1));
    ask(&mut h, bob, ann);
    assert_eq!(
        (stands(&h, ann, bob), stands(&h, bob, ann)),
        ((FIGHT, 0), (FIGHT, 0))
    );
    // Both see what each hit does.
    let from = h.sent.len();
    assert_eq!(hit(&mut h, ann, bob), [(NORMAL, HIT)]);
    assert_eq!(damage(&h, from, bob), [(vid(&h, bob), NORMAL, HIT)]);
    assert!(!hit(&mut h, bob, ann).is_empty());
    // Nobody else has a part in it.
    assert_eq!((told(&h, cid), hit(&mut h, cid, bob)), (0, vec![]));
    assert_eq!(hit(&mut h, ann, cid), []);
    // Asking while they fight is ignored.
    let told_before = told(&h, ann);
    ask(&mut h, ann, bob);
    assert_eq!(told(&h, ann), told_before);
}

#[test]
fn who_cannot_be_asked_is_said() {
    let (mut h, ann, bob) = pair(&[], &[]);
    h.send(ann, ClientMessage::AskToDuel(AskToDuel { vid: 999 }));
    assert_eq!(last_line(&h, ann), "There is nobody to duel with.");
    let own = vid(&h, ann);
    h.send(ann, ClientMessage::AskToDuel(AskToDuel { vid: own }));
    assert_eq!((told(&h, ann), told(&h, bob)), (0, 0));
    // One that lies dead neither asks nor is asked.
    let (mut h, ann, bob) = fighting(&[], &[]);
    let cid = warrior(&mut h, "Cid", 1, |_| {});
    beat(&mut h, ann, bob);
    ask(&mut h, cid, bob);
    assert_eq!(last_line(&h, cid), "Bob cannot duel now.");
    ask(&mut h, bob, cid);
    assert_eq!((told(&h, cid), stands(&h, bob, cid)), (0, (NONE, 0)));
}

#[test]
fn too_many_requests_are_refused() {
    let mut h = Harness::with_content(
        Config {
            duel_ask_burst: 2,
            max_duel_asks: 2,
            ..Config::default()
        },
        content(&[], &[]),
    );
    let names = ["Ann", "Bob", "Cid", "Dan"];
    let [ann, bob, cid, dan] = names.map(|name| warrior(&mut h, name, 1, |_| {}));
    ask(&mut h, ann, dan);
    ask(&mut h, bob, dan);
    ask(&mut h, cid, dan);
    assert_eq!(last_line(&h, cid), "Dan has too many duels to answer.");
    assert_eq!(stands(&h, dan, cid), (NONE, 0));
    // Two in ten seconds; answering one is none of them.
    ask(&mut h, ann, cid);
    ask(&mut h, ann, bob);
    assert_eq!(
        last_line(&h, ann),
        "You ask for too many duels: wait a moment."
    );
    ask(&mut h, bob, ann);
    ask(&mut h, ann, bob);
    assert_eq!(stands(&h, ann, bob), (FIGHT, 0));
    h.wait(10_000);
    ask(&mut h, cid, bob);
    assert_eq!(stands(&h, bob, cid), (ASKS, 0));
}

#[test]
fn the_loser_lies_for_nothing_and_may_take_revenge() {
    let (mut h, ann, bob) = fighting(&[], &[]);
    let from = h.sent.len();
    beat(&mut h, ann, bob);
    assert!(died(&h, from, bob, ann) && died(&h, from, bob, bob));
    assert_eq!(
        (stands(&h, ann, bob), stands(&h, bob, ann)),
        ((WON, 0), (LOST, 0))
    );
    let winners = h
        .events
        .iter()
        .filter(|event| matches!(event, Event::DuelWon { .. }));
    assert_eq!(winners.count(), 1);
    // It is over until the loser wants more: the winner can't start it.
    ask(&mut h, ann, bob);
    assert_eq!(stands(&h, ann, bob), (WON, 0));
    h.wait(1_000);
    h.restart(bob, false);
    assert_eq!(last_line(&h, bob), "A death in a duel costs no experience.");
    assert_eq!(h.point(bob, EXP), 1_000);
    assert_eq!(hit(&mut h, ann, bob), []);
    // Nor once he is up again.
    ask(&mut h, ann, bob);
    assert_eq!(stands(&h, ann, bob), (WON, 0));
    ask(&mut h, bob, ann);
    assert_eq!(
        (stands(&h, ann, bob), stands(&h, bob, ann)),
        ((FIGHT, 0), (FIGHT, 0))
    );
    assert_eq!(hit(&mut h, ann, bob), [(NORMAL, HIT)]);
}

#[test]
fn only_a_duels_death_costs_nothing() {
    let config = Config {
        death_loss_one_in: 1,
        ..Config::default()
    };
    let mut h = Harness::with_content(config, content(&[], &[]));
    h.quiet_ticks = true;
    let ann = warrior(&mut h, "Ann", 0, |_| {});
    let bob = warrior(&mut h, "Bob", 2, |_| {});
    begin(&mut h, ann, bob);
    beat(&mut h, ann, bob);
    h.restart(bob, false);
    assert_eq!(h.point(bob, EXP), 1_000);
    // Then the Crusher gets him: that one is paid for, and his duel with
    // Ann is as it was.
    h.go(bob, (START.0 + 200, START.1), (START.0 + 5_900, START.1));
    run_for(&mut h, 3_000);
    assert_eq!(h.point(bob, HP), 0, "the Crusher bites");
    h.restart(bob, false);
    assert_eq!(h.point(bob, EXP), 0);
    assert_eq!(stands(&h, bob, ann), (LOST, 0));
}

#[test]
fn a_duel_ends_when_nothing_happens_or_one_leaves() {
    let (mut h, ann, bob) = pair(&[], &[]);
    let idle = Config::default().duel_idle;
    let wait_out = |h: &mut Harness, ms: u64| {
        // Both clients are heard of meanwhile.
        for _ in 0..ms / 10_000 {
            h.wait(10_000);
            h.pong(ann);
            h.pong(bob);
            h.tick();
        }
    };
    ask(&mut h, ann, bob);
    wait_out(&mut h, idle - 10_000);
    assert_eq!(stands(&h, bob, ann), (ASKS, 0));
    wait_out(&mut h, 10_000);
    assert_eq!(
        (stands(&h, ann, bob), stands(&h, bob, ann)),
        ((NONE, IDLE), (NONE, IDLE))
    );
    // A hit begins the wait again.
    begin(&mut h, ann, bob);
    wait_out(&mut h, idle - 10_000);
    hit(&mut h, ann, bob);
    wait_out(&mut h, idle - 10_000);
    assert_eq!(stands(&h, ann, bob), (FIGHT, 0));
    h.send(bob, ClientMessage::LeaveGame(LeaveGame));
    let bobs = h.sent.iter().rev().find_map(|(to, message)| match message {
        ServerMessage::Duel(d) if *to == ann => Some((d.name.clone(), d.stage, d.why)),
        _ => None,
    });
    assert_eq!(bobs, Some(("Bob".to_owned(), NONE, LEFT)));
    let from = h.sent.len();
    h.close(ann);
    assert!(h.sent[from..].is_empty(), "nobody is left to hear of it");
}

#[test]
fn members_of_one_party_do_not_duel() {
    let (mut h, ann, bob) = fighting(&[], &[]);
    let guest = vid(&h, bob);
    h.send(
        ann,
        ClientMessage::InviteToParty(InviteToParty { vid: guest }),
    );
    let answer = AnswerParty {
        name: "Ann".to_owned(),
        accept: true,
    };
    h.send(bob, ClientMessage::AnswerParty(answer));
    assert_eq!(
        (stands(&h, ann, bob), stands(&h, bob, ann)),
        ((NONE, PARTY), (NONE, PARTY))
    );
    assert_eq!(hit(&mut h, ann, bob), []);
    ask(&mut h, bob, ann);
    assert_eq!(
        last_line(&h, bob),
        "You cannot duel with a member of your party."
    );
}

#[test]
fn nobody_fights_where_it_is_safe() {
    let (mut h, ann, bob) = fighting(&[], &[]);
    let lines = |h: &Harness, conn: ConnId| {
        let safe = h.sent.iter().filter(|(to, message)| {
            *to == conn && matches!(message, ServerMessage::Chat(c) if c.text.contains("fight"))
        });
        safe.count()
    };
    // Bob walks into the square, Ann stays beside it.
    let beside = (SQUARE.0 - 150, SQUARE.1);
    h.go(ann, START, beside);
    h.go(bob, (START.0 + 200, START.1), SQUARE);
    h.tick();
    assert_eq!(hit(&mut h, ann, bob), []);
    assert_eq!(last_line(&h, ann), "They stand where nobody fights.");
    assert_eq!(hit(&mut h, bob, ann), []);
    assert_eq!(last_line(&h, bob), "You cannot fight here.");
    assert_eq!(skill_on(&mut h, ann, bob, 1), []);
    // Said once in three seconds.
    for _ in 0..4 {
        hit(&mut h, bob, ann);
    }
    assert_eq!(lines(&h, bob), 1);
    h.wait(1_000);
    hit(&mut h, bob, ann);
    assert_eq!(lines(&h, bob), 2);
    // Their duel is not over for that.
    h.go(bob, SQUARE, beside);
    h.tick();
    assert_eq!(hit(&mut h, ann, bob), [(NORMAL, HIT)]);
}

#[test]
fn who_keeps_a_shop_is_not_hit() {
    use m2_protocol::profile::openm2::{CloseStall, OpenStall, StallOffer};
    let mut h = harness(&[], &[]);
    let ann = warrior(&mut h, "Ann", 0, |_| {});
    let bob = warrior(&mut h, "Bob", 2, |c| {
        c.items.extend([item(0, BUNDLE, 1), item(1, PEBBLE, 5)]);
    });
    begin(&mut h, ann, bob);
    let open = OpenStall {
        slot: 0,
        name: "Pebbles".to_owned(),
        goods: vec![StallOffer {
            place: 0,
            slot: 1,
            vnum: PEBBLE,
            count: 5,
            price: 10,
        }],
    };
    h.send(bob, ClientMessage::OpenStall(open));
    assert_eq!(hit(&mut h, ann, bob), []);
    // Nor is it asked for a duel.
    let cid = warrior(&mut h, "Cid", 1, |_| {});
    ask(&mut h, cid, bob);
    assert_eq!(last_line(&h, cid), "Bob cannot duel now.");
    h.send(bob, ClientMessage::CloseStall(CloseStall));
    assert_eq!(hit(&mut h, ann, bob).len(), 1);
}

#[test]
fn hits_follow_reach_and_rate() {
    let (mut h, ann, bob) = fighting(&[], &[]);
    let on = vid(&h, bob);
    let from = h.sent.len();
    h.wait(1_000);
    // Two at once: the second is too soon.
    h.attack(ann, on);
    h.attack(ann, on);
    assert_eq!(damage(&h, from, ann).len(), 1);
    // Six metres away is too far.
    h.go(bob, (START.0 + 200, START.1), (START.0 + 600, START.1));
    h.tick();
    assert_eq!(hit(&mut h, ann, bob), []);
}

#[test]
fn bonuses_between_players_count() {
    assert_eq!(swing(&[], &[]), [(NORMAL, HIT)]);
    // 294 of attack: 10 % more, 20 % more of that, half of that.
    let human = (bonus::AGAINST_HALF_HUMANS, 10);
    let warriors = (bonus::AGAINST_WARRIORS, 20);
    assert_eq!(swing(&[human], &[]), [(NORMAL, 323 - 90)]);
    assert_eq!(swing(&[human, warriors], &[]), [(NORMAL, 387 - 90)]);
    let less = (bonus::RESIST_WARRIORS, 50);
    assert_eq!(swing(&[human, warriors], &[less]), [(NORMAL, 193 - 90)]);
    // What is against monsters, or other jobs and weapons, does nothing.
    let others = [
        (bonus::AGAINST_MONSTERS, 50),
        (bonus::AGAINST_NINJAS, 50),
        (bonus::AGAINST_UNDEAD, 50),
    ];
    assert_eq!(swing(&others, &[]), [(NORMAL, HIT)]);
    let others = [(bonus::RESIST_SURAS, 50), (bonus::RESIST_DAGGERS, 50)];
    assert_eq!(swing(&[], &others), [(NORMAL, HIT)]);
    assert_eq!(swing(&[], &[(bonus::RESIST_SWORDS, 50)]), [(NORMAL, 102)]);
    assert_eq!(swing(&[], &[(bonus::RESIST_HITS, 10)]), [(NORMAL, 183)]);
    assert_eq!(swing(&[(bonus::HIT_DAMAGE, 50)], &[]), [(NORMAL, 306)]);
    // Defence, by a percent of it: 90 and half of that.
    assert_eq!(swing(&[], &[(bonus::DEFENCE_PERCENT, 50)]), [(NORMAL, 159)]);
}

#[test]
fn luck_and_what_keeps_it_off() {
    let critical = (bonus::CRITICAL, 100);
    let piercing = (bonus::PIERCING, 100);
    assert_eq!(swing(&[critical], &[]), [(NORMAL | CRITICAL, 408)]);
    assert_eq!(
        swing(&[critical], &[(bonus::RESIST_CRITICAL, 100)]),
        [(NORMAL, HIT)]
    );
    assert_eq!(swing(&[piercing], &[]), [(NORMAL | PIERCING, 294)]);
    assert_eq!(
        swing(&[piercing], &[(bonus::RESIST_PIERCING, 100)]),
        [(NORMAL, HIT)]
    );
    // A skill is lucky 27 times in 100 with it, and never against 27.
    let lucky = |mail: &[(u8, i32)]| {
        let (mut h, ann, bob) = fighting(&[critical], mail);
        let mut lucky = 0;
        for _ in 0..30 {
            let [(flags, amount)] = skill_on(&mut h, ann, bob, 1)[..] else {
                panic!("the cut counts");
            };
            assert_eq!(amount, if flags & CRITICAL != 0 { 220 } else { 110 });
            lucky += usize::from(flags & CRITICAL != 0);
            // Nobody dies of it.
            h.restart(bob, false);
            if stands(&h, bob, ann).0 == LOST {
                ask(&mut h, bob, ann);
            }
        }
        lucky
    };
    assert!((2..20).contains(&lucky(&[])), "{}", lucky(&[]));
    assert_eq!(lucky(&[(bonus::RESIST_CRITICAL, 27)]), 0);
}

#[test]
fn skills_meet_what_the_other_resists() {
    assert_eq!(cast(&[], &[], 1), [(NORMAL, 110)]);
    assert_eq!(cast(&[], &[(bonus::RESIST_SKILLS, 50)], 1), [(NORMAL, 55)]);
    assert_eq!(cast(&[], &[(bonus::RESIST_SWORDS, 50)], 1), [(NORMAL, 10)]);
    // A spell works past the defence, and its fire past the mail's.
    assert_eq!(cast(&[], &[], 2), [(NORMAL, 200)]);
    assert_eq!(cast(&[], &[(bonus::RESIST_MAGIC, 50)], 2), [(NORMAL, 100)]);
    assert_eq!(cast(&[], &[(bonus::RESIST_FIRE, 50)], 2), [(NORMAL, 200)]);
    // Blocks, reflection and what counts for swings don't count for skills.
    let swings = [
        (bonus::BLOCK, 100),
        (bonus::RESIST_HITS, 50),
        (bonus::REFLECT, 100),
    ];
    let (mut h, ann, bob) = fighting(&[], &swings);
    let from = h.sent.len();
    assert_eq!(skill_on(&mut h, ann, bob, 2), [(NORMAL, 200)]);
    assert_eq!(damage(&h, from, ann).len(), 1, "nothing comes back");
}

#[test]
fn swings_are_blocked_and_shots_dodged() {
    for (weapon, kind, flag) in [(BLADE, bonus::BLOCK, BLOCKED), (BOW, bonus::DODGE, DODGED)] {
        let mut h = harness(&[], &[(kind, 50)]);
        let ann = warrior(&mut h, "Ann", 0, |c| {
            c.items = vec![item(HAND, weapon, 1), item(QUIVER, ARROWS, 100)];
        });
        let bob = warrior(&mut h, "Bob", 2, |_| {});
        begin(&mut h, ann, bob);
        let (mut avoided, mut landed) = (0, 0);
        for _ in 0..12 {
            h.wait(1_000);
            let before = h.point(bob, HP);
            let from = h.sent.len();
            match hit(&mut h, ann, bob)[..] {
                [(flags, 0)] if flags == flag => {
                    avoided += 1;
                    assert_eq!(h.point(bob, HP), before);
                    // Bob sees that he did.
                    assert_eq!(damage(&h, from, bob), [(vid(&h, bob), flag, 0)]);
                }
                [(NORMAL, HIT)] => landed += 1,
                ref other => panic!("{other:?}"),
            }
        }
        assert!(avoided > 0 && landed > 0, "{avoided} {landed}");
    }
}

#[test]
fn a_shot_uses_an_arrow_and_loses_with_distance() {
    let mut h = harness(&[], &[(bonus::RESIST_ARROWS, 50)]);
    let ann = warrior(&mut h, "Ann", 0, |c| {
        c.items = vec![item(HAND, BOW, 1), item(QUIVER, ARROWS, 2)];
    });
    let bob = warrior(&mut h, "Bob", 15, |c| {
        c.items.remove(0);
    });
    begin(&mut h, ann, bob);
    h.wait(1_000);
    // Half by the mail, half by the 15 m.
    assert_eq!(hit(&mut h, ann, bob), [(NORMAL, 51)]);
    let shown = h.sent.iter().any(|(to, message)| {
        *to == bob && matches!(message, ServerMessage::Projectile(p) if p.target == vid(&h, bob))
    });
    assert!(shown, "Bob sees it fly");
    h.wait(1_000);
    assert_eq!(hit(&mut h, ann, bob).len(), 1);
    h.wait(1_000);
    assert_eq!(hit(&mut h, ann, bob), [], "no arrow is left");
}

#[test]
fn a_swing_comes_back_and_can_kill_who_made_it() {
    let (mut h, ann, bob) = fighting(&[], &[(bonus::REFLECT, 50)]);
    let from = h.sent.len();
    hit(&mut h, ann, bob);
    let (me, him) = (vid(&h, ann), vid(&h, bob));
    let both = [(him, NORMAL, HIT), (me, NORMAL, HIT / 2)];
    assert_eq!(
        (damage(&h, from, ann), damage(&h, from, bob)),
        (both.to_vec(), both.to_vec())
    );
    // Ann dies of her own.
    let mut h = harness(&[], &[(bonus::REFLECT, 50)]);
    let ann = warrior(&mut h, "Ann", 0, |c| {
        c.items.truncate(1);
        c.hp = 50;
    });
    let bob = warrior(&mut h, "Bob", 2, |_| {});
    begin(&mut h, ann, bob);
    hit(&mut h, ann, bob);
    assert_eq!(
        (stands(&h, ann, bob), stands(&h, bob, ann)),
        ((LOST, 0), (WON, 0))
    );
}

#[test]
fn the_dead_throw_nothing_back_and_burn_no_more() {
    let blade = [(bonus::POISON, 100)];
    let mut h = harness(&blade, &[(bonus::REFLECT, 50)]);
    let ann = warrior(&mut h, "Ann", 0, |c| c.items.truncate(1));
    let bob = warrior(&mut h, "Bob", 2, |c| c.hp = 50);
    begin(&mut h, ann, bob);
    let from = h.sent.len();
    hit(&mut h, ann, bob);
    assert_eq!(stands(&h, ann, bob), (WON, 0));
    assert_eq!(damage(&h, from, ann).len(), 1, "only his own");
    assert_eq!(affects(&h, bob, ann) & POISONED, 0);
    let health = h.point(ann, HP);
    run_for(&mut h, 2_000);
    assert!(h.point(ann, HP) >= health);
}

#[test]
fn fire_goes_out_once_who_set_it_is_out_of_sight() {
    let config = Config::default();
    let config = Config {
        burning: StateRule {
            lasts: 60_000,
            ..sure(config.burning)
        },
        view_radius: 1_000,
        view_margin: 200,
        ..config
    };
    let mut h = Harness::with_content(config, content(&[], &[]));
    h.quiet_ticks = true;
    let ann = warrior(&mut h, "Ann", 0, |_| {});
    let bob = warrior(&mut h, "Bob", 2, |_| {});
    begin(&mut h, ann, bob);
    skill_on(&mut h, ann, bob, 3);
    run_for(&mut h, 2_000);
    assert_eq!(affects(&h, bob, bob), BURNS);
    h.go(ann, START, (START.0 - 2_000, START.1));
    h.tick();
    let from = h.sent.len();
    run_for(&mut h, 3_000);
    assert_eq!((affects(&h, bob, bob), damage(&h, from, ann)), (0, vec![]));
    assert_eq!(stands(&h, ann, bob), (FIGHT, 0), "the duel goes on");
}

/// As [`harness`], where fire burns for a minute.
fn long_fire() -> Harness {
    let config = Config::default();
    let config = Config {
        burning: StateRule {
            lasts: 60_000,
            ..sure(config.burning)
        },
        ..config
    };
    let mut h = Harness::with_content(config, content(&[], &[]));
    h.quiet_ticks = true;
    h
}

#[test]
fn fire_takes_nothing_where_nobody_fights() {
    let mut h = long_fire();
    let ann = warrior(&mut h, "Ann", 0, |_| {});
    let bob = warrior(&mut h, "Bob", 2, |_| {});
    begin(&mut h, ann, bob);
    skill_on(&mut h, ann, bob, 3);
    run_for(&mut h, 2_000);
    // It burns on in the square, and takes nothing there.
    h.go(bob, (START.0 + 200, START.1), SQUARE);
    h.tick();
    let from = h.sent.len();
    run_for(&mut h, 3_000);
    assert_eq!(
        (affects(&h, bob, bob), damage(&h, from, bob)),
        (BURNS, vec![])
    );
    // Nor while the one who set it stands there.
    let beside = (SQUARE.0 - 150, SQUARE.1);
    h.go(ann, START, SQUARE);
    h.go(bob, SQUARE, beside);
    h.tick();
    let from = h.sent.len();
    run_for(&mut h, 3_000);
    assert_eq!(damage(&h, from, bob), []);
    h.go(ann, SQUARE, beside);
    run_for(&mut h, 2_000);
    assert!(!damage(&h, from, bob).is_empty(), "outside it does again");
}

#[test]
fn fire_ends_with_the_fight() {
    let mut h = long_fire();
    let ann = warrior(&mut h, "Ann", 0, |_| {});
    let bob = warrior(&mut h, "Bob", 2, |_| {});
    let cid = warrior(&mut h, "Cid", 1, |_| {});
    begin(&mut h, ann, bob);
    begin(&mut h, ann, cid);
    // Who won burns no more of the one who lost, before any revenge.
    skill_on(&mut h, bob, ann, 3);
    assert_eq!(affects(&h, ann, ann), BURNS);
    beat(&mut h, ann, bob);
    assert_eq!(affects(&h, ann, ann), 0);
    // But the fire of another fight burns on.
    skill_on(&mut h, cid, ann, 3);
    h.restart(bob, false);
    ask(&mut h, bob, ann);
    beat(&mut h, ann, bob);
    assert_eq!(affects(&h, ann, ann), BURNS);
    // Coming into one party ends a fight, and its fire, too.
    h.restart(bob, false);
    ask(&mut h, bob, ann);
    skill_on(&mut h, ann, bob, 3);
    assert_eq!(affects(&h, bob, bob), BURNS);
    let guest = vid(&h, bob);
    h.send(
        ann,
        ClientMessage::InviteToParty(InviteToParty { vid: guest }),
    );
    let answer = AnswerParty {
        name: "Ann".to_owned(),
        accept: true,
    };
    h.send(bob, ClientMessage::AnswerParty(answer));
    assert_eq!(stands(&h, ann, bob), (NONE, PARTY));
    assert_eq!((affects(&h, bob, bob), affects(&h, ann, ann)), (0, BURNS));
}

#[test]
fn asking_outside_the_game_closes_the_connection() {
    let (mut h, ann, _) = pair(&[], &[]);
    h.send(ann, ClientMessage::LeaveGame(LeaveGame));
    h.send(ann, ClientMessage::AskToDuel(AskToDuel { vid: 2 }));
    assert!(h.client(ann).closed);
}

#[test]
fn hits_take_mana_and_give_back() {
    let (mut h, ann, bob) = fighting(&[(bonus::MANA_BURN, 100)], &[]);
    let before = h.point(bob, SP);
    hit(&mut h, ann, bob);
    assert_eq!(h.point(bob, SP), before - 50);
    skill_on(&mut h, ann, bob, 1);
    assert_eq!(h.point(bob, SP), before - 50, "a skill burns none");
    // One hit in ten takes half of what it does, from the mana there is.
    let blade = [(bonus::MANA_FROM_HITS, 50), (bonus::HEALTH_FROM_HITS, 50)];
    let mut h = harness(&blade, &[]);
    let ann = warrior(&mut h, "Ann", 0, |c| (c.hp, c.sp) = (100, 0));
    let bob = warrior(&mut h, "Bob", 2, |c| {
        c.items.remove(0);
        (c.ht, c.sp) = (200, 60);
    });
    begin(&mut h, ann, bob);
    let (mut health, mut mana) = (Vec::new(), Vec::new());
    for _ in 0..200 {
        let of = |h: &Harness| (h.point(ann, HP), h.point(ann, SP), h.point(bob, SP));
        let before = of(&h);
        h.wait(200);
        let on = vid(&h, bob);
        h.attack(ann, on);
        let after = of(&h);
        if after.0 > before.0 {
            health.push(after.0 - before.0);
        }
        if after.1 > before.1 {
            mana.push((after.1 - before.1, before.2 - after.2));
        }
        if stands(&h, ann, bob).0 != FIGHT {
            h.restart(bob, false);
            ask(&mut h, bob, ann);
        }
    }
    assert!(!health.is_empty() && !mana.is_empty());
    assert!(mana.iter().all(|(got, lost)| got == lost), "{mana:?}");
    assert_eq!(mana[0].0, 30, "half of the 60 there are");
}

#[test]
fn a_mana_shield_takes_its_part_until_a_lucky_skill_breaks_it() {
    let (mut h, ann, bob) = fighting(&[(bonus::CRITICAL, 100)], &[]);
    h.use_skill(bob, 6, None);
    let mana = h.point(bob, SP);
    // Half of the critical hit goes to his mana.
    assert_eq!(hit(&mut h, ann, bob), [(NORMAL | CRITICAL, 204)]);
    assert_eq!(h.point(bob, SP), mana - 204);
    for _ in 0..60 {
        h.restart(bob, false);
        if stands(&h, bob, ann).0 == LOST {
            panic!("he lives through it");
        }
        let [(flags, amount)] = skill_on(&mut h, ann, bob, 3)[..] else {
            panic!("the spell counts");
        };
        if flags & CRITICAL != 0 {
            assert_eq!(amount, 20, "all of it: the shield broke");
            return;
        }
        assert_eq!(amount, 5);
    }
    panic!("no spell was lucky");
}

#[test]
fn hits_put_states_on_the_other() {
    let blade = [(bonus::POISON, 100), (bonus::SLOW, 100), (bonus::STUN, 100)];
    let (mut h, ann, bob) = fighting(&blade, &[]);
    hit(&mut h, ann, bob);
    let all = POISONED | SLOWED | STUNNED;
    assert_eq!((affects(&h, bob, ann), affects(&h, bob, bob)), (all, all));
    // Stunned, he does nothing.
    assert_eq!(hit(&mut h, bob, ann), []);
    run_for(&mut h, 2_000);
    assert_eq!(affects(&h, bob, ann), POISONED | SLOWED);
    assert!(!hit(&mut h, bob, ann).is_empty());
    // Who resists poison as much as it comes is never poisoned.
    let (mut h, ann, bob) = fighting(&[(bonus::POISON, 100)], &[(bonus::RESIST_POISON, 100)]);
    hit(&mut h, ann, bob);
    assert_eq!(affects(&h, bob, ann), 0);
}

#[test]
fn a_skills_fire_burns_on_and_can_kill() {
    let (mut h, ann, bob) = fighting(&[], &[]);
    let most = h.point(bob, MAX_HP) as i32;
    skill_on(&mut h, ann, bob, 3);
    assert_eq!(affects(&h, bob, ann), BURNS);
    let from = h.sent.len();
    run_for(&mut h, 7_000);
    let burnt: Vec<_> = damage(&h, from, ann);
    assert_eq!(burnt, vec![(vid(&h, bob), BURNING, most * 2 / 100); 6]);
    assert_eq!(affects(&h, bob, ann), 0);
    // One nearly dead dies of it, and the duel is won.
    let mut h = harness(&[], &[]);
    let ann = warrior(&mut h, "Ann", 0, |_| {});
    let bob = warrior(&mut h, "Bob", 2, |c| c.hp = 20);
    begin(&mut h, ann, bob);
    skill_on(&mut h, ann, bob, 3);
    assert_eq!(stands(&h, ann, bob), (FIGHT, 0));
    run_for(&mut h, 2_000);
    assert_eq!(
        (stands(&h, ann, bob), stands(&h, bob, ann)),
        ((WON, 0), (LOST, 0))
    );
    // Once who set it is gone, it goes out.
    let (mut h, ann, bob) = fighting(&[], &[]);
    skill_on(&mut h, ann, bob, 3);
    h.send(ann, ClientMessage::LeaveGame(LeaveGame));
    run_for(&mut h, 2_000);
    assert_eq!(affects(&h, bob, bob), 0);
}

#[test]
fn ghosts_and_bursts_hit_the_other_too() {
    let (mut h, ann, bob) = fighting(&[], &[]);
    let cid = warrior(&mut h, "Cid", 1, |_| {});
    let him = vid(&h, bob);
    let on_him = |h: &Harness, from: usize| {
        let took = damage(h, from, ann).into_iter();
        let took: Vec<_> = took.map(|(vid, _, amount)| (vid, amount)).collect();
        assert!(damage(h, from, cid).is_empty(), "nobody else is hit");
        took
    };
    let from = h.sent.len();
    h.use_skill(ann, 5, None);
    run_for(&mut h, 1_200);
    assert_eq!(on_him(&h, from), [(him, 110)]);
    // The ghosts only go for who she looks at.
    let from = h.sent.len();
    h.use_skill(ann, 4, None);
    run_for(&mut h, 2_500);
    assert_eq!(on_him(&h, from), []);
    h.set_target(ann, him);
    run_for(&mut h, 2_000);
    assert_eq!(on_him(&h, from), [(him, 50)]);
}

/// Ann's combo step `step` facing east, to Bob, and the push that came.
fn throw(h: &mut Harness, ann: ConnId, bob: ConnId, step: u8) -> Option<EntityPushed> {
    let message = CharacterMove {
        kind: COMBO,
        argument: step,
        angle: 90,
        x: START.0,
        y: START.1,
        time: h.now.wire(),
    };
    h.send(ann, ClientMessage::CharacterMove(message));
    let (from, him) = (h.sent.len(), vid(h, bob));
    h.attack(ann, him);
    let seen = |to: ConnId| {
        h.sent[from..]
            .iter()
            .find_map(|(conn, message)| match message {
                ServerMessage::EntityPushed(p) if *conn == to => Some(p.clone()),
                _ => None,
            })
    };
    let (hers, his) = (seen(ann), seen(bob));
    assert_eq!(hers, his, "both see the same");
    hers
}

#[test]
fn a_combos_last_swing_throws_the_other_down() {
    let (mut h, ann, bob) = fighting(&[], &[]);
    let him = vid(&h, bob);
    // Cid is about to come back into the game.
    let cid = warrior(&mut h, "Cid", 1, |_| {});
    h.send(cid, ClientMessage::LeaveGame(LeaveGame));
    h.select(cid, 0);
    // The light ones move no player.
    for step in 1..=3 {
        assert_eq!(throw(&mut h, ann, bob, step), None);
        h.wait(600);
    }
    // 4 m away over a second, on his face: he looked the same way. He lies
    // as long as he slides, though his race's falls are shorter.
    let there = START.0 + 600;
    let push = EntityPushed {
        vid: him,
        x: there,
        y: START.1,
        slide: 1_000,
        fall: 2,
        lies: 1_000,
    };
    assert_eq!(throw(&mut h, ann, bob, 4), Some(push));
    // A walk from before he heard of it doesn't get him up half-way, and
    // the end of his slide is where he is.
    h.wait(100);
    h.walk(bob, WALK, START.0 + 200, START.1 + 300);
    let (from, her) = (h.sent.len(), vid(&h, ann));
    h.attack(bob, her);
    assert_eq!(damage(&h, from, bob), [], "she is in reach, but he lies");
    h.wait(700);
    h.walk(bob, WALK, START.0 + 200, START.1 + 300);
    // Who comes to see him now sees him slide the rest of the way.
    let from = h.sent.len();
    h.enter(cid);
    let seen = h.sent[from..]
        .iter()
        .filter_map(|(to, message)| match message {
            _ if *to != cid => None,
            ServerMessage::EntitySpawn(s) if s.vid == him => Some((s.x, s.y, 0, 0)),
            ServerMessage::EntityPushed(p) if p.vid == him => Some((p.x, p.y, p.slide, p.lies)),
            _ => None,
        });
    let at = START.0 + 200 + 384;
    assert_eq!(
        seen.collect::<Vec<_>>(),
        [(at, START.1, 0, 0), (there, START.1, 200, 200)]
    );
    h.wait(1_000);
    h.tick();
    h.walk(bob, WALK, there, START.1 + 300);
    let moved = h.sent.iter().rev().find_map(|(to, message)| match message {
        ServerMessage::EntityMove(m) if *to == ann && m.vid == him => Some((m.x, m.y)),
        _ => None,
    });
    assert_eq!(moved, Some((there, START.1 + 300)));
}

#[test]
fn a_killing_blow_throws_the_body() {
    let mut h = harness(&[], &[]);
    let ann = warrior(&mut h, "Ann", 0, |_| {});
    let bob = warrior(&mut h, "Bob", 2, |c| c.hp = 50);
    begin(&mut h, ann, bob);
    for step in 1..=3 {
        let message = CharacterMove {
            kind: COMBO,
            argument: step,
            angle: 90,
            x: START.0,
            y: START.1,
            time: h.now.wire(),
        };
        h.send(ann, ClientMessage::CharacterMove(message));
        h.wait(600);
    }
    assert!(throw(&mut h, ann, bob, 4).is_some());
    assert_eq!(stands(&h, ann, bob), (WON, 0));
    // He gets up where it lay.
    h.wait(3_000);
    let from = h.sent.len();
    h.restart(bob, false);
    let him = vid(&h, bob);
    let at = h.sent[from..]
        .iter()
        .find_map(|(to, message)| match message {
            ServerMessage::EntitySpawn(s) if *to == ann && s.vid == him => Some((s.x, s.y)),
            _ => None,
        });
    assert_eq!(at, Some((START.0 + 600, START.1)));
}

#[derive(Debug, Clone)]
enum Act {
    Ask(usize, usize),
    Hit(usize, usize),
    Skill(usize, u8, usize),
    Restart(usize, bool),
    Walk(usize, i32),
    Together(usize, usize),
    Apart(usize),
    Leave(usize),
    Wait(u64),
}

fn act() -> impl Strategy<Value = Act> {
    let who = 0..3usize;
    prop_oneof![
        5 => (who.clone(), who.clone()).prop_map(|(a, b)| Act::Ask(a, b)),
        12 => (who.clone(), who.clone()).prop_map(|(a, b)| Act::Hit(a, b)),
        6 => (who.clone(), 1..7u8, who.clone()).prop_map(|(a, skill, b)| Act::Skill(a, skill, b)),
        3 => (who.clone(), any::<bool>()).prop_map(|(a, town)| Act::Restart(a, town)),
        3 => (who.clone(), 0..14i32).prop_map(|(a, east)| Act::Walk(a, east)),
        1 => (who.clone(), who.clone()).prop_map(|(a, b)| Act::Together(a, b)),
        1 => who.clone().prop_map(Act::Apart),
        1 => who.prop_map(Act::Leave),
        4 => (100..3_000u64).prop_map(Act::Wait),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(200))]

    /// Whatever three players do, both sides of a duel are told the same of
    /// it, and nobody is hurt but by one it fights a duel with.
    #[test]
    fn random_duels_stand_alike_on_both_sides(
        acts in proptest::collection::vec(act(), 1..120)
    ) {
        let blade = [(bonus::POISON, 20), (bonus::STUN, 10), (bonus::CRITICAL, 30)];
        let mut h = harness(&blade, &[(bonus::REFLECT, 10), (bonus::BLOCK, 10)]);
        let names = ["Ann", "Bob", "Cid"];
        let mut conns = [0, 1, 2].map(|n| warrior(&mut h, names[n], 2 * n as i32, |_| {}));
        for act in acts {
            // Who fights whom before it, and where the news begin.
            let mut fights: BTreeMap<(ConnId, ConnId), u8> = BTreeMap::new();
            for a in conns {
                for b in conns {
                    fights.insert((a, b), stands(&h, a, b).0);
                }
            }
            let from = h.sent.len();
            match act {
                Act::Ask(a, b) => ask(&mut h, conns[a], conns[b]),
                Act::Hit(a, b) => {
                    h.wait(200);
                    let on = vid(&h, conns[b]);
                    h.attack(conns[a], on);
                }
                Act::Skill(a, skill, b) => {
                    h.wait(200);
                    let on = vid(&h, conns[b]);
                    h.set_target(conns[a], on);
                    h.use_skill(conns[a], skill, None);
                    h.skill_hit(conns[a], skill, on);
                }
                Act::Restart(a, town) => h.restart(conns[a], town),
                Act::Walk(a, east) => h.walk(conns[a], WALK, START.0 + 100 * east, START.1),
                Act::Together(a, b) => {
                    let guest = vid(&h, conns[b]);
                    h.send(conns[a], ClientMessage::InviteToParty(InviteToParty { vid: guest }));
                    let answer = AnswerParty { name: names[a].to_owned(), accept: true };
                    h.send(conns[b], ClientMessage::AnswerParty(answer));
                }
                Act::Apart(a) => {
                    use m2_protocol::profile::openm2::LeaveParty;
                    h.send(conns[a], ClientMessage::LeaveParty(LeaveParty));
                }
                Act::Leave(a) => {
                    h.close(conns[a]);
                    let game = h.join(names[a]);
                    h.select(game, 0);
                    h.enter(game);
                    conns[a] = game;
                }
                Act::Wait(ms) => run_for(&mut h, ms),
            }
            h.tick();
            for a in conns {
                for b in conns.into_iter().filter(|b| *b != a) {
                    let mirror = match stands(&h, a, b).0 {
                        ASKED => ASKS,
                        ASKS => ASKED,
                        LOST => WON,
                        WON => LOST,
                        same => same,
                    };
                    prop_assert_eq!(mirror, stands(&h, b, a).0);
                }
                // Each hit on another that it hears of is on one it fought,
                // before it or since.
                for (on, flags, _) in damage(&h, from, a) {
                    let Some(other) = conns.into_iter().find(|b| vid(&h, *b) == on) else {
                        continue;
                    };
                    if other == a {
                        continue;
                    }
                    let fought = fights.get(&(a, other)) == Some(&FIGHT)
                        || h.sent[from..].iter().any(|(to, message)| {
                            *to == a
                                && matches!(message, ServerMessage::Duel(d)
                                    if d.vid == on && d.stage == FIGHT)
                        });
                    prop_assert!(fought, "flags {} on {}", flags, on);
                }
            }
        }
    }
}
