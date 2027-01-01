//! What skills do besides their damage and the points they raise on their
//! user (`docs/specs/server/world.md`, "Skill effects"): the
//! points that change how hits and bites land, the states attack skills
//! put on monsters, pushes, skills that stay on, and hiding. What a hit
//! does to another player is in `rivals.rs`.

use std::collections::BTreeSet;
use std::sync::Arc;

use m2_content::{Blow, Bonuses, Monster, Skill, SkillKind, bonus, immune};
use m2_protocol::profile::openm2::{
    Affect, Affects, Damage, EntitySkills, EntityUpdate, ServerMessage,
};

use super::abilities::{DEADLY, magic_chance, resisted};
use super::combat::{Bite, NORMAL_HIT, monster_defence, raised_by};
use super::grid::within;
use super::items::{Held, more_by};
use super::mobs::{ARROW_SHOTS, MAGIC_SHOTS, below, shoots};
use super::points::raised;
use super::shots::ARROWS;
use super::skills::Boost;
use super::{Server, Stage};
use crate::config::StateRule;
use crate::time::{ConnId, Millis};

/// How a monster's bite went.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Bitten {
    /// It was neither dodged nor blocked.
    pub landed: bool,
    /// The player died of it.
    pub died: bool,
    /// What the player's reflection sends back.
    pub back: u32,
    /// It stuns the player.
    pub stuns: bool,
}

/// A hit of a player on a monster, checked already.
pub(super) struct Strike<'a> {
    /// Its damage, before what may raise it.
    pub damage: u32,
    /// Damage's flags.
    pub flags: u8,
    /// The skill whose hit it is, at its level.
    pub skill: Option<(&'a Skill, u8)>,
    /// What it does besides.
    pub blow: Blow,
    /// It hits from afar, or all around: no one's turn to push.
    pub afar: bool,
}

/// Damage's flags (`combat.md`, "Damage").
pub(super) const POISON_HIT: u8 = 2;
pub(super) const DODGED: u8 = 4;
pub(super) const BLOCKED: u8 = 8;
pub(super) const PIERCING: u8 = 16;
pub(super) const CRITICAL: u8 = 32;
pub(super) const HEAL: u8 = 64;
pub(super) const BURNING_HIT: u8 = 128;

/// EntitySpawn's and EntityUpdate's `affects` bit of a hidden player
/// (`entities.md`, "State and parts").
const HIDDEN_BIT: u64 = 1 << 4;
/// The most of a bite resistance, blocking or dodging takes, in percent.
pub(super) const MOST_AVOIDED: i64 = 90;
/// The most casting speed takes off a cooldown, in percent.
const MOST_CASTING: i64 = 90;
/// The most the resistance to hits takes, in percent.
pub(super) const MOST_RESISTED: i64 = 99;
/// One in how many hits gives back health or mana by what the player wears,
/// and one in how many kills (the original server's source).
pub(super) const GIVES_BACK_ONE_IN: u32 = 10;
/// How much more experience a kill gives when what the player wears brings
/// more, in percent (the original server's source).
const MORE_EXPERIENCE: i64 = 30;

/// A state an attack skill puts on a monster, or on another player.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum State {
    /// It loses health every second.
    Poisoned,
    /// It loses health every second.
    Burning,
    /// It moves slower.
    Slowed,
    /// It neither moves nor bites.
    Stunned,
}

impl State {
    /// Each state, with the skill flag that gives it.
    pub(super) const ALL: [(State, &'static str); 4] = [
        (State::Poisoned, "attack_poison"),
        (State::Burning, "attack_fire_cont"),
        (State::Slowed, "attack_slow"),
        (State::Stunned, "attack_stun"),
    ];

    /// Its bit in EntitySpawn's and EntityUpdate's `affects`.
    pub(super) fn bit(self) -> u64 {
        match self {
            State::Poisoned => 1,
            State::Burning => 1 << 1,
            State::Slowed => 1 << 2,
            State::Stunned => 1 << 3,
        }
    }

    /// The flag of the monsters it never comes on, if there are any.
    fn immunity(self) -> Option<u32> {
        match self {
            State::Poisoned => Some(immune::POISON),
            State::Burning => None,
            State::Slowed => Some(immune::SLOW),
            State::Stunned => Some(immune::STUN),
        }
    }
}

/// A state on a monster: until when, who gave it, and its next loss of
/// health.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Afflicted {
    pub until: Millis,
    pub by: ConnId,
    pub next_tick: Millis,
    /// The rule's amount when it was given.
    pub amount: u32,
}

/// The poison on a player: until when, and its next loss of health.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Poisoned {
    pub until: Millis,
    pub next_tick: Millis,
}

/// The fire another player's skill set on a player: as [`Poisoned`], and
/// whose it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Burning {
    pub until: Millis,
    pub next_tick: Millis,
    pub by: ConnId,
}

/// A skill that stays on: its level, when it costs mana next, and, for an
/// attack skill, when it hits next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Toggle {
    pub level: u8,
    pub next_cost: Millis,
    pub next_hit: Option<Millis>,
}

/// Whether a skill's damage is magic: worked out without the target's
/// defence.
fn is_magic(data: &Skill) -> bool {
    data.kind == SkillKind::Magic || data.has_flag("compute_magic_damage")
}

/// Whether the target's defence takes anything off a skill's damage: off a
/// melee one's, unless it is magic or goes past the defence by itself.
pub(super) fn meets_defence(data: &Skill) -> bool {
    data.kind == SkillKind::Melee && !is_magic(data) && !data.has_flag("penetrate")
}

