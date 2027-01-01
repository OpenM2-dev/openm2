//! What a player's hit does to another player in a duel
//! (`docs/specs/server/duels.md`, "A hit"): what the victim's gear and
//! skills take off it, the states it brings, the fall it throws it into,
//! and dying of it. How it comes about is the same as a hit on a monster
//! (`combat.rs`, `shots.rs`, `skills.rs`).

use m2_content::{Blow, Bonuses, Skill, bonus};
use m2_protocol::profile::openm2::{Damage, ServerMessage};

use super::Server;
use super::abilities::magic_chance;
use super::combat::NORMAL_HIT;
use super::effects::{
    BLOCKED, BURNING_HIT, Burning, CRITICAL, DODGED, GIVES_BACK_ONE_IN, MOST_AVOIDED,
    MOST_RESISTED, PIERCING, State, Strike, less, meets_defence, share,
};
use super::items::more_by;
use super::mobs::below;
use super::skills::Boost;
use crate::time::{ConnId, Millis};

/// The mana a hit burns, by what its player wears (the rule players know).
const BURNS: u32 = 50;

impl Server {
    /// One of the hits of the player on `conn` on the one on `other`, in
    /// their duel. A swing may be blocked and a shot dodged, with nothing
    /// taken; it may land critically and pierce, as a skill's at the lower
    /// odds of [`magic_chance`]; what the victim resists, its mana shield
    /// and its reflection count as against a bite. One that lands gives the
    /// hitter what it takes from hits, may put states on the victim, and may
    /// throw it down; it may die of it.
    pub(super) fn strike_rival(
        &mut self,
        now: Millis,
        conn: ConnId,
        other: ConnId,
        strike: Strike<'_>,
    ) {
        let Strike {
            damage,
            mut flags,
            skill,
            blow,
            afar,
        } = strike;
        let ours = self.gear(conn).bonuses;
        let theirs = self.gear(other);
        let has = &theirs.bonuses;
        self.duel_hit(now, conn, other);
        if self.unhide(conn) {
            self.buffs_changed(now, conn);
        }
        // Who is hit gets no rest.
        if let Some(player) = self.player_mut(other) {
            player.stirred = now;
        }
        let avoid = match (skill.is_some(), afar) {
            (true, _) => 0,
            (false, true) => self
                .boosted(other, Boost::Dodge)
                .saturating_add(has.of(bonus::DODGE)),
            (false, false) => has.of(bonus::BLOCK),
        };
        if self.chance(avoid.clamp(0, MOST_AVOIDED)) {
            let flags = if afar { DODGED } else { BLOCKED };
            self.show_damage(other, [other, conn], 0, flags);
            return;
        }
        let mut damage = damage;
        if skill.is_none() {
            let resists = self.boosted(other, Boost::Resistance).min(MOST_AVOIDED);
            damage = less(damage, resists);
        }
        // What a swing's victim throws back, before luck raises it.
        let back = if skill.is_none() && !afar {
            let reflects = self
                .boosted(other, Boost::Reflection)
                .saturating_add(has.of(bonus::REFLECT));
            share(damage, reflects)
        } else {
            0
        };
        let odds = |percent: i64, resists: i64| {
            let percent = percent.clamp(0, 100);
            let percent = if skill.is_some() {
                magic_chance(percent)
            } else {
                percent
            };
            percent - resists
        };
        let critical = self
            .boosted(conn, Boost::Critical)
            .saturating_add(ours.of(bonus::CRITICAL));
        if self.chance(odds(critical, has.of(bonus::RESIST_CRITICAL))) {
            damage = damage.saturating_mul(2);
            flags |= CRITICAL;
        }
        // What works past the defence already has nothing to pierce.
        let past = skill.is_some_and(|(data, _)| !meets_defence(data));
        let piercing = odds(ours.of(bonus::PIERCING), has.of(bonus::RESIST_PIERCING));
        if !past && self.chance(piercing) {
            let defence = self
                .fighter(other)
                .map_or(0, |character| theirs.whole_defence(&character));
            damage = damage.saturating_add(defence);
            flags |= PIERCING;
        }
        // A skill's lucky hit breaks the shield it meets.
        if skill.is_some() && flags & (CRITICAL | PIERCING) != 0 {
            self.break_shield(now, other);
        }
        let (more, resists) = match skill {
            Some((data, _)) => (
                ours.of(bonus::SKILL_DAMAGE) + self.skill_bonus(conn, data.vnum),
                has.of(bonus::RESIST_SKILLS),
            ),
            None => (ours.of(bonus::HIT_DAMAGE), has.of(bonus::RESIST_HITS)),
        };
        damage = more_by(damage, more).max(damage.min(1));
        damage = less(damage, resists.min(MOST_RESISTED));
        damage = self.shielded(other, damage);
        let (health, mana) = self
            .player(other)
            .map_or((0, 0), |player| (player.character.hp, player.character.sp));
        // Before it may die of it: it dies the way the blow throws it.
        self.throw_rival(now, conn, other, blow, afar);
        let died = self.hurt_rival(now, conn, other, damage, flags);
        self.take_from_hit(
            conn,
            other,
            damage.min(health),
            mana,
            &ours,
            skill.is_none(),
        );
        if died {
            return;
        }
        match skill {
            Some((data, level)) => self.afflict_rival(now, conn, other, data, level),
            None => self.afflict_rival_by_items(now, conn, other, &ours),
        }
        if back > 0 {
            self.hurt_rival(now, other, conn, back, NORMAL_HIT);
        }
    }

