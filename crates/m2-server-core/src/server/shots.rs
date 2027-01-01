//! What players hit from afar (`docs/specs/server/world.md`, "Shots"): a
//! bow's arrows, skills that land on who they are aimed at and around it,
//! and skills that burst around who uses them. The client says when a shot
//! leaves and at whom; everything else is worked out here.

use std::sync::Arc;

use m2_content::{Skill, bonus};
use m2_protocol::profile::openm2::{Projectile, ServerMessage};

use super::abilities::resisted;
use super::combat::{NORMAL_HIT, against, hit_rating, monster_defence};
use super::effects::Strike;
use super::grid::within;
use super::skills::group_skills;
use super::walk::length;
use super::{Server, Stage};
use crate::time::{ConnId, Millis};

/// The flag of a skill that shoots arrows.
pub(super) const ARROWS: &str = "use_arrow_damage";
/// The flag of a skill that also hits around its target.
pub(super) const SPLASH: &str = "splash";
/// Up to how many metres an arrow does all its damage, and the percent it
/// loses with each metre beyond: the rule players know.
const FULL_METRES: i64 = 5;
const LOST_A_METRE: i64 = 5;
/// The most monsters a skill without a `max_hit` hits around it.
const MOST_AROUND: usize = 16;

/// The percent of its damage an arrow does `far` centimetres away, shot by
/// one whose arrows carry `farther` metres more.
fn reaches(far: i64, farther: i64) -> i64 {
    let beyond = far / 100 - FULL_METRES - farther.clamp(0, 1_000);
    (100 - beyond.max(0).saturating_mul(LOST_A_METRE)).max(0)
}

/// Centimetres between two points.
fn apart(a: (i32, i32), b: (i32, i32)) -> i64 {
    length(
        i64::from(a.0) - i64::from(b.0),
        i64::from(a.1) - i64::from(b.1),
    ) as i64
}

/// Whether a use of skill `data` bursts around its user: the server hits
/// by itself, whatever the client tells.
pub(super) fn bursts(data: &Skill) -> bool {
    data.has_flag("attack")
        && data.has_flag("selfonly")
        && !data.has_flag("toggle")
        && data.point.as_deref() == Some("hp")
}

impl Server {
    /// The percent of its damage an arrow of the player on `conn` does to
    /// monster `vid` from where both are.
    pub(super) fn arrow_reaches(&self, conn: ConnId, vid: u32, now: Millis) -> i64 {
        let (Some(player), Some(mob)) = (self.player(conn), self.mobs.get(&vid)) else {
            return 0;
        };
        let far = apart(player.position(now), mob.position(now));
        reaches(far, self.gear(conn).bonuses.of(bonus::BOW_DISTANCE))
    }

    /// A shot of the player on `conn` with the bow it holds, at monster
    /// `vid`. It leaves only when the player wears arrows, sees the monster,
    /// which is alive and near enough for an arrow to do anything, and shot
    /// its last one long enough ago ([`crate::Config::shot_every`], less by
    /// its attack speed). It uses up an arrow, and mana
    /// ([`crate::Config::shot_cost`]) of one who learned other skills than
    /// an archer's.
    pub(super) fn shoot(&mut self, now: Millis, conn: ConnId, vid: u32) {
        let content = Arc::clone(&self.content);
        let gear = self.gear(conn);
        let Some(character) = self.fighter(conn) else {
            return;
        };
        let share = self.arrow_reaches(conn, vid, now);
        let Some(player) = self.player(conn) else {
            return;
        };
        let Some(mob) = self.mobs.get(&vid) else {
            // No fights between players.
            return;
        };
        let Some(monster) = content.monster(mob.vnum()) else {
            return;
        };
        if gear.arrow.is_none()
            || !player.seen.contains(&vid)
            || !mob.can_be_hit()
            || share == 0
            || now < player.next_shot
        {
            return;
        }
        let there = mob.position(now);
        let cost = if self.learned_archery(conn) {
            0
        } else {
            self.config.shot_cost
        };
        let every = self.config.shot_every * 100 / u64::from(gear.attack_speed.max(1));
        let Some(player) = self.player_mut(conn) else {
            return;
        };
        player.next_shot = now.plus(every);
        player.attacks(now);
        if player.character.sp < cost {
            self.info(conn, "You do not have enough mana.");
            return;
        }
        player.character.sp -= cost;
        if cost > 0 {
            self.send_points(conn);
        }
        self.show_shot(conn, vid, there);
        let victim = hit_rating(monster.stats.dx, monster.level);
        let (attack, _) = self.player_attack(&character, &gear, victim);
        let whole = self.after_defence(against(&gear, monster, attack), monster_defence(monster));
        let whole = resisted(whole, monster.resists.bow);
        let damage = i64::from(whole).saturating_mul(share) / 100;
        let strike = Strike {
            damage: u32::try_from(damage.max(1)).unwrap_or(u32::MAX),
            flags: NORMAL_HIT,
            skill: None,
            blow: m2_content::Blow::default(),
            afar: true,
        };
        self.strike(now, conn, vid, strike);
        // Once it landed: the last arrow counts as the others do.
        self.use_arrow(conn);
    }

