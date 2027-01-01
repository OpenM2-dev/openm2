//! Each class's own numbers, and levels (`docs/specs/server/world.md`,
//! "Points", "Experience and levels", "Dying", "Regeneration"): what each
//! class attacks with, what its levels give it, a kill's experience and loot
//! shared by damage, a level's quarters, what a death costs and what keeps
//! it, and resting. The content is made up: monsters that never move, two
//! metres from Shinsoo's start, and a rock jaw that kills at a bite.

mod support;

use std::collections::BTreeSet;

use m2_content::{Content, Sources, parse};
use m2_protocol::profile::openm2::{ClientMessage, ItemBoost, LeaveGame, ServerMessage};
use m2_server_core::{Character, Config, ConnId, Event, Grown, StoredItem, StoredSkill};
use support::{Harness, account_of};

/// Shinsoo's start.
const START: (i32, i32) = (475_000, 966_100);
/// The vids: a hopper, a stone that calls hoppers, the rock jaw 45 m south.
const HOPPER: u32 = 1;
const STONE: u32 = 2;
const ROCK_JAW: u32 = 3;
const ROCK_JAW_AT: (i32, i32) = (475_000, 970_600);
/// Where the nipper stands, 30 m west, which hardly hurts.
const NIPPER_AT: (i32, i32) = (472_000, 966_100);
/// Points.
const LEVEL: u8 = 1;
const EXP: u8 = 3;
const HP: u8 = 5;
const MAX_HP: u8 = 6;
const SP: u8 = 7;
const MAX_SP: u8 = 8;
const ATTACK: u8 = 18;
const STAT_POINTS: u8 = 26;
const SKILL_POINTS: u8 = 28;
/// The medal that takes a death's price, and two broths that raise a
/// point for 10 and 600 s.
const MEDAL: u32 = 2001;
const SHORT_BROTH: u32 = 2004;
const LONG_BROTH: u32 = 2005;
/// A skill that stays on and hits by itself.
const GHOSTS: u8 = 78;
/// What levels 1 and 20 need, by the server's own curve.
const NEEDS_1: u32 = 302;
const NEEDS_20: u32 = 406_000;

const MONSTERS: &str = r#"format = 1

[[monster]]
vnum = 1001
name = "Grey Hopper"
kind = "monster"
hp = 900
moves = false
experience = 1000

[[monster]]
vnum = 1002
name = "Old Stone"
kind = "stone"
hp = 300
experience = 1000
calls = [7]

[[monster]]
vnum = 1003
name = "Rock Jaw"
kind = "monster"
hp = 100000
damage = [50000, 50000]
attack_range = 2
aggressive = true
aggressive_sight = 8
moves = false

[[monster]]
vnum = 1004
name = "Nipper"
kind = "monster"
hp = 100000
damage = [1, 1]
attack_range = 2
aggressive = true
aggressive_sight = 3
moves = false
"#;

const SKILLS: &str = r#"format = 1

[[skill]]
vnum = 78
name = "Fire Ghosts"
job = "sura"
kind = "magic"
flags = ["attack", "compute_magic_damage", "toggle"]
point = "hp"
amount = "-10"
max_hit = 1
target_range = 8
"#;

const ITEMS: &str = r#"format = 1

[[item]]
vnum = 2001
name = "Quiet Medal"
kind = 3
subtype = 8
flags = 4
values = [511, 0, 0, 0, 0, 0]

[[item]]
vnum = 2002
name = "Pelt"
kind = 5

[[item]]
vnum = 2003
name = "Claw"
kind = 5

[[item]]
vnum = 2004
name = "Short Broth"
kind = 3
subtype = 7
flags = 4
values = [5, 10, 3, 0, 0, 0]

[[item]]
vnum = 2005
name = "Long Broth"
kind = 3
subtype = 7
flags = 4
values = [6, 600, 3, 0, 0, 0]
"#;

const SPAWNS: &str = r#"format = 1

[[group]]
map = "test_map"
at = [150, 63]
monster = 1001
respawn = 10

