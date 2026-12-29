//! Hits that push and throw down (`docs/specs/server/world.md`): what a
//! combo's swings and a skill's hits do to a monster, who may push it, how
//! long it lies, and monsters that throw players down. The content is made
//! up: a warrior with a blade, 2 m north of a monster that faces it.

mod support;

use m2_content::{Content, Sources, WalkMap, parse};
use m2_protocol::profile::openm2::{
    CharacterMove, ClientMessage, EntityMove, EntityPushed, ServerMessage,
};
use m2_server_core::{Character, Config, ConnId, StateRule, StoredSkill};
use support::Harness;

/// The map's corner, and Shinsoo's start on it.
const BASE: (i32, i32) = (460_000, 960_000);
const START: (i32, i32) = (475_000, 966_100);
/// The monster's vid, and where it stands: 2 m south of the start.
const FOE: u32 = 1;
const FOE_AT: (i32, i32) = (475_000, 966_300);
/// Move kinds.
const WAIT: u8 = 0;
const WALK: u8 = 1;
const ATTACK: u8 = 2;
const COMBO: u8 = 3;
/// How long the monster lies hit from the front, and from behind.
const LIES: u32 = 1_200;
const LIES_BACK: u32 = 800;

/// A monster that stands where it is put, falls and never bites.
const TARGET: &str = "hp = 1000000\nfalls = { front = [1.2, 1.3], back = [0.8, 0.5] }\n";
/// One that bites on sight and throws down half a second later.
const THROWER: &str = "hp = 1000000\ndamage = [1, 2]\nattack_range = 3\naggressive = true\naggressive_sight = 12\nfalls = { front = [1.2, 1.3], back = [0.8, 0.5] }\nattacks = [{ weight = 0 }, { weight = 9, lands = 0.5, throws = true }]\n";

const SKILLS: &str = r#"format = 1

[[skill]]
vnum = 1
name = "Two Cuts"
job = "warrior"
kind = "melee"
flags = ["attack"]
point = "hp"
amount = "-10"
cooldown = "1"
blows = [{}, { push = 0.5, throws = true }]

[[skill]]
vnum = 2
name = "Crush"
job = "warrior"
kind = "melee"
flags = ["attack", "crush"]
point = "hp"
amount = "-10"
cooldown = "1"

[[skill]]
vnum = 3
name = "Long Crush"
job = "warrior"
kind = "melee"
flags = ["attack", "crush_long"]
point = "hp"
amount = "-10"
cooldown = "1"

[[skill]]
vnum = 4
name = "Heavy Feet"
job = "warrior"
flags = ["selfonly", "keeps_feet"]
point = "def_grade"
amount = "1"
duration = "60"

[[skill]]
vnum = 5
name = "Stunning Crush"
job = "warrior"
kind = "melee"
flags = ["attack", "crush", "attack_stun"]
point = "hp"
amount = "-10"
cooldown = "1"

[[skill]]
vnum = 6
name = "Ghosts"
job = "warrior"
kind = "magic"
flags = ["attack", "toggle"]
point = "hp"
amount = "-10"
cooldown = "1"
target_range = 8
"#;

/// The blade's combo: two light swings, one that does nothing and one that
/// throws 4 m.
const RACES: &str = r#"format = 1

[[race]]
race = 0
run_speed = 4.5
falls = { front = [1, 1.5], back = [0.7, 0.5] }

[[race.swings]]
weapon = 0
steps = [{ push = 1 }, { push = 0.4 }, {}, { push = 4, throws = true }]
"#;