/// `damage` less the `resist` percent of it that a player resists, at least
/// 1 of it.
pub(super) fn less(damage: u32, resist: i64) -> u32 {
    if damage > 0 && resist > 0 {
        share(damage, 100 - resist).max(1)
    } else {
        damage
    }
}

/// `percent` of `value`, rounded down.
pub(super) fn share(value: u32, percent: i64) -> u32 {
    let part = i64::from(value) * percent.clamp(0, 100) / 100;
    u32::try_from(part).unwrap_or(0)
}

impl Server {
    /// The rule of `state` in the config.
    pub(super) fn rule(&self, state: State) -> StateRule {
        match state {
            State::Poisoned => self.config.poison,
            State::Burning => self.config.burning,
            State::Slowed => self.config.slowness,
            State::Stunned => self.config.stun,
        }
    }

    /// What the skills on the player on `conn` raise `boost` by, in all.
    pub(super) fn boosted(&self, conn: ConnId, boost: Boost) -> i64 {
        self.player(conn).map_or(0, |player| {
            player
                .buffs
                .iter()
                .filter(|buff| buff.boost == boost)
                .map(|buff| i64::from(buff.value))
                .sum()
        })
    }

    /// Whether the player on `conn` is hidden (Stealth).
    pub(super) fn hidden(&self, conn: ConnId) -> bool {
        self.player(conn)
            .is_some_and(|player| player.buffs.iter().any(|buff| buff.boost == Boost::Hidden))
    }

    /// EntitySpawn's and EntityUpdate's `affects` of the player on `conn`.
    pub(super) fn affects_of(&self, conn: ConnId) -> u64 {
        let hidden = if self.hidden(conn) { HIDDEN_BIT } else { 0 };
        self.player(conn).map_or(hidden, |player| {
            [
                (State::Poisoned, player.poisoned.is_some()),
                (State::Burning, player.burning.is_some()),
                (State::Slowed, player.slowed.is_some()),
                (State::Stunned, player.stunned.is_some()),
            ]
            .into_iter()
            .filter(|(_, on)| *on)
            .fold(hidden, |bits, (state, _)| bits | state.bit())
        })
    }

    /// Whether the player on `conn` can do nothing: it lies on the ground,
    /// or is stunned.
    pub(super) fn helpless(&self, conn: ConnId, now: Millis) -> bool {
        self.stunned(conn, now) || self.lies(conn, now)
    }

    /// Whether the player on `conn` is stunned at `now`: not once its time
    /// is over, whether or not the tick that ends it has come.
    pub(super) fn stunned(&self, conn: ConnId, now: Millis) -> bool {
        self.player(conn)
            .and_then(|player| player.stunned)
            .is_some_and(|until| now < until)
    }

    /// A random roll of `percent` in 100.
    pub(super) fn chance(&mut self, percent: i64) -> bool {
        percent > 0 && i64::from(below(&mut self.world_rng, 100)) < percent
    }

    /// The percent the casting speed of the player on `conn`, its skills'
    /// and its items', takes off a cooldown.
    pub(super) fn casting(&self, conn: ConnId) -> u32 {
        let worn = self.gear(conn).bonuses.of(bonus::CASTING_SPEED);
        let percent = self
            .boosted(conn, Boost::CastingSpeed)
            .saturating_add(worn)
            .clamp(0, MOST_CASTING);
        u32::try_from(percent).unwrap_or(0)
    }

    /// A cooldown of `millis` for the player on `conn`, shorter by its
    /// casting speed.
    pub(super) fn cast_faster(&self, conn: ConnId, millis: u64) -> u64 {
        let left = 100 - u64::from(self.casting(conn));
        millis.saturating_mul(left) / 100
    }

    /// Affects: what skills raise on the player on `conn` now, and the
    /// skills it has on that raise nothing (point 0).
    pub(super) fn send_affects(&mut self, now: Millis, conn: ConnId) {
        let Some(player) = self.player(conn) else {
            return;
        };
        let mut affects: Vec<Affect> = player
            .buffs
            .iter()
            .filter(|buff| buff.item == 0)
            .map(|buff| Affect {
                skill: buff.skill,
                point: buff.boost.wire(),
                amount: buff.value,
                seconds: buff.until.map_or(0, |until| {
                    u32::try_from(until.since(now).div_ceil(1_000)).unwrap_or(u32::MAX)
                }),
            })
            .collect();
        for skill in player.toggles.keys() {
            if !affects.iter().any(|affect| affect.skill == *skill) {
                affects.push(Affect {
                    skill: *skill,
                    point: 0,
                    amount: 0,
                    seconds: 0,
                });
            }
        }
        self.send(conn, ServerMessage::Affects(Affects { affects }));
        self.send_item_boosts(now, conn);
        self.tell_skills(conn);
    }

    /// Whether the player on `conn` holds a fishing pole.
    pub(super) fn holds_pole(&self, conn: ConnId) -> bool {
        self.player(conn)
            .and_then(|player| player.bag.worn(m2_content::wear::WEAPON))
            .and_then(|held| self.content.item(held.vnum))
            .is_some_and(|item| item.rod().is_some())
    }

