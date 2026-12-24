//! What an item does, in words (`docs/specs/ui.md`, "An item's values"):
//! its attack or defence, what using it gives, and what it adds when worn,
//! for the tooltips over it in the bag, a shop and the Build window.

use m2_assets::items::Items;
use m2_content::{BOOST_APPLIES, bonus};
use m2_formats::ItemRecord;
use m2_ui::Colour;

use crate::interface::TOOLTIP_DETAIL;

/// Colour of what an item adds when worn.
const BONUS: Colour = [150, 230, 150, 255];
/// Colour of what it takes away.
const PENALTY: Colour = [235, 150, 135, 255];
/// Colour of what does nothing on openm2's server.
const NOTHING: Colour = [140, 140, 140, 255];

/// The client's numbering of the kinds and subtypes read here.
const WEAPON: u8 = 1;
const ARROWS: u8 = 6;
const ARMOUR: u8 = 2;
const USE: u8 = 3;
const POTION: u8 = 0;
const RAISES: u8 = 7;
const POTION_AT_ONCE: u8 = 11;
const CURE: u8 = 12;
const HIDES: u8 = 13;
/// A stone that goes into another item: its wear flags say which.
const SOUL_STONE: u8 = 10;

/// What item `vnum` does, a line each; none for an item `items` doesn't
/// have or that says nothing of it.
pub(crate) fn value_lines(items: &Items, vnum: u32) -> Vec<(String, Colour)> {
    let Some(info) = items.get(vnum) else {
        return Vec::new();
    };
    let record = &info.record;
    let mut lines: Vec<(String, Colour)> = own_values(record)
        .into_iter()
        .map(|line| (line, TOOLTIP_DETAIL))
        .collect();
    // What isn't worn adds nothing: a costume, a belt, a soul stone.
    let worn = record.wear_flags != 0 && record.kind != SOUL_STONE;
    for apply in record.applies.iter().filter(|apply| apply.value != 0) {
        match bonus_line(apply.kind, apply.value) {
            Some((line, Works::Here)) if worn => {
                let colour = if apply.value < 0 { PENALTY } else { BONUS };
                lines.push((line, colour));
            }
            Some((line, Works::BetweenPlayers)) => {
                lines.push((format!("{line} (player fights only)"), NOTHING));
            }
            Some((line, Works::Here | Works::Nowhere)) => {
                lines.push((format!("{line} (no effect)"), NOTHING));
            }
            None => {}
        }
    }
    lines
}

/// `from`–`to`, or one number when they are the same.
fn range(from: i64, to: i64) -> String {
    let (from, to) = (from.min(to), from.max(to));
    if from == to {
        from.to_string()
    } else {
        format!("{from}\u{2013}{to}")
    }
}

/// What its kind and values say: attack, defence, what using it gives.
fn own_values(record: &ItemRecord) -> Vec<String> {
    let [a, b, c, d, e, f] = record.values.map(i64::from);
    let mut lines = Vec::new();
    match (record.kind, record.subtype) {
        (WEAPON, ARROWS) => {}
        (WEAPON, _) => {
            // The bonus counts as the roll does, on both ends.
            for (name, least, most) in [("Attack", d, e), ("Magic attack", b, c)] {
                if least.max(most) > 0 {
                    lines.push(format!("{name} {}", range(least + f, most + f)));
                }
            }
        }
        (ARMOUR, _) => {
            let defence = b + 2 * f;
            if defence > 0 {
                lines.push(format!("Defence {defence}"));
            }
        }
        (USE, POTION | POTION_AT_ONCE) => {
            let percents = if record.subtype == POTION_AT_ONCE {
                (d, e)
            } else {
                (0, 0)
            };
            for (name, flat, percent) in [("Health", a, percents.0), ("Mana", b, percents.1)] {
                if flat > 0 {
                    lines.push(format!("{name} +{flat}"));
                }
                if percent > 0 {
                    lines.push(format!("{name} +{percent}%"));
                }
            }
        }
        (USE, RAISES) => {
            let raised = u8::try_from(a)
                .ok()
                .filter(|kind| BOOST_APPLIES.contains(kind))
                .zip(i32::try_from(c).ok())
                .and_then(|(kind, amount)| bonus_line(kind, amount));
            if let (Some((line, Works::Here)), true) = (raised, b > 0) {
                lines.push(format!("{line} for {}", lasts(b)));
            }
        }
        (USE, CURE) => lines.push("Cures poison".to_owned()),
        (USE, HIDES) => lines.push("Hides you from monsters".to_owned()),
        _ => {}
    }
    lines
}

