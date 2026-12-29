//! What worn items add (`docs/specs/server/world.md`, "Bonuses"): stats and
//! maxima, hits and kills, bites and poison. The content is made up: a
//! warrior starts with a blade that always rolls 100 and has the bonuses a
//! test gives it, beside one monster.

mod support;

use m2_content::{Content, Sources, bonus, parse};
use m2_protocol::profile::openm2::{Damage, ServerMessage};
use m2_server_core::{Character, Config, ConnId, StoredSkill};
use support::Harness;

/// The monster's vid: the only one of the world.
const FOE: u32 = 1;
/// The blade's place on the body.
const HAND: u16 = 94;
/// Points (`entities.md`, "Points").
const EXP: u8 = 3;
const HP: u8 = 5;
const MAX_HP: u8 = 6;
const SP: u8 = 7;
const MAX_SP: u8 = 8;
const GOLD: u8 = 11;
const STATS: [u8; 4] = [12, 13, 14, 15];
const DEFENCE: u8 = 16;
const ATTACK_GRADE: u8 = 18;
const CASTING_SPEED: u8 = 21;
/// Damage's flags.
const NORMAL: u8 = 1;
const POISON: u8 = 2;
const PIERCING: u8 = 16;
const CRITICAL: u8 = 32;
/// EntityUpdate's `affects`.
const POISONED: u64 = 1;
const STUNNED: u64 = 1 << 3;

/// A monster that stands and does nothing.
const DUMMY: &str = "hp = 1000000\nmoves = false\n";
/// One that bites the player for 200 or so.
const BITER: &str = "hp = 1000000\nmoves = false\ndamage = [100, 100]\nattack_range = 8\naggressive = true\naggressive_sight = 12\n";

/// A cut, a spell and one whose damage is its weapon's magic attack.
const SKILLS: &str = r#"format = 1

[[skill]]
vnum = 1
name = "Cut"
job = "warrior"
kind = "melee"
flags = ["attack"]
point = "hp"
amount = "-200"
cooldown = "10"

[[skill]]
vnum = 2
name = "Spell"
job = "warrior"
kind = "magic"
flags = ["attack"]
point = "hp"
amount = "-200"
cooldown = "10"

[[skill]]
vnum = 3
name = "Wand"
job = "warrior"
kind = "magic"
flags = ["attack"]
point = "hp"
amount = "-mwep"
cooldown = "10"

[[skill]]
vnum = 4
name = "Throw"
job = "warrior"
kind = "range"
flags = ["attack"]
point = "hp"
amount = "-200"
cooldown = "10"
"#;