[[group]]
map = "test_map"
at = [148, 61]
monster = 1002

[[group]]
map = "test_map"
at = [150, 106]
monster = 1003

[[group]]
map = "test_map"
at = [120, 61]
monster = 1004
"#;

/// Two items a hopper always leaves.
const DROPS: &str = "format = 1\n\n[[drop]]\nmonster = 1001\nitem = 2002\nchance = 100\n\n[[drop]]\nmonster = 1001\nitem = 2003\nchance = 100\n";

fn content() -> Content {
    let mut sources = Sources::new();
    for (path, text) in [
        ("content.toml", "format = 1\nname = \"levels\"\n"),
        (
            "maps.toml",
            "format = 1\n\n[[map]]\nname = \"test_map\"\nbase = [4600, 9600]\nsize = [256, 256]\n",
        ),
        ("monsters.toml", MONSTERS),
        ("items.toml", ITEMS),
        ("skills.toml", SKILLS),
        ("drops.toml", DROPS),
        (
            "packs.toml",
            "format = 1\n\n[[pack]]\nnumber = 7\nleader = 1001\n",
        ),
        ("spawns/field.toml", SPAWNS),
    ] {
        sources.insert(path, text).unwrap();
    }
    parse(&sources).unwrap()
}

/// A world with alice as its game master, its rules changed by `change`.
fn harness(change: impl FnOnce(&mut Config)) -> Harness {
    let mut config = Config {
        game_masters: BTreeSet::from([account_of("alice")]),
        ..Config::default()
    };
    change(&mut config);
    let mut h = Harness::with_content(config, content());
    h.quiet_ticks = true;
    h
}

/// `subject`'s character of Shinsoo of `class`, changed in storage before
/// it enters.
fn player(
    h: &mut Harness,
    subject: &str,
    class: u8,
    change: impl FnOnce(&mut Character),
) -> ConnId {
    let game = h.join(subject);
    h.empire(game, 1);
    h.create(game, 0, subject, class);
    h.close(game);
    change(stored(h, subject));
    enter(h, subject)
}

/// `subject`'s stored character.
fn stored<'a>(h: &'a mut Harness, subject: &str) -> &'a mut Character {
    let (_, character) = h
        .store
        .characters
        .values_mut()
        .find(|(_, c)| c.name == subject)
        .unwrap();
    character
}

/// `subject`'s first character enters the game.
fn enter(h: &mut Harness, subject: &str) -> ConnId {
    let game = h.join(subject);
    h.select(game, 0);
    h.enter(game);
    game
}

fn run_for(h: &mut Harness, ms: u64) {
    for _ in 0..ms / 100 {
        h.wait(100);
        h.tick();
    }
}

/// Hits `vid` until it dies.
fn kill(h: &mut Harness, conn: ConnId, vid: u32) {
    for _ in 0..200 {
        h.attack(conn, vid);
        if h.server.mob_hp(vid, h.now).is_none() {
            return;
        }
        h.wait(200);
    }
    panic!("{vid} still lives");
}

/// The damage `conn` was told it did to `vid`.
fn done(h: &Harness, conn: ConnId, vid: u32) -> u64 {
    h.sent
        .iter()
        .filter_map(|(to, message)| match message {
            ServerMessage::Damage(d) if *to == conn && d.vid == vid => {
                Some(u64::try_from(d.amount).unwrap())
            }
            _ => None,
        })
        .sum()
}

/// The info lines `conn` got, the last first.
fn last_line(h: &Harness, conn: ConnId) -> Option<&str> {
    h.sent.iter().rev().find_map(|(to, message)| match message {
        ServerMessage::Chat(chat) if *to == conn && chat.kind == 1 => Some(chat.text.as_str()),
        _ => None,
    })
}

/// The last ItemBoosts `conn` got.
fn boosts(h: &Harness, conn: ConnId) -> Option<Vec<ItemBoost>> {
    h.sent.iter().rev().find_map(|(to, message)| match message {
        ServerMessage::ItemBoosts(all) if *to == conn => Some(all.boosts.clone()),
        _ => None,
    })
}