    /// The character of the player on `conn` as it fights: its stats
    /// raised by what it wears and by the items it used.
    pub(super) fn fighter(&self, conn: ConnId) -> Option<crate::Character> {
        let mut character = self.player(conn)?.character.clone();
        let worn = self.gear(conn).bonuses;
        let strength = self.boosted(conn, Boost::Strength);
        let dexterity = self.boosted(conn, Boost::Dexterity);
        character.st = raised(character.st, worn.of(bonus::STRENGTH) + strength);
        character.dx = raised(character.dx, worn.of(bonus::DEXTERITY) + dexterity);
        character.ht = raised(character.ht, worn.of(bonus::VITALITY));
        character.iq = raised(character.iq, worn.of(bonus::INTELLIGENCE));
        Some(character)
    }

    /// The skills on the player on `conn`, by number, in order: those its
    /// raised points come from and those it has on.
    fn skills_on(&self, conn: ConnId) -> Vec<u8> {
        let Some(player) = self.player(conn) else {
            return Vec::new();
        };
        let mut skills: Vec<u8> = player
            .buffs
            .iter()
            .filter(|buff| buff.item == 0)
            .map(|buff| buff.skill)
            .chain(player.toggles.keys().copied())
            .collect();
        skills.sort_unstable();
        skills.dedup();
        skills
    }

    /// EntitySkills of the player on `conn` to it and the players that see
    /// it, when the skills on it changed since they were told.
    fn tell_skills(&mut self, conn: ConnId) {
        let skills = self.skills_on(conn);
        let Some(player) = self.player_mut(conn) else {
            return;
        };
        if player.skills_shown == skills {
            return;
        }
        player.skills_shown.clone_from(&skills);
        let vid = player.vid;
        let message = ServerMessage::EntitySkills(EntitySkills { vid, skills });
        self.send(conn, message.clone());
        for watcher in self.watchers_of(conn) {
            self.send(watcher, message.clone());
        }
    }

    /// EntitySkills of the player on `of` to the player on `to`, who comes
    /// to see it, when skills are on it.
    pub(super) fn show_skills(&mut self, of: ConnId, to: ConnId) {
        let Some(player) = self.player(of).filter(|p| !p.skills_shown.is_empty()) else {
            return;
        };
        let message = ServerMessage::EntitySkills(EntitySkills {
            vid: player.vid,
            skills: player.skills_shown.clone(),
        });
        self.send(to, message);
    }

    /// What the skills on the player on `conn` raise changed: its
    /// EntityUpdate and points, then Affects.
    pub(super) fn buffs_changed(&mut self, now: Millis, conn: ConnId) {
        self.gear_changed(conn);
        self.send_affects(now, conn);
    }

    /// The player on `conn` stops being hidden. Returns whether it was.
    pub(super) fn unhide(&mut self, conn: ConnId) -> bool {
        let Some(player) = self.player_mut(conn) else {
            return false;
        };
        let before = player.buffs.len();
        player.buffs.retain(|buff| buff.boost != Boost::Hidden);
        player.buffs.len() != before
    }

    /// The player on `conn` gains `amount` health, up to its maximum.
    /// Returns what it gained.
    pub(super) fn gain_health(&mut self, conn: ConnId, amount: u32) -> u32 {
        let Some(player) = self.player_mut(conn) else {
            return 0;
        };
        let before = player.character.hp;
        player.character.hp = before.saturating_add(amount).min(player.max_hp).max(before);
        player.character.hp - before
    }

    /// A heal of `amount` from the player on `from` on the player on `on`:
    /// up to its maximum; Damage flag 64 with the health given to both, its
    /// points, its health to the players looking at it.
    pub(super) fn heal(&mut self, from: ConnId, on: ConnId, amount: u32) {
        let Some(vid) = self.player(on).filter(|p| p.alive()).map(|p| p.vid) else {
            return;
        };
        let given = self.gain_health(on, amount);
        let message = ServerMessage::Damage(Damage {
            vid,
            flags: HEAL,
            amount: i32::try_from(given).unwrap_or(i32::MAX),
        });
        self.send(on, message.clone());
        if from != on {
            self.send(from, message);
        }
        self.send_points(on);
        let percent = self.player(on).map_or(0, super::Player::health_percent);
        let watchers = self.watchers_of(on);
        self.tell_targeters(vid, watchers, percent);
    }

    /// The percent more skill `skill` of the player on `conn` does by what
    /// it wears for that skill alone.
    pub(super) fn skill_bonus(&self, conn: ConnId, skill: u32) -> i64 {
        let Ok(skill) = u8::try_from(skill) else {
            return 0;
        };
        self.player(conn).map_or(0, |player| {
            player
                .bag
                .worn_with_stones(&self.content)
                .map(|item| item.skill_bonus(skill))
                .sum()
        })
    }

