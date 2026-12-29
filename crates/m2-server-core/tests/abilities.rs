//! What monsters can do besides biting (`docs/specs/server/world.md`, "What
//! monsters can do"): what they resist, bites that land critically, pierce,
//! slow, stun or are deadly, what changes as their health falls, the helpers
//! they call, the fallen they bring back and the mana they drain. The
//! content is made up: a character whose weapon always rolls 100, 2 m north
//! of one monster or a pack.

mod support;

use m2_content::{Content, Sources, parse};
use m2_protocol::profile::openm2::{Damage, ServerMessage};
use m2_server_core::{Character, Config, ConnId, StateRule, StoredSkill};
use support::Harness;

/// The first monster's vid.
const FOE: u32 = 1;
/// Shinsoo's start, and a place out of the monsters' reach.
const START: (i32, i32) = (475_000, 966_100);
const AWAY: (i32, i32) = (476_000, 966_100);
/// Move kinds.
const WALK: u8 = 1;
/// Points.
const EXP: u8 = 3;
const HP: u8 = 5;
const SP: u8 = 7;
const DEFENCE: u8 = 16;
const MOVE_SPEED: u8 = 19;
/// Damage's flags.
const NORMAL: u8 = 1;
const POISON: u8 = 2;
const PIERCING: u8 = 16;
const CRITICAL: u8 = 32;
/// EntityUpdate's `affects`.
const POISONED: u64 = 1;
const SLOWED: u64 = 1 << 2;
const STUNNED: u64 = 1 << 3;

/// A monster that stands and does nothing.
const DUMMY: &str = "hp = 1000000\nmoves = false\n";
/// One that bites on sight, always for the same.
const BITER: &str = "hp = 1000000\nmoves = false\ndamage = [250, 250]\nattack_range = 8\naggressive = true\naggressive_sight = 12\n";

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
name = "Throw"
job = "warrior"
kind = "range"
flags = ["attack"]
point = "hp"
amount = "-200"

[[skill]]
vnum = 3
name = "Spell"
job = "warrior"
kind = "magic"
flags = ["attack"]
point = "hp"
amount = "-200"

[[skill]]
vnum = 4
name = "Flame"
job = "warrior"
kind = "magic"
flags = ["attack", "fire"]
point = "hp"
amount = "-200"

[[skill]]
vnum = 5
name = "Bolt"
job = "warrior"
kind = "magic"
flags = ["attack", "elec"]
point = "hp"
amount = "-200"

[[skill]]
vnum = 6
name = "Gale and venom"
job = "warrior"
kind = "magic"
flags = ["attack", "wind", "attack_poison"]
point = "hp"
amount = "-200"

[[skill]]
vnum = 16
name = "Thirst"
job = "warrior"
flags = ["selfonly"]
point = "hit_hp_recover"
amount = "50"
duration = "600"

[[skill]]
vnum = 17
name = "Burst"
job = "warrior"
kind = "melee"
flags = ["attack", "selfonly", "splash"]
point = "hp"
amount = "-200"
splash_range = 5
lands = 1.0

[[skill]]
vnum = 109
name = "Relief"
job = "shaman"
flags = ["remove_bad_affect"]
point = "hp"
amount = "10"
amount2 = "100"
target_range = 10
"#;

