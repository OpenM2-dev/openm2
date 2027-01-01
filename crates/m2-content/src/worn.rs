//! What items add when worn (`docs/specs/server/content.md`, "Bonuses"):
//! the numbers of the bonuses, in the client's numbering, and the sum of
//! what a player wears.

use crate::model::{Item, Monster};

/// The numbers of the bonuses the server puts in force (an item's
/// `applies`; the client's numbering).
#[allow(missing_docs)]
pub mod bonus {
    pub const MAX_HEALTH: u8 = 1;
    pub const MAX_MANA: u8 = 2;
    pub const VITALITY: u8 = 3;
    pub const INTELLIGENCE: u8 = 4;
    pub const STRENGTH: u8 = 5;
    pub const DEXTERITY: u8 = 6;
    pub const ATTACK_SPEED: u8 = 7;
    pub const MOVE_SPEED: u8 = 8;
    pub const CASTING_SPEED: u8 = 9;
    pub const HEALTH_REGEN: u8 = 10;
    pub const MANA_REGEN: u8 = 11;
    pub const POISON: u8 = 12;
    pub const STUN: u8 = 13;
    pub const SLOW: u8 = 14;
    pub const CRITICAL: u8 = 15;
    pub const PIERCING: u8 = 16;
    pub const AGAINST_HALF_HUMANS: u8 = 17;
    pub const AGAINST_ANIMALS: u8 = 18;
    pub const AGAINST_ORCS: u8 = 19;
    pub const AGAINST_MYSTICS: u8 = 20;
    pub const AGAINST_UNDEAD: u8 = 21;
    pub const AGAINST_DEVILS: u8 = 22;
    pub const HEALTH_FROM_HITS: u8 = 23;
    pub const MANA_FROM_HITS: u8 = 24;
    pub const MANA_BURN: u8 = 25;
    pub const BLOCK: u8 = 27;
    pub const DODGE: u8 = 28;
    pub const RESIST_SWORDS: u8 = 29;
    pub const RESIST_TWO_HANDED: u8 = 30;
    pub const RESIST_DAGGERS: u8 = 31;
    pub const RESIST_BELLS: u8 = 32;
    pub const RESIST_FANS: u8 = 33;
    pub const RESIST_ARROWS: u8 = 34;
    pub const RESIST_FIRE: u8 = 35;
    pub const RESIST_LIGHTNING: u8 = 36;
    pub const RESIST_MAGIC: u8 = 37;
    pub const RESIST_WIND: u8 = 38;
    pub const REFLECT: u8 = 39;
    pub const RESIST_POISON: u8 = 41;
    pub const MANA_FROM_KILLS: u8 = 42;
    pub const MORE_EXPERIENCE: u8 = 43;
    pub const DOUBLE_GOLD: u8 = 44;
    pub const DOUBLE_DROPS: u8 = 45;
    pub const POTIONS: u8 = 46;
    pub const HEALTH_FROM_KILLS: u8 = 47;
    pub const SKILL: u8 = 51;
    pub const BOW_DISTANCE: u8 = 52;
    pub const ATTACK: u8 = 53;
    pub const DEFENCE: u8 = 54;
    pub const MAGIC_ATTACK: u8 = 55;
    pub const MAGIC_DEFENCE: u8 = 56;
    pub const AGAINST_WARRIORS: u8 = 59;
    pub const AGAINST_NINJAS: u8 = 60;
    pub const AGAINST_SURAS: u8 = 61;
    pub const AGAINST_SHAMANS: u8 = 62;
    pub const AGAINST_MONSTERS: u8 = 63;
    pub const ATTACK_PERCENT: u8 = 64;
    pub const DEFENCE_PERCENT: u8 = 65;
    pub const EXPERIENCE_PERCENT: u8 = 66;
    pub const MAX_HEALTH_PERCENT: u8 = 69;
    pub const MAX_MANA_PERCENT: u8 = 70;
    pub const SKILL_DAMAGE: u8 = 71;
    pub const HIT_DAMAGE: u8 = 72;
    pub const RESIST_SKILLS: u8 = 73;
    pub const RESIST_HITS: u8 = 74;
    pub const RESIST_WARRIORS: u8 = 78;
    pub const RESIST_NINJAS: u8 = 79;
    pub const RESIST_SURAS: u8 = 80;
    pub const RESIST_SHAMANS: u8 = 81;
    pub const DEFENCE_TOO: u8 = 83;
    pub const MAGIC_PERCENT: u8 = 85;
    pub const ATTACK_AND_MAGIC_PERCENT: u8 = 86;
    pub const RESIST_ICE: u8 = 87;
    pub const RESIST_EARTH: u8 = 88;
    pub const RESIST_DARK: u8 = 89;
    pub const RESIST_CRITICAL: u8 = 90;
    pub const RESIST_PIERCING: u8 = 91;