    /// One of the player's hits on `vid`: on another player it is
    /// [`Self::strike_rival`]'s. On a monster it may land critically,
    /// ends hiding, gives health back by the player's `hit_hp_recover`, and
    /// may push the monster and throw it down, one it kills too; a skill's
    /// hit may then put its states on the living.
    pub(super) fn strike(&mut self, now: Millis, conn: ConnId, vid: u32, strike: Strike<'_>) {
        let Strike {
            damage,
            flags,
            skill,
            blow,
            afar,
        } = strike;
        if let Some(rival) = self.rival(conn, vid) {
            self.strike_rival(now, conn, rival, strike);
            return;
        }
        let drains = self
            .mobs
            .get(&vid)
            .and_then(|mob| self.content.monster(mob.vnum()))
            .map_or(0, |monster| monster.drains);
        let worn = self.gear(conn).bonuses;
        let critical = self
            .boosted(conn, Boost::Critical)
            .saturating_add(worn.of(bonus::CRITICAL))
            .clamp(0, 100);
        let (mut damage, mut flags) = if self.chance(critical) {
            (damage.saturating_mul(2), flags | CRITICAL)
        } else {
            (damage, flags)
        };
        // A piercing hit does what the monster's defence took off; what
        // works past the defence already has nothing to pierce.
        let past = skill.is_some_and(|(data, _)| !meets_defence(data));
        if !past && self.chance(worn.of(bonus::PIERCING)) {
            let content = Arc::clone(&self.content);
            let monster = self
                .mobs
                .get(&vid)
                .and_then(|mob| content.monster(mob.vnum()));
            damage = damage.saturating_add(monster.map_or(0, monster_defence));
            flags |= PIERCING;
        }
        let more = match skill {
            Some((data, _)) => worn.of(bonus::SKILL_DAMAGE) + self.skill_bonus(conn, data.vnum),
            None => worn.of(bonus::HIT_DAMAGE),
        };
        let damage = more_by(damage, more).max(damage.min(1));
        let health = self.mob_hp(vid, now).unwrap_or(0);
        if self.unhide(conn) {
            self.buffs_changed(now, conn);
        }
        // Before it may die of it: it dies the way the blow throws it.
        self.blow_lands(now, conn, vid, blow, afar);
        let damage = self.mob_hit_flags(vid, conn, damage, flags, now);
        let back = share(damage, self.boosted(conn, Boost::HealthFromHits));
        if back > 0 && self.gain_health(conn, back) > 0 {
            self.send_points(conn);
        }
        self.absorb(conn, damage.min(health), &worn);
        self.drain(conn, drains);
        let alive = self
            .mobs
            .get(&vid)
            .is_some_and(super::mobs::Mob::can_be_hit);
        if let (Some((data, level)), true) = (skill, alive) {
            self.afflict(now, conn, vid, data, level);
        }
        if skill.is_none() && alive {
            self.afflict_by_items(now, conn, vid, &worn);
        }
    }

    /// A hit that took `damage` from a monster gives the player on `conn`
    /// a part of it back as health and as mana, by what it wears, one hit
    /// in [`GIVES_BACK_ONE_IN`] each.
    fn absorb(&mut self, conn: ConnId, damage: u32, worn: &Bonuses) {
        let mut parts = [0u32; 2];
        for (part, kind) in parts
            .iter_mut()
            .zip([bonus::HEALTH_FROM_HITS, bonus::MANA_FROM_HITS])
        {
            let percent = worn.of(kind);
            if percent > 0 && below(&mut self.world_rng, GIVES_BACK_ONE_IN) == 0 {
                *part = share(damage, percent);
            }
        }
        self.give_back(conn, parts);
    }

    /// The player on `conn` gains health and mana, up to its maxima.
    pub(super) fn give_back(&mut self, conn: ConnId, [health, mana]: [u32; 2]) {
        if health == 0 && mana == 0 {
            return;
        }
        self.gain_health(conn, health);
        if let Some(player) = self.player_mut(conn) {
            let sp = player.character.sp;
            player.character.sp = sp.saturating_add(mana).min(player.max_sp).max(sp);
        }
        self.send_points(conn);
    }

    /// What a kill gives back to the player on `conn` by what it wears:
    /// health and mana, a percent of its maxima, one kill in
    /// [`GIVES_BACK_ONE_IN`].
    pub(super) fn kill_gives_back(&mut self, conn: ConnId) {
        let worn = self.gear(conn).bonuses;
        let (health, mana) = (
            worn.of(bonus::HEALTH_FROM_KILLS),
            worn.of(bonus::MANA_FROM_KILLS),
        );
        if (health > 0 || mana > 0) && below(&mut self.world_rng, GIVES_BACK_ONE_IN) == 0 {
            let (max_hp, max_sp) = self
                .player(conn)
                .filter(|player| player.alive())
                .map_or((0, 0), |player| (player.max_hp, player.max_sp));
            self.give_back(conn, [share(max_hp, health), share(max_sp, mana)]);
        }
    }

    /// A kill's `experience` for the player on `conn`, more by what it
    /// wears.
    pub(super) fn more_experience(&mut self, conn: ConnId, experience: u32) -> u32 {
        let worn = self.gear(conn).bonuses;
        let experience = more_by(experience, worn.of(bonus::EXPERIENCE_PERCENT));
        if self.chance(worn.of(bonus::MORE_EXPERIENCE)) {
            return more_by(experience, MORE_EXPERIENCE);
        }
        experience
    }

    /// A hit of the player on `conn` that isn't a skill's puts the states
    /// it wears a chance of on monster `vid`.
    fn afflict_by_items(&mut self, now: Millis, conn: ConnId, vid: u32, worn: &Bonuses) {
        let mut fresh = false;
        for (state, kind) in [
            (State::Poisoned, bonus::POISON),
            (State::Slowed, bonus::SLOW),
            (State::Stunned, bonus::STUN),
        ] {
            if self.chance(worn.of(kind)) {
                let rule = self.rule(state);
                fresh |= self.give_state(now, conn, vid, state, rule);
            }
        }
        if fresh {
            self.send_mob_update(vid);
        }
    }