/// The world: `monsters` from number 1001 on, by their fields besides
/// number, name and kind, the first of them near the start (or `packs`' pack
/// 1, when there is one), and a weapon of `subtype`.
fn content(monsters: &[&str], pack: Option<&str>, subtype: u8) -> Content {
    let monsters = (1001..)
        .zip(monsters)
        .fold("format = 1\n".to_owned(), |all, (vnum, fields)| {
            format!("{all}\n[[monster]]\nvnum = {vnum}\nname = \"Foe {vnum}\"\nkind = \"monster\"\n{fields}")
        });
    let mut sources = Sources::new();
    for (path, text) in [
        ("content.toml", "format = 1\nname = \"abilities\"\n".to_owned()),
        (
            "maps.toml",
            "format = 1\n\n[[map]]\nname = \"test_map\"\nbase = [4600, 9600]\nsize = [256, 256]\n"
                .to_owned(),
        ),
        ("monsters.toml", monsters),
        (
            "items.toml",
            format!(
                r#"format = 1

[[item]]
vnum = 2001
name = "Weapon"
kind = 1
subtype = {subtype}
wear_flags = 16
values = [0, 0, 0, 100, 100, 0]

[[item]]
vnum = 2002
name = "Arrows"
kind = 1
subtype = 6
flags = 4
wear_flags = 512

[[item]]
vnum = 2003
name = "Cure"
kind = 3
subtype = 12
flags = 4

[[item]]
vnum = 2004
name = "Pelt"
kind = 5
"#
            ),
        ),
        ("skills.toml", SKILLS.to_owned()),
        (
            "races.toml",
            "format = 1\n\n[[race]]\nrace = 0\nrun_speed = 4.5\nfalls = { front = [1.0, 1.0], back = [1.0, 1.0] }\n"
                .to_owned(),
        ),
        (
            "start.toml",
            "format = 1\n\n[[item]]\nitem = 2001\nwear = true\n\n[[item]]\nitem = 2002\ncount = 100\nwear = true\n\n[[item]]\nitem = 2003\ncount = 2\n"
                .to_owned(),
        ),
        (
            "drops.toml",
            "format = 1\n\n[[drop]]\nmonster = 1001\nitem = 2004\nchance = 100\n".to_owned(),
        ),
        (
            "packs.toml",
            format!("format = 1\n{}", pack.unwrap_or_default()),
        ),
        (
            "spawns/field.toml",
            format!(
                "format = 1\n\n[[group]]\nmap = \"test_map\"\nat = [150, 63]\nrespawn = 3600\n{}\n",
                if pack.is_some() { "pack = 1" } else { "monster = 1001" }
            ),
        ),
    ] {
        sources.insert(path, text).unwrap();
    }
    parse(&sources).unwrap()
}

/// A character of `class` and level 50 in `content`, changed in storage by
/// `change` before it enters.
fn enter(content: Content, class: u8, change: impl FnOnce(&mut Character)) -> (Harness, ConnId) {
    let sure = |rule: StateRule| StateRule {
        chance: 100,
        ..rule
    };
    let config = Config::default();
    let config = Config {
        poison: sure(config.poison),
        ..config
    };
    let mut h = Harness::with_content(config, content);
    h.quiet_ticks = true;
    let first = h.join("alice");
    h.empire(first, 1);
    h.create(first, 0, "Hero", class);
    h.close(first);
    let (_, character) = h.store.characters.values_mut().next().unwrap();
    character.level = 50;
    // Healthy enough for minutes of bites.
    character.ht = 200;
    character.skill_group = 1;
    character.skills = [1, 2, 3, 4, 5, 6, 16, 17, 109]
        .into_iter()
        .map(|skill| StoredSkill {
            skill,
            level: 40,
            next_read: 0,
        })
        .collect();
    character.hp = 100_000;
    character.sp = 100_000;
    change(character);
    let game = h.join("alice");
    h.select(game, 0);
    h.enter(game);
    (h, game)
}

/// A warrior with a sword, beside `foe`.
fn beside(foe: &str) -> (Harness, ConnId) {
    enter(content(&[foe], None, 0), 0, |_| {})
}

fn run_for(h: &mut Harness, ms: u64) {
    for _ in 0..ms / 100 {
        h.wait(100);
        h.tick();
    }
}

/// The Damage `conn` was told of since message `from`.
fn damage(h: &Harness, from: usize, conn: ConnId) -> Vec<Damage> {
    h.sent
        .iter()
        .skip(from)
        .filter_map(|(to, message)| match message {
            ServerMessage::Damage(damage) if *to == conn => Some(damage.clone()),
            _ => None,
        })
        .collect()
}

/// What `foe` took from three hits of a weapon of `subtype`.
fn hits(foe: &str, subtype: u8) -> Vec<i32> {
    let class = if subtype == 2 { 1 } else { 0 };
    let (mut h, conn) = enter(content(&[foe], None, subtype), class, |_| {});
    let from = h.sent.len();
    for _ in 0..3 {
        h.wait(1_500);
        h.attack(conn, FOE);
    }
    let took = damage(&h, from, conn);
    assert_eq!(took.len(), 3, "each hit counts");
    took.iter().map(|hit| hit.amount).collect()
}