    /// Whether one copy of an item may have bonus `kind`: one the server
    /// puts in force, but for [`SKILL`], whose value says more than how
    /// much.
    pub fn rolls(kind: u8) -> bool {
        matches!(
            kind,
            MAX_HEALTH..=MANA_BURN
                | BLOCK..=REFLECT
                | RESIST_POISON..=HEALTH_FROM_KILLS
                | BOW_DISTANCE..=MAGIC_DEFENCE
                | AGAINST_WARRIORS..=EXPERIENCE_PERCENT
                | MAX_HEALTH_PERCENT..=RESIST_HITS
                | RESIST_WARRIORS..=RESIST_SHAMANS
                | DEFENCE_TOO
                | MAGIC_PERCENT..=RESIST_PIERCING
        )
    }

    /// What a [`SKILL`] bonus of `value` says: its skill, in the highest 8
    /// bits, and the percent more damage it gives it, or less: 1 in the
    /// next bit is more, and the rest is how much.
    pub fn one_skill(value: i32) -> (u8, i64) {
        let [skill, sign, high, low] = value.to_be_bytes();
        let amount = i64::from(u32::from_be_bytes([0, sign & 0x7f, high, low]));
        (skill, if sign & 0x80 != 0 { amount } else { -amount })
    }
}

/// One more than the highest bonus number (the client's 91).
const KINDS: usize = 92;

/// The bonus against each race of monsters, by the race's flag (the
/// client's numbering).
const AGAINST_RACES: [(u32, u8); 6] = [
    (1, bonus::AGAINST_ANIMALS),
    (1 << 1, bonus::AGAINST_UNDEAD),
    (1 << 2, bonus::AGAINST_DEVILS),
    (1 << 3, bonus::AGAINST_HALF_HUMANS),
    (1 << 4, bonus::AGAINST_ORCS),
    (1 << 5, bonus::AGAINST_MYSTICS),
];

/// The resistance to each element a monster may attack with, by its race
/// flag (the client's numbering).
const ELEMENTS: [(u32, u8); 6] = [
    (1 << 11, bonus::RESIST_LIGHTNING),
    (1 << 12, bonus::RESIST_FIRE),
    (1 << 13, bonus::RESIST_ICE),
    (1 << 14, bonus::RESIST_WIND),
    (1 << 15, bonus::RESIST_EARTH),
    (1 << 16, bonus::RESIST_DARK),
];

/// The bonus against each job of players, and the resistance to each, by
/// the job's number.
const AGAINST_JOBS: [u8; 4] = [
    bonus::AGAINST_WARRIORS,
    bonus::AGAINST_NINJAS,
    bonus::AGAINST_SURAS,
    bonus::AGAINST_SHAMANS,
];
const RESIST_JOBS: [u8; 4] = [
    bonus::RESIST_WARRIORS,
    bonus::RESIST_NINJAS,
    bonus::RESIST_SURAS,
    bonus::RESIST_SHAMANS,
];

