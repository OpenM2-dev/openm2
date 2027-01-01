//! A player's points (`docs/specs/server/world.md`, "Points"): health, mana
//! and their maxima, attack and defence, experience and levels, and how
//! health and mana come back.

use std::collections::{BTreeMap, BTreeSet};

use m2_protocol::profile::openm2::{
    EntityEffect, PointValue, Points, PointsChanged, ServerMessage,
};

use m2_content::{Bonuses, bonus};

use super::items::{Gear, more_by};
use super::skills::job_of;
use super::{Event, Player, Server, Stage};
use crate::config::Config;
use crate::store::{Character, Grown};
use crate::time::{ConnId, Millis};

/// The points the server fills (`entities.md`, "Points").
mod point {
    pub const LEVEL: usize = 1;
    pub const EXP: usize = 3;
    pub const NEXT_EXP: usize = 4;
    pub const HP: usize = 5;
    pub const MAX_HP: usize = 6;
    pub const SP: usize = 7;
    pub const MAX_SP: usize = 8;
    pub const GOLD: usize = 11;
    pub const ST: usize = 12;
    pub const HT: usize = 13;
    pub const DX: usize = 14;
    pub const IQ: usize = 15;
    pub const DEFENCE_GRADE: usize = 16;
    pub const ATTACK_SPEED: usize = 17;
    pub const ATTACK_GRADE: usize = 18;
    pub const MOVE_SPEED: usize = 19;
    pub const DEFENCE: usize = 20;
    pub const CASTING_SPEED: usize = 21;
    pub const STAT_POINTS: usize = 26;
    pub const SUB_SKILL: usize = 27;
    pub const SKILL_POINTS: usize = 28;
    pub const PLAYTIME: usize = 31;
}

/// EntityEffect's kinds: a potion gave health back.
pub(super) const EFFECT_HEALTH_POTION: u8 = 0;
/// A potion gave mana back.
pub(super) const EFFECT_MANA_POTION: u8 = 1;
/// A level gained.
pub(super) const EFFECT_LEVEL_UP: u8 = 2;

/// The quarters of a level that give a status point: the first three. The
/// last one is the next level.
const QUARTERS: u8 = 3;
/// The last level whose quarters give status points.
const LAST_STAT_POINTS: u8 = 90;
/// Skill points a level-up gives.
pub(super) const SKILL_POINTS_PER_LEVEL: u16 = 1;
/// Up to this level what a level needs follows one curve; past it each needs
/// [`LATE_PERCENT`] more than the one before (openm2).
const EARLY_LEVELS: u8 = 60;
const LATE_PERCENT: u64 = 11;
/// A rider's attack grows by one part in this many of itself for each level
/// of its mount; a sura's that learned to fight with its weapon by half.
const MOUNT_PART: u64 = 30;
/// Health a regeneration gives besides its percent of the maximum, and that
/// percent at rest and otherwise.
const REGEN_HEALTH: u32 = 15;
const REST_PERCENT: u32 = 5;
const STIR_PERCENT: u32 = 1;

/// What a player did in the last [`Config::rest_after`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pace {
    /// It attacked.
    Fighting,
    /// It moved.
    Moving,
    /// It stood still.
    Resting,
}

/// The mana a regeneration gives a player whose most is `most`, and whether
/// its health is `whole`: more for those who live by their magic (`caster`:
/// shamans, and suras of black magic).
fn mana_back(most: u32, caster: bool, pace: Pace, whole: bool) -> u32 {
    let (flat, per_mille) = match (caster, pace) {
        (true, Pace::Fighting) => (2, 10),
        (true, Pace::Moving) => (3, 20),
        (true, Pace::Resting) => (10, 30),
        (false, Pace::Fighting) => (2, 5),
        (false, Pace::Resting) if whole => (9, 10),
        (false, Pace::Moving | Pace::Resting) => (2, 10),
    };
    let part = u64::from(most) * per_mille / 1_000;
    u32::try_from(part).unwrap_or(most).saturating_add(flat)
}