/// The world: `foe`'s fields besides its number, name and kind, and the
/// blade's bonuses.
fn content(foe: &str, bonuses: &[(u8, i32)]) -> Content {
    let applies: Vec<String> = bonuses
        .iter()
        .map(|(kind, value)| format!("{{ kind = {kind}, value = {value} }}"))
        .collect();
    let mut sources = Sources::new();
    for (path, text) in [
        ("content.toml", "format = 1\nname = \"bonuses\"\n".to_owned()),
        (
            "maps.toml",
            "format = 1\n\n[[map]]\nname = \"test_map\"\nbase = [4600, 9600]\nsize = [256, 256]\n"
                .to_owned(),
        ),
        (
            "monsters.toml",
            format!("format = 1\n\n[[monster]]\nvnum = 1001\nname = \"Foe\"\nkind = \"monster\"\n{foe}"),
        ),
        (
            "items.toml",
            format!(
                r#"format = 1

[[item]]
vnum = 2001
name = "Blade"
kind = 1
wear_flags = 16
values = [0, 0, 0, 100, 100, 0]
applies = [{}]

[[item]]
vnum = 2005
name = "Wand"
kind = 1
wear_flags = 16
values = [0, 30, 30, 100, 100, 5]

[[item]]
vnum = 2002
name = "Draught"
kind = 3
flags = 4
values = [100, 40, 0, 0, 0, 0]

[[item]]
vnum = 2003
name = "Cure"
kind = 3
subtype = 12
flags = 4

[[item]]
vnum = 2006
name = "Warm broth"
kind = 3
subtype = 7
flags = 4
values = [53, 60, 10, 0, 0, 0]

[[item]]
vnum = 2007
name = "Cold broth"
kind = 3
subtype = 7
flags = 4
values = [37, 60, 50, 0, 0, 0]

[[item]]
vnum = 2004
name = "Soul stone"
kind = 10
wear_flags = 16
applies = [{{ kind = 5, value = 9 }}]
"#,
                applies.join(", ")
            ),
        ),
        ("skills.toml", SKILLS.to_owned()),
        // Levels long enough that no kill's experience is cut.
        (
            "levels.toml",
            (1..=98).fold("format = 1\n".to_owned(), |levels, level| {
                format!("{levels}\n[[level]]\nlevel = {level}\nexperience = 10000\n")
            }),
        ),
        (
            "start.toml",
            "format = 1\n\n[[item]]\nitem = 2001\nwear = true\n\n[[item]]\nitem = 2002\ncount = 5\n\n[[item]]\nitem = 2003\ncount = 2\n\n[[item]]\nitem = 2004\n"
                .to_owned(),
        ),
        (
            "drops.toml",
            "format = 1\n\n[[gold]]\nmonster = 1001\namount = [50, 50]\n\n[[drop]]\nmonster = 1001\nitem = 2002\nchance = 100\n"
                .to_owned(),
        ),
        (
            "spawns/field.toml",
            "format = 1\n\n[[group]]\nmap = \"test_map\"\nat = [150, 63]\nmonster = 1001\n"
                .to_owned(),
        ),
    ] {
        sources.insert(path, text).unwrap();
    }
    parse(&sources).unwrap()
}

/// A warrior beside `foe`, wearing the blade with `bonuses`, changed in
/// storage by `change` before it enters.
fn warrior(
    foe: &str,
    bonuses: &[(u8, i32)],
    change: impl FnOnce(&mut Character),
) -> (Harness, ConnId) {
    let mut h = Harness::with_content(Config::default(), content(foe, bonuses));
    h.quiet_ticks = true;
    let first = h.join("alice");
    h.empire(first, 1);
    h.create(first, 0, "Hero", 0);
    h.close(first);
    let (_, character) = h.store.characters.values_mut().next().unwrap();
    change(character);
    let game = h.join("alice");
    h.select(game, 0);
    h.enter(game);
    (h, game)
}

fn run_for(h: &mut Harness, ms: u64) {
    for _ in 0..ms / 100 {
        h.wait(100);
        h.tick();
    }
}

/// The Damage `conn` was told of so far.
fn damage(h: &Harness, conn: ConnId) -> Vec<Damage> {
    h.sent
        .iter()
        .filter_map(|(to, message)| match message {
            ServerMessage::Damage(damage) if *to == conn => Some(damage.clone()),
            _ => None,
        })
        .collect()
}

/// What `times` hits on the foe did: flags and amounts.
fn hits(h: &mut Harness, conn: ConnId, times: usize) -> Vec<(u8, i32)> {
    let before = damage(h, conn).len();
    for _ in 0..times {
        h.wait(700);
        h.attack(conn, FOE);
    }
    damage(h, conn)
        .into_iter()
        .skip(before)
        .filter(|hit| hit.vid == FOE && hit.flags & NORMAL != 0)
        .map(|hit| (hit.flags, hit.amount))
        .collect()
}

/// The hits of a warrior whose blade has `bonuses` on `foe`.
fn hits_with(foe: &str, bonuses: &[(u8, i32)]) -> Vec<(u8, i32)> {
    let (mut h, conn) = warrior(foe, bonuses, |_| {});
    let hits = hits(&mut h, conn, 5);
    assert_eq!(hits.len(), 5, "each hit counts");
    hits
}