    /// Whether the player on `conn` shoots for nothing: it chose no skills
    /// yet, or its skills shoot arrows.
    fn learned_archery(&self, conn: ConnId) -> bool {
        let Some(c) = self.player(conn).map(|player| &player.character) else {
            return true;
        };
        c.skill_group == 0
            || group_skills(c.class, c.skill_group).any(|skill| {
                self.content
                    .skill(u32::from(skill))
                    .is_some_and(|data| data.has_flag(ARROWS))
            })
    }

    /// The players that see the one on `conn` are told what it shot at:
    /// Projectile, at monster `vid`, which is at `there`. The shooter's own
    /// client shows its shots by itself.
    pub(super) fn show_shot(&mut self, conn: ConnId, vid: u32, there: (i32, i32)) {
        let Some(shooter) = self.player(conn).map(|player| player.vid) else {
            return;
        };
        let shot = Projectile {
            shooter,
            target: vid,
            x: there.0,
            y: there.1,
        };
        for watcher in self.watchers_of(conn) {
            self.send(watcher, ServerMessage::Projectile(shot.clone()));
        }
    }

    /// Skill `data` at `level`, in use by the player on `conn`, hits the
    /// monsters within its `splash_range` of `middle` it hasn't hit yet,
    /// the nearest first, as many as its `max_hit` still lets it, each for
    /// its `splash_damage` of what its target takes. However soon after the
    /// player's last hit: that limit is for what clients tell.
    pub(super) fn hits_around(
        &mut self,
        now: Millis,
        conn: ConnId,
        (data, level): (&Skill, u8),
        middle: (i32, i32),
    ) {
        let Some(player) = self.player(conn) else {
            return;
        };
        let Some(cast) = &player.cast else {
            return;
        };
        let most = match data.max_hit {
            0 => MOST_AROUND,
            most => usize::from(most),
        };
        let reach = data.splash_range_cm();
        let mut near: Vec<(i64, u32)> = player
            .seen
            .iter()
            .filter(|vid| !cast.has_hit(**vid))
            .filter_map(|vid| {
                let mob = self.mobs.get(vid).filter(|mob| mob.can_be_hit())?;
                let at = mob.position(now);
                within(middle, at, reach).then(|| (apart(middle, at), *vid))
            })
            .collect();
        near.sort_unstable();
        near.truncate(most.saturating_sub(cast.count()));
        for (_, vid) in near {
            self.skill_lands(now, conn, vid, (data, level), data.splash_percent());
        }
    }

    /// The bursts of the skills in use that land by `now`, around where
    /// their users then are. One whose user died, left, rides, is stunned or
    /// keeps a shop of its own by then does nothing.
    pub(super) fn land_bursts(&mut self, now: Millis) {
        let content = Arc::clone(&self.content);
        while let Some(&(at, conn, skill)) = self.bursts.first() {
            if at > now {
                break;
            }
            self.bursts.pop_first();
            if self.stage(conn) != Some(Stage::Game)
                || self.riding(conn)
                || self.stunned(conn, now)
                || self.keeps_stall(conn)
            {
                continue;
            }
            let Some(player) = self.player(conn).filter(|player| player.alive()) else {
                continue;
            };
            let Some(level) = player.cast.as_ref().and_then(|cast| cast.burst(skill)) else {
                continue;
            };
            let here = player.position(now);
            if let Some(data) = content.skill(u32::from(skill)) {
                self.hits_around(now, conn, (data, level), here);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_arrow_loses_with_the_distance() {
        for (metres, farther, percent) in [
            (0, 0, 100),
            (5, 0, 100),
            (6, 0, 95),
            (15, 0, 50),
            (24, 0, 5),
            (25, 0, 0),
            (100, 0, 0),
            // One whose arrows carry 3 m farther.
            (8, 3, 100),
            (27, 3, 5),
            (28, 3, 0),
            // Items that take reach away take none.
            (5, -3, 100),
        ] {
            assert_eq!(reaches(metres * 100 + 99, farther), percent, "{metres} m");
        }
    }
}