/// The health a regeneration gives a player whose most is `most`.
fn health_back(most: u32, pace: Pace) -> u32 {
    let percent = match pace {
        Pace::Resting => REST_PERCENT,
        Pace::Fighting | Pace::Moving => STIR_PERCENT,
    };
    let part = u64::from(most) * u64::from(percent) / 100;
    u32::try_from(part)
        .unwrap_or(most)
        .saturating_add(REGEN_HEALTH)
}

/// The jobs of suras and shamans ([`job_of`]).
const SURA: u8 = 2;
const SHAMAN: u8 = 3;

/// `stat` raised by `by`, from 0 to the most a byte holds.
pub(super) fn raised(stat: u8, by: i64) -> u8 {
    u8::try_from((i64::from(stat) + by).clamp(0, i64::from(u8::MAX))).unwrap_or(stat)
}

/// What the levels of a character of `class` at `level` gave it, each the
/// average: for a character from before they were kept.
pub(super) fn average_growth(config: &Config, class: u8, level: u8) -> Grown {
    let base = config.class(class);
    let gained = u64::from(level.saturating_sub(1));
    let average = |[least, most]: [u32; 2]| {
        let average = (u64::from(least) + u64::from(most)) / 2;
        u32::try_from(gained * average).unwrap_or(u32::MAX)
    };
    Grown {
        hp: average(base.hp_per_level),
        sp: average(base.sp_per_level),
    }
}

/// The status points a character that reached `level` has had, over none at
/// level 1: one for each quarter that gives one.
pub(super) fn stat_points_by(level: u8) -> u16 {
    let levels = level.min(LAST_STAT_POINTS + 1).saturating_sub(1);
    u16::from(levels) * u16::from(QUARTERS)
}

/// A character's maximum health and mana: its class's start values and what
/// its levels gave it, plus 40 health per vitality and 20 mana per
/// intelligence, both as what it wears raises them; then the percent more
/// it wears, and what it wears flat. At least 1 of each.
pub(super) fn maxima(config: &Config, character: &Character, worn: &Bonuses) -> (u32, u32) {
    let base = config.class(character.class);
    let grown = character
        .grown
        .unwrap_or_else(|| average_growth(config, character.class, character.level));
    let ht = raised(character.ht, worn.of(bonus::VITALITY));
    let iq = raised(character.iq, worn.of(bonus::INTELLIGENCE));
    let with = |own: u32, percent: u8, flat: u8| {
        let most = i64::from(more_by(own, worn.of(percent))) + worn.of(flat);
        u32::try_from(most.max(1)).unwrap_or(u32::MAX)
    };
    (
        with(
            grown
                .hp
                .saturating_add(base.start_hp)
                .saturating_add(40 * u32::from(ht)),
            bonus::MAX_HEALTH_PERCENT,
            bonus::MAX_HEALTH,
        ),
        with(
            grown
                .sp
                .saturating_add(base.start_sp)
                .saturating_add(20 * u32::from(iq)),
            bonus::MAX_MANA_PERCENT,
            bonus::MAX_MANA,
        ),
    )
}

/// A character's defence: its level plus four fifths of its vitality (QCX).
pub(super) fn defence(character: &Character) -> u32 {
    u32::from(character.level) + u32::from(character.ht) * 4 / 5
}

