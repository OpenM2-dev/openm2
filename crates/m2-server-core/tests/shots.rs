//! What players hit from afar (`docs/specs/server/world.md`, "Shots"): a
//! bow's arrows, skills that land on who they are aimed at and around it,
//! and skills that burst around who uses them. The content is made up: a
//! ninja with a bow north of monsters that never move or bite.

mod support;

use m2_content::{Content, Sources, parse};
use m2_protocol::profile::openm2::{ClientMessage, Projectile, ServerMessage, UseItem};
use m2_server_core::{Character, Config, ConnId, StoredItem, StoredSkill};
use support::Harness;

/// Where the ninja stands, Shinsoo's start.
const START: (i32, i32) = (475_000, 966_100);
/// The monsters' vids, by how far south of it they stand: 4 m, 15 m, 16 m,
/// 18.5 m and 26 m.
const NEAR: u32 = 1;
const MIDDLE: u32 = 2;
const BESIDE: u32 = 3;
const BEHIND: u32 = 4;
const FAR: u32 = 5;
/// Where weapons and arrows are worn.
const WEAPON: u16 = 94;
const ARROWS: u16 = 99;

const ITEMS: &str = r#"format = 1

[[item]]
vnum = 2001
name = "Bow"
kind = 1
subtype = 2
wear_flags = 16
values = [0, 0, 0, 500, 500, 0]

[[item]]
vnum = 2002
name = "Arrow"
kind = 1
subtype = 6
flags = 4
wear_flags = 512
values = [0, 0, 0, 100, 0, 0]

[[item]]
vnum = 2003
name = "Blade"
kind = 1
wear_flags = 16
values = [0, 0, 0, 500, 500, 0]

[[item]]
vnum = 2004
name = "Far Bow"
kind = 1
subtype = 2
wear_flags = 16
applies = [{ kind = 52, value = 5 }]
values = [0, 0, 0, 500, 500, 0]
"#;

const SKILLS: &str = r#"format = 1

[[skill]]
vnum = 31
name = "Stab"
job = "ninja"
kind = "melee"
flags = ["attack"]
point = "hp"
amount = "-100"

[[skill]]
vnum = 46
name = "Shot"
job = "ninja"
kind = "range"
flags = ["attack", "use_arrow_damage"]
point = "hp"
amount = "-atk"
sp_cost = "10"
max_hit = 3
target_range = 25
aimed = true

[[skill]]
vnum = 47
name = "Fire"
job = "ninja"
kind = "range"
flags = ["attack", "splash", "use_arrow_damage"]
point = "hp"
amount = "-1000"
max_hit = 3
target_range = 25
splash_range = 3
splash_damage = 0.5
aimed = true

[[skill]]
vnum = 48
name = "Burst"
job = "ninja"
kind = "magic"
flags = ["attack", "selfonly", "splash"]
point = "hp"
amount = "-1000"
max_hit = 1
splash_range = 5
lands = 1

[[skill]]
vnum = 49
name = "Shove"
job = "ninja"
kind = "magic"
flags = ["attack", "crush"]
point = "hp"
amount = "-10"
max_hit = 1
target_range = 25
aimed = true
"#;

fn content(moves: bool) -> Content {
    let spawns: String = [
        (4.0, 150.0),
        (15.0, 150.0),
        (16.0, 150.0),
        (18.5, 150.0),
        (26.0, 150.0),
    ]
    .iter()
    .map(|(south, east)| {
        format!(
            "\n[[group]]\nmap = \"test_map\"\nat = [{east}, {}]\nmonster = 1001\nrotation = 180\n",
            61.0 + south
        )
    })
    .collect();
    let mut sources = Sources::new();
    for (path, text) in [
        ("content.toml", "format = 1\nname = \"shots\"\n".to_owned()),
        (
            "maps.toml",
            "format = 1\n\n[[map]]\nname = \"test_map\"\nbase = [4600, 9600]\nsize = [256, 256]\n"
                .to_owned(),
        ),
        (
            "monsters.toml",
            format!(
                "format = 1\n\n[[monster]]\nvnum = 1001\nname = \"Foe\"\nkind = \"monster\"\nhp = 1000000\nmoves = {moves}\n"
            ),
        ),
        ("items.toml", ITEMS.to_owned()),
        ("skills.toml", SKILLS.to_owned()),
        ("spawns/field.toml", format!("format = 1\n{spawns}")),
    ] {
        sources.insert(path, &text).unwrap();
    }
    parse(&sources).unwrap()
}