/// Walks to the rock jaw and dies.
fn die(h: &mut Harness, conn: ConnId) {
    h.walk(conn, 1, ROCK_JAW_AT.0, ROCK_JAW_AT.1 - 100);
    run_for(h, 12_000);
    assert_eq!(h.point(conn, HP), 0);
    assert!(h.server.mob_hp(ROCK_JAW, h.now).is_some());
}

#[test]
fn each_class_attacks_with_its_own_stats() {
    // Strength 10, dexterity 20, intelligence 31: twice the strength for
    // warriors and suras, and with half as much of dexterity or intelligence
    // for ninjas and shamans, in thirds rounded down.
    for (class, attack) in [(0, 20), (1, 26), (2, 20), (3, 34)] {
        for class in [class, class + 4] {
            let mut h = harness(|_| {});
            let conn = player(&mut h, "alice", class, |c| {
                (c.level, c.st, c.dx, c.iq) = (5, 10, 20, 31);
            });
            assert_eq!(h.point(conn, ATTACK), 2 * 5 + attack, "class {class}");
        }
    }
}

#[test]
fn a_level_adds_health_and_mana_by_chance() {
    let mut h = harness(|_| {});
    let conn = player(&mut h, "alice", 0, |c| {
        (c.exp, c.quarters) = (NEEDS_1 - 1, 3);
    });
    // Level 1 has the class's start and its stats' only.
    let level_1 = (600 + 4 * 40, 200 + 3 * 20);
    assert_eq!((h.point(conn, MAX_HP), h.point(conn, MAX_SP)), level_1);
    kill(&mut h, conn, HOPPER);
    assert_eq!(h.point(conn, LEVEL), 2);
    let hp = h.point(conn, MAX_HP) - level_1.0;
    let sp = h.point(conn, MAX_SP) - level_1.1;
    assert!((36..=44).contains(&hp), "{hp}");
    assert!((18..=22).contains(&sp), "{sp}");
    assert_eq!(h.point(conn, HP), h.point(conn, MAX_HP), "and heals");
    // It is kept with the character.
    h.close(conn);
    assert_eq!(stored(&mut h, "alice").grown, Some(Grown { hp, sp }));
    let conn = enter(&mut h, "alice");
    assert_eq!(h.point(conn, MAX_HP), level_1.0 + hp);
}

#[test]
fn levels_from_before_they_were_kept_count_as_average_ones() {
    let mut h = harness(|_| {});
    let conn = player(&mut h, "alice", 3, |c| {
        (c.level, c.grown) = (11, None);
    });
    assert_eq!(h.point(conn, MAX_HP), 700 + 4 * 40 + 10 * 40);
    assert_eq!(h.point(conn, MAX_SP), 200 + 6 * 20 + 10 * 20);
    // The next level adds its own to them.
    h.close(conn);
    let c = stored(&mut h, "alice");
    (c.exp, c.quarters) = (40_000, 3);
    let conn = enter(&mut h, "alice");
    kill(&mut h, conn, HOPPER);
    h.close(conn);
    let c = stored(&mut h, "alice");
    assert_eq!(c.level, 12);
    let grown = c.grown.unwrap();
    assert!((436..=444).contains(&grown.hp) && (218..=222).contains(&grown.sp));
}

#[test]
fn a_kill_gives_a_tenth_of_a_level_at_most() {
    let mut h = harness(|_| {});
    let conn = player(&mut h, "alice", 0, |_| {});
    kill(&mut h, conn, HOPPER);
    assert_eq!(h.point(conn, EXP), NEEDS_1 / 10);
}