    /// Damage of `amount` with `flags` on the player on `on`, to the
    /// players on `to`.
    fn show_damage(&mut self, on: ConnId, to: [ConnId; 2], amount: u32, flags: u8) {
        let Some(vid) = self.player(on).map(|player| player.vid) else {
            return;
        };
        let damage = ServerMessage::Damage(Damage {
            vid,
            flags,
            amount: i32::try_from(amount).unwrap_or(i32::MAX),
        });
        for conn in to {
            self.send(conn, damage.clone());
        }
    }

    /// The player on `conn` takes `damage` from the one on `by`, who sees it
    /// too. At no health left it dies, and its duel with `by` is won.
    /// Returns whether it did.
    fn hurt_rival(
        &mut self,
        now: Millis,
        by: ConnId,
        conn: ConnId,
        damage: u32,
        flags: u8,
    ) -> bool {
        let Some(vid) = self
            .player(conn)
            .filter(|player| player.alive())
            .map(|player| player.vid)
        else {
            return false;
        };
        let died = self.hurt_player(conn, damage, flags);
        let amount = i32::try_from(damage).unwrap_or(i32::MAX);
        self.send(by, ServerMessage::Damage(Damage { vid, flags, amount }));
        if died {
            self.fall(conn, now);
            self.duel_won(now, by, conn);
        }
        died
    }

    /// What a hit that took `damage` gives the player on `conn`: health by
    /// its skills, health and mana by what it wears, the mana at most what
    /// the one on `other` had (`mana`) and taken from it. A `swing` or a
    /// shot may burn some of that too.
    fn take_from_hit(
        &mut self,
        conn: ConnId,
        other: ConnId,
        damage: u32,
        mana: u32,
        ours: &Bonuses,
        swing: bool,
    ) {
        if self.player(conn).is_none_or(|player| !player.alive()) {
            return;
        }
        let back = share(damage, self.boosted(conn, Boost::HealthFromHits));
        if back > 0 && self.gain_health(conn, back) > 0 {
            self.send_points(conn);
        }
        let mut takes =
            |percent: i64| percent > 0 && below(&mut self.world_rng, GIVES_BACK_ONE_IN) == 0;
        let (health_part, mana_part) = (
            ours.of(bonus::HEALTH_FROM_HITS),
            ours.of(bonus::MANA_FROM_HITS),
        );
        let health = if takes(health_part) {
            share(damage, health_part)
        } else {
            0
        };
        let drained = if takes(mana_part) {
            share(damage.min(mana), mana_part)
        } else {
            0
        };
        self.give_back(conn, [health, drained]);
        let burnt = if swing && self.chance(ours.of(bonus::MANA_BURN)) {
            BURNS
        } else {
            0
        };
        let lost = drained.saturating_add(burnt);
        if lost > 0
            && let Some(player) = self.player_mut(other)
        {
            player.character.sp = player.character.sp.saturating_sub(lost);
            self.send_points(other);
        }
    }

    /// The mana shield on the player on `conn`, if it has one, ends.
    fn break_shield(&mut self, now: Millis, conn: ConnId) {
        let Some(player) = self.player_mut(conn) else {
            return;
        };
        let shields: Vec<u8> = player
            .buffs
            .iter()
            .filter(|buff| buff.boost == Boost::ManaShield)
            .map(|buff| buff.skill)
            .collect();
        let Some(skill) = shields.first().copied() else {
            return;
        };
        if player.toggles.contains_key(&skill) {
            self.toggle_off(now, conn, skill);
            return;
        }
        player.buffs.retain(|buff| buff.skill != skill);
        self.buffs_changed(now, conn);
    }