/// A character's whole attack grade: twice its level, what its class makes
/// of its stats ([`crate::config::ClassBase::attack`]), and what items and
/// skills add. A rider's stats count at least twice its strength, and its
/// mount's level raises both by a part of them each.
pub(super) fn attack_grade(config: &Config, character: &Character, gear: &Gear) -> u32 {
    let [st, dx, iq] = config.class(character.class).attack.map(u64::from);
    let strength = u64::from(character.st);
    let thirds = st * strength + dx * u64::from(character.dx) + iq * u64::from(character.iq);
    let level = 2 * u64::from(character.level);
    let own = match gear.mount {
        None => level + thirds / 3,
        Some(mount) => {
            let own = level + (thirds / 3).max(2 * strength);
            // A sura's blade weighs less from the saddle.
            let halved = job_of(character.class) == SURA && character.skill_group == 1;
            let part = if halved { 2 * MOUNT_PART } else { MOUNT_PART };
            own + own * u64::from(mount) / part
        }
    };
    u32::try_from(own)
        .unwrap_or(u32::MAX)
        .saturating_add(gear.attack_grade)
}

/// What going from `level` to the next needs, by openm2's own curve: 300 a
/// level and 2.5 times its fourth power, up to level 60; from there each
/// level needs 11 % more than the one before.
fn own_level_needs(level: u8) -> u32 {
    let early = u64::from(level.min(EARLY_LEVELS));
    let mut needs = 300 * early + 5 * early.pow(4) / 2;
    for _ in EARLY_LEVELS..level {
        needs = needs.saturating_add(needs.saturating_mul(LATE_PERCENT) / 100);
    }
    u32::try_from(needs).unwrap_or(u32::MAX)
}

/// The quarter of a level that `exp` of the `needed` has reached, 0 to 3.
fn quarter_of(exp: u32, needed: u32) -> u8 {
    let quarter = u64::from(exp) * 4 / u64::from(needed.max(1));
    u8::try_from(quarter).unwrap_or(QUARTERS).min(QUARTERS)
}

/// `character` has reached `quarter` of its level: a status point for each
/// one it had not reached before, up to level [`LAST_STAT_POINTS`]. Returns
/// whether it is new.
fn reach_quarter(character: &mut Character, quarter: u8) -> bool {
    let new = quarter.saturating_sub(character.quarters);
    if new == 0 {
        return false;
    }
    character.quarters = quarter;
    if character.level <= LAST_STAT_POINTS {
        character.stat_points = character.stat_points.saturating_add(u16::from(new));
    }
    true
}

impl Server {
    /// Works the maxima of the player on `conn` out again, after a change
    /// of what it wears: health and mana above them are lost, what it had
    /// is not healed. The players looking at it are told its health when
    /// its percent changed.
    pub(super) fn settle_maxima(&mut self, conn: ConnId) {
        let worn = self.gear(conn).bonuses;
        let Some(character) = self.player(conn).map(|player| &player.character) else {
            return;
        };
        let (max_hp, max_sp) = maxima(&self.config, character, &worn);
        let Some(player) = self.player_mut(conn) else {
            return;
        };
        let before = player.health_percent();
        player.max_hp = max_hp;
        player.max_sp = max_sp;
        player.character.hp = player.character.hp.min(max_hp);
        player.character.sp = player.character.sp.min(max_sp);
        let (vid, percent) = (player.vid, player.health_percent());
        if percent != before {
            let watchers = self.watchers_of(conn);
            self.tell_targeters(vid, watchers, percent);
        }
    }

    /// The experience it takes to go from `level` to the next: the
    /// content's `levels.toml`, else openm2's own ([`own_level_needs`]) up
    /// to [`Config::max_level`]. `None` at the highest level.
    pub(super) fn experience_needed(&self, level: u8) -> Option<u32> {
        let levels = self.content.levels();
        if levels.is_empty() {
            if level >= self.config.max_level {
                return None;
            }
            return Some(own_level_needs(level));
        }
        let index = usize::from(level).checked_sub(1)?;
        levels.get(index).map(|entry| entry.experience)
    }

    /// The points of the player on `conn`, by point number; those that are
    /// 0 are left out.
    pub(super) fn points_of(&self, conn: ConnId) -> BTreeMap<u8, u32> {
        let points = self.point_array(conn);
        (0..=u8::MAX)
            .zip(points)
            .filter(|(_, value)| *value != 0)
            .collect()
    }