/// The world with `foe` in it, and walls where `walls` puts them.
fn content(foe: &str, walls: impl FnOnce(&mut WalkMap)) -> Content {
    let mut mask = WalkMap::open(256, 256).unwrap();
    walls(&mut mask);
    let mut sources = Sources::new();
    for (path, text) in [
        ("content.toml", "format = 1\nname = \"blows\"\n"),
        (
            "maps.toml",
            "format = 1\n\n[[map]]\nname = \"test_map\"\nbase = [4600, 9600]\nsize = [256, 256]\nwalk = \"walk/test_map.png\"\n",
        ),
        (
            "monsters.toml",
            &format!(
                "format = 1\n\n[[monster]]\nvnum = 1001\nname = \"Foe\"\nkind = \"monster\"\n{foe}"
            ),
        ),
        (
            "items.toml",
            "format = 1\n\n[[item]]\nvnum = 2001\nname = \"Blade\"\nkind = 1\nwear_flags = 16\nvalues = [0, 0, 0, 1, 1, 0]\n",
        ),
        ("races.toml", RACES),
        ("skills.toml", SKILLS),
        (
            "start.toml",
            "format = 1\n\n[[item]]\nitem = 2001\nwear = true\n",
        ),
        // It faces north, to the start.
        (
            "spawns/field.toml",
            "format = 1\n\n[[group]]\nmap = \"test_map\"\nat = [150, 63]\nmonster = 1001\nrotation = 180\n",
        ),
    ] {
        sources.insert(path, text).unwrap();
    }
    sources
        .insert_walk("walk/test_map.png", mask.to_png(None).unwrap())
        .unwrap();
    parse(&sources).unwrap()
}

/// `name`'s warrior in the world at the start, with the skills.
fn warrior(h: &mut Harness, name: &str, change: impl FnOnce(&mut Character)) -> ConnId {
    let first = h.join(name);
    h.empire(first, 1);
    h.create(first, 0, name, 0);
    h.close(first);
    let (_, character) = h
        .store
        .characters
        .values_mut()
        .find(|(_, c)| c.name == name)
        .unwrap();
    character.skill_group = 1;
    character.skills = (1..=6)
        .map(|skill| StoredSkill {
            skill,
            level: 1,
            next_read: 0,
        })
        .collect();
    change(character);
    let game = h.join(name);
    h.select(game, 0);
    h.enter(game);
    game
}

fn world(foe: &str) -> (Harness, ConnId) {
    let mut h = Harness::with_content(Config::default(), content(foe, |_| {}));
    h.quiet_ticks = true;
    let hero = warrior(&mut h, "hero", |_| {});
    (h, hero)
}

fn run_for(h: &mut Harness, ms: u64) {
    for _ in 0..ms / 100 {
        h.wait(100);
        h.tick();
    }
}

/// The player on `conn` makes a move of `kind` where it stands, facing
/// `angle`.
fn moves(h: &mut Harness, conn: ConnId, kind: u8, argument: u8, angle: u16, at: (i32, i32)) {
    let message = CharacterMove {
        kind,
        argument,
        angle,
        x: at.0,
        y: at.1,
        time: h.now.wire(),
    };
    h.send(conn, ClientMessage::CharacterMove(message));
}

/// Combo step `step` from the start, facing the monster, and its hit.
fn swing(h: &mut Harness, conn: ConnId, step: u8) -> Option<EntityPushed> {
    moves(h, conn, COMBO, step, 0, START);
    let before = h.sent.len();
    h.attack(conn, FOE);
    pushes(h, before, conn).pop()
}

/// The pushes `to` was told of since `from`.
fn pushes(h: &Harness, from: usize, to: ConnId) -> Vec<EntityPushed> {
    h.sent[from..]
        .iter()
        .filter(|(conn, _)| *conn == to)
        .filter_map(|(_, packet)| match packet {
            ServerMessage::EntityPushed(pushed) => Some(pushed.clone()),
            _ => None,
        })
        .collect()
}

/// The moves of `kind` `to` was told of since `from`.
fn moved(h: &Harness, from: usize, to: ConnId, kind: u8) -> Vec<EntityMove> {
    h.sent[from..]
        .iter()
        .filter(|(conn, _)| *conn == to)
        .filter_map(|(_, packet)| match packet {
            ServerMessage::EntityMove(m) if m.kind == kind => Some(m.clone()),
            _ => None,
        })
        .collect()
}