/// `name`'s ninja at the start, a bow in hand and `arrows` worn, an
/// archer's skills learned.
fn ninja(h: &mut Harness, name: &str, arrows: u8, change: impl FnOnce(&mut Character)) -> ConnId {
    let first = h.join(name);
    h.empire(first, 1);
    h.create(first, 0, name, 1);
    h.close(first);
    let (_, character) = h
        .store
        .characters
        .values_mut()
        .find(|(_, c)| c.name == name)
        .unwrap();
    character.level = 40;
    character.skill_group = 2;
    character.skills = [31, 46, 47, 48, 49]
        .map(|skill| StoredSkill {
            skill,
            level: 1,
            next_read: 0,
        })
        .to_vec();
    character.items = vec![item(WEAPON, 2001, 1)];
    if arrows > 0 {
        character.items.push(item(ARROWS, 2002, arrows));
    }
    change(character);
    let game = h.join(name);
    h.select(game, 0);
    h.enter(game);
    game
}

fn item(slot: u16, vnum: u32, count: u8) -> StoredItem {
    StoredItem {
        slot,
        vnum,
        count,
        ..StoredItem::default()
    }
}

fn world(arrows: u8, change: impl FnOnce(&mut Character)) -> (Harness, ConnId) {
    let mut h = Harness::with_content(Config::default(), content(false));
    h.quiet_ticks = true;
    let hero = ninja(&mut h, "hero", arrows, change);
    (h, hero)
}

/// What `to` was told of since `from`, by `pick`.
fn told<T>(
    h: &Harness,
    from: usize,
    to: ConnId,
    pick: impl Fn(&ServerMessage) -> Option<T>,
) -> Vec<T> {
    h.sent[from..]
        .iter()
        .filter(|(conn, _)| *conn == to)
        .filter_map(|(_, message)| pick(message))
        .collect()
}

/// Whom the player on `to` was told it hurt since `from`, and how much.
fn hurt(h: &Harness, from: usize, to: ConnId) -> Vec<(u32, i32)> {
    told(h, from, to, |message| match message {
        ServerMessage::Damage(d) if d.vid <= FAR => Some((d.vid, d.amount)),
        _ => None,
    })
}

/// How many arrows it was told it wears since `from`, each time.
fn left(h: &Harness, from: usize, to: ConnId) -> Vec<(u16, u8)> {
    told(h, from, to, |message| match message {
        ServerMessage::ItemSet(set) => Some((set.slot, set.count)),
        _ => None,
    })
}

fn shots(h: &Harness, from: usize, to: ConnId) -> Vec<Projectile> {
    told(h, from, to, |message| match message {
        ServerMessage::Projectile(shot) => Some(shot.clone()),
        _ => None,
    })
}

fn run_for(h: &mut Harness, ms: u64) {
    for _ in 0..ms / 100 {
        h.wait(100);
        h.tick();
    }
}

#[test]
fn a_bow_shoots_from_afar_and_loses_with_the_distance() {
    let (mut h, hero) = world(200, |_| {});
    let before = h.sent.len();
    for foe in [NEAR, MIDDLE, FAR] {
        h.attack(hero, foe);
        h.wait(1_300);
    }
    let hits = hurt(&h, before, hero);
    let [(NEAR, near), (MIDDLE, middle)] = hits[..] else {
        panic!("{hits:?}");
    };
    // Half of it 15 m away, nothing from 25 m on.
    assert_eq!(middle, near / 2);
    // Its own 100 counts once beside twice the bow's.
    assert!(near > 700, "{near}");
    // An arrow for each that flew.
    assert_eq!(left(&h, before, hero), [(ARROWS, 199), (ARROWS, 198)]);
}