/// `seconds` in words: `10 min`, `45 s`.
fn lasts(seconds: i64) -> String {
    if seconds >= 60 && seconds % 60 == 0 {
        format!("{} min", seconds / 60)
    } else {
        format!("{seconds} s")
    }
}

/// Where a bonus does something on openm2's server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Works {
    /// In the world, alone or not.
    Here,
    /// Only when players fight each other, which they can't yet.
    BetweenPlayers,
    /// Nowhere: openm2 has nothing it adds to.
    Nowhere,
}

/// Bonus `kind` of `n` in words, and where it works; `None` for a number
/// no bonus has.
fn bonus_line(kind: u8, n: i32) -> Option<(String, Works)> {
    let here = match kind {
        bonus::MAX_HEALTH => format!("Most health {n:+}"),
        bonus::MAX_MANA => format!("Most mana {n:+}"),
        bonus::VITALITY => format!("Vitality {n:+}"),
        bonus::INTELLIGENCE => format!("Intelligence {n:+}"),
        bonus::STRENGTH => format!("Strength {n:+}"),
        bonus::DEXTERITY => format!("Dexterity {n:+}"),
        bonus::ATTACK_SPEED => format!("Attack speed {n:+}%"),
        bonus::MOVE_SPEED => format!("Movement speed {n:+}%"),
        bonus::CASTING_SPEED => format!("Cooldowns {:+}%", -i64::from(n)),
        bonus::HEALTH_REGEN => format!("Health comes back {n:+}%"),
        bonus::MANA_REGEN => format!("Mana comes back {n:+}%"),
        bonus::POISON => format!("Poisons {n}% of the time"),
        bonus::STUN => format!("Stuns {n}% of the time"),
        bonus::SLOW => format!("Slows {n}% of the time"),
        bonus::CRITICAL => format!("Critical hits {n}%"),
        bonus::PIERCING => format!("Piercing hits {n}%"),
        bonus::AGAINST_HALF_HUMANS => format!("Against half-humans {n:+}%"),
        bonus::AGAINST_ANIMALS => format!("Against animals {n:+}%"),
        bonus::AGAINST_ORCS => format!("Against orcs {n:+}%"),
        bonus::AGAINST_MYSTICS => format!("Against mystics {n:+}%"),
        bonus::AGAINST_UNDEAD => format!("Against undead {n:+}%"),
        bonus::AGAINST_DEVILS => format!("Against devils {n:+}%"),
        bonus::AGAINST_MONSTERS => format!("Against monsters {n:+}%"),
        bonus::HEALTH_FROM_HITS => format!("1 hit in 10 gives back {n}% as health"),
        bonus::MANA_FROM_HITS => format!("1 hit in 10 gives back {n}% as mana"),
        bonus::HEALTH_FROM_KILLS => format!("1 kill in 10 gives back {n}% health"),
        bonus::MANA_FROM_KILLS => format!("1 kill in 10 gives back {n}% mana"),
        bonus::BLOCK => format!("Blocks {n}% of close hits"),
        bonus::DODGE => format!("Dodges {n}% of shots"),
        bonus::RESIST_ARROWS => format!("Arrow resistance {n}%"),
        bonus::RESIST_MAGIC => format!("Magic resistance {n}%"),
        bonus::RESIST_FIRE => format!("Fire resistance {n}%"),
        bonus::RESIST_LIGHTNING => format!("Lightning resistance {n}%"),
        bonus::RESIST_WIND => format!("Wind resistance {n}%"),
        bonus::RESIST_ICE => format!("Ice resistance {n}%"),
        bonus::RESIST_EARTH => format!("Earth resistance {n}%"),
        bonus::RESIST_DARK => format!("Darkness resistance {n}%"),
        bonus::RESIST_POISON => format!("Poison resistance {n}%"),
        bonus::RESIST_HITS => format!("Damage from hits -{n}%"),
        bonus::REFLECT => format!("Reflects {n}% of close hits"),
        bonus::MORE_EXPERIENCE => format!("{n}% of kills give more experience"),
        bonus::EXPERIENCE_PERCENT => format!("Experience {n:+}%"),
        bonus::DOUBLE_GOLD => format!("{n}% of kills drop double gold"),
        bonus::DOUBLE_DROPS => format!("{n}% of kills drop double items"),
        bonus::POTIONS => format!("Potions {n:+}%"),
        bonus::ATTACK => format!("Attack {n:+}"),
        bonus::ATTACK_PERCENT => format!("Attack {n:+}%"),
        bonus::DEFENCE | bonus::DEFENCE_TOO => format!("Defence {n:+}"),
        bonus::DEFENCE_PERCENT => format!("Defence {n:+}%"),
        bonus::MAGIC_ATTACK => format!("Magic attack {n:+}"),
        bonus::MAGIC_DEFENCE => format!("Magic defence {n:+}"),
        bonus::MAGIC_PERCENT => format!("Magic attack {n:+}%"),
        bonus::ATTACK_AND_MAGIC_PERCENT => format!("Attack and magic {n:+}%"),
        bonus::MAX_HEALTH_PERCENT => format!("Most health {n:+}%"),
        bonus::MAX_MANA_PERCENT => format!("Most mana {n:+}%"),
        bonus::SKILL => format!("One skill's damage {:+}%", bonus::one_skill(n).1),
        bonus::SKILL_DAMAGE => format!("Skill damage {n:+}%"),
        bonus::HIT_DAMAGE => format!("Hit damage {n:+}%"),
        _ => return elsewhere(kind, n),
    };
    Some((here, Works::Here))
}