    /// The 255 points of the player on `conn`, by point number.
    fn point_array(&self, conn: ConnId) -> [u32; 255] {
        let mut points = [0u32; 255];
        let Some(player) = self.player(conn) else {
            return points;
        };
        // Its stats as items raise them.
        let Some(boosted) = self.fighter(conn) else {
            return points;
        };
        let character = &boosted;
        let gear = self.gear(conn);
        let defence = gear.whole_defence(character);
        let next = self.experience_needed(character.level).unwrap_or_default();
        let mut set = |index: usize, value: u32| {
            if let Some(point) = points.get_mut(index) {
                *point = value;
            }
        };
        set(point::LEVEL, u32::from(character.level));
        set(point::EXP, character.exp);
        set(point::NEXT_EXP, next);
        set(point::HP, character.hp);
        set(point::MAX_HP, player.max_hp);
        set(point::SP, character.sp);
        set(point::MAX_SP, player.max_sp);
        set(point::GOLD, character.gold);
        set(point::ST, u32::from(character.st));
        set(point::HT, u32::from(character.ht));
        set(point::DX, u32::from(character.dx));
        set(point::IQ, u32::from(character.iq));
        set(point::DEFENCE_GRADE, defence);
        set(point::ATTACK_SPEED, u32::from(gear.attack_speed));
        set(
            point::ATTACK_GRADE,
            attack_grade(&self.config, character, &gear),
        );
        set(point::MOVE_SPEED, u32::from(gear.move_speed));
        set(point::DEFENCE, defence);
        set(point::CASTING_SPEED, self.casting(conn));
        set(point::STAT_POINTS, u32::from(character.stat_points));
        set(point::SUB_SKILL, 1);
        set(point::SKILL_POINTS, u32::from(character.skill_points));
        set(
            point::PLAYTIME,
            u32::try_from(character.playtime / 60).unwrap_or(u32::MAX),
        );
        points
    }

    /// Sends the player on `conn` all its points: Points, while it loads.
    pub(super) fn send_all_points(&mut self, conn: ConnId) {
        let points = self.points_of(conn);
        let list = points
            .iter()
            .map(|(&point, &value)| PointValue { point, value })
            .collect();
        if let Some(player) = self.player_mut(conn) {
            player.told = points;
        }
        self.send(conn, ServerMessage::Points(Points { points: list }));
    }

    /// Sends the player on `conn` the points that changed since it was last
    /// told: PointsChanged, nothing when none did.
    pub(super) fn send_points(&mut self, conn: ConnId) {
        let points = self.points_of(conn);
        let Some(player) = self.player_mut(conn) else {
            return;
        };
        let numbers: BTreeSet<u8> = points.keys().chain(player.told.keys()).copied().collect();
        let changed: Vec<PointValue> = numbers
            .into_iter()
            .filter_map(|point| {
                let value = points.get(&point).copied().unwrap_or(0);
                let told = player.told.get(&point).copied().unwrap_or(0);
                (value != told).then_some(PointValue { point, value })
            })
            .collect();
        player.told = points;
        self.tell_party_health(conn);
        if !changed.is_empty() {
            self.send(
                conn,
                ServerMessage::PointsChanged(PointsChanged { points: changed }),
            );
        }
    }

    /// What the levels from 1 to `level` give a character of `class`, each
    /// by chance between its class's least and most.
    pub(super) fn grow(&mut self, class: u8, level: u8) -> Grown {
        let mut grown = Grown::default();
        for _ in 1..level {
            self.grow_once(class, &mut grown);
        }
        grown
    }

    /// One more level's health and mana for a character of `class`.
    fn grow_once(&mut self, class: u8, grown: &mut Grown) {
        let base = self.config.class(class);
        let [least, most] = base.hp_per_level;
        grown.hp = grown.hp.saturating_add(self.roll(least, most));
        let [least, most] = base.sp_per_level;
        grown.sp = grown.sp.saturating_add(self.roll(least, most));
    }