#[test]
fn each_quarter_of_a_level_gives_a_status_point_and_heals() {
    let mut h = harness(|_| {});
    // One kill short of the first quarter, hurt.
    let conn = player(&mut h, "alice", 0, |c| (c.exp, c.hp) = (60, 100));
    kill(&mut h, conn, HOPPER);
    assert_eq!(h.point(conn, EXP), 90);
    assert_eq!((h.point(conn, LEVEL), h.point(conn, STAT_POINTS)), (1, 1));
    assert_eq!(h.point(conn, HP), h.point(conn, MAX_HP));
    assert_eq!(h.point(conn, SP), h.point(conn, MAX_SP));
    // Taken back below the quarter, it gives nothing a second time.
    h.close(conn);
    let c = stored(&mut h, "alice");
    assert_eq!(c.quarters, 1);
    c.exp = 60;
    let conn = enter(&mut h, "alice");
    run_for(&mut h, 16_000);
    kill(&mut h, conn, HOPPER);
    assert_eq!((h.point(conn, EXP), h.point(conn, STAT_POINTS)), (90, 1));
    // The level itself gives a skill point, and no status point.
    h.close(conn);
    let c = stored(&mut h, "alice");
    (c.exp, c.quarters, c.stat_points) = (NEEDS_1 - 1, 3, 3);
    let conn = enter(&mut h, "alice");
    run_for(&mut h, 16_000);
    kill(&mut h, conn, HOPPER);
    assert_eq!((h.point(conn, LEVEL), h.point(conn, STAT_POINTS)), (2, 3));
    assert_eq!(h.point(conn, SKILL_POINTS), 1);
    // A character from before the quarters were counted gets the ones it
    // passed at its next kill.
    h.close(conn);
    let c = stored(&mut h, "alice");
    (c.level, c.exp, c.quarters, c.stat_points) = (1, 220, 0, 0);
    let conn = enter(&mut h, "alice");
    run_for(&mut h, 16_000);
    kill(&mut h, conn, HOPPER);
    assert_eq!((h.point(conn, EXP), h.point(conn, STAT_POINTS)), (250, 3));
}

#[test]
fn who_looks_at_a_player_sees_a_quarter_heal_it() {
    let mut h = harness(|_| {});
    let alice = player(&mut h, "alice", 0, |c| (c.exp, c.hp) = (60, 100));
    let bob = player(&mut h, "bob", 0, |_| {});
    let vid = h.client(alice).vid.unwrap();
    h.set_target(bob, vid);
    kill(&mut h, alice, HOPPER);
    let seen = h.sent.iter().rev().find_map(|(to, message)| match message {
        ServerMessage::TargetHealth(health) if *to == bob && health.vid == vid => {
            Some(health.percent)
        }
        _ => None,
    });
    assert_eq!(seen, Some(100));
}

#[test]
fn the_last_levels_quarters_give_no_status_points() {
    for (level, points) in [(90, 1), (91, 0)] {
        let mut h = harness(|_| {});
        let conn = player(&mut h, "alice", 0, |c| c.level = level);
        // Just below the quarter: 1 % of 1000 is enough.
        let needed = h.point(conn, 4);
        h.close(conn);
        let c = stored(&mut h, "alice");
        (c.exp, c.hp) = (needed / 4 - 5, 10);
        let conn = enter(&mut h, "alice");
        kill(&mut h, conn, HOPPER);
        assert_eq!(h.point(conn, STAT_POINTS), points, "level {level}");
        assert_eq!(h.point(conn, HP), h.point(conn, MAX_HP), "but heal");
    }
}

/// What a level 9 player gets of `part` of a level 1 monster's experience:
/// 70 %, eight levels below it.
fn at_level_9(part: u64) -> u32 {
    u32::try_from(part * 70 / 100).unwrap()
}