/// The resistance to the hits of each kind of weapon, by its subtype (the
/// client's numbering).
const RESIST_WEAPONS: [u8; 6] = [
    bonus::RESIST_SWORDS,
    bonus::RESIST_DAGGERS,
    bonus::RESIST_ARROWS,
    bonus::RESIST_TWO_HANDED,
    bonus::RESIST_BELLS,
    bonus::RESIST_FANS,
];

/// The sum of the bonuses of what a player wears, whole: what order it is
/// added in makes no difference.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bonuses([i64; KINDS]);

impl Default for Bonuses {
    fn default() -> Self {
        Self([0; KINDS])
    }
}

impl Bonuses {
    /// Adds what `item` gives worn. A bonus on one skill is not summed
    /// ([`Item::skill_bonus`]).
    pub fn wear(&mut self, item: &Item) {
        for apply in item.applies.iter().filter(|a| a.kind != bonus::SKILL) {
            if let Some(sum) = self.0.get_mut(usize::from(apply.kind)) {
                *sum = sum.saturating_add(i64::from(apply.value));
            }
        }
    }

    /// Adds `value` to bonus `kind`, from something that isn't worn.
    pub fn add(&mut self, kind: u8, value: i64) {
        if let Some(sum) = self.0.get_mut(usize::from(kind)) {
            *sum = sum.saturating_add(value);
        }
    }

    /// The sum of bonus `kind` (one of [`bonus`]'s numbers), at most what
    /// one bonus may be.
    pub fn of(&self, kind: u8) -> i64 {
        self.0
            .get(usize::from(kind))
            .map_or(0, |sum| (*sum).clamp(i32::MIN.into(), i32::MAX.into()))
    }

    /// The percent more a hit does to `monster`: the best of the bonuses
    /// against its races.
    pub fn against(&self, monster: &Monster) -> i64 {
        self.best(&AGAINST_RACES, monster)
    }

    /// The percent more a hit does to a player of job `job` (0 warrior, 1
    /// ninja, 2 sura, 3 shaman): a player is a half-human, then what is
    /// against its job counts.
    pub fn against_job(&self, job: u8) -> [i64; 2] {
        let job = AGAINST_JOBS.get(usize::from(job));
        [
            self.of(bonus::AGAINST_HALF_HUMANS),
            job.map_or(0, |kind| self.of(*kind)),
        ]
    }

    /// What of a hit of a player of job `job` is resisted, in percent.
    pub fn resists_job(&self, job: u8) -> i64 {
        RESIST_JOBS
            .get(usize::from(job))
            .map_or(0, |kind| self.of(*kind))
    }

    /// What of a hit with a weapon of `subtype` (the client's numbering,
    /// [`Item::subtype`]) is resisted, in percent.
    pub fn resists_weapon(&self, subtype: u8) -> i64 {
        RESIST_WEAPONS
            .get(usize::from(subtype))
            .map_or(0, |kind| self.of(*kind))
    }

    /// The resistance, in percent, to the element `monster` attacks with:
    /// the best of those that fit; 0 for a monster that attacks with none.
    pub fn resists(&self, monster: &Monster) -> i64 {
        self.best(&ELEMENTS, monster)
    }

    fn best(&self, kinds: &[(u32, u8)], monster: &Monster) -> i64 {
        kinds
            .iter()
            .filter(|(flag, _)| monster.race_flags & flag != 0)
            .map(|(_, kind)| self.of(*kind))
            .max()
            .unwrap_or(0)
    }
}