    /// The player on `conn` gains `amount` experience: a status point at
    /// each of the first three quarters of a level, and at its end the next
    /// one, with a skill point and more health and mana. Each of them fills
    /// its health and mana while it lives. It gets the points that changed,
    /// and on a level-up it and the players that see it get its EntityInfo
    /// with the new level. At the highest level experience is not gathered.
    pub(super) fn gain_experience(&mut self, conn: ConnId, amount: u32) {
        let mut reached = false;
        let mut left = amount;
        let Some(mut character) = self.player(conn).map(|p| p.character.clone()) else {
            return;
        };
        let before = character.level;
        if self.experience_needed(before).is_none() {
            return;
        }
        while let Some(needed) = self.experience_needed(character.level) {
            let missing = needed.saturating_sub(character.exp);
            if left < missing || character.level == u8::MAX {
                character.exp = character.exp.saturating_add(left);
                let quarter = quarter_of(character.exp, needed);
                reached |= reach_quarter(&mut character, quarter);
                break;
            }
            left -= missing;
            reach_quarter(&mut character, QUARTERS);
            let mut grown = character
                .grown
                .unwrap_or_else(|| average_growth(&self.config, character.class, character.level));
            self.grow_once(character.class, &mut grown);
            character.grown = Some(grown);
            character.exp = 0;
            character.quarters = 0;
            character.level += 1;
            character.skill_points = character
                .skill_points
                .saturating_add(SKILL_POINTS_PER_LEVEL);
            reached = true;
        }
        let levelled = character.level > before;
        let worn = self.gear(conn).bonuses;
        let (max_hp, max_sp) = maxima(&self.config, &character, &worn);
        let level = character.level;
        let id = character.id;
        let Some(player) = self.player_mut(conn) else {
            return;
        };
        let percent = player.health_percent();
        player.max_hp = max_hp;
        player.max_sp = max_sp;
        // A quarter and a level heal, but raise nobody from the dead.
        if reached && player.alive() {
            character.hp = max_hp;
            character.sp = max_sp;
        }
        player.character = character;
        let (vid, healed) = (player.vid, player.health_percent());
        self.send_points(conn);
        if healed != percent {
            let watchers = self.watchers_of(conn);
            self.tell_targeters(vid, watchers, healed);
        }
        if levelled {
            self.event(Event::LevelledUp {
                conn,
                character: id,
                level,
            });
            self.guild_levelled(conn);
            self.show_effect(conn, EFFECT_LEVEL_UP);
            if let Some(info) = self.info_of(conn) {
                self.send(conn, info.clone());
                for watcher in self.watchers_of(conn) {
                    self.send(watcher, info.clone());
                }
            }
            if before < self.config.skill_group_level {
                self.remind_skill_group(conn);
            }
        }
    }

    /// The player on `conn` shows what happened to it (EntityEffect of
    /// `kind`), to it and the players that see it, as the original server
    /// sends its effects.
    pub(super) fn show_effect(&mut self, conn: ConnId, kind: u8) {
        let Some(vid) = self.player(conn).map(|p| p.vid) else {
            return;
        };
        let effect = ServerMessage::EntityEffect(EntityEffect { kind, vid });
        self.send(conn, effect.clone());
        for watcher in self.watchers_of(conn) {
            self.send(watcher, effect.clone());
        }
    }