fn push(at: (i32, i32), slide: u32, fall: u8, lies: u32) -> EntityPushed {
    EntityPushed {
        vid: FOE,
        x: at.0,
        y: at.1,
        slide,
        fall,
        lies,
    }
}

#[test]
fn a_combo_pushes_the_monster_and_its_last_swing_throws_it_down() {
    let (mut h, hero) = world(TARGET);
    let south = |by: i32| (FOE_AT.0, FOE_AT.1 + by);
    assert_eq!(swing(&mut h, hero, 1), Some(push(south(100), 1_000, 0, 0)));
    // It slides, faster at first: three quarters of the way half-way in.
    h.wait(500);
    assert_eq!(h.server.mob_position(FOE, h.now), Some(south(75)));
    h.wait(500);
    assert_eq!(h.server.mob_position(FOE, h.now), Some(south(100)));
    assert_eq!(swing(&mut h, hero, 2), Some(push(south(140), 1_000, 0, 0)));
    h.wait(700);
    // One that does nothing leaves it where the last push took it.
    assert_eq!(swing(&mut h, hero, 3), None);
    h.wait(300);
    assert_eq!(h.server.mob_position(FOE, h.now), Some(south(140)));
    // The last: 4 m away, on its back, as it faced the blow.
    assert_eq!(
        swing(&mut h, hero, 4),
        Some(push(south(540), 1_000, 1, LIES))
    );
}

#[test]
fn a_swing_out_of_turn_does_nothing_but_its_damage() {
    let (mut h, hero) = world(TARGET);
    // A client that says each swing is the fourth.
    for _ in 0..3 {
        let before = h.sent.len();
        assert_eq!(swing(&mut h, hero, 4), None);
        let hurt = h.sent[before..]
            .iter()
            .any(|(_, packet)| matches!(packet, ServerMessage::Damage(d) if d.vid == FOE));
        assert!(hurt);
        h.wait(500);
    }
    // Nor does a hit without a swing, or bare-handed.
    moves(&mut h, hero, WAIT, 0, 0, START);
    moves(&mut h, hero, ATTACK, 0, 0, START);
    let before = h.sent.len();
    h.attack(hero, FOE);
    assert!(pushes(&h, before, hero).is_empty());
    let (mut h, hero) = world(TARGET);
    h.move_item(hero, 94, 0);
    assert_eq!(swing(&mut h, hero, 1), None);
}

/// Hits on the monster every 200 ms for `ms`, without a swing: how many
/// push it.
fn hits_for(h: &mut Harness, conn: ConnId, ms: u64) -> usize {
    let before = h.sent.len();
    for _ in 0..ms / 200 {
        h.wait(200);
        h.pong(conn);
        h.tick();
        h.attack(conn, FOE);
    }
    pushes(h, before, conn).len()
}

#[test]
fn a_swing_throws_a_monster_once() {
    let (mut h, hero) = world(TARGET);
    for step in 1..=4 {
        moves(&mut h, hero, COMBO, step, 0, START);
        h.wait(400);
    }
    // The last swing's own hit throws it; those told after it do nothing
    // but their damage, however long.
    assert_eq!(hits_for(&mut h, hero, 200), 1);
    let health = h.server.mob_hp(FOE, h.now);
    assert_eq!(hits_for(&mut h, hero, 6_000), 0);
    assert!(h.server.mob_hp(FOE, h.now) < health);
}

#[test]
fn a_combo_quicker_than_anyone_swings_throws_nothing() {
    let (mut h, hero) = world(TARGET);
    for step in 1..=4 {
        moves(&mut h, hero, COMBO, step, 0, START);
    }
    assert_eq!(hits_for(&mut h, hero, 3_000), 0);
}