/// The bites `foe` landed in half a minute on a warrior with `bonuses`:
/// what each took.
fn bites_with(foe: &str, bonuses: &[(u8, i32)]) -> Vec<i32> {
    let (mut h, conn) = warrior(foe, bonuses, |c| c.level = 50);
    run_for(&mut h, 8_000);
    let bites: Vec<i32> = damage(&h, conn)
        .iter()
        .filter(|hit| hit.vid != FOE && hit.flags == NORMAL)
        .map(|hit| hit.amount)
        .collect();
    assert!(bites.len() >= 3, "it bit: {bites:?}");
    bites
}

/// The last `affects` `conn` was told of `of` in an EntityUpdate.
fn affects(h: &Harness, conn: ConnId, of: impl Fn(u32) -> bool) -> u64 {
    h.sent
        .iter()
        .rev()
        .find_map(|(to, message)| match message {
            ServerMessage::EntityUpdate(update) if *to == conn && of(update.vid) => {
                Some(update.affects)
            }
            _ => None,
        })
        .unwrap_or(0)
}

#[test]
fn stats_and_maxima_follow_what_is_worn() {
    let (mut h, conn) = warrior(
        DUMMY,
        &[
            (bonus::STRENGTH, 10),
            (bonus::VITALITY, 5),
            (bonus::DEXTERITY, 3),
            (bonus::INTELLIGENCE, 4),
            (bonus::MAX_HEALTH, 100),
            (bonus::MAX_HEALTH_PERCENT, 10),
            (bonus::MAX_MANA, 70),
            (bonus::CASTING_SPEED, 30),
        ],
        |_| {},
    );
    let with = h.points(conn);
    assert_eq!(with[&HP], with[&MAX_HP], "a new character starts whole");
    assert_eq!(with[&SP], with[&MAX_SP]);
    assert_eq!(with[&CASTING_SPEED], 30);
    h.use_item(conn, HAND);
    let bare = h.points(conn);
    let raised = STATS.map(|stat| with[&stat] - bare[&stat]);
    assert_eq!(
        raised,
        [10, 5, 3, 4],
        "strength, vitality, dexterity, intelligence"
    );
    // 40 health a vitality, a tenth more of it all, and 100.
    let whole = bare[&MAX_HP] + 40 * 5;
    assert_eq!(with[&MAX_HP], whole + whole / 10 + 100);
    assert_eq!(with[&MAX_SP], bare[&MAX_SP] + 20 * 4 + 70);
    assert_eq!(with[&ATTACK_GRADE], bare[&ATTACK_GRADE] + 2 * 10);
    assert_eq!(
        bare[&HP], bare[&MAX_HP],
        "what is above the maximum is lost"
    );
    assert!(!bare.contains_key(&CASTING_SPEED));
    // On again, from the first free place, after the three stacks it
    // started with: the maximum is back, what was lost isn't.
    h.use_item(conn, 3);
    assert_eq!(h.point(conn, MAX_HP), with[&MAX_HP]);
    assert_eq!(h.point(conn, HP), bare[&HP]);
}

#[test]
fn attack_and_defence_add_to_the_grades() {
    let (mut h, conn) = warrior(
        DUMMY,
        &[
            (bonus::ATTACK, 25),
            (bonus::DEFENCE, 12),
            (bonus::DEFENCE_TOO, 3),
        ],
        |_| {},
    );
    let with = h.points(conn);
    h.use_item(conn, HAND);
    assert_eq!(with[&ATTACK_GRADE], h.point(conn, ATTACK_GRADE) + 25);
    assert_eq!(with[&DEFENCE], h.point(conn, DEFENCE) + 15);
}