    /// The damage of a hit of skill `data` at `level` from the player on
    /// `conn` on `vid`, the `chain`th it hit, and Damage's flags: the
    /// skill's negative amount, less the victim's defence for a melee
    /// one that doesn't pierce it (`penetrate`) nor works out magic damage;
    /// its hit rating counts for nothing with `ignore_target_rating`. The
    /// attack of one that shoots arrows is an arrow's from that far.
    pub(super) fn skill_damage(
        &mut self,
        now: Millis,
        conn: ConnId,
        vid: u32,
        (data, level): (&Skill, u8),
        chain: usize,
    ) -> Option<(u32, u8)> {
        let character = self.fighter(conn)?;
        let gear = self.gear(conn);
        let victim = self.victim(conn, vid, &gear)?;
        let there = self.hittable(now, conn, vid)?;
        let rating = if data.has_flag("ignore_target_rating") {
            0
        } else {
            victim.rating
        };
        let (attack, roll) = self.player_attack(&character, &gear, rating);
        let attack = if data.has_flag(ARROWS) {
            attack.saturating_mul(self.arrow_reaches(conn, there, now)) / 100
        } else {
            attack
        };
        let magic = self.magic_attack(&gear, roll);
        let defence = victim.defence;
        let amount = self.work_out(
            data.amount.as_ref(),
            conn,
            level,
            (attack, magic, defence),
            chain,
        );
        let raw = (-amount).max(0);
        let worn = &gear.bonuses;
        let raw = if is_magic(data) && raw > 0 {
            raised_by(
                raw + worn.of(bonus::MAGIC_ATTACK).max(0),
                worn.of(bonus::MAGIC_PERCENT) + worn.of(bonus::ATTACK_AND_MAGIC_PERCENT),
            )
        } else {
            raw
        };
        let raw = victim
            .resists(data)
            .into_iter()
            .fold(victim.raise(raw), |raw, percent| raised_by(raw, -percent));
        let damage = if meets_defence(data) {
            self.after_defence(raw, defence)
        } else {
            u32::try_from(raw.max(1)).unwrap_or(u32::MAX)
        };
        let pierces = !is_magic(data) && data.has_flag("penetrate");
        Some((damage, NORMAL_HIT | if pierces { PIERCING } else { 0 }))
    }

    /// A skill's hit on monster `vid` landed: each state its flags name
    /// comes with its chance times the skill's power; the players that see
    /// the monster get its EntityUpdate when one is new.
    fn afflict(&mut self, now: Millis, conn: ConnId, vid: u32, data: &Skill, level: u8) {
        let power = u64::try_from(self.skill_power(level)).unwrap_or(0);
        let mut fresh = false;
        for (state, flag) in State::ALL {
            if !data.has_flag(flag) {
                continue;
            }
            let rule = self.rule(state);
            // In hundred-thousandths: a percent times thousandths.
            let chance = u64::from(rule.chance).saturating_mul(power);
            let roll = u64::from(below(&mut self.world_rng, 100_000));
            if roll < chance {
                fresh |= self.give_state(now, conn, vid, state, rule);
            }
        }
        if fresh {
            self.send_mob_update(vid);
        }
    }

    /// Monster `vid` gets `state` from the player on `conn`, for the rule's
    /// time from now: a stunned monster stops where it is. Not one the
    /// content says is immune to it. Returns whether the state is new on
    /// it.
    fn give_state(
        &mut self,
        now: Millis,
        conn: ConnId,
        vid: u32,
        state: State,
        rule: StateRule,
    ) -> bool {
        let tick = self.config.state_tick.max(1);
        let immune = |vnum: u32| {
            self.content.monster(vnum).is_some_and(|monster| {
                state.immunity().is_some_and(|flag| monster.immune_to(flag))
                    || (state == State::Poisoned && monster.resists.poison >= 100)
            })
        };
        if self.mobs.get(&vid).is_none_or(|mob| immune(mob.vnum())) {
            return false;
        }
        let Some(mob) = self.mobs.get_mut(&vid) else {
            return false;
        };
        let until = now.plus(rule.lasts);
        let fresh = mob
            .states
            .insert(
                state,
                Afflicted {
                    until,
                    by: conn,
                    next_tick: now.plus(tick),
                    amount: rule.amount,
                },
            )
            .is_none();
        self.afflicted.insert(vid);
        if state == State::Stunned {
            // One a hit pushes or throws down slides on and lies.
            if !self.is_down(vid, now) {
                self.stop_mob(vid, now, true);
            }
            self.hold_down(vid, now);
        }
        fresh
    }

    /// EntityUpdate of monster `vid` (its speeds and states) to the players
    /// that see it.
    pub(super) fn send_mob_update(&mut self, vid: u32) {
        let Some(mob) = self.mobs.get(&vid) else {
            return;
        };
        let update = ServerMessage::EntityUpdate(EntityUpdate {
            vid,
            parts: [0; 4],
            move_speed: mob.moving_speed(),
            attack_speed: mob.attack_speed(),
            state: 0,
            affects: mob.affect_bits(),
            guild: 0,
        });
        for watcher in mob.watchers.clone() {
            self.send(watcher, update.clone());
        }
    }

    /// The next loss of health `state` on monster `vid` takes by `now`, if
    /// one is due: who gave it and how much; its next one `tick` later.
    fn due_tick(
        &mut self,
        vid: u32,
        state: State,
        now: Millis,
        tick: u64,
    ) -> Option<(ConnId, u32)> {
        let mob = self.mobs.get_mut(&vid)?;
        let max_hp = mob.max_hp();
        let afflicted = mob.states.get_mut(&state)?;
        if afflicted.next_tick > now || afflicted.next_tick > afflicted.until {
            return None;
        }
        afflicted.next_tick = afflicted.next_tick.plus(tick);
        Some((
            afflicted.by,
            share(max_hp, i64::from(afflicted.amount)).max(1),
        ))
    }