    /// RaiseStatus: the player spends a status point on strength (12),
    /// vitality (13), dexterity (14) or intelligence (15), raising it by
    /// one up to [`Config::max_stat`] (openm2). Its maxima are worked out
    /// again, without healing, and it gets the points that changed; no
    /// points left or a stat at its highest get a line in the chat, another
    /// point number is ignored. Outside the game it closes the connection.
    pub(super) fn raise_status(&mut self, now: Millis, conn: ConnId, number: u8) {
        if self.stage(conn) != Some(Stage::Game) {
            self.close(now, conn, "a game message outside the game");
            return;
        }
        let max_stat = self.config.max_stat;
        let Some(player) = self.player(conn) else {
            return;
        };
        let c = &player.character;
        let (value, name) = match usize::from(number) {
            point::ST => (c.st, "Strength"),
            point::HT => (c.ht, "Vitality"),
            point::DX => (c.dx, "Dexterity"),
            point::IQ => (c.iq, "Intelligence"),
            _ => return,
        };
        if c.stat_points == 0 {
            self.info(conn, "You have no status points left.");
            return;
        }
        if value >= max_stat {
            let line = format!("{name} cannot go any higher.");
            self.info(conn, &line);
            return;
        }
        let mut character = c.clone();
        character.stat_points -= 1;
        let stat = match usize::from(number) {
            point::ST => &mut character.st,
            point::HT => &mut character.ht,
            point::DX => &mut character.dx,
            _ => &mut character.iq,
        };
        *stat += 1;
        let value = *stat;
        let worn = self.gear(conn).bonuses;
        let (max_hp, max_sp) = maxima(&self.config, &character, &worn);
        let id = character.id;
        let Some(player) = self.player_mut(conn) else {
            return;
        };
        player.max_hp = max_hp;
        player.max_sp = max_sp;
        player.character = character;
        self.event(Event::StatRaised {
            conn,
            character: id,
            point: number,
            value,
        });
        self.send_points(conn);
    }

    /// Health and mana come back to the players in game every
    /// [`Config::regen_every`]: more to one at rest, who stood still for
    /// [`Config::rest_after`] ([`health_back`], [`mana_back`]), and more by
    /// what the player wears for each. The dead do not heal, and the
    /// poisoned only their mana.
    pub(super) fn regenerate(&mut self, now: Millis) {
        let every = self.config.regen_every.max(1);
        let rest_after = self.config.rest_after;
        let playing: Vec<ConnId> = self
            .conns
            .iter()
            .filter(|(_, state)| state.stage == Stage::Game)
            .map(|(conn, _)| *conn)
            .collect();
        for conn in playing {
            if self.player(conn).is_none_or(|p| now < p.next_regen) {
                continue;
            }
            let worn = self.gear(conn).bonuses;
            let Some(player) = self.player_mut(conn) else {
                continue;
            };
            player.next_regen = now.plus(every);
            if !player.alive() {
                continue;
            }
            let pace = player.pace(now, rest_after);
            let character = &player.character;
            let caster = match job_of(character.class) {
                SHAMAN => true,
                SURA => character.skill_group == 2,
                _ => false,
            };
            let (hp, sp) = (player.character.hp, player.character.sp);
            let (max_hp, max_sp) = (player.max_hp, player.max_sp);
            if hp >= max_hp && sp >= max_sp {
                continue;
            }
            if player.poisoned.is_none() {
                let gain = more_by(health_back(max_hp, pace), worn.of(bonus::HEALTH_REGEN));
                player.character.hp = hp.saturating_add(gain).min(max_hp).max(hp);
            }
            let gain = mana_back(max_sp, caster, pace, hp >= max_hp);
            let gain = more_by(gain, worn.of(bonus::MANA_REGEN));
            player.character.sp = sp.saturating_add(gain).min(max_sp).max(sp);
            self.send_points(conn);
        }
    }
}

impl Player {
    /// Whether it lives.
    pub(super) fn alive(&self) -> bool {
        self.character.hp > 0
    }

    /// Whether it is walking at `now`.
    pub(super) fn walking(&self, now: Millis) -> bool {
        super::walk::remaining(self.walk, now) > 0
    }

    /// It attacks at `now`: it does not rest for a while.
    pub(super) fn attacks(&mut self, now: Millis) {
        self.stirred = now;
        self.fought = Some(now);
    }