/// The bonuses that do nothing in openm2's world yet: those for fights
/// between players, and those of what openm2 has not.
fn elsewhere(kind: u8, n: i32) -> Option<(String, Works)> {
    let between = match kind {
        25 => format!("Burns mana {n}% of the time"),
        29 => format!("Sword resistance {n}%"),
        30 => format!("Two-handed resistance {n}%"),
        31 => format!("Dagger resistance {n}%"),
        32 => format!("Bell resistance {n}%"),
        33 => format!("Fan resistance {n}%"),
        59 => format!("Against warriors {n:+}%"),
        60 => format!("Against ninjas {n:+}%"),
        61 => format!("Against suras {n:+}%"),
        62 => format!("Against shamans {n:+}%"),
        73 => format!("Damage from skills -{n}%"),
        78 => format!("Damage from warriors -{n}%"),
        79 => format!("Damage from ninjas -{n}%"),
        80 => format!("Damage from suras -{n}%"),
        81 => format!("Damage from shamans -{n}%"),
        90 => format!("Critical hits on you -{n}%"),
        91 => format!("Piercing hits on you -{n}%"),
        _ => {
            let nowhere = match kind {
                58 => format!("Most stamina {n:+}"),
                _ => return None,
            };
            return Some((nowhere, Works::Nowhere));
        }
    };
    Some((between, Works::BetweenPlayers))
}

#[cfg(test)]
mod tests {
    use super::*;
    use m2_assets::items::ItemInfo;
    use m2_formats::proto::TypeValue;

    fn lines(record: ItemRecord) -> Vec<(String, Colour)> {
        let items = Items::from_infos(
            vec![ItemInfo {
                record: ItemRecord { vnum: 7, ..record },
                icon: None,
                model: None,
                glow: 0,
            }],
            None,
        );
        value_lines(&items, 7)
    }

    fn texts(record: ItemRecord) -> Vec<String> {
        lines(record).into_iter().map(|(line, _)| line).collect()
    }

    fn bonuses(list: &[(u8, i32)]) -> [TypeValue; 3] {
        let mut applies = [TypeValue::default(); 3];
        for (apply, (kind, value)) in applies.iter_mut().zip(list) {
            (apply.kind, apply.value) = (*kind, *value);
        }
        applies
    }