/// What `foe` took from skill `skill`, and what its poison took after it.
fn spell(foe: &str, skill: u8) -> (i32, Vec<i32>) {
    let (mut h, conn) = beside(foe);
    let from = h.sent.len();
    h.use_skill(conn, skill, None);
    h.skill_hit(conn, skill, FOE);
    run_for(&mut h, 3_500);
    let took = damage(&h, from, conn);
    let ticks = took.iter().filter(|hit| hit.flags == POISON);
    (took[0].amount, ticks.map(|hit| hit.amount).collect())
}

/// The bites of a level 50 player by `foe` in `ms`: flags and amounts, and
/// the player's defence.
fn bites(foe: &str, ms: u64) -> (Vec<(u8, i32)>, i32) {
    let (mut h, conn) = beside(foe);
    let from = h.sent.len();
    run_for(&mut h, ms);
    let bites = damage(&h, from, conn)
        .iter()
        .filter(|hit| hit.vid != FOE && hit.flags & NORMAL != 0)
        .map(|hit| (hit.flags, hit.amount))
        .collect();
    (bites, h.point(conn, DEFENCE) as i32)
}

/// Our character's last `affects` in an EntityUpdate.
fn affects(h: &Harness, conn: ConnId) -> u64 {
    h.sent
        .iter()
        .rev()
        .find_map(|(to, message)| match message {
            ServerMessage::EntityUpdate(update) if *to == conn && update.vid >= 1_000 => {
                Some(update.affects)
            }
            ServerMessage::EntityUpdate(update) if *to == conn && own(h, conn, update.vid) => {
                Some(update.affects)
            }
            _ => None,
        })
        .unwrap_or(0)
}

/// Whether `vid` is the character `conn` plays: what its bites were told as.
fn own(h: &Harness, conn: ConnId, vid: u32) -> bool {
    h.sent.iter().any(|(to, message)| {
        matches!(message, ServerMessage::EntityInfo(info) if *to == conn && info.vid == vid && info.name == "Hero")
    })
}

/// The attack speeds `conn` was told of for monster `vid`, in order.
fn attack_speeds(h: &Harness, conn: ConnId, vid: u32) -> Vec<u8> {
    h.sent
        .iter()
        .filter_map(|(to, message)| match message {
            ServerMessage::EntityUpdate(update) if *to == conn && update.vid == vid => {
                Some(update.attack_speed)
            }
            _ => None,
        })
        .collect()
}

/// The monsters `conn` sees now, by what it was told.
fn seen(h: &Harness, conn: ConnId) -> Vec<(u32, u16)> {
    let mut seen = Vec::new();
    for (_, message) in h.sent.iter().filter(|(to, _)| *to == conn) {
        match message {
            ServerMessage::EntitySpawn(spawn) if spawn.kind == 0 => {
                seen.push((spawn.vid, spawn.race));
            }
            ServerMessage::EntityRemove(gone) => seen.retain(|(vid, _)| *vid != gone.vid),
            _ => {}
        }
    }
    seen
}

fn deaths(h: &Harness, conn: ConnId, vid: u32) -> usize {
    h.sent
        .iter()
        .filter(|(to, message)| {
            *to == conn && matches!(message, ServerMessage::EntityDied(died) if died.vid == vid)
        })
        .count()
}

#[test]
fn monsters_resist_some_weapons_and_fear_others() {
    for (subtype, name) in [
        (0, "sword"),
        (1, "dagger"),
        (2, "bow"),
        (3, "two_handed"),
        (4, "bell"),
        (5, "fan"),
    ] {
        let plain = hits(DUMMY, subtype);
        let with = |percent: i32| {
            hits(
                &format!("{DUMMY}resists = {{ {name} = {percent} }}\n"),
                subtype,
            )
        };
        let less: Vec<i32> = plain.iter().map(|by| by * 60 / 100).collect();
        let more: Vec<i32> = plain.iter().map(|by| by * 125 / 100).collect();
        assert_eq!(with(40), less, "{name}");
        assert_eq!(with(-25), more, "{name}");
        assert_eq!(with(100), [1, 1, 1], "{name}: a hit always does something");
        let others = "resists = { sword = 50, dagger = 50, bow = 50, two_handed = 50, bell = 50, fan = 50, fire = 50, lightning = 50, magic = 50, wind = 50, poison = 50 }";
        let others = others.replace(&format!("{name} = 50"), &format!("{name} = 0"));
        assert_eq!(
            hits(&format!("{DUMMY}{others}\n"), subtype),
            plain,
            "{name}"
        );
    }
}