    /// The states' part of a tick: poison and fire take their health, the
    /// states that ended come off.
    fn state_tick(&mut self, now: Millis) {
        let tick = self.config.state_tick.max(1);
        let vids: Vec<u32> = self.afflicted.iter().copied().collect();
        for vid in vids {
            let resists = self
                .mobs
                .get(&vid)
                .and_then(|mob| self.content.monster(mob.vnum()))
                .map_or(0, |monster| monster.resists.poison);
            for (state, flags) in [(State::Poisoned, POISON_HIT), (State::Burning, BURNING_HIT)] {
                while let Some((by, damage)) = self.due_tick(vid, state, now, tick) {
                    let sees = self.stage(by) == Some(Stage::Game)
                        && self
                            .player(by)
                            .is_some_and(|player| player.seen.contains(&vid));
                    if !sees {
                        // Its giver left, or no longer sees it: it ends.
                        if let Some(mob) = self.mobs.get_mut(&vid) {
                            mob.states.remove(&state);
                        }
                        self.send_mob_update(vid);
                        break;
                    }
                    let damage = match state {
                        State::Poisoned => resisted(damage, resists.into()),
                        _ => damage,
                    };
                    self.mob_hit_flags(vid, by, damage, flags, now);
                }
            }
            let Some(mob) = self.mobs.get_mut(&vid) else {
                self.afflicted.remove(&vid);
                continue;
            };
            let ended: Vec<State> = mob
                .states
                .iter()
                .filter(|(_, afflicted)| afflicted.until <= now)
                .map(|(state, _)| *state)
                .collect();
            for state in &ended {
                mob.states.remove(state);
            }
            let empty = mob.states.is_empty();
            if empty {
                self.afflicted.remove(&vid);
            }
            if !ended.is_empty() {
                self.send_mob_update(vid);
                if ended.contains(&State::Stunned) {
                    self.wake_up(vid, now);
                }
            }
        }
    }

    /// Skill `skill` of the player on `conn`, if it is on.
    fn toggled(&self, conn: ConnId, skill: u8) -> Option<Toggle> {
        self.player(conn)?.toggles.get(&skill).copied()
    }

    /// Skill `skill` of the player on `conn` goes off: what it raised ends.
    pub(super) fn toggle_off(&mut self, now: Millis, conn: ConnId, skill: u8) {
        let Some(player) = self.player_mut(conn) else {
            return;
        };
        if player.toggles.remove(&skill).is_none() {
            return;
        }
        player.buffs.retain(|buff| buff.skill != skill);
        self.buffs_changed(now, conn);
    }

    /// The skills that stay on, a tick: each costs its `duration_sp_cost`
    /// every [`crate::Config::toggle_every`] and ends when the mana doesn't
    /// pay; an attack skill hits every [`crate::Config::spirit_every`].
    fn toggle_tick(&mut self, now: Millis) {
        let content = Arc::clone(&self.content);
        let (every, spirit_every) = (
            self.config.toggle_every.max(1),
            self.config.spirit_every.max(1),
        );
        let on: Vec<(ConnId, u8)> = self
            .conns
            .iter()
            .filter(|(_, state)| state.stage == Stage::Game)
            .filter_map(|(conn, state)| Some((*conn, state.player.as_ref()?)))
            .flat_map(|(conn, player)| player.toggles.keys().map(move |skill| (conn, *skill)))
            .collect();
        for (conn, skill) in on {
            let Some(toggle) = self.toggled(conn, skill) else {
                continue;
            };
            let Some(data) = content.skill(u32::from(skill)) else {
                continue;
            };
            if now >= toggle.next_cost {
                let cost = self.toggle_cost(conn, data, toggle.level);
                let Some(player) = self.player_mut(conn) else {
                    continue;
                };
                if player.character.sp < cost {
                    self.toggle_off(now, conn, skill);
                    let line = format!("Not enough mana: {} ends.", data.name);
                    self.info(conn, &line);
                    continue;
                }
                player.character.sp -= cost;
                let next = toggle.next_cost.plus(every);
                if let Some(toggle) = player.toggles.get_mut(&skill) {
                    toggle.next_cost = if next > now { next } else { now.plus(every) };
                }
                if cost > 0 {
                    self.send_points(conn);
                }
            }
            if toggle.next_hit.is_some_and(|at| now >= at) {
                if let Some(toggle) = self
                    .player_mut(conn)
                    .and_then(|player| player.toggles.get_mut(&skill))
                {
                    toggle.next_hit = Some(now.plus(spirit_every));
                }
                self.spirit_hit(now, conn, data, toggle.level);
            }
        }
    }

    /// What a skill that stays on costs every few seconds.
    fn toggle_cost(&mut self, conn: ConnId, data: &Skill, level: u8) -> u32 {
        let cost = self.work_out(data.duration_sp_cost.as_ref(), conn, level, (0, 0, 0), 0);
        u32::try_from(cost.max(0)).unwrap_or(u32::MAX)
    }