#[test]
fn hits_do_more_by_what_is_worn() {
    let plain = hits_with(DUMMY, &[]);
    let twice: Vec<(u8, i32)> = plain.iter().map(|(flags, by)| (*flags, 2 * by)).collect();
    assert_eq!(hits_with(DUMMY, &[(bonus::HIT_DAMAGE, 100)]), twice);
    // What is for skills does nothing to a hit.
    assert_eq!(hits_with(DUMMY, &[(bonus::SKILL_DAMAGE, 100)]), plain);
    let more = |foe: &str, kind: u8| {
        let with = hits_with(foe, &[(kind, 50)]);
        let (with, plain): (i32, i32) = (
            with.iter().map(|(_, by)| by).sum(),
            plain.iter().map(|(_, by)| by).sum(),
        );
        with * 100 / plain
    };
    let animal = format!("{DUMMY}race_flags = 1\n");
    let undead = format!("{DUMMY}race_flags = 2\n");
    assert!((149..=152).contains(&more(&animal, bonus::AGAINST_ANIMALS)));
    assert_eq!(more(&undead, bonus::AGAINST_ANIMALS), 100, "not an animal");
    assert!((149..=152).contains(&more(&undead, bonus::AGAINST_UNDEAD)));
    assert!((149..=152).contains(&more(DUMMY, bonus::AGAINST_MONSTERS)));
    assert!((149..=152).contains(&more(DUMMY, bonus::ATTACK_PERCENT)));
}

#[test]
fn critical_and_piercing_hits() {
    let armoured = format!("{DUMMY}defence = 60\n");
    let plain = hits_with(&armoured, &[]);
    for (flags, by) in hits_with(&armoured, &[(bonus::CRITICAL, 100)]) {
        assert_eq!(flags, NORMAL | CRITICAL);
        assert_eq!(by, 2 * plain[0].1);
    }
    // Level 1 and its defence are what a piercing hit goes past.
    for (flags, by) in hits_with(&armoured, &[(bonus::PIERCING, 100)]) {
        assert_eq!(flags, NORMAL | PIERCING);
        assert_eq!(by, plain[0].1 + 61);
    }
}

/// What a hit of skill `skill` did to a foe of defence 60 for a warrior
/// whose blade has `bonuses`: flags and amount; and when the skill is
/// ready again, in seconds.
fn skill_with(skill: u8, bonuses: &[(u8, i32)], change: fn(&mut Character)) -> (u8, i32, String) {
    let armoured = format!("{DUMMY}defence = 60\n");
    let (mut h, conn) = warrior(&armoured, bonuses, |c| {
        c.skill_group = 1;
        c.skills = (1..=4)
            .map(|skill| StoredSkill {
                skill,
                level: 1,
                next_read: 0,
            })
            .collect();
        change(c);
    });
    h.use_skill(conn, skill, None);
    h.skill_hit(conn, skill, FOE);
    let all = damage(&h, conn);
    let hit = all.iter().find(|hit| hit.vid == FOE).expect("a hit");
    h.use_skill(conn, skill, None);
    let line = h.sent.iter().rev().find_map(|(to, message)| match message {
        ServerMessage::Chat(chat) if *to == conn => {
            Some(String::from_utf8_lossy(chat.text.as_bytes()).into_owned())
        }
        _ => None,
    });
    (hit.flags, hit.amount, line.unwrap_or_default())
}