#[test]
fn a_stun_leaves_a_push_as_it_is() {
    let config = Config::default();
    let sure = Config {
        stun: StateRule {
            chance: 100,
            ..config.stun
        },
        ..config
    };
    let mut h = Harness::with_content(sure, content(TARGET, |_| {}));
    h.quiet_ticks = true;
    let hero = warrior(&mut h, "hero", |c| c.skills[4].level = 40);
    moves(&mut h, hero, WAIT, 0, 0, START);
    h.use_skill(hero, 5, None);
    h.skill_hit(hero, 5, FOE);
    let end = (FOE_AT.0, FOE_AT.1 + 200);
    assert_eq!(pushes(&h, 0, hero), [push(end, 1_000, 1, LIES)]);
    assert_eq!(moved(&h, 0, hero, WAIT), [], "nothing stops it");
    run_for(&mut h, 1_000);
    assert_eq!(h.server.mob_at(FOE), Some(end));
}

#[test]
fn a_thrown_monster_goes_home_once_it_may_get_up() {
    let (mut h, hero) = world(TARGET);
    let watcher = warrior(&mut h, "watcher", |c| c.x += 1_000);
    for step in 1..=4 {
        swing(&mut h, hero, step);
        h.wait(300);
    }
    let before = h.sent.len();
    h.close(hero);
    run_for(&mut h, 800);
    assert_eq!(moved(&h, before, watcher, WALK), [], "it lies");
    run_for(&mut h, 400);
    assert_eq!(moved(&h, before, watcher, WALK).len(), 1);
}

#[test]
fn hit_from_behind_it_falls_on_its_face() {
    let (mut h, hero) = world(TARGET);
    // From the south, where it has its back.
    let behind = (FOE_AT.0, FOE_AT.1 + 200);
    h.go(hero, START, (START.0 + 300, START.1));
    h.go(hero, (START.0 + 300, START.1), (START.0 + 300, behind.1));
    h.go(hero, (START.0 + 300, behind.1), behind);
    for step in 1..=4 {
        moves(&mut h, hero, COMBO, step, 180, behind);
        h.wait(300);
    }
    let before = h.sent.len();
    h.attack(hero, FOE);
    let north = (FOE_AT.0, FOE_AT.1 - 400);
    assert_eq!(pushes(&h, before, hero), [push(north, 1_000, 2, LIES_BACK)]);
}

#[test]
fn what_lies_does_nothing_until_it_may_get_up() {
    let (mut h, hero) = world(&THROWER.replace("throws = true", "throws = false"));
    run_for(&mut h, 300);
    for step in 1..=4 {
        swing(&mut h, hero, step);
        h.wait(300);
    }
    let thrown = pushes(&h, 0, hero);
    assert_eq!(thrown.last().map(|p| (p.fall, p.lies)), Some((1, LIES)));
    // Lying it is hit all the same, but thrown down no more.
    let nearer = (START.0, START.1 + 350);
    h.walk(hero, WALK, nearer.0, nearer.1);
    h.wait(800);
    h.walk(hero, WAIT, nearer.0, nearer.1);
    let before = h.sent.len();
    let health = h.server.mob_hp(FOE, h.now);
    h.use_skill(hero, 2, None);
    h.skill_hit(hero, 2, FOE);
    assert!(h.server.mob_hp(FOE, h.now) < health);
    let again = pushes(&h, before, hero);
    assert_eq!(again.iter().map(|p| p.fall).collect::<Vec<_>>(), [0]);
    // Up again, it fights on.
    let before = h.sent.len();
    run_for(&mut h, 3_000);
    let on = moved(&h, before, hero, ATTACK).len() + moved(&h, before, hero, WALK).len();
    assert!(on > 0, "it fights on");
}

#[test]
fn lying_monsters_neither_bite_nor_walk() {
    let (mut h, hero) = world(&THROWER.replace("throws = true", "throws = false"));
    run_for(&mut h, 300);
    for step in 1..=4 {
        swing(&mut h, hero, step);
        h.wait(300);
    }
    let before = h.sent.len();
    run_for(&mut h, 800);
    assert!(moved(&h, before, hero, ATTACK).is_empty());
    assert!(moved(&h, before, hero, WALK).is_empty());
    run_for(&mut h, 600);
    assert!(
        !moved(&h, before, hero, WALK).is_empty(),
        "back to the hero"
    );
}