    #[test]
    fn a_weapon_says_its_attack_and_what_it_adds() {
        let blade = lines(ItemRecord {
            kind: WEAPON,
            values: [0, 10, 14, 20, 30, 5],
            wear_flags: 16,
            applies: bonuses(&[(bonus::ATTACK_SPEED, 17), (bonus::MOVE_SPEED, -2), (60, 10)]),
            ..ItemRecord::default()
        });
        let line = |text: &str, colour| (text.to_owned(), colour);
        assert_eq!(
            blade,
            [
                line("Attack 25\u{2013}35", TOOLTIP_DETAIL),
                line("Magic attack 15\u{2013}19", TOOLTIP_DETAIL),
                line("Attack speed +17%", BONUS),
                line("Movement speed -2%", PENALTY),
                line("Against ninjas +10% (player fights only)", NOTHING),
            ]
        );
    }

    #[test]
    fn an_armour_says_its_defence() {
        let coat = ItemRecord {
            kind: ARMOUR,
            values: [0, 40, 0, 3, 0, 6],
            applies: bonuses(&[(58, 50), (bonus::MOVE_SPEED, 0)]),
            ..ItemRecord::default()
        };
        assert_eq!(texts(coat), ["Defence 52", "Most stamina +50 (no effect)"]);
        let secret = ItemRecord {
            wear_flags: 128,
            applies: bonuses(&[(bonus::SKILL, 0x1180_0005)]),
            ..ItemRecord::default()
        };
        assert_eq!(texts(secret), ["One skill's damage +5%"]);
    }

    #[test]
    fn what_is_not_worn_adds_nothing() {
        let hair = ItemRecord {
            kind: 28,
            applies: bonuses(&[(bonus::MAX_HEALTH, 500)]),
            ..ItemRecord::default()
        };
        let line = |text: &str| vec![(text.to_owned(), NOTHING)];
        assert_eq!(lines(hair), line("Most health +500 (no effect)"));
        let stone = ItemRecord {
            kind: SOUL_STONE,
            wear_flags: 16,
            applies: bonuses(&[(bonus::CRITICAL, 5)]),
            ..ItemRecord::default()
        };
        assert_eq!(lines(stone), line("Critical hits 5% (no effect)"));
    }

    #[test]
    fn what_is_used_says_what_it_gives() {
        let used = |subtype: u8, values: [i32; 6]| {
            texts(ItemRecord {
                kind: USE,
                subtype,
                values,
                ..ItemRecord::default()
            })
        };
        assert_eq!(used(POTION, [300, 0, 0, 9, 9, 0]), ["Health +300"]);
        assert_eq!(
            used(POTION_AT_ONCE, [0, 50, 0, 20, 0, 0]),
            ["Health +20%", "Mana +50"]
        );
        assert_eq!(
            used(RAISES, [7, 600, 25, 0, 0, 0]),
            ["Attack speed +25% for 10 min"]
        );
        assert_eq!(used(RAISES, [5, 45, 8, 0, 0, 0]), ["Strength +8 for 45 s"]);
        assert_eq!(
            used(RAISES, [53, 1_800, 10, 0, 0, 0]),
            ["Attack +10 for 30 min"]
        );
        assert!(used(RAISES, [1, 600, 10, 0, 0, 0]).is_empty(), "not raised");
        assert_eq!(used(CURE, [0; 6]), ["Cures poison"]);
    }

    #[test]
    fn an_item_that_says_nothing_has_no_lines() {
        assert!(lines(ItemRecord::default()).is_empty());
        assert!(value_lines(&Items::default(), 7).is_empty());
        let odd = ItemRecord {
            applies: bonuses(&[(255, 5)]),
            ..ItemRecord::default()
        };
        assert!(lines(odd).is_empty());
    }

    #[test]
    fn a_line_fits_beside_the_windows() {
        for kind in 0..=91 {
            if let Some((line, _)) = bonus_line(kind, 100) {
                assert!(line.len() <= 44, "{line}");
            }
        }
    }
}