#[test]
fn skills_do_more_by_what_is_worn() {
    let same = |_: &mut Character| {};
    let (cut, spell) = (skill_with(1, &[], same), skill_with(2, &[], same));
    assert_eq!((cut.0, cut.1), (NORMAL, 200 - 61), "less the defence");
    assert_eq!((spell.0, spell.1), (NORMAL, 200), "magic goes past it");
    assert!(cut.2.contains("ready again in 10 s"), "{}", cut.2);
    let by = |skill, kind, value| skill_with(skill, &[(kind, value)], same);
    assert_eq!(by(1, bonus::SKILL_DAMAGE, 100).1, 2 * cut.1);
    assert_eq!(by(1, bonus::HIT_DAMAGE, 100).1, cut.1, "not a plain hit");
    // Skill 1's own: 50 % more, for it alone.
    assert_eq!(by(1, bonus::SKILL, 0x0180_0032).1, cut.1 * 3 / 2);
    assert_eq!(by(2, bonus::SKILL, 0x0180_0032).1, spell.1);
    // A piercing cut goes past the defence; a spell has none to go past.
    let pierced = by(1, bonus::PIERCING, 100);
    assert_eq!((pierced.0, pierced.1), (NORMAL | PIERCING, 200));
    for past in [2, 4] {
        let pierced = by(past, bonus::PIERCING, 100);
        assert_eq!((pierced.0, pierced.1), (NORMAL, 200), "skill {past}");
    }
    // Magic attack is for spells.
    assert_eq!(by(2, bonus::MAGIC_ATTACK, 30).1, 230);
    assert_eq!(by(2, bonus::MAGIC_PERCENT, 10).1, 220);
    assert_eq!(by(1, bonus::MAGIC_ATTACK, 30).1, cut.1);
    // The largest there may be are no more than a number holds.
    let most = [(bonus::ATTACK, i32::MAX), (bonus::ATTACK_PERCENT, i32::MAX)];
    assert_eq!(skill_with(1, &most, same).1, cut.1, "its own damage");
    // Casting speed shortens the wait.
    let fast = by(1, bonus::CASTING_SPEED, 30).2;
    assert!(fast.contains("ready again in 7 s"), "{fast}");
}

#[test]
fn a_weapons_own_magic_attack_counts_for_magic() {
    // The blade has none: its attack counts, 100.
    assert_eq!(skill_with(3, &[], |_| {}).1, 100);
    // The wand's is 30, and its bonus 5.
    let wand = skill_with(3, &[], |c| {
        for item in c.items.iter_mut().filter(|item| item.vnum == 2001) {
            item.vnum = 2005;
        }
    });
    assert_eq!(wand.1, 35);
}

#[test]
fn some_hits_give_health_and_mana_back() {
    let (mut h, conn) = warrior(
        DUMMY,
        &[(bonus::HEALTH_FROM_HITS, 10), (bonus::MANA_FROM_HITS, 10)],
        |c| (c.hp, c.sp) = (1, 1),
    );
    let mut gave = [0, 0];
    for _ in 0..60 {
        let before = (h.point(conn, HP), h.point(conn, SP));
        // No tick: nothing heals by itself.
        let by = hits(&mut h, conn, 1)[0].1;
        let after = (h.point(conn, HP), h.point(conn, SP));
        for (at, gain) in [after.0 - before.0, after.1 - before.1]
            .into_iter()
            .enumerate()
        {
            assert!(gain == 0 || gain == by as u32 / 10, "{gain} of {by}");
            gave[at] += u32::from(gain > 0);
        }
    }
    assert!(
        gave.iter().all(|times| (1..=20).contains(times)),
        "about one hit in ten each: {gave:?}"
    );
}

#[test]
fn hits_stun_what_is_not_immune() {
    let (mut h, conn) = warrior(BITER, &[(bonus::STUN, 100)], |c| c.level = 50);
    hits(&mut h, conn, 1);
    assert_eq!(affects(&h, conn, |vid| vid == FOE), STUNNED);
    let immune = format!("{BITER}immune_flags = 1\n");
    let (mut h, conn) = warrior(&immune, &[(bonus::STUN, 100)], |c| c.level = 50);
    hits(&mut h, conn, 1);
    assert_eq!(affects(&h, conn, |vid| vid == FOE), 0);
}