#[test]
fn a_bite_does_not_stop_a_push() {
    let (mut h, hero) = world(&THROWER.replace("throws = true", "throws = false"));
    run_for(&mut h, 300);
    // It bites every 2 s: push it just before.
    let bites = |h: &Harness| moved(h, 0, hero, ATTACK).len();
    assert_eq!(bites(&h), 1);
    run_for(&mut h, 1_600);
    assert_eq!(bites(&h), 1);
    assert!(swing(&mut h, hero, 1).is_some());
    run_for(&mut h, 500);
    assert_eq!(bites(&h), 2);
    let end = pushes(&h, 0, hero).last().map(|p| (p.x, p.y)).unwrap();
    let bite = moved(&h, 0, hero, ATTACK).pop().unwrap();
    assert_eq!((bite.x, bite.y, bite.duration), (end.0, end.1, 0));
    assert_ne!(h.server.mob_position(FOE, h.now), Some(end), "on its way");
    h.wait(1_000);
    assert_eq!(h.server.mob_position(FOE, h.now), Some(end));
}

#[test]
fn one_player_at_a_time_pushes_a_monster() {
    let (mut h, hero) = world(TARGET);
    let other = warrior(&mut h, "other", |_| {});
    assert!(swing(&mut h, hero, 1).is_some());
    h.wait(1_000);
    // The other's hits only throw it down.
    for step in 1..=3 {
        assert_eq!(swing(&mut h, other, step), None, "step {step}");
        h.wait(300);
    }
    let thrown = swing(&mut h, other, 4).unwrap();
    assert_eq!((thrown.slide, thrown.fall), (0, 1));
    // Once the first left it alone for 3 s, they push it, from near.
    h.wait(3_000);
    let near = (START.0, START.1 + 100);
    h.go(other, START, near);
    moves(&mut h, other, COMBO, 1, 0, near);
    let before = h.sent.len();
    h.attack(other, FOE);
    let pushed = pushes(&h, before, other);
    assert!(matches!(&pushed[..], [p] if p.slide > 0), "{pushed:?}");
    h.wait(300);
    assert_eq!(swing(&mut h, hero, 1), None);
}

#[test]
fn from_afar_nobody_begins_to_push() {
    let (mut h, hero) = world(TARGET);
    let far = (START.0, START.1 - 100);
    h.go(hero, START, far);
    moves(&mut h, hero, COMBO, 1, 0, far);
    let before = h.sent.len();
    h.attack(hero, FOE);
    assert!(pushes(&h, before, hero).is_empty(), "3 m away");
}

#[test]
fn some_monsters_stay_where_they_are() {
    for foe in [
        // Never moves; too heavy for any blow.
        "hp = 1000000\nmoves = false\nfalls = { front = [1, 1], back = [1, 1] }\n",
        "hp = 1000000\nfirm = true\nfalls = { front = [1, 1], back = [1, 1] }\n",
    ] {
        let (mut h, hero) = world(foe);
        for step in 1..=4 {
            assert_eq!(swing(&mut h, hero, step), None, "{foe}");
            h.wait(300);
        }
    }
    // One without a fall slides on its feet.
    let (mut h, hero) = world("hp = 1000000\n");
    for step in 1..=3 {
        swing(&mut h, hero, step);
        h.wait(300);
    }
    let last = swing(&mut h, hero, 4).unwrap();
    assert_eq!((last.slide, last.fall, last.lies), (1_000, 0, 0));
}