#[test]
fn a_bow_that_carries_farther_loses_later() {
    let hit = |bow: u32| {
        let (mut h, hero) = world(200, |c| c.items[0].vnum = bow);
        h.attack(hero, MIDDLE);
        hurt(&h, 0, hero)[0].1
    };
    // 15 m is 10 m too far for one, 5 m for the other: half, and three
    // quarters.
    let (plain, far) = (hit(2001), hit(2004));
    assert_eq!(far / 3, plain / 2, "{plain} {far}");
}

#[test]
fn without_arrows_a_bow_does_nothing() {
    let (mut h, hero) = world(0, |_| {});
    h.attack(hero, NEAR);
    assert_eq!(hurt(&h, 0, hero), []);
    // Arrows alone don't fly, and a blade doesn't reach.
    let (mut h, hero) = world(5, |c| c.items[0].vnum = 2003);
    h.attack(hero, MIDDLE);
    h.attack(hero, NEAR);
    assert_eq!(hurt(&h, 0, hero).len(), 1);
    assert_eq!(left(&h, 0, hero).last(), Some(&(ARROWS, 5)));
}

#[test]
fn nobody_shoots_quicker_than_a_bow_does() {
    let (mut h, hero) = world(200, |_| {});
    let before = h.sent.len();
    // Every 200 ms for 3.6 s, at whoever is near.
    for shot in 0..18 {
        h.attack(hero, if shot % 2 == 0 { NEAR } else { MIDDLE });
        h.wait(200);
    }
    assert_eq!(hurt(&h, before, hero).len(), 4);
    assert_eq!(left(&h, before, hero).len(), 4);
}

#[test]
fn the_next_arrows_come_out_of_the_bag() {
    let (mut h, hero) = world(1, |c| {
        c.items.push(item(7, 2002, 1));
    });
    let before = h.sent.len();
    h.attack(hero, NEAR);
    // The bag's stack is worn now, and its place is free.
    assert_eq!(left(&h, before, hero), [(7, 0), (ARROWS, 1)]);
    h.wait(1_300);
    let before = h.sent.len();
    h.attack(hero, NEAR);
    assert_eq!(left(&h, before, hero), [(ARROWS, 0)]);
    h.wait(1_300);
    let before = h.sent.len();
    h.attack(hero, NEAR);
    assert_eq!(hurt(&h, before, hero), []);
}

#[test]
fn some_of_a_stack_of_arrows_are_worn_and_taken_off() {
    let (mut h, hero) = world(0, |c| {
        c.items.push(item(7, 2002, 50));
    });
    let before = h.sent.len();
    h.move_some(hero, 7, ARROWS, 20);
    assert_eq!(left(&h, before, hero), [(7, 30), (ARROWS, 20)]);
    // One shot is one of those worn.
    let before = h.sent.len();
    h.attack(hero, NEAR);
    assert_eq!(left(&h, before, hero), [(ARROWS, 19)]);
    // Five of them back onto the others, the rest onto a free place: the
    // client still counts the one just shot.
    let before = h.sent.len();
    h.move_some(hero, ARROWS, 7, 5);
    assert_eq!(left(&h, before, hero), [(ARROWS, 14), (7, 35)]);
    let before = h.sent.len();
    h.move_some(hero, ARROWS, 8, 15);
    assert_eq!(left(&h, before, hero), [(ARROWS, 0), (8, 14)]);
    // Put on again, and more onto those worn.
    let before = h.sent.len();
    h.move_item(hero, 8, ARROWS);
    h.move_some(hero, 7, ARROWS, 6);
    assert_eq!(
        left(&h, before, hero),
        [(8, 0), (ARROWS, 14), (7, 29), (ARROWS, 20)]
    );
    // All of them off, onto the others.
    let before = h.sent.len();
    h.move_item(hero, ARROWS, 7);
    assert_eq!(left(&h, before, hero), [(ARROWS, 0), (7, 49)]);
}

