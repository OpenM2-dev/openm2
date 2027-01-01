//! What a player's hit meets: a monster, or another player it duels with.
//! The hits' formulas (`combat.rs`, `shots.rs`, `effects.rs`) are the same
//! for both; what differs are the numbers here.

use m2_content::{Monster, Skill, SkillKind, bonus};

use super::combat::{hit_rating, monster_defence, raised_by};
use super::effects::MOST_RESISTED;
use super::items::Gear;
use super::skills::{Boost, job_of};
use super::{Holder, Server, Stage};
use crate::store::Character;
use crate::time::{ConnId, Millis};

/// How long after it was told why it can't hit someone a player isn't told
/// again, in milliseconds.
const TOLD_AGAIN: u64 = 3_000;

/// The numbers of who a hit is on, as one hitter meets them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Victim {
    /// Its hit rating.
    pub rating: i64,
    pub defence: u32,
    /// What raises the attack on it, in percent, one after the other: the
    /// hitter's items, then, below 0, its own.
    raises: [i64; 3],
    /// The percent it resists of a hit of the hitter's weapon.
    pub weapon: i64,
    /// The percent it resists of arrows and of magic.
    pub bow: i64,
    magic: i64,
    /// The percent it resists of a skill's elements.
    fire: i64,
    lightning: i64,
    wind: i64,
}

impl Victim {
    /// What a player with `gear` meets in `monster`: the best of its bonuses
    /// against the monster's races counts, then the one against every
    /// monster.
    fn monster(gear: &Gear, monster: &Monster) -> Self {
        let resists = &monster.resists;
        Self {
            rating: hit_rating(monster.stats.dx, monster.level),
            defence: monster_defence(monster),
            raises: [
                gear.bonuses.against(monster),
                gear.bonuses.of(bonus::AGAINST_MONSTERS),
                0,
            ],
            weapon: gear.weapon_resist(resists).into(),
            bow: resists.bow.into(),
            magic: resists.magic.into(),
            fire: resists.fire.into(),
            lightning: resists.lightning.into(),
            wind: resists.wind.into(),
        }
    }

    /// What a player of job `job` with `gear` meets in the player
    /// `character`, its stats as items raise them, who wears `worn` and
    /// resists `magic` percent of magic by its skills. Its resistances to
    /// fire, lightning and wind are for monsters' attacks: skills of other
    /// players take no notice of them (the rule players know).
    fn player(job: u8, gear: &Gear, character: &Character, worn: &Gear, magic: i64) -> Self {
        let [human, class] = gear.bonuses.against_job(job_of(character.class));
        let has = &worn.bonuses;
        let weapon = gear.weapon_kind.map_or(0, |kind| has.resists_weapon(kind));
        Self {
            rating: hit_rating(character.dx, character.level),
            defence: worn.whole_defence(character),
            raises: [human, class, -has.resists_job(job).clamp(0, MOST_RESISTED)],
            weapon,
            bow: has.of(bonus::RESIST_ARROWS),
            magic: magic.saturating_add(has.of(bonus::RESIST_MAGIC)),
            fire: 0,
            lightning: 0,
            wind: 0,
        }
    }

    /// `attack` as the items of both sides raise it, before its defence.
    pub fn raise(&self, attack: i64) -> i64 {
        self.raises
            .iter()
            .fold(attack, |attack, percent| raised_by(attack, *percent))
    }

    /// What a hit of skill `data` loses, in percent each: by its kind, the
    /// weapon's for a melee one, then by each element it hits with.
    pub fn resists(&self, data: &Skill) -> [i64; 4] {
        let by_kind = match data.kind {
            SkillKind::Melee => self.weapon,
            SkillKind::Range => self.bow,
            SkillKind::Magic => self.magic,
            SkillKind::Normal => 0,
        };
        let element = |flag: &str, percent: i64| if data.has_flag(flag) { percent } else { 0 };
        [
            by_kind,
            element("fire", self.fire),
            element("elec", self.lightning),
            element("wind", self.wind),
        ]
    }
}

impl Server {
    /// The player with `vid` that the one on `conn` fights a duel with.
    pub(super) fn rival(&self, conn: ConnId, vid: u32) -> Option<ConnId> {
        match self.vids.get(&vid) {
            Some(Holder::Player(other)) if self.duelling(conn, *other) => Some(*other),
            _ => None,
        }
    }

    /// Whether the player on `conn` stands where nobody fights: in a town's
    /// square, say.
    fn is_safe(&self, now: Millis, conn: ConnId) -> bool {
        self.player(conn)
            .is_some_and(|player| self.content.is_safe(player.position(now)))
    }

    /// Where `vid` is, if the player on `conn` can hit it now: a living
    /// monster or stone, or a living player it duels with, that keeps no
    /// shop, neither of them where nobody fights.
    pub(super) fn hittable(&self, now: Millis, conn: ConnId, vid: u32) -> Option<(i32, i32)> {
        if let Some(mob) = self.mobs.get(&vid) {
            return mob.can_be_hit().then(|| mob.position(now));
        }
        let other = self.rival(conn, vid)?;
        let there = self.player(other).filter(|player| player.alive())?;
        let fights = self.stage(other) == Some(Stage::Game)
            && !self.keeps_stall(other)
            && !self.is_safe(now, conn)
            && !self.is_safe(now, other);
        fights.then(|| there.position(now))
    }

    /// When the player on `conn` last hit `vid`.
    pub(super) fn last_hit_on(&self, conn: ConnId, vid: u32) -> Option<Millis> {
        match self.mobs.get(&vid) {
            Some(mob) => mob.last_hit_by(conn),
            None => self.last_duel_hit(conn, self.rival(conn, vid)?),
        }
    }

    /// The player on `conn` hit at `vid`, which it can't: when that is a
    /// player it duels with and one of them stands where nobody fights, a
    /// line says so, now and then.
    pub(super) fn tell_it_is_safe(&mut self, now: Millis, conn: ConnId, vid: u32) {
        let Some(other) = self.rival(conn, vid) else {
            return;
        };
        let line = if self.is_safe(now, conn) {
            "You cannot fight here."
        } else if self.is_safe(now, other) {
            "They stand where nobody fights."
        } else {
            return;
        };
        let Some(player) = self.player_mut(conn) else {
            return;
        };
        if player
            .told_safe
            .is_some_and(|at| now.since(at) < TOLD_AGAIN)
        {
            return;
        }
        player.told_safe = Some(now);
        self.info(conn, line);
    }

    /// What the hits of the player on `conn`, with `gear`, meet in `vid`.
    pub(super) fn victim(&self, conn: ConnId, vid: u32, gear: &Gear) -> Option<Victim> {
        if let Some(mob) = self.mobs.get(&vid) {
            let monster = self.content.monster(mob.vnum())?;
            return Some(Victim::monster(gear, monster));
        }
        let other = self.rival(conn, vid)?;
        let job = job_of(self.player(conn)?.character.class);
        let magic = self.boosted(other, Boost::MagicResistance);
        let character = self.fighter(other)?;
        let worn = self.gear(other);
        Some(Victim::player(job, gear, &character, &worn, magic))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_attack_is_raised_then_lowered() {
        let victim = Victim {
            raises: [10, 20, -50],
            ..Victim::default()
        };
        // 200, 220, 264, 132.
        assert_eq!(victim.raise(200), 132);
        assert_eq!(Victim::default().raise(200), 200);
    }
}