    /// A hit of an attack skill that stays on (Flame Spirit): on the
    /// player's target it can hit, a player it duels with too, else the
    /// nearest monster fighting it, within the
    /// skill's `target_range`; nothing when there is none, nor while the
    /// player rides (a job's skills are used on foot, `mounts.rs`), lies or
    /// keeps a shop of its own.
    fn spirit_hit(&mut self, now: Millis, conn: ConnId, data: &Skill, level: u8) {
        if self.riding(conn) || self.helpless(conn, now) || self.keeps_stall(conn) {
            return;
        }
        let reach = self.config.attack_reach.max(data.target_range_cm());
        let Some(player) = self.player(conn).filter(|player| player.alive()) else {
            return;
        };
        let from = player.position(now);
        let near = |vid: &u32| {
            player.seen.contains(vid)
                && self
                    .hittable(now, conn, *vid)
                    .is_some_and(|there| within(from, there, reach))
        };
        let target = player.target.filter(|vid| near(vid)).or_else(|| {
            player
                .hunted_by
                .iter()
                .copied()
                .filter(&near)
                .min_by_key(|vid| {
                    let at = self.mobs.get(vid).map_or(from, |mob| mob.position(now));
                    let (dx, dy) = (
                        i64::from(at.0) - i64::from(from.0),
                        i64::from(at.1) - i64::from(from.1),
                    );
                    (dx * dx + dy * dy, *vid)
                })
        });
        let Some(vid) = target else {
            return;
        };
        let Some((damage, flags)) = self.skill_damage(now, conn, vid, (data, level), 0) else {
            return;
        };
        let strike = Strike {
            damage,
            flags,
            skill: Some((data, level)),
            blow: self.skill_blow(data, 0),
            afar: false,
        };
        if let Some(player) = self.player_mut(conn) {
            player.attacks(now);
        }
        self.strike(now, conn, vid, strike);
    }

    /// Skill effects, a tick: the skills that stay on, the states on
    /// monsters.
    pub(super) fn effects_tick(&mut self, now: Millis) {
        self.land_bursts(now);
        self.toggle_tick(now);
        self.state_tick(now);
        self.player_states_tick(now);
    }

    /// A bite or a hit poisons the player on `conn`, unless it is poisoned
    /// already: it loses health every second for the rule's time.
    pub(super) fn poison_player(&mut self, now: Millis, conn: ConnId) {
        let (rule, tick) = (self.config.poison, self.config.state_tick.max(1));
        let Some(player) = self.player_mut(conn).filter(|p| p.poisoned.is_none()) else {
            return;
        };
        player.poisoned = Some(Poisoned {
            until: now.plus(rule.lasts),
            next_tick: now.plus(tick),
        });
        self.send_update(conn);
    }

    /// A bite or a hit slows the player on `conn`, unless it is slowed
    /// already.
    pub(super) fn slow_player(&mut self, now: Millis, conn: ConnId) {
        let until = now.plus(self.config.slowness.lasts);
        if let Some(player) = self.player_mut(conn).filter(|p| p.slowed.is_none()) {
            player.slowed = Some(until);
            self.gear_changed(conn);
        }
    }

    /// A bite or a hit stuns the player on `conn`, unless it is stunned
    /// already: it stops where it is, and does nothing until that ends. Its
    /// client is told where that is even if it stood: a swing may be
    /// carrying it forward there.
    pub(super) fn stun_player(&mut self, now: Millis, conn: ConnId) {
        let until = now.plus(self.config.stun.lasts);
        let Some(player) = self
            .player_mut(conn)
            .filter(|p| p.alive() && p.stunned.is_none())
        else {
            return;
        };
        player.stunned = Some(until);
        player.swing = None;
        self.stop_fishing(conn);
        self.send_update(conn);
        // One a hit throws slides on and lies.
        if !self.slides(conn, now) {
            self.stand_still(now, conn);
        }
    }

    /// The states on players, a tick: poison takes its part of their most
    /// health, but never the last of it (openm2), fire what it does
    /// ([`Self::burn`]), and what is over ends.
    fn player_states_tick(&mut self, now: Millis) {
        let (rule, tick) = (self.config.poison, self.config.state_tick.max(1));
        let held: Vec<ConnId> = self
            .conns
            .iter()
            .filter(|(_, state)| {
                state.stage == Stage::Game
                    && state.player.as_ref().is_some_and(|p| {
                        p.poisoned.is_some()
                            || p.burning.is_some()
                            || p.slowed.is_some()
                            || p.stunned.is_some()
                    })
            })
            .map(|(conn, _)| *conn)
            .collect();
        for conn in held {
            while let Some(player) = self.player_mut(conn)
                && let Some(poison) = player.poisoned.as_mut()
                && poison.next_tick <= now.min(poison.until)
            {
                poison.next_tick = poison.next_tick.plus(tick);
                let damage = share(player.max_hp, i64::from(rule.amount))
                    .max(1)
                    .min(player.character.hp.saturating_sub(1));
                if damage > 0 {
                    self.hurt_player(conn, damage, POISON_HIT);
                }
            }
            self.burn(now, conn);
            self.end_states(conn, Some(now));
        }
    }

    /// The states on the player on `conn` that are over at `now` end, or
    /// all of them without a time. Returns whether there were any.
    pub(super) fn end_states(&mut self, conn: ConnId, now: Option<Millis>) -> bool {
        let over = |until: Millis| now.is_none_or(|now| until <= now);
        let Some(player) = self.player_mut(conn) else {
            return false;
        };
        let poison = player.poisoned.take_if(|poison| over(poison.until));
        let fire = player.burning.take_if(|fire| over(fire.until));
        let slowness = player.slowed.take_if(|until| over(*until));
        let stun = player.stunned.take_if(|until| over(*until));
        if slowness.is_some() {
            self.gear_changed(conn);
        } else if poison.is_some() || fire.is_some() || stun.is_some() {
            self.send_update(conn);
        } else {
            return false;
        }
        true
    }

    /// The player on `conn` uses the cure at `slot`: it ends the states on
    /// it; one that would cure nothing is kept.
    pub(super) fn use_cure(&mut self, conn: ConnId, slot: u16, held: Held) {
        if self.end_states(conn, None) {
            self.use_one(conn, slot, held);
        } else {
            self.info(conn, "There is nothing to cure.");
        }
    }