#[test]
fn kills_bring_more() {
    let weak = "hp = 1\nmoves = false\nexperience = 100\n";
    let kill = |bonuses: &[(u8, i32)]| {
        let (mut h, conn) = warrior(weak, bonuses, |_| {});
        hits(&mut h, conn, 1);
        let on_ground = h.ground_seen(conn);
        for (vid, _) in &on_ground {
            h.pick_up(conn, *vid);
        }
        (h.point(conn, EXP), h.point(conn, GOLD), on_ground.len())
    };
    assert_eq!(kill(&[]), (100, 50, 2), "the gold and the drop");
    assert_eq!(kill(&[(bonus::EXPERIENCE_PERCENT, 50)]), (150, 50, 2));
    assert_eq!(kill(&[(bonus::MORE_EXPERIENCE, 100)]), (130, 50, 2));
    assert_eq!(kill(&[(bonus::DOUBLE_GOLD, 100)]), (100, 100, 2));
    assert_eq!(kill(&[(bonus::DOUBLE_DROPS, 100)]), (100, 50, 3));
}

#[test]
fn double_gold_is_no_more_than_a_purse_holds() {
    let config = Config {
        max_gold: 80,
        ..Config::default()
    };
    let weak = "hp = 1\nmoves = false\n";
    let mut h = Harness::with_content(config, content(weak, &[(bonus::DOUBLE_GOLD, 100)]));
    let conn = h.play("alice", "Hero", 1);
    hits(&mut h, conn, 1);
    for (vid, _) in h.ground_seen(conn) {
        h.pick_up(conn, vid);
    }
    assert_eq!(h.point(conn, GOLD), 80, "not the 100 nobody could take");
}

#[test]
fn who_looks_at_a_player_sees_its_health_against_its_new_maximum() {
    let mut h = Harness::with_content(
        Config::default(),
        content(DUMMY, &[(bonus::MAX_HEALTH, 100)]),
    );
    let alice = h.play("alice", "Alice", 1);
    let vid = h
        .sent
        .iter()
        .find_map(|(to, message)| match message {
            ServerMessage::MainCharacter(main) if *to == alice => Some(main.vid),
            _ => None,
        })
        .unwrap();
    let bob = h.play("bob", "Bob", 1);
    h.set_target(bob, vid);
    let seen = |h: &Harness| -> Vec<u8> {
        h.sent
            .iter()
            .filter_map(|(to, message)| match message {
                ServerMessage::TargetHealth(health) if *to == bob => Some(health.percent),
                _ => None,
            })
            .collect()
    };
    assert_eq!(seen(&h), [100]);
    h.use_item(alice, HAND);
    assert_eq!(seen(&h), [100], "whole still, of less");
    h.use_item(alice, 3);
    let share = h.point(alice, HP) * 100 / h.point(alice, MAX_HP);
    assert!(share < 100);
    assert_eq!(seen(&h), [100, u8::try_from(share).unwrap()]);
}

#[test]
fn some_kills_give_health_and_mana_back() {
    let weak = "hp = 1\nmoves = false\n";
    let (mut h, conn) = warrior(
        weak,
        &[(bonus::HEALTH_FROM_KILLS, 20), (bonus::MANA_FROM_KILLS, 20)],
        |c| (c.hp, c.sp) = (1, 1),
    );
    let (max_hp, max_sp) = (h.point(conn, MAX_HP), h.point(conn, MAX_SP));
    // The warrior comes back with 1 health and mana for each kill, and
    // waits for the next foe after it.
    let mut gave = 0;
    for _ in 0..60 {
        h.close(conn_of(&h));
        let (_, character) = h.store.characters.values_mut().next().unwrap();
        (character.hp, character.sp) = (1, 1);
        let conn = h.join("alice");
        h.select(conn, 0);
        h.enter(conn);
        let before = (h.point(conn, HP), h.point(conn, SP));
        assert_eq!(hits(&mut h, conn, 1).len(), 1, "the foe is back");
        let after = (h.point(conn, HP), h.point(conn, SP));
        if after != before {
            assert_eq!(after, (1 + max_hp / 5, 1 + max_sp / 5));
            gave += 1;
        }
        for _ in 0..5 {
            h.wait(20_000);
            h.pong(conn);
            h.tick();
        }
    }
    assert!((1..=20).contains(&gave), "about one kill in ten: {gave}");
}