#[test]
fn a_kill_is_shared_by_the_damage_done() {
    let mut h = harness(|_| {});
    let strong = |c: &mut Character| (c.level, c.st) = (9, 40);
    let alice = player(&mut h, "alice", 0, strong);
    let bob = player(&mut h, "bob", 0, |c| c.level = 9);
    let carol = player(&mut h, "carol", 0, strong);
    // Carol hurts it too, and is 60 m away when it dies: Bob keeps the
    // fight up meanwhile.
    h.attack(carol, HOPPER);
    h.attack(bob, HOPPER);
    h.walk(carol, 1, START.0 + 6_000, START.1);
    run_for(&mut h, 11_000);
    h.attack(bob, HOPPER);
    // The most damage is Alice's, the last blow Bob's.
    while h.server.mob_hp(HOPPER, h.now).unwrap() > 250 {
        h.attack(alice, HOPPER);
        h.wait(200);
    }
    kill(&mut h, bob, HOPPER);
    let (most, less) = (done(&h, alice, HOPPER), done(&h, bob, HOPPER));
    assert!(most > less && less >= 90, "{most} {less}");
    assert!(done(&h, carol, HOPPER) > 0);
    // A fifth to Alice first, then each their part of the rest.
    let part = |damage: u64| 800 * damage / (most + less);
    assert_eq!(h.point(alice, EXP), at_level_9(200 + part(most)));
    assert_eq!(h.point(bob, EXP), at_level_9(part(less)));
    assert_eq!(h.point(carol, EXP), 0);
    let flights: Vec<(u32, u32)> = h
        .sent
        .iter()
        .filter_map(|(to, message)| match message {
            ServerMessage::Flight(f) if *to == alice => Some((f.from, f.to)),
            _ => None,
        })
        .collect();
    let vid = |conn| h.client(conn).vid.unwrap();
    assert_eq!(
        flights,
        [(HOPPER, vid(alice)), (HOPPER, vid(bob))],
        "to each who gets some, the most first"
    );
    // The two items are theirs in turn.
    let owners: Vec<&str> = h
        .sent
        .iter()
        .filter_map(|(to, message)| match message {
            ServerMessage::ItemOwnership(owner) if *to == alice => Some(owner.owner.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(owners, ["alice", "bob"]);
}

#[test]
fn what_one_character_did_is_not_anothers_on_the_same_connection() {
    // Alice hurts it and leaves for the character list; Bob keeps the fight
    // up and kills it when her second character, or she again, is there.
    for (slot, shares) in [(1, false), (0, true)] {
        let mut h = harness(|_| {});
        let alice = h.join("alice");
        h.empire(alice, 1);
        h.create(alice, 0, "alice", 0);
        h.create(alice, 1, "ally", 0);
        h.select(alice, 0);
        h.enter(alice);
        let bob = player(&mut h, "bob", 0, |_| {});
        h.attack(alice, HOPPER);
        h.attack(bob, HOPPER);
        h.send(alice, ClientMessage::LeaveGame(LeaveGame));
        h.select(alice, slot);
        h.enter(alice);
        kill(&mut h, bob, HOPPER);
        assert_eq!(h.point(alice, EXP) > 0, shares, "the character in {slot}");
        assert!(h.point(bob, EXP) > 0);
    }
}

#[test]
fn what_a_stone_calls_leaves_it_half_its_experience() {
    let mut h = harness(|_| {});
    let conn = player(&mut h, "alice", 0, |c| c.level = 9);
    let mut called = None;
    while called.is_none() {
        h.attack(conn, STONE);
        h.wait(200);
        called = h
            .sent
            .iter()
            .filter_map(|(to, message)| match message {
                ServerMessage::EntitySpawn(spawn) if *to == conn => Some(spawn.vid),
                _ => None,
            })
            // Not a monster of the spawns nor the player.
            .find(|vid| *vid > h.client(conn).vid.unwrap());
    }
    let called = called.unwrap();
    let at = h.server.mob_at(called).unwrap();
    h.walk(conn, 1, at.0, at.1 - 100);
    run_for(&mut h, 4_000);
    kill(&mut h, conn, called);
    assert_eq!(h.point(conn, EXP), at_level_9(500));
    h.walk(conn, 1, START.0, START.1);
    run_for(&mut h, 4_000);
    kill(&mut h, conn, STONE);
    // The stone's own and the 500 it was left; whatever else it called
    // falls with it and gives nothing.
    assert_eq!(h.point(conn, EXP), at_level_9(500) + at_level_9(1_500));
}

#[test]
fn getting_up_where_one_fell_may_cost_experience() {
    let mut h = harness(|c| c.death_loss_one_in = 1);
    let conn = player(&mut h, "alice", 0, |c| (c.level, c.exp) = (20, 100_000));
    die(&mut h, conn);
    h.restart(conn, false);
    // 4 % of what level 20 needs.
    let loss = NEEDS_20 / 25;
    assert_eq!(h.point(conn, EXP), 100_000 - loss);
    assert_eq!(
        last_line(&h, conn),
        Some(format!("Your death cost you {loss} experience.").as_str())
    );
    // Never more than it has, and never a level.
    run_for(&mut h, 3_000);
    h.close(conn);
    stored(&mut h, "alice").exp = 5;
    let conn = enter(&mut h, "alice");
    if h.point(conn, HP) > 0 {
        die(&mut h, conn);
    }
    h.restart(conn, false);
    assert_eq!((h.point(conn, LEVEL), h.point(conn, EXP)), (20, 0));
}

#[test]
fn a_death_costs_nothing_in_town_or_at_a_low_level_or_by_luck() {
    // Certain where it may cost. From level 10 a line always says so.
    let in_town = "Back in town: your death cost no experience.";
    for (level, town, line) in [(20, true, Some(in_town)), (9, false, None), (9, true, None)] {
        let mut h = harness(|c| c.death_loss_one_in = 1);
        let conn = player(&mut h, "alice", 0, |c| (c.level, c.exp) = (level, 500));
        h.sent.retain(|(_, m)| !matches!(m, ServerMessage::Chat(_)));
        die(&mut h, conn);
        h.restart(conn, town);
        assert_eq!(h.point(conn, EXP), 500, "level {level}");
        assert_eq!(last_line(&h, conn), line, "level {level}, town {town}");
    }
    let mut h = harness(|c| c.death_loss_one_in = u32::MAX);
    let conn = player(&mut h, "alice", 0, |c| (c.level, c.exp) = (20, 500));
    die(&mut h, conn);
    h.restart(conn, false);
    assert_eq!(h.point(conn, EXP), 500);
    assert_eq!(
        last_line(&h, conn),
        Some("You were lucky: your death cost no experience.")
    );
}

#[test]
fn a_death_with_nothing_to_lose_says_so_and_keeps_the_medal() {
    let mut h = harness(|c| c.death_loss_one_in = 1);
    let conn = player(&mut h, "alice", 0, |c| {
        (c.level, c.exp, c.guard) = (20, 0, MEDAL);
    });
    die(&mut h, conn);
    h.restart(conn, false);
    assert_eq!(last_line(&h, conn), Some("You had no experience to lose."));
    h.close(conn);
    assert_eq!(stored(&mut h, "alice").guard, MEDAL);
}

#[test]
fn a_medal_takes_the_price_of_one_death() {
    let mut h = harness(|c| c.death_loss_one_in = 1);
    let conn = player(&mut h, "alice", 0, |c| {
        (c.level, c.exp) = (20, 100_000);
        c.items = vec![StoredItem {
            slot: 0,
            vnum: MEDAL,
            count: 2,
            sockets: [0; 3],
            bonuses: Default::default(),
        }];
    });
    assert_eq!(boosts(&h, conn), None);
    h.use_item(conn, 0);
    let shown = vec![ItemBoost {
        item: MEDAL,
        point: 0,
        amount: 0,
        seconds: 0,
    }];
    assert_eq!(boosts(&h, conn), Some(shown.clone()));
    assert_eq!(
        last_line(&h, conn),
        Some("The Quiet Medal will take the price of one death.")
    );
    // One at a time: the second stays in the bag.
    h.use_item(conn, 0);
    assert_eq!(
        last_line(&h, conn),
        Some("Your next loss is covered already.")
    );
    // It is kept with the character, and shown again as it enters.
    h.close(conn);
    let c = stored(&mut h, "alice");
    assert_eq!((c.guard, c.items[0].count), (MEDAL, 1));
    h.sent.clear();
    let conn = enter(&mut h, "alice");
    assert_eq!(boosts(&h, conn), Some(shown));
    die(&mut h, conn);
    h.restart(conn, false);
    assert_eq!(h.point(conn, EXP), 100_000);
    assert_eq!(boosts(&h, conn), Some(vec![]));
    assert_eq!(
        last_line(&h, conn),
        Some("The Quiet Medal took your death's price: no experience lost.")
    );
    // Once: the next death costs.
    run_for(&mut h, 3_000);
    if h.point(conn, HP) > 0 {
        die(&mut h, conn);
    }
    h.restart(conn, false);
    assert_eq!(h.point(conn, EXP), 100_000 - NEEDS_20 / 25);
}

#[test]
fn an_item_that_has_ended_is_not_told_beside_a_new_one() {
    let mut h = harness(|_| {});
    let conn = player(&mut h, "alice", 0, |c| {
        c.items = [SHORT_BROTH, LONG_BROTH]
            .into_iter()
            .zip(0..)
            .map(|(vnum, slot)| StoredItem {
                slot,
                vnum,
                count: 1,
                sockets: [0; 3],
                bonuses: Default::default(),
            })
            .collect();
    });
    h.use_item(conn, 0);
    // Its time is up; no tick has taken it off yet.
    h.wait(10_000);
    h.use_item(conn, 1);
    let told: Vec<(u32, u32)> = boosts(&h, conn)
        .unwrap()
        .iter()
        .map(|boost| (boost.item, boost.seconds))
        .collect();
    assert_eq!(told, [(LONG_BROTH, 600)]);
}

#[test]
fn a_share_never_raises_the_dead() {
    let mut h = harness(|_| {});
    let alice = player(&mut h, "alice", 0, |c| {
        (c.exp, c.quarters) = (NEEDS_1 - 1, 3);
    });
    let bob = player(&mut h, "bob", 0, |_| {});
    h.attack(alice, HOPPER);
    h.attack(bob, HOPPER);
    // She dies 43 m from the hopper, near enough for her part.
    die(&mut h, alice);
    kill(&mut h, bob, HOPPER);
    assert_eq!(h.point(alice, LEVEL), 2, "her part took her there");
    assert_eq!(h.point(alice, HP), 0);
    assert!(
        h.events
            .iter()
            .any(|e| matches!(e, Event::LevelledUp { level: 2, .. }))
    );
}

/// What came back to `conn` in one regeneration, health and mana.
fn regained(h: &mut Harness, conn: ConnId) -> (u32, u32) {
    let before = (h.point(conn, HP), h.point(conn, SP));
    for _ in 0..40 {
        h.wait(100);
        h.tick();
        let after = (h.point(conn, HP), h.point(conn, SP));
        if after != before {
            return (after.0 - before.0, after.1 - before.1);
        }
    }
    (0, 0)
}

#[test]
fn who_stands_still_and_fights_nobody_rests() {
    // A warrior, a shaman, and suras of both groups: all with a maximum
    // of 1000 mana, hurt.
    let caster = |class: u8, group: u8| class % 4 == 3 || (class % 4 == 2 && group == 2);
    for (class, group) in [(0, 1), (1, 1), (3, 0), (2, 1), (2, 2)] {
        let mut h = harness(|c| {
            for base in &mut c.classes {
                (base.start_hp, base.start_sp) = (1_000, 1_000);
            }
        });
        let conn = player(&mut h, "alice", class, |c| {
            (c.ht, c.iq, c.skill_group) = (0, 0, group);
            (c.hp, c.sp) = (100, 100);
        });
        assert_eq!(
            (h.point(conn, MAX_HP), h.point(conn, MAX_SP)),
            (1_000, 1_000)
        );
        run_for(&mut h, 3_000);
        let casts = caster(class, group);
        assert_eq!(
            regained(&mut h, conn),
            (65, if casts { 40 } else { 12 }),
            "class {class}, group {group}, at rest"
        );
        h.walk(conn, 1, START.0 + 300, START.1);
        assert_eq!(
            regained(&mut h, conn),
            (25, if casts { 23 } else { 12 }),
            "class {class}, group {group}, on its way"
        );
        h.wait(500);
        h.attack(conn, HOPPER);
        assert_eq!(
            regained(&mut h, conn),
            (25, if casts { 12 } else { 7 }),
            "class {class}, group {group}, fighting"
        );
    }
}

/// A shaman, or a sura of black magic with a skill that hits by itself,
/// with a maximum of 1000 mana, hurt: 40 mana comes back at rest, 23 to one
/// who moved and 12 to one who fought.
fn caster(h: &mut Harness, class: u8) -> ConnId {
    player(h, "alice", class, |c| {
        (c.ht, c.iq, c.skill_group) = (0, 0, 2);
        (c.hp, c.sp) = (100, 100);
        c.skills = vec![StoredSkill {
            skill: GHOSTS,
            level: 1,
            next_read: 0,
        }];
    })
}

fn wide(config: &mut Config) {
    for base in &mut config.classes {
        (base.start_hp, base.start_sp) = (1_000, 1_000);
    }
}

/// The mana `conn` got back at the next regeneration.
fn next_mana(h: &mut Harness, conn: ConnId) -> u32 {
    let before = h.point(conn, SP);
    for _ in 0..40 {
        h.wait(100);
        h.tick();
        if h.point(conn, SP) != before {
            return h.point(conn, SP) - before;
        }
    }
    0
}

#[test]
fn who_is_bitten_does_not_rest() {
    let mut h = harness(wide);
    let conn = caster(&mut h, 3);
    run_for(&mut h, 3_000);
    assert_eq!(next_mana(&mut h, conn), 40);
    h.walk(conn, 1, NIPPER_AT.0 + 150, NIPPER_AT.1);
    // There since long, bitten every 2 s.
    run_for(&mut h, 15_000);
    assert!(h.point(conn, HP) > 0);
    assert_eq!(next_mana(&mut h, conn), 23);
}

#[test]
fn a_skill_that_hits_by_itself_keeps_its_user_from_resting() {
    let mut h = harness(wide);
    let conn = caster(&mut h, 2);
    h.set_target(conn, HOPPER);
    h.use_skill(conn, GHOSTS, Some(HOPPER));
    run_for(&mut h, 12_000);
    assert!(done(&h, conn, HOPPER) > 0);
    assert_eq!(next_mana(&mut h, conn), 12);
    // Off, it rests again.
    h.use_skill(conn, GHOSTS, None);
    run_for(&mut h, 6_000);
    assert_eq!(next_mana(&mut h, conn), 40);
}

#[test]
fn a_walk_cut_short_counts_until_it_ended() {
    let mut h = harness(wide);
    let conn = caster(&mut h, 3);
    run_for(&mut h, 3_000);
    // East for more than 5 s; after 5 s a stop far off is refused.
    h.walk(conn, 1, START.0 + 6_000, START.1);
    run_for(&mut h, 5_000);
    h.walk(conn, 0, START.0, START.1 + 4_000);
    assert!(
        h.sent
            .iter()
            .any(|(_, message)| matches!(message, ServerMessage::MoveRefused(_)))
    );
    assert_eq!(next_mana(&mut h, conn), 23, "it moved a moment ago");
    run_for(&mut h, 3_000);
    assert_eq!(next_mana(&mut h, conn), 40);
}

#[test]
fn a_game_masters_level_counts_the_quarters_had() {
    let mut h = harness(|_| {});
    let conn = player(&mut h, "alice", 0, |c| {
        // Two quarters into level 3: 2 levels of three points and 2 more.
        (c.level, c.exp, c.quarters, c.stat_points) = (3, 600, 2, 8);
    });
    h.say(conn, 0, "/level 3");
    assert_eq!(h.point(conn, STAT_POINTS), 8);
    h.say(conn, 0, "/level 5");
    assert_eq!(h.point(conn, STAT_POINTS), 12, "as many as level 5 has had");
    h.say(conn, 0, "/level 99");
    assert_eq!(h.point(conn, STAT_POINTS), 270, "none past level 90");
    let hp = h.point(conn, MAX_HP) - 760;
    assert!((98 * 36..=98 * 44).contains(&hp), "{hp}");
}