impl Item {
    /// The percent more damage it gives skill `skill` when worn
    /// ([`bonus::one_skill`]).
    pub fn skill_bonus(&self, skill: u8) -> i64 {
        self.applies
            .iter()
            .filter(|apply| apply.kind == bonus::SKILL)
            .map(|apply| bonus::one_skill(apply.value))
            .filter_map(|(of, more)| (of == skill).then_some(more))
            .sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ItemBonus;

    fn item(applies: &[(u8, i32)]) -> Item {
        let mut item: Item = toml::from_str("vnum = 1\nname = \"a\"").expect("an item");
        item.applies = applies
            .iter()
            .map(|(kind, value)| ItemBonus {
                kind: *kind,
                value: *value,
            })
            .collect();
        item
    }

    fn monster(race_flags: u32) -> Monster {
        let mut monster: Monster =
            toml::from_str("vnum = 1\nname = \"a\"\nkind = \"monster\"").expect("a monster");
        monster.race_flags = race_flags;
        monster
    }

    #[test]
    fn what_is_worn_adds_up() {
        let mut sum = Bonuses::default();
        sum.wear(&item(&[(bonus::STRENGTH, 8), (bonus::MOVE_SPEED, -2)]));
        sum.wear(&item(&[(bonus::STRENGTH, 4), (200, 9), (bonus::SKILL, 7)]));
        assert_eq!(sum.of(bonus::STRENGTH), 12);
        assert_eq!(sum.of(bonus::MOVE_SPEED), -2);
        assert_eq!(sum.of(bonus::SKILL), 0, "not a sum");
        assert_eq!(sum.of(200), 0, "no such bonus");
        // The largest take each other away whatever stands between them.
        let mut sum = Bonuses::default();
        for value in [i32::MAX, 10, -i32::MAX] {
            sum.wear(&item(&[(bonus::ATTACK, value)]));
        }
        assert_eq!(sum.of(bonus::ATTACK), 10);
        for _ in 0..2 {
            sum.wear(&item(&[(bonus::ATTACK, i32::MAX)]));
        }
        assert_eq!(sum.of(bonus::ATTACK), i64::from(i32::MAX));
    }

    #[test]
    fn the_best_bonus_against_a_monsters_races_counts() {
        let mut sum = Bonuses::default();
        sum.wear(&item(&[
            (bonus::AGAINST_UNDEAD, 5),
            (bonus::AGAINST_DEVILS, 20),
            (bonus::RESIST_WIND, 10),
        ]));
        assert_eq!(sum.against(&monster(1 << 1)), 5);
        assert_eq!(sum.against(&monster(1 << 1 | 1 << 2)), 20);
        assert_eq!(sum.against(&monster(1)), 0);
        assert_eq!(sum.resists(&monster(1 << 14)), 10);
        assert_eq!(sum.resists(&monster(1 << 11)), 0);
        assert_eq!(sum.resists(&monster(1 << 1)), 0);
    }

    #[test]
    fn players_count_by_their_job_and_weapon() {
        let mut sum = Bonuses::default();
        sum.wear(&item(&[
            (bonus::AGAINST_HALF_HUMANS, 10),
            (bonus::AGAINST_NINJAS, 7),
            (bonus::RESIST_SHAMANS, 4),
        ]));
        sum.wear(&item(&[
            (bonus::RESIST_DAGGERS, 3),
            (bonus::RESIST_TWO_HANDED, 9),
        ]));
        assert_eq!(sum.against_job(1), [10, 7]);
        assert_eq!(sum.against_job(0), [10, 0]);
        assert_eq!(sum.against_job(4), [10, 0], "no such job");
        assert_eq!([0, 1, 2, 3].map(|job| sum.resists_job(job)), [0, 0, 0, 4]);
        // Daggers are weapon subtype 1, two-handed swords 3.
        let weapons = [0, 1, 2, 3, 4, 5, 6].map(|kind| sum.resists_weapon(kind));
        assert_eq!(weapons, [0, 3, 0, 9, 0, 0, 0]);
    }

    #[test]
    fn a_skills_own_bonus_is_read_from_its_bits() {
        let more = item(&[(bonus::SKILL, 0x0980_0005)]);
        assert_eq!(more.skill_bonus(9), 5);
        assert_eq!(more.skill_bonus(8), 0);
        let less = item(&[(bonus::SKILL, 0x0900_0005)]);
        assert_eq!(less.skill_bonus(9), -5);
    }
}