#[test]
fn a_wall_shortens_a_push() {
    // A wall 3 m south of the monster, east to west.
    let walls = |mask: &mut WalkMap| {
        for x in 140..=160 {
            mask.set_blocked(x, 66, true);
        }
    };
    let mut h = Harness::with_content(Config::default(), content(TARGET, walls));
    h.quiet_ticks = true;
    let hero = warrior(&mut h, "hero", |_| {});
    for step in 1..=3 {
        moves(&mut h, hero, COMBO, step, 0, START);
        h.wait(300);
    }
    let thrown = swing(&mut h, hero, 4).unwrap();
    assert_eq!((thrown.x, thrown.y), (FOE_AT.0, FOE_AT.1 + 200), "half");
    assert!(thrown.y < BASE.1 + 6_600);
}

#[test]
fn skills_push_by_their_hits_or_their_flags() {
    let hit = |skill: u8, hits: usize| {
        let (mut h, hero) = world(TARGET);
        moves(&mut h, hero, WAIT, 0, 0, START);
        h.use_skill(hero, skill, None);
        for _ in 0..hits {
            h.skill_hit(hero, skill, FOE);
            h.wait(200);
        }
        pushes(&h, 0, hero)
            .iter()
            .map(|p| (p.y - FOE_AT.1, p.fall))
            .collect::<Vec<_>>()
    };
    // Its first cut does nothing, its second throws half a metre.
    assert_eq!(hit(1, 1), []);
    assert_eq!(hit(1, 2), [(50, 1)]);
    // `crush` 2 m, `crush_long` twice as far.
    assert_eq!(hit(2, 1), [(200, 1)]);
    assert_eq!(hit(3, 1), [(400, 1)]);
}

#[test]
fn a_killing_blow_throws_the_dead() {
    let (mut h, hero) = world(&TARGET.replace("1000000", "1"));
    for step in 1..=3 {
        moves(&mut h, hero, COMBO, step, 0, START);
        h.wait(300);
    }
    let before = h.sent.len();
    let thrown = swing(&mut h, hero, 4);
    let end = (FOE_AT.0, FOE_AT.1 + 400);
    assert_eq!(thrown, Some(push(end, 1_000, 1, LIES)));
    let names: Vec<&str> = h.sent[before..]
        .iter()
        .filter(|(conn, _)| *conn == hero)
        .map(|(_, packet)| packet.name())
        .collect();
    let at = |name: &str| names.iter().position(|n| *n == name);
    assert!(at("EntityPushed") < at("EntityDied"), "{names:?}");
    // It lies where the blow took it.
    assert_eq!(h.server.mob_at(FOE), Some(end));
}

#[test]
fn who_comes_to_see_it_sees_it_lie() {
    let (mut h, hero) = world(TARGET);
    for step in 1..=4 {
        swing(&mut h, hero, step);
        h.wait(300);
    }
    let before = h.sent.len();
    let late = warrior(&mut h, "late", |_| {});
    let shown = pushes(&h, before, late);
    let [shown] = &shown[..] else {
        panic!("{shown:?}");
    };
    assert_eq!(shown.fall, 1);
    assert!(shown.lies <= LIES - 300 && shown.slide <= 700, "{shown:?}");
}