    /// Who wears `worn` hit the player on `other` with a swing or a shot:
    /// each state it wears a chance of may come on it.
    fn afflict_rival_by_items(&mut self, now: Millis, conn: ConnId, other: ConnId, worn: &Bonuses) {
        for (state, kind) in [
            (State::Poisoned, bonus::POISON),
            (State::Slowed, bonus::SLOW),
            (State::Stunned, bonus::STUN),
        ] {
            let chance = worn.of(kind);
            if chance > 0 && self.chance(chance - self.resists_state(other, state)) {
                self.put_state(now, conn, other, state);
            }
        }
    }

    /// A skill's hit on the player on `other` landed: each state its flags
    /// name comes with its chance times the skill's power.
    fn afflict_rival(&mut self, now: Millis, conn: ConnId, other: ConnId, data: &Skill, level: u8) {
        let power = self.skill_power(level).max(0);
        for (state, flag) in State::ALL {
            if !data.has_flag(flag) {
                continue;
            }
            // In hundred-thousandths: a percent times thousandths.
            let chance = i64::from(self.rule(state).chance).saturating_mul(power)
                - self.resists_state(other, state).saturating_mul(1_000);
            let roll = i64::from(below(&mut self.world_rng, 100_000));
            if roll < chance {
                self.put_state(now, conn, other, state);
            }
        }
    }

    /// The percentage points off the chance of `state` on the player on
    /// `conn`, by what it wears.
    fn resists_state(&self, conn: ConnId, state: State) -> i64 {
        match state {
            State::Poisoned => self.gear(conn).bonuses.of(bonus::RESIST_POISON),
            State::Burning | State::Slowed | State::Stunned => 0,
        }
    }

    /// The player on `other` gets `state` from the one on `by`, unless it
    /// has it already.
    fn put_state(&mut self, now: Millis, by: ConnId, other: ConnId, state: State) {
        match state {
            State::Poisoned => self.poison_player(now, other),
            State::Slowed => self.slow_player(now, other),
            State::Stunned => self.stun_player(now, other),
            State::Burning => {
                let (rule, tick) = (self.config.burning, self.config.state_tick.max(1));
                let Some(player) = self.player_mut(other).filter(|p| p.burning.is_none()) else {
                    return;
                };
                player.burning = Some(Burning {
                    until: now.plus(rule.lasts),
                    next_tick: now.plus(tick),
                    by,
                });
                self.send_update(other);
            }
        }
    }

    /// The fire on the player on `conn` takes its part of its most health
    /// each second up to `now`. It may die of it. It takes nothing while who
    /// set it could not hit the player either: one of them stands where
    /// nobody fights, say. The fire goes out once its duel with who set it
    /// is over, or that one no longer sees it.
    pub(super) fn burn(&mut self, now: Millis, conn: ConnId) {
        let (rule, tick) = (self.config.burning, self.config.state_tick.max(1));
        while let Some(player) = self.player_mut(conn)
            && let Some(fire) = player.burning.as_mut()
            && fire.next_tick <= now.min(fire.until)
        {
            fire.next_tick = fire.next_tick.plus(tick);
            let (by, vid) = (fire.by, player.vid);
            let damage = share(player.max_hp, i64::from(rule.amount)).max(1);
            let sees = self.player(by).is_some_and(|by| by.seen.contains(&vid));
            if !sees || !self.duelling(conn, by) {
                self.quench(conn, by);
                return;
            }
            if self.hittable(now, by, vid).is_some() {
                self.hurt_rival(now, by, conn, damage, BURNING_HIT);
            }
        }
    }

    /// The fire the player on `by` set on the one on `conn`, if it burns,
    /// goes out. Another's burns on.
    pub(super) fn quench(&mut self, conn: ConnId, by: ConnId) {
        let fire = self
            .player_mut(conn)
            .and_then(|player| player.burning.take_if(|fire| fire.by == by));
        if fire.is_some() {
            self.send_update(conn);
        }
    }

    /// `blow` of the player on `conn` lands on the one on `other`: one that
    /// throws pushes it away and puts it on the ground. A light one moves no
    /// player (openm2): that would cut each of its steps and swings.
    fn throw_rival(&mut self, now: Millis, conn: ConnId, other: ConnId, blow: Blow, afar: bool) {
        if !blow.throws {
            return;
        }
        let Some((from, faces)) = self.player(conn).map(|p| (p.position(now), p.angle)) else {
            return;
        };
        let near = self
            .player(other)
            .is_some_and(|player| self.near_to_push(from, player.position(now)));
        let push = if near || afar { blow.push_cm() } else { 0 };
        self.throw_down(now, other, from, faces, push);
    }
}