/// The connection of the one player.
fn conn_of(h: &Harness) -> ConnId {
    h.sent.iter().rev().map(|(to, _)| *to).next().unwrap()
}

#[test]
fn potions_give_more() {
    let drink = |bonuses: &[(u8, i32)]| {
        let (mut h, conn) = warrior(DUMMY, bonuses, |c| (c.hp, c.sp) = (1, 1));
        h.use_item(conn, 0);
        (h.point(conn, HP), h.point(conn, SP))
    };
    assert_eq!(drink(&[]), (101, 41));
    assert_eq!(drink(&[(bonus::POTIONS, 50)]), (151, 61));
}

#[test]
fn resistances_take_their_part_of_bites() {
    let archer = format!("{BITER}battle = 1\n");
    let mage = format!("{BITER}battle = 2\n");
    for (foe, kind) in [
        (BITER, bonus::RESIST_HITS),
        (&archer, bonus::RESIST_HITS),
        (&archer, bonus::RESIST_ARROWS),
        (&mage, bonus::RESIST_MAGIC),
    ] {
        let plain = bites_with(foe, &[]);
        let halves: Vec<i32> = plain.iter().map(|by| by / 2).collect();
        assert_eq!(bites_with(foe, &[(kind, 50)]), halves, "bonus {kind}");
    }
    for (foe, kind) in [
        (BITER, bonus::RESIST_ARROWS),
        (BITER, bonus::RESIST_MAGIC),
        (&archer, bonus::RESIST_MAGIC),
        (&mage, bonus::RESIST_ARROWS),
        (BITER, bonus::RESIST_WIND),
    ] {
        assert_eq!(bites_with(foe, &[(kind, 50)]), bites_with(foe, &[]));
    }
    // An element is 30 % of its monster's attack, before the defence.
    let windy = format!("{BITER}race_flags = {}\n", 1 << 14);
    let (h, conn) = warrior(&windy, &[], |c| c.level = 50);
    let defence = h.point(conn, DEFENCE) as i32;
    let less: Vec<i32> = bites_with(&windy, &[])
        .iter()
        .map(|by| {
            let attack = by + defence;
            attack - attack * 30 / 100 - defence
        })
        .collect();
    assert_eq!(bites_with(&windy, &[(bonus::RESIST_WIND, 100)]), less);
}

#[test]
fn what_is_drunk_raises_attack_and_resistance_for_a_while() {
    let drink = |vnum: u32| {
        move |c: &mut Character| {
            c.level = 50;
            for item in c.items.iter_mut().filter(|item| item.vnum == 2003) {
                item.vnum = vnum;
            }
        }
    };
    let (mut h, conn) = warrior(DUMMY, &[], drink(2006));
    let before = h.point(conn, ATTACK_GRADE);
    h.use_item(conn, 1);
    assert_eq!(h.point(conn, ATTACK_GRADE), before + 10);
    run_for(&mut h, 61_000);
    assert_eq!(h.point(conn, ATTACK_GRADE), before, "it wears off");

    let mage = format!("{BITER}battle = 2\n");
    let plain = bites_with(&mage, &[]);
    let (mut h, conn) = warrior(&mage, &[], drink(2007));
    h.use_item(conn, 1);
    run_for(&mut h, 3_000);
    let first = damage(&h, conn)
        .iter()
        .find(|hit| hit.vid != FOE)
        .map(|hit| hit.amount);
    assert_eq!(first, Some(plain[0] / 2));
}