#[test]
fn skills_meet_the_resistance_to_what_they_hit_with() {
    let (plain, _) = spell(DUMMY, 3);
    assert_eq!(plain, 200, "magic has no defence to pass");
    for (skill, resists, left) in [
        (2, "bow = 50", 100),
        (2, "sword = 50, magic = 50, fire = 50", 200),
        (3, "magic = 25", 150),
        (3, "fire = 50, lightning = 50, wind = 50, sword = 50", 200),
        (4, "fire = 50", 100),
        // One after the other.
        (4, "magic = 50, fire = 50", 50),
        (4, "fire = -50", 300),
        (5, "lightning = 50", 100),
        (6, "wind = 50", 100),
    ] {
        let foe = format!("{DUMMY}resists = {{ {resists} }}\n");
        assert_eq!(
            spell(&foe, skill).0,
            left,
            "skill {skill} against {resists}"
        );
    }
    // A melee skill by the weapon's, before the defence.
    let armoured = format!("{DUMMY}defence = 50\n");
    let (whole, _) = spell(&armoured, 1);
    let defence = 200 - whole;
    let (half, _) = spell(&format!("{armoured}resists = {{ sword = 50 }}\n"), 1);
    assert_eq!(half, 100 - defence);
}

#[test]
fn poison_takes_less_from_what_resists_it() {
    let (_, plain) = spell(DUMMY, 6);
    assert_eq!(plain, [10_000; 3], "a hundredth of its health a second");
    let (_, less) = spell(&format!("{DUMMY}resists = {{ poison = 30 }}\n"), 6);
    assert_eq!(less, [7_000; 3]);
    let (_, none) = spell(&format!("{DUMMY}resists = {{ poison = 100 }}\n"), 6);
    assert_eq!(none, [0; 0]);
}

#[test]
fn bites_land_critically_and_pierce() {
    let (plain, defence) = bites(BITER, 5_000);
    let (flags, by) = plain[0];
    assert_eq!(flags, NORMAL);
    let (critical, _) = bites(&format!("{BITER}critical = 100\n"), 5_000);
    assert!(
        critical
            .iter()
            .all(|bite| *bite == (NORMAL | CRITICAL, 2 * by)),
        "{critical:?}"
    );
    let (pierces, _) = bites(&format!("{BITER}pierce = 100\n"), 5_000);
    assert!(
        pierces
            .iter()
            .all(|bite| *bite == (NORMAL | PIERCING, by + defence)),
        "{pierces:?}"
    );
    let (both, _) = bites(&format!("{BITER}critical = 100\npierce = 100\n"), 5_000);
    assert_eq!(both[0], (NORMAL | CRITICAL | PIERCING, 2 * by + defence));
    // A bite weaker than the defence pierces for its own attack, no more.
    let weak = BITER.replace("[250, 250]", "[10, 10]");
    let (weak, _) = bites(&format!("{weak}pierce = 100\n"), 5_000);
    assert!(weak[0].1 < defence, "{weak:?} against {defence}");
    assert!(weak.iter().all(|bite| *bite == weak[0]), "{weak:?}");
}

#[test]
fn magic_shots_land_critically_less_often() {
    let (shots, _) = bites(
        &format!(
            "{}battle = 2\ncritical = 100\n",
            BITER.replace("[250, 250]", "[0, 0]")
        ),
        240_000,
    );
    let critical = shots
        .iter()
        .filter(|(flags, _)| flags & CRITICAL != 0)
        .count();
    // 27 in a hundred.
    let percent = critical * 100 / shots.len();
    assert!(
        (17..=37).contains(&percent),
        "{critical} of {}",
        shots.len()
    );
}

#[test]
fn a_deadly_bite_does_four_times_as_much() {
    let (plain, _) = bites(BITER, 3_000);
    let (deadly, _) = bites(&format!("{BITER}deadly = 100\n"), 3_000);
    assert_eq!(deadly[0], (NORMAL, 4 * plain[0].1));
}