#[test]
fn a_heavy_attack_throws_the_player_down_when_it_lands() {
    let (mut h, hero) = world(THROWER);
    let vid = h.client(hero).vid.unwrap();
    let watcher = warrior(&mut h, "watcher", |c| c.x += 1_500);
    let mut bitten = None;
    for _ in 0..40 {
        h.wait(100);
        h.tick();
        let bites = moved(&h, 0, hero, ATTACK);
        if let Some(bite) = bites.first() {
            // The only attack with a weight.
            assert_eq!(bite.argument, 2);
            bitten.get_or_insert(h.now);
        }
        if !pushes(&h, 0, hero).is_empty() {
            break;
        }
    }
    let bitten = bitten.expect("a bite");
    assert_eq!(h.now.since(bitten), 500, "half a second later");
    let down = EntityPushed {
        vid,
        x: START.0,
        y: START.1,
        slide: 0,
        fall: 2,
        lies: 700,
    };
    // It faced south-east by chance (90): the monster struck from its side.
    let shown = pushes(&h, 0, hero);
    assert_eq!(shown.len(), 1);
    assert_eq!(
        (shown[0].vid, shown[0].x, shown[0].y),
        (vid, down.x, down.y)
    );
    assert!(shown[0].fall > 0 && shown[0].lies >= 700, "{shown:?}");
    assert_eq!(pushes(&h, 0, watcher), shown, "others see it");
    // On the ground it can't fight.
    let health = h.server.mob_hp(FOE, h.now);
    assert_eq!(swing(&mut h, hero, 1), None);
    h.use_skill(hero, 2, None);
    h.skill_hit(hero, 2, FOE);
    assert_eq!(h.server.mob_hp(FOE, h.now), health);
    assert!(moved(&h, 0, watcher, COMBO).is_empty());
    // Walking gets it up at once.
    let before = h.sent.len();
    h.walk(hero, WALK, START.0 - 100, START.1);
    assert_eq!(moved(&h, before, watcher, WALK).len(), 1);
    h.wait(400);
    h.walk(hero, WAIT, START.0 - 100, START.1);
    moves(&mut h, hero, COMBO, 1, 0, (START.0 - 100, START.1));
    h.attack(hero, FOE);
    assert!(h.server.mob_hp(FOE, h.now) < health);
}

#[test]
fn heavy_attacks_land_with_their_motions() {
    // Half a second in, at the motion's own speed: also at none.
    for (speed, lands) in [(200, 300), (50, 1_000), (0, 500)] {
        let (mut h, hero) = world(&format!("{THROWER}attack_speed = {speed}\n"));
        let mut bitten = None;
        until_thrown_with(&mut h, hero, |h| {
            if !moved(h, 0, hero, ATTACK).is_empty() {
                bitten.get_or_insert(h.now);
            }
        });
        let after = h.now.since(bitten.expect("a bite"));
        assert_eq!(after, lands, "at {speed}");
    }
}

/// The player on `hero` until a monster threw it down.
fn until_thrown(h: &mut Harness, hero: ConnId) {
    until_thrown_with(h, hero, |_| {});
}

/// Ticks until the player is thrown down, `each` called after every one.
fn until_thrown_with(h: &mut Harness, hero: ConnId, mut each: impl FnMut(&Harness)) {
    for _ in 0..60 {
        h.wait(100);
        h.tick();
        each(h);
        if !pushes(h, 0, hero).is_empty() {
            return;
        }
    }
    panic!("never thrown");
}

#[test]
fn a_walk_on_its_way_ends_where_the_player_fell() {
    let (mut h, hero) = world(THROWER);
    let watcher = warrior(&mut h, "watcher", |c| c.x += 1_500);
    until_thrown(&mut h, hero);
    let before = h.sent.len();
    // Sent before its client heard of the fall, which then stops it.
    h.walk(hero, WALK, START.0 - 1_000, START.1);
    h.wait(100);
    h.walk(hero, WAIT, START.0, START.1);
    let stop = moved(&h, before, watcher, WAIT);
    assert_eq!((stop[0].x, stop[0].y), START);
    // Still down, the same stop does nothing, and is nothing odd.
    let (mut h, hero) = world(THROWER);
    until_thrown(&mut h, hero);
    let before = h.log.len();
    h.walk(hero, WAIT, START.0, START.1);
    assert!(!h.log[before..].contains("Ignored"), "{}", &h.log[before..]);
}