    /// Its walk ends at `now`, wherever it was: it moved until then.
    pub(super) fn stop_walking(&mut self, now: Millis) {
        if let Some(walk) = self.walk.take() {
            let end = walk.started.plus(u64::from(walk.duration)).min(now);
            self.stirred = self.stirred.max(end);
        }
    }

    /// What it did in the last `rest_after` milliseconds.
    fn pace(&self, now: Millis, rest_after: u64) -> Pace {
        let lately = |when: Millis| now.since(when) < rest_after;
        if self.fought.is_some_and(lately) {
            return Pace::Fighting;
        }
        // A walk that ended moved it until then.
        let walked = self
            .walk
            .is_some_and(|walk| lately(walk.started.plus(u64::from(walk.duration))));
        if self.walking(now) || walked || lately(self.stirred) {
            Pace::Moving
        } else {
            Pace::Resting
        }
    }

    /// Its health in percent of its maximum, rounded down.
    pub(super) fn health_percent(&self) -> u8 {
        percent(self.character.hp, self.max_hp)
    }
}

/// `value` in percent of `max`, rounded down, at most 100.
pub(super) fn percent(value: u32, max: u32) -> u8 {
    if max == 0 {
        return 0;
    }
    let percent = (u64::from(value) * 100 / u64::from(max)).min(100);
    u8::try_from(percent).unwrap_or(100)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_level_needs_more_than_the_one_before() {
        assert_eq!(own_level_needs(1), 302);
        assert_eq!(own_level_needs(10), 28_000);
        assert_eq!(own_level_needs(30), 2_034_000);
        assert_eq!(own_level_needs(60), 32_418_000);
        assert_eq!(own_level_needs(61), 35_983_980);
        for level in 1..98 {
            assert!(
                own_level_needs(level) < own_level_needs(level + 1),
                "{level}"
            );
        }
        assert_eq!(own_level_needs(u8::MAX), u32::MAX);
    }

    #[test]
    fn average_levels_stop_at_the_most_a_number_holds() {
        let mut config = Config::default();
        let usual = Grown { hp: 400, sp: 200 };
        assert_eq!(average_growth(&config, 0, 11), usual);
        assert_eq!(average_growth(&config, 0, 1), Grown::default());
        config.classes[0].hp_per_level = [u32::MAX, u32::MAX];
        config.classes[0].sp_per_level = [50_000_000, 50_000_000];
        assert_eq!(average_growth(&config, 0, 2).hp, u32::MAX);
        assert_eq!(average_growth(&config, 0, 99).sp, u32::MAX);
    }

    #[test]
    fn a_level_has_four_quarters() {
        assert_eq!(quarter_of(0, 302), 0);
        assert_eq!(quarter_of(75, 302), 0);
        assert_eq!(quarter_of(76, 302), 1);
        assert_eq!(quarter_of(151, 302), 2);
        assert_eq!(quarter_of(301, 302), 3);
        assert_eq!(quarter_of(u32::MAX, 302), 3);
        assert_eq!(quarter_of(0, 0), 0);
        assert_eq!(
            [1, 2, 90, 91, 99].map(stat_points_by),
            [0, 3, 267, 270, 270]
        );
    }

    #[test]
    fn mana_comes_back_by_class_and_pace() {
        use Pace::{Fighting, Moving, Resting};
        let paces = [Fighting, Moving, Resting];
        assert_eq!(paces.map(|p| mana_back(1_000, true, p, true)), [12, 23, 40]);
        assert_eq!(paces.map(|p| mana_back(1_000, false, p, true)), [7, 12, 19]);
        assert_eq!(mana_back(1_000, false, Resting, false), 12);
        assert_eq!(paces.map(|p| health_back(1_000, p)), [25, 25, 65]);
    }

    #[test]
    fn percents_round_down() {
        assert_eq!(percent(126, 126), 100);
        assert_eq!(percent(125, 126), 99);
        assert_eq!(percent(0, 126), 0);
        assert_eq!(percent(500, 126), 100);
        assert_eq!(percent(5, 0), 0);
    }
}