    /// A bite of `monster` on the player on `conn`, after what the player's
    /// skills and items raise: a shot may be dodged (Damage flag 4) and a
    /// melee bite blocked (flag 8), with nothing taken, resistance takes its
    /// percent off, a mana shield takes part of it from mana. It may land
    /// critically and pierce, be a deadly one, and give the player its
    /// states. Returns whether the player died and what goes back to the
    /// monster (`reflect_melee`, for a monster that doesn't shoot), which
    /// the caller deals after the bite, as it stuns the player.
    pub(super) fn bitten(
        &mut self,
        now: Millis,
        conn: ConnId,
        monster: &Monster,
        bite: Bite,
    ) -> Bitten {
        // A shot may be dodged, by the worn items and the skills that
        // raise dodging; a melee bite may be blocked, by the worn items, as
        // the original server does.
        let worn = self.gear(conn).bonuses;
        let (avoid, flags) = if shoots(monster) {
            let dodge = self
                .boosted(conn, Boost::Dodge)
                .saturating_add(worn.of(bonus::DODGE));
            (dodge, DODGED)
        } else {
            (worn.of(bonus::BLOCK), BLOCKED)
        };
        if self.chance(avoid.clamp(0, MOST_AVOIDED)) {
            if let Some(vid) = self.player(conn).map(|player| player.vid) {
                self.send(
                    conn,
                    ServerMessage::Damage(Damage {
                        vid,
                        flags,
                        amount: 0,
                    }),
                );
            }
            return Bitten::default();
        }
        let shots = match monster.battle {
            ARROW_SHOTS => worn.of(bonus::RESIST_ARROWS),
            MAGIC_SHOTS => self
                .boosted(conn, Boost::MagicResistance)
                .saturating_add(worn.of(bonus::RESIST_MAGIC)),
            _ => 0,
        };
        let mut damage = less(bite.damage, shots.min(MOST_AVOIDED));
        damage = less(
            damage,
            self.boosted(conn, Boost::Resistance).min(MOST_AVOIDED),
        );
        // What lands critically does double; what pierces, as if there were
        // no defence.
        let magic = monster.battle == MAGIC_SHOTS;
        let odds = |percent: u8| {
            let percent = i64::from(percent);
            if magic {
                magic_chance(percent)
            } else {
                percent
            }
        };
        let mut flags = NORMAL_HIT;
        if self.chance(odds(monster.critical)) {
            damage = damage.saturating_mul(2);
            flags |= CRITICAL;
        }
        if self.chance(odds(monster.pierce)) {
            damage = damage.saturating_add(bite.held);
            flags |= PIERCING;
        }
        damage = less(damage, worn.of(bonus::RESIST_HITS).min(MOST_RESISTED));
        damage = self.shielded(conn, damage);
        // Who is bitten gets no rest.
        if let Some(player) = self.player_mut(conn) {
            player.stirred = now;
        }
        let whole = damage;
        if self.chance(i64::from(monster.deadly)) {
            damage = damage.saturating_mul(DEADLY);
        }
        let died = self.hurt_player(conn, damage, flags);
        let poison = i64::from(monster.poison) - worn.of(bonus::RESIST_POISON);
        if monster.poison > 0 && !died && self.chance(poison) {
            self.poison_player(now, conn);
        }
        if !died && self.chance(i64::from(monster.slow)) {
            self.slow_player(now, conn);
        }
        let stuns = !died && self.chance(i64::from(monster.stun));
        let reflect = self
            .boosted(conn, Boost::Reflection)
            .saturating_add(worn.of(bonus::REFLECT));
        let back = if died || shoots(monster) {
            0
        } else {
            share(whole, reflect)
        };
        Bitten {
            landed: true,
            died,
            back,
            stuns,
        }
    }

    /// What is left of `damage` to the player on `conn` once its mana shield
    /// took its part, for mana: all of it without one.
    pub(super) fn shielded(&mut self, conn: ConnId, damage: u32) -> u32 {
        let shield = self.boosted(conn, Boost::ManaShield).max(0);
        if shield == 0 {
            return damage;
        }
        let part = share(damage, i64::from(self.config.manashield_share));
        let Some(player) = self.player_mut(conn) else {
            return damage;
        };
        let sp = u64::from(player.character.sp);
        let shield = u64::try_from(shield).unwrap_or(u64::MAX);
        // As much of it as the mana pays, at `shield` percent.
        let paid = u64::from(part).min(sp.saturating_mul(100) / shield);
        let cost = (paid.saturating_mul(shield).div_ceil(100)).min(sp);
        player.character.sp -= u32::try_from(cost).unwrap_or(0);
        damage - u32::try_from(paid).unwrap_or(0)
    }

    /// Ends what skills raised on the player on `conn` and the skills it
    /// has on, as death does; Affects if it had any.
    pub(super) fn end_effects(&mut self, now: Millis, conn: ConnId) {
        let Some(player) = self.player_mut(conn) else {
            return;
        };
        let had = !player.buffs.is_empty() || !player.toggles.is_empty();
        player.buffs.clear();
        player.toggles.clear();
        self.end_states(conn, None);
        if had {
            self.send_affects(now, conn);
        }
    }

    /// Each player of `changed` gets its EntityUpdate, points and Affects.
    pub(super) fn updated(&mut self, now: Millis, changed: &BTreeSet<ConnId>) {
        for conn in changed {
            self.buffs_changed(now, *conn);
        }
    }
}