#[test]
fn a_weak_monster_rages_hardens_and_bites_faster() {
    // Each hit of the warrior takes between a tenth and a third of it.
    let foe = |ability: &str| format!("{}{ability}", BITER.replace("hp = 1000000", "hp = 2000"));
    let fight = |ability: &str| {
        let (mut h, conn) = beside(&foe(ability));
        let mut log = Vec::new();
        for _ in 0..200 {
            let Some(health) = h.server.mob_hp(FOE, h.now) else {
                break;
            };
            let from = h.sent.len();
            h.attack(conn, FOE);
            run_for(&mut h, 2_000);
            for hit in damage(&h, from, conn) {
                log.push((hit.vid == FOE, health, hit.amount));
            }
            if h.server.mob_hp(FOE, h.now).is_some_and(|hp| hp < 300) {
                break;
            }
        }
        (h, conn, log)
    };
    let (_, _, plain) = fight("");
    let hit = plain.iter().find(|(ours, ..)| *ours).unwrap().2;
    let bite = plain.iter().find(|(ours, ..)| !*ours).unwrap().2;

    let (h, conn, raging) = fight("rages = 50\n");
    let defence = h.point(conn, DEFENCE) as i32;
    let last = raging.iter().rev().find(|(ours, ..)| !*ours).unwrap().2;
    assert_eq!(last, 2 * (bite + defence) - defence, "twice its attack");
    let first = raging.iter().find(|(ours, ..)| !*ours).unwrap().2;
    assert_eq!(first, bite, "not while it is well");

    let (_, _, hard) = fight("hardens = 50\n");
    for (_, health, took) in hard.iter().filter(|(ours, ..)| *ours) {
        let whole = if *health < 1_000 { (hit + 1) / 2 } else { hit };
        assert_eq!(*took, whole, "at {health}");
    }

    let (mut h, conn, _) = fight("hastens = 50\n");
    assert_eq!(attack_speeds(&h, conn, FOE), [250], "told once");
    let from = h.sent.len();
    run_for(&mut h, 8_000);
    let quick = damage(&h, from, conn).len();
    assert_eq!(quick, 10, "a bite in 0.8 s, not 2");
    // Left alone, it bites at its own speed again.
    h.go(conn, START, AWAY);
    run_for(&mut h, 60_000);
    assert_eq!(attack_speeds(&h, conn, FOE).last(), Some(&100));
}

#[test]
fn a_slow_bite_slows_until_it_wears_off_or_is_cured() {
    let (mut h, conn) = beside(&format!("{BITER}slow = 100\n"));
    let before = h.point(conn, MOVE_SPEED);
    run_for(&mut h, 1_000);
    assert_eq!(affects(&h, conn), SLOWED);
    assert_eq!(h.point(conn, MOVE_SPEED), before * 70 / 100);
    // Out of reach it wears off, 6 s after the bite.
    h.go(conn, START, AWAY);
    assert_eq!(affects(&h, conn), SLOWED);
    run_for(&mut h, 5_000);
    assert_eq!(affects(&h, conn), 0);
    assert_eq!(h.point(conn, MOVE_SPEED), before);
    // A cure ends it at once.
    h.go(conn, AWAY, START);
    run_for(&mut h, 2_500);
    assert_eq!(affects(&h, conn), SLOWED);
    h.use_item(conn, 0);
    assert_eq!(affects(&h, conn), 0);
    assert_eq!(h.point(conn, MOVE_SPEED), before);
}