#[test]
fn a_shot_costs_mana_unless_one_is_an_archer() {
    for (group, sp, costs) in [
        (0, 100, Some(0)),
        (2, 100, Some(0)),
        (1, 100, Some(5)),
        (1, 4, None),
    ] {
        let (mut h, hero) = world(200, |c| {
            c.skill_group = group;
            c.sp = sp;
        });
        let before = h.sent.len();
        h.attack(hero, NEAR);
        let shot = hurt(&h, before, hero).len() == 1;
        assert_eq!(shot, costs.is_some(), "group {group}, {sp} mana");
        let now = h.point(hero, 7);
        assert_eq!(now, sp - costs.unwrap_or(0), "group {group}, {sp} mana");
        if !shot {
            assert_eq!(left(&h, before, hero), [], "the arrow is kept");
        }
    }
}

#[test]
fn others_see_what_a_player_shoots_at() {
    let (mut h, hero) = world(200, |_| {});
    let vid = h.client(hero).vid.unwrap();
    let watcher = ninja(&mut h, "watcher", 0, |c| c.x += 500);
    h.attack(hero, MIDDLE);
    let shot = Projectile {
        shooter: vid,
        target: MIDDLE,
        x: START.0,
        y: START.1 + 1_500,
    };
    assert_eq!(shots(&h, 0, watcher), [shot]);
    // Its own client shows it already; one refused flies for nobody.
    assert_eq!(shots(&h, 0, hero), []);
    h.attack(hero, MIDDLE);
    assert_eq!(shots(&h, 0, watcher).len(), 1);
}

#[test]
fn a_skill_that_shoots_uses_an_arrow_for_each_it_hits() {
    let (mut h, hero) = world(200, |_| {});
    let watcher = ninja(&mut h, "watcher", 0, |c| c.x += 500);
    h.use_skill(hero, 46, Some(NEAR));
    let before = h.sent.len();
    for foe in [NEAR, MIDDLE, NEAR, BESIDE, BEHIND] {
        h.skill_hit(hero, 46, foe);
        h.wait(200);
    }
    // Each once, as many as it may hit.
    let hits = hurt(&h, before, hero);
    let who: Vec<u32> = hits.iter().map(|(vid, _)| *vid).collect();
    assert_eq!(who, [NEAR, MIDDLE, BESIDE]);
    assert_eq!(left(&h, before, hero).len(), 3);
    assert_eq!(shots(&h, before, watcher).len(), 3);
    // An arrow's attack is less from afar, in a skill too.
    assert!(hits[1].1 * 10 < hits[0].1 * 6, "{hits:?}");
}

#[test]
fn the_last_arrow_does_as_much_as_the_others() {
    // Shot by the bow, by a skill, and by one with splash.
    let hits = |arrows: u8, skill: Option<u8>| {
        let (mut h, hero) = world(arrows, |_| {});
        let before = h.sent.len();
        match skill {
            Some(number) => {
                h.use_skill(hero, number, Some(BESIDE));
                h.skill_hit(hero, number, BESIDE);
            }
            None => h.attack(hero, NEAR),
        }
        hurt(&h, before, hero)
    };
    for (skill, count) in [(None, 1), (Some(46), 1), (Some(47), 3)] {
        let last = hits(1, skill);
        assert_eq!(last.len(), count);
        assert_eq!(last, hits(200, skill));
    }
}