#[test]
fn a_reflected_bite_hurts_the_biter() {
    let (mut h, conn) = warrior(BITER, &[(bonus::REFLECT, 50)], |c| c.level = 50);
    run_for(&mut h, 3_000);
    let all = damage(&h, conn);
    let bite = all.iter().find(|hit| hit.vid != FOE).unwrap();
    let back = all.iter().find(|hit| hit.vid == FOE).unwrap();
    assert_eq!(back.amount, bite.amount / 2);
}

#[test]
fn a_poisonous_bite_until_it_wears_off_or_is_cured() {
    let snake = format!("{BITER}poison = 100\n");
    let poisoned = |h: &Harness, conn| affects(h, conn, |vid| vid != FOE) & POISONED != 0;
    let (mut h, conn) = warrior(&snake, &[], |c| c.level = 50);
    run_for(&mut h, 1_000);
    assert!(poisoned(&h, conn));
    run_for(&mut h, 1_500);
    let max = h.point(conn, MAX_HP) as i32;
    let took: Vec<i32> = damage(&h, conn)
        .iter()
        .filter(|hit| hit.flags == POISON)
        .map(|hit| hit.amount)
        .collect();
    assert!(
        !took.is_empty() && took.iter().all(|by| *by == max / 100),
        "{took:?}"
    );
    // A cure ends it, and one is used up.
    h.use_item(conn, 1);
    assert!(!poisoned(&h, conn));
    let cures = h.sent.iter().rev().find_map(|(_, message)| match message {
        ServerMessage::ItemSet(set) if set.slot == 1 => Some(set.count),
        _ => None,
    });
    assert_eq!(cures, Some(1));
    // With all the resistance it never comes.
    let (mut h, conn) = warrior(&snake, &[(bonus::RESIST_POISON, 100)], |c| c.level = 50);
    run_for(&mut h, 5_000);
    assert!(damage(&h, conn).iter().all(|hit| hit.flags != POISON));
    assert!(!poisoned(&h, conn));
}

#[test]
fn poison_leaves_the_last_health_and_keeps_it_from_coming_back() {
    let snake = "hp = 1000000\nmoves = false\ndamage = [0, 0]\nattack_range = 8\naggressive = true\naggressive_sight = 12\npoison = 100\n";
    let (mut h, conn) = warrior(snake, &[], |c| c.hp = 12);
    let poisoned = |h: &Harness| affects(h, conn, |vid| vid != FOE) & POISONED != 0;
    for _ in 0..100 {
        if !poisoned(&h) {
            run_for(&mut h, 100);
        }
    }
    assert!(poisoned(&h), "bitten");
    // Out of the snake's reach: only the poison takes health from here.
    let bites = |h: &Harness| {
        let all = damage(h, conn);
        all.iter().filter(|hit| hit.flags == NORMAL).count()
    };
    let bitten = bites(&h);
    h.go(conn, (475_000, 966_100), (477_000, 966_100));
    run_for(&mut h, 1_000);
    assert_eq!(bites(&h), bitten);
    let taken = damage(&h, conn);
    assert!(taken.iter().any(|hit| hit.flags == POISON));
    assert_eq!(taken.iter().map(|hit| hit.amount).sum::<i32>(), 11);
    assert!(poisoned(&h), "it lasts still");
    assert_eq!(h.point(conn, HP), 1, "the last is left, and none came back");
    let died =
        |(_, message): &(ConnId, ServerMessage)| matches!(message, ServerMessage::EntityDied(_));
    assert!(!h.sent.iter().any(died));
}

#[test]
fn a_soul_stone_is_not_worn() {
    let (mut h, conn) = warrior(DUMMY, &[], |_| {});
    let before = h.points(conn);
    h.use_item(conn, HAND);
    let bare = h.points(conn);
    // The stone lies third in the bag, after the draughts and the cures.
    h.use_item(conn, 2);
    h.move_item(conn, 2, HAND);
    assert_eq!(h.points(conn), bare);
    assert_eq!(before[&STATS[0]], bare[&STATS[0]]);
}