#[test]
fn a_stunned_player_stands_still_and_does_nothing() {
    // It bites every 4 s.
    let (mut h, conn) = beside(&format!("{BITER}attack_speed = 50\nstun = 100\n"));
    let refused = |h: &Harness, from: usize| {
        h.sent
            .iter()
            .skip(from)
            .filter_map(|(to, message)| match message {
                ServerMessage::MoveRefused(at) if *to == conn => Some((at.x, at.y)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    // On its way when it is bitten, it stops there.
    h.walk(conn, WALK, START.0 + 600, START.1);
    let from = h.sent.len();
    let until_stunned = |h: &mut Harness| {
        for _ in 0..100 {
            if affects(h, conn) & STUNNED != 0 {
                return;
            }
            run_for(h, 100);
        }
        panic!("never stunned");
    };
    until_stunned(&mut h);
    let stopped = refused(&h, from);
    assert_eq!(stopped.len(), 1);
    let (x, y) = stopped[0];
    assert!(
        x > START.0 && x < START.0 + 600 && y == START.1,
        "{stopped:?}"
    );
    // It walks nowhere, hits nothing and uses no skill.
    let from = h.sent.len();
    h.walk(conn, WALK, AWAY.0, AWAY.1);
    h.attack(conn, FOE);
    h.use_skill(conn, 1, None);
    h.skill_hit(conn, 1, FOE);
    assert_eq!(refused(&h, from), stopped);
    assert!(damage(&h, from, conn).iter().all(|hit| hit.vid != FOE));
    // 2 s later it does again.
    for _ in 0..30 {
        if affects(&h, conn) & STUNNED == 0 {
            break;
        }
        h.wait(100);
        h.tick();
    }
    assert_eq!(affects(&h, conn), 0);
    let from = h.sent.len();
    h.attack(conn, FOE);
    assert!(damage(&h, from, conn).iter().any(|hit| hit.vid == FOE));
    // Bitten where it stands, it is told where that is too; a cure ends it.
    let from = h.sent.len();
    until_stunned(&mut h);
    assert_eq!(refused(&h, from), stopped);
    h.use_item(conn, 0);
    assert_eq!(affects(&h, conn), 0);
    // Its time over, it acts before the tick that says so.
    until_stunned(&mut h);
    h.wait(2_000);
    let from = h.sent.len();
    h.attack(conn, FOE);
    assert!(damage(&h, from, conn).iter().any(|hit| hit.vid == FOE));
}

#[test]
fn a_burst_due_while_its_user_is_stunned_does_nothing() {
    // It bites, and stuns for 2 s, every 4 s.
    let foe = format!("{BITER}attack_speed = 50\nstun = 100\n");
    let (mut h, conn) = enter(content(&[&foe], None, 0), 0, |c| c.skill_group = 2);
    let burst = |h: &mut Harness| {
        let from = h.sent.len();
        h.use_skill(conn, 17, None);
        run_for(h, 1_300);
        let hits = damage(h, from, conn);
        hits.iter().filter(|hit| hit.vid == FOE).count()
    };
    let until_stunned = |h: &mut Harness| {
        while affects(h, conn) & STUNNED == 0 {
            run_for(h, 100);
        }
    };
    until_stunned(&mut h);
    run_for(&mut h, 2_300);
    assert_eq!(burst(&mut h), 1, "a second later, between two bites");
    until_stunned(&mut h);
    run_for(&mut h, 3_300);
    assert_eq!(burst(&mut h), 0, "bitten before it burst");
    assert_eq!(affects(&h, conn), STUNNED);
}

#[test]
fn a_walk_under_way_slows_and_quickens_again() {
    let (mut h, conn) = beside(&format!("{BITER}slow = 100\n"));
    let watcher = h.play("bob", "Watcher", 1);
    // It is after who hits it.
    h.attack(conn, FOE);
    let from = h.sent.len();
    let start = h.now;
    let end = (START.0 + 3_500, START.1);
    h.walk(conn, WALK, end.0, end.1);
    let mut told = Vec::new();
    for _ in 0..100 {
        let before = h.sent.len();
        h.wait(100);
        h.tick();
        let now = h.now.since(start);
        told.extend(
            h.sent
                .iter()
                .skip(before.max(from))
                .filter_map(|(to, m)| match m {
                    ServerMessage::EntityMove(m) if *to == watcher && m.kind == WALK => {
                        Some((now, (m.x, m.y), m.duration))
                    }
                    _ => None,
                }),
        );
    }
    // 35 m take 5.132 s; slowed by three tenths, 95 % of the motion's time
    // for 66 %.
    let whole = 5_132;
    let [(slowed, to, left), (over, again, rest)] = told[..] else {
        panic!("{told:?}");
    };
    assert_eq!((to, again), (end, end));
    let slower = (whole - slowed) * 95 / 66;
    assert!(u64::from(left).abs_diff(slower) < 20, "{left} for {slower}");
    let quicker = (u64::from(left) - (over - slowed)) * 66 / 95;
    assert!(
        u64::from(rest).abs_diff(quicker) < 20,
        "{rest} for {quicker}"
    );
}

#[test]
fn a_hardened_monster_gives_back_by_what_it_took() {
    let second_hit = |foe: &str| {
        let (mut h, conn) = enter(content(&[foe], None, 0), 0, |c| {
            c.skill_group = 2;
            c.hp = 100;
        });
        h.use_skill(conn, 16, None);
        h.wait(1_000);
        h.attack(conn, FOE);
        h.wait(1_000);
        let (from, before) = (h.sent.len(), h.point(conn, HP));
        h.attack(conn, FOE);
        let took = damage(&h, from, conn)[0].amount;
        (took, h.point(conn, HP) - before)
    };
    let (whole, back) = second_hit(DUMMY);
    assert_eq!(back, whole as u32 / 2, "a half");
    let (less, back) = second_hit(&format!("{DUMMY}hardens = 100\n"));
    assert_eq!(less, (whole + 1) / 2);
    assert_eq!(back, less as u32 / 2);
}

#[test]
fn a_shamans_relief_ends_what_monsters_gave() {
    let foe = format!("{BITER}slow = 100\npoison = 100\n");
    let (mut h, conn) = enter(content(&[&foe], None, 4), 3, |c| c.skill_group = 2);
    run_for(&mut h, 1_000);
    assert_eq!(affects(&h, conn), SLOWED | POISONED);
    h.use_skill(conn, 109, None);
    assert_eq!(affects(&h, conn), 0);
}

#[test]
fn death_ends_what_monsters_gave() {
    let foe = format!("{BITER}slow = 100\nstun = 100\n");
    let foe = foe.replace("[250, 250]", "[900, 900]");
    let (mut h, conn) = enter(content(&[&foe], None, 0), 0, |c| c.hp = 1_000);
    for _ in 0..200 {
        if h.point(conn, HP) == 0 {
            break;
        }
        run_for(&mut h, 100);
    }
    assert_eq!(h.point(conn, HP), 0, "dead");
    assert_eq!(affects(&h, conn), 0);
}

#[test]
fn a_monster_drains_mana_from_who_hits_it() {
    let (mut h, conn) = beside(&format!("{DUMMY}drains = 60\n"));
    let before = h.point(conn, SP);
    h.wait(1_000);
    h.attack(conn, FOE);
    assert_eq!(h.point(conn, SP), before - 60);
    for _ in 0..100 {
        h.wait(1_000);
        h.attack(conn, FOE);
    }
    assert_eq!(h.point(conn, SP), 0, "down to nothing");
}

#[test]
fn a_monster_calls_helpers_to_its_side() {
    // The first calls the second, which calls the first's kind.
    let caller = format!(
        "{}helper = 1002\n",
        BITER.replace("hp = 1000000", "hp = 100")
    );
    let helper = "hp = 1000000\nmoves = false\ndamage = [1, 1]\nattack_range = 8\nhelper = 1003\n";
    let last = "hp = 1000000\nmoves = false\ndamage = [1, 1]\nattack_range = 8\n";
    let (mut h, conn) = enter(content(&[&caller, helper, last], None, 0), 0, |c| {
        c.ht = 250;
    });
    let count = |h: &Harness, race: u16| seen(h, conn).iter().filter(|(_, r)| *r == race).count();
    assert_eq!((count(&h, 1002), count(&h, 1003)), (0, 0));
    run_for(&mut h, 40_000);
    assert_eq!((count(&h, 1002), count(&h, 1003)), (3, 3), "and no more");
    assert_eq!(h.server.entities(), 7);
    // They bite too, for next to nothing.
    let from = h.sent.len();
    run_for(&mut h, 2_000);
    let small = damage(&h, from, conn)
        .iter()
        .filter(|hit| hit.amount <= 5)
        .count();
    assert!(small >= 6, "{small}");
    // They fight on when it dies.
    h.attack(conn, FOE);
    assert_eq!(deaths(&h, conn, FOE), 1);
    let from = h.sent.len();
    run_for(&mut h, 8_000);
    assert_eq!(count(&h, 1001), 0);
    assert_eq!((count(&h, 1002), count(&h, 1003)), (3, 3));
    assert!(damage(&h, from, conn).len() >= 18);
    assert_eq!(h.point(conn, EXP), 0);
}

/// A pack of a healer and one more, whose first monster stands at the
/// start; both die at a hit.
fn pack(healer: &str) -> (Harness, ConnId) {
    let member = "hp = 10\nmoves = false\nexperience = 100\nattack_range = 8\n";
    let healer = format!("hp = 10\nmoves = false\n{healer}");
    enter(
        content(
            &[member, &healer],
            Some("\n[[pack]]\nnumber = 1\nleader = 1001\nmembers = [{ monster = 1002 }]\n"),
            0,
        ),
        0,
        |_| {},
    )
}

#[test]
fn a_pack_brings_its_fallen_back_once() {
    let (mut h, conn) = pack("revives = 100\n");
    h.wait(1_000);
    h.attack(conn, FOE);
    assert_eq!(deaths(&h, conn, FOE), 1);
    assert_eq!(h.ground_seen(conn).len(), 1, "what it left stays");
    let gained = h.point(conn, EXP);
    assert!(gained > 0);
    run_for(&mut h, 2_900);
    assert_eq!(h.server.mob_hp(FOE, h.now), None);
    run_for(&mut h, 200);
    assert_eq!(
        h.server.mob_hp(FOE, h.now),
        Some(10),
        "it stands again, whole"
    );
    assert!(seen(&h, conn).contains(&(FOE, 1001)));
    // The second time it stays dead, and leaves only its experience.
    h.wait(1_000);
    h.attack(conn, FOE);
    assert_eq!(deaths(&h, conn, FOE), 2);
    assert_eq!(h.ground_seen(conn).len(), 1);
    assert_eq!(h.point(conn, EXP), 2 * gained);
    run_for(&mut h, 6_000);
    assert_eq!(h.server.mob_hp(FOE, h.now), None);
    assert!(!seen(&h, conn).iter().any(|(vid, _)| *vid == FOE));
}

#[test]
fn nobody_comes_back_without_who_brings_it_back() {
    // The healer falls while the other lies: that one stays dead.
    let (mut h, conn) = pack("revives = 100\n");
    let healer = seen(&h, conn)
        .iter()
        .find_map(|(vid, race)| (*race == 1002).then_some(*vid))
        .unwrap();
    let there = h.server.mob_at(healer).unwrap();
    h.wait(1_000);
    h.attack(conn, FOE);
    h.go(conn, START, there);
    h.attack(conn, healer);
    assert_eq!(deaths(&h, conn, healer), 1, "a healer brings itself never");
    run_for(&mut h, 8_000);
    assert_eq!(deaths(&h, conn, FOE), 1);
    assert_eq!(h.server.mob_hp(FOE, h.now), None);
    assert!(seen(&h, conn).is_empty(), "both are gone");
    // Nor in a pack without one.
    let (mut h, conn) = pack("");
    h.wait(1_000);
    h.attack(conn, FOE);
    run_for(&mut h, 4_000);
    assert_eq!(h.server.mob_hp(FOE, h.now), None);
}

#[test]
fn an_attack_under_way_ends_with_who_made_it() {
    // Its blow lands 4 s after it began; killed meanwhile, it stands again
    // after 3 s and fights on.
    let member = "hp = 10\nmoves = false\naggressive = true\naggressive_sight = 12\nattack_range = 8\nattack_speed = 50\nattacks = [{ lands = 2.0, throws = true }]\n";
    let healer = "hp = 10\nmoves = false\nrevives = 100\n";
    let packs = "\n[[pack]]\nnumber = 1\nleader = 1001\nmembers = [{ monster = 1002 }]\n";
    let (mut h, conn) = enter(content(&[member, healer], Some(packs), 0), 0, |_| {});
    let thrown = |h: &Harness| {
        let pushed = |(to, m): &&(ConnId, ServerMessage)| {
            *to == conn && matches!(m, ServerMessage::EntityPushed(push) if push.fall > 0)
        };
        h.sent.iter().filter(pushed).count()
    };
    while damage(&h, 0, conn).is_empty() {
        run_for(&mut h, 100);
    }
    h.attack(conn, FOE);
    assert_eq!(deaths(&h, conn, FOE), 1);
    let from = h.sent.len();
    run_for(&mut h, 5_000);
    assert!(
        damage(&h, from, conn).iter().any(|hit| hit.vid != FOE),
        "it stands and bites again"
    );
    assert_eq!(thrown(&h), 0, "the blow it died in never lands");
    run_for(&mut h, 3_000);
    assert_eq!(thrown(&h), 1, "the next one does");
}

#[test]
fn who_was_brought_back_looks_for_players() {
    let (mut h, conn) = pack("revives = 100\n");
    h.wait(1_000);
    h.attack(conn, FOE);
    // Neither of them bites on sight; the one that stands up does.
    run_for(&mut h, 3_100);
    let from = h.sent.len();
    run_for(&mut h, 3_000);
    let bites: Vec<Damage> = damage(&h, from, conn);
    assert!(!bites.is_empty(), "it bites");
}