#[test]
fn a_skill_that_shoots_needs_a_bow_and_arrows() {
    let (mut h, hero) = world(0, |c| c.sp = 50);
    h.use_skill(hero, 46, Some(NEAR));
    h.skill_hit(hero, 46, NEAR);
    assert_eq!(hurt(&h, 0, hero), []);
    assert_eq!(h.point(hero, 7), 50, "nothing spent");
    // Its arrows taken off after the use: nothing flies.
    let (mut h, hero) = world(200, |_| {});
    h.use_skill(hero, 46, Some(NEAR));
    h.send(
        hero,
        ClientMessage::UseItem(UseItem {
            window: 1,
            slot: ARROWS,
        }),
    );
    let before = h.sent.len();
    h.skill_hit(hero, 46, NEAR);
    assert_eq!(hurt(&h, before, hero), []);
}

#[test]
fn a_skill_with_splash_hits_around_its_target() {
    let (mut h, hero) = world(200, |_| {});
    h.use_skill(hero, 47, Some(BESIDE));
    let before = h.sent.len();
    h.skill_hit(hero, 47, BESIDE);
    // The nearest first, each for half; the ones 12 m and 10 m off not.
    assert_eq!(
        hurt(&h, before, hero),
        [(BESIDE, 1_000), (MIDDLE, 500), (BEHIND, 500)]
    );
    assert_eq!(left(&h, before, hero).len(), 1, "one arrow");
    // Those it hit already aren't hit again, nor more than it may.
    h.wait(300);
    let before = h.sent.len();
    h.skill_hit(hero, 47, MIDDLE);
    h.skill_hit(hero, 47, NEAR);
    assert_eq!(hurt(&h, before, hero), []);
}

#[test]
fn a_burst_lands_after_its_time_around_who_used_it() {
    let (mut h, hero) = world(0, |_| {});
    h.use_skill(hero, 48, None);
    // Whatever the client tells.
    h.skill_hit(hero, 48, NEAR);
    h.skill_hit(hero, 48, MIDDLE);
    run_for(&mut h, 900);
    assert_eq!(hurt(&h, 0, hero), []);
    run_for(&mut h, 200);
    assert_eq!(hurt(&h, 0, hero), [(NEAR, 1_000)]);
    run_for(&mut h, 3_000);
    assert_eq!(hurt(&h, 0, hero).len(), 1);
    // Where it is by then: 15 m on, by one of the three there.
    let (mut h, hero) = world(0, |_| {});
    h.use_skill(hero, 48, None);
    h.walk(hero, 1, START.0, START.1 + 400);
    run_for(&mut h, 1_100);
    assert_eq!(hurt(&h, 0, hero), [(NEAR, 1_000)]);
}

#[test]
fn splash_hits_who_was_just_hit() {
    // How soon a client may tell of the next hit is no limit to it.
    let (mut h, hero) = world(200, |_| {});
    h.attack(hero, MIDDLE);
    h.wait(50);
    h.use_skill(hero, 47, Some(BESIDE));
    let before = h.sent.len();
    h.skill_hit(hero, 47, BESIDE);
    let who: Vec<u32> = hurt(&h, before, hero).iter().map(|(vid, _)| *vid).collect();
    assert_eq!(who, [BESIDE, MIDDLE, BEHIND]);
}

#[test]
fn a_burst_of_one_who_left_does_nothing() {
    let (mut h, hero) = world(0, |_| {});
    h.use_skill(hero, 48, None);
    h.close(hero);
    let before = h.sent.len();
    run_for(&mut h, 2_000);
    assert_eq!(hurt(&h, before, hero), []);
}

#[test]
fn what_hits_from_afar_pushes_too() {
    let mut h = Harness::with_content(Config::default(), content(true));
    h.quiet_ticks = true;
    let hero = ninja(&mut h, "hero", 0, |_| {});
    h.use_skill(hero, 49, Some(MIDDLE));
    h.skill_hit(hero, 49, MIDDLE);
    let pushed = told(&h, 0, hero, |message| match message {
        ServerMessage::EntityPushed(pushed) => Some((pushed.vid, pushed.y)),
        _ => None,
    });
    assert_eq!(pushed, [(MIDDLE, START.1 + 1_700)]);
}