#[test]
fn a_refused_walk_leaves_the_player_on_the_ground() {
    // A wall 2 m north of the player, east to west.
    let walls = |mask: &mut WalkMap| {
        for x in 130..=170 {
            mask.set_blocked(x, 57, true);
        }
    };
    let mut h = Harness::with_content(Config::default(), content(THROWER, walls));
    h.quiet_ticks = true;
    let hero = warrior(&mut h, "hero", |_| {});
    let watcher = warrior(&mut h, "watcher", |c| c.x += 1_500);
    until_thrown(&mut h, hero);
    let fell = pushes(&h, 0, hero).remove(0);
    h.wait(200);
    let before = h.sent.len();
    h.walk(hero, WALK, START.0, START.1 - 1_000);
    // Both clients took it for up: they are told that it lies on.
    let still = EntityPushed {
        lies: fell.lies - 200,
        ..fell
    };
    let told = pushes(&h, before, hero);
    assert_eq!(told, [still]);
    assert_eq!(pushes(&h, before, watcher), told);
    // One that stands isn't.
    h.wait(5_000);
    let before = h.sent.len();
    h.walk(hero, WALK, START.0, START.1 - 1_000);
    assert_eq!(pushes(&h, before, hero), []);
}

#[test]
fn a_skill_that_stays_on_rests_while_its_user_lies() {
    let (mut h, hero) = world(THROWER);
    h.use_skill(hero, 6, None);
    h.set_target(hero, FOE);
    let mut down = None;
    for _ in 0..80 {
        let (before, health) = (h.sent.len(), h.server.mob_hp(FOE, h.now));
        h.wait(100);
        h.pong(hero);
        h.tick();
        if let Some(fall) = pushes(&h, before, hero).first() {
            down = Some(h.now.plus(u64::from(fall.lies)));
        }
        if down.is_some_and(|until| h.now < until) {
            assert_eq!(h.server.mob_hp(FOE, h.now), health);
        }
    }
    assert!(down.is_some());
}

#[test]
fn a_heavy_attack_misses_who_is_gone_and_who_keeps_their_feet() {
    // Gone before it lands.
    let (mut h, hero) = world(THROWER);
    let until_bitten = |h: &mut Harness, hero: ConnId| {
        for _ in 0..40 {
            if !moved(h, 0, hero, ATTACK).is_empty() {
                return;
            }
            h.wait(100);
            h.tick();
        }
        panic!("no bite");
    };
    until_bitten(&mut h, hero);
    h.walk(hero, WALK, START.0, START.1 - 1_500);
    run_for(&mut h, 600);
    assert!(pushes(&h, 0, hero).is_empty(), "out of its reach");
    // Kept on its feet by a skill, from grand master on.
    for (level, falls) in [(29, true), (30, false)] {
        let mut h = Harness::with_content(Config::default(), content(THROWER, |_| {}));
        h.quiet_ticks = true;
        let hero = warrior(&mut h, "hero", |c| c.skills[3].level = level);
        h.use_skill(hero, 4, None);
        until_bitten(&mut h, hero);
        run_for(&mut h, 3_000);
        assert_eq!(!pushes(&h, 0, hero).is_empty(), falls, "level {level}");
    }
    // Using an attack skill.
    let (mut h, hero) = world(THROWER);
    until_bitten(&mut h, hero);
    h.use_skill(hero, 1, None);
    run_for(&mut h, 600);
    assert!(pushes(&h, 0, hero).is_empty(), "it is using a skill");
}

#[test]
fn a_player_is_thrown_down_again_only_once_it_stands() {
    // Bites come every 2 s. Facing the monster it lies for 1 s and gets up
    // for 1.5 s, whether it fights on as soon as it may or not.
    for fights in [false, true] {
        let (mut h, hero) = world(THROWER);
        moves(&mut h, hero, WAIT, 0, 0, START);
        moves(&mut h, hero, ATTACK, 0, 0, START);
        let mut falls = Vec::new();
        for _ in 0..150 {
            let before = h.sent.len();
            h.wait(100);
            h.pong(hero);
            h.tick();
            if !pushes(&h, before, hero).is_empty() {
                falls.push(h.now);
            }
            if fights {
                moves(&mut h, hero, ATTACK, 0, 0, START);
            }
        }
        assert!(falls.len() >= 3, "{falls:?}");
        for pair in falls.windows(2) {
            assert!(pair[1].since(pair[0]) >= 2_500, "{fights}: {falls:?}");
        }
    }
}
