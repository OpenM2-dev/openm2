//! What some monsters do besides biting (`docs/specs/server/world.md`,
//! "What monsters can do"): as their health falls they rage, harden and
//! bite faster; they strike a deadly blow, call helpers to their side,
//! bring the fallen of their pack back, resist what they are hit with, and
//! take mana from who hits them.

use std::sync::Arc;

use m2_content::{Area, Monster, Resists, Skill, SkillKind};

use super::Server;
use super::items::{Gear, more_by};
use super::mobs::{Mob, below};
use crate::time::{ConnId, Millis};

/// How many times what a raging monster's bite does otherwise.
pub(super) const RAGE: i64 = 2;
/// How many times what a deadly bite does otherwise.
pub(super) const DEADLY: u32 = 4;
/// The attack speed of a monster that bites faster as its health falls.
pub(super) const HASTE: u8 = 250;
/// How far from it the helper of a monster comes, in world units (3 m).
const HELPER_RADIUS: i32 = 300;
/// One in how many of its bites a monster calls a helper before.
const HELPER_ONE_IN: u32 = 4;
/// The most helpers of a kind that stand by a pack.
const MOST_HELPERS: usize = 3;

/// `damage` less by what of it `percent` resists, more by one below 0; at
/// least 1 of it is left.
pub(super) fn resisted(damage: u32, percent: i8) -> u32 {
    more_by(damage, -i64::from(percent)).max(damage.min(1))
}

/// A chance of a magic shot's bite to land critically or to pierce: half of
/// one below 10 %, and 5 % and a quarter of what is above it otherwise.
pub(super) fn magic_chance(percent: u8) -> i64 {
    let percent = i64::from(percent);
    if percent < 10 {
        percent / 2
    } else {
        5 + (percent - 10) / 4
    }
}

/// What a hit of skill `data` loses to `resists`, in percent each: by its
/// kind, the weapon's for a melee one, then by each element it hits with.
pub(super) fn skill_resists(data: &Skill, gear: &Gear, resists: &Resists) -> [i8; 4] {
    let by_kind = match data.kind {
        SkillKind::Melee => gear.weapon_resist(resists),
        SkillKind::Range => resists.bow,
        SkillKind::Magic => resists.magic,
        SkillKind::Normal => 0,
    };
    let element = |flag: &str, percent: i8| if data.has_flag(flag) { percent } else { 0 };
    [
        by_kind,
        element("fire", resists.fire),
        element("elec", resists.lightning),
        element("wind", resists.wind),
    ]
}

impl Server {
    /// Monster `vid`, about to bite the player on `target`: it bites faster
    /// from now on when its health is low enough, and may call a helper.
    pub(super) fn before_a_bite(
        &mut self,
        vid: u32,
        target: ConnId,
        monster: &Monster,
        now: Millis,
    ) {
        if let Some(mob) = self.mobs.get_mut(&vid)
            && !mob.hastened
            && mob.weaker_than(monster.hastens)
        {
            mob.hastened = true;
            self.send_mob_update(vid);
        }
        if let Some(helper) = monster.helper {
            self.call_helper(vid, target, helper, now);
        }
    }

    /// Monster `vid` fights no more: it bites at its own speed again.
    pub(super) fn calms_down(&mut self, vid: u32) {
        if let Some(mob) = self.mobs.get_mut(&vid)
            && std::mem::take(&mut mob.hastened)
        {
            self.send_mob_update(vid);
        }
    }

    /// One time in [`HELPER_ONE_IN`], monster `vid` calls a monster `helper`
    /// within [`HELPER_RADIUS`] of it, which fights the player on `target`,
    /// unless [`MOST_HELPERS`] of them stand by its pack. Who a helper
    /// calls helps who called it: a pack's helpers are never more.
    fn call_helper(&mut self, vid: u32, target: ConnId, helper: u32, now: Millis) {
        if below(&mut self.world_rng, HELPER_ONE_IN) != 0 {
            return;
        }
        let content = Arc::clone(&self.content);
        let Some(monster) = content.monster(helper) else {
            return;
        };
        let standing = self
            .kin(vid)
            .iter()
            .filter_map(|kin| self.mobs.get(kin))
            .filter(|mob| mob.vnum() == helper && mob.alive())
            .count();
        let Some(here) = self.mobs.get(&vid).map(|mob| mob.position(now)) else {
            return;
        };
        if standing >= MOST_HELPERS {
            return;
        }
        let near = self.random_point(here, Area::Circle(HELPER_RADIUS));
        // Not behind a wall: beside it instead.
        let at = if self.passable(here, near).is_ok() {
            near
        } else {
            here
        };
        let caller = self.caller_of(vid).unwrap_or(vid);
        let rotation = self.facing(None);
        self.call(caller, target, at, now, |server, id| {
            vec![server.add_mob(monster, Some(id), at, rotation, true)]
        });
    }

    /// The monster that called monster `vid` to its side, if one did.
    fn caller_of(&self, vid: u32) -> Option<u32> {
        let id = self.mobs.get(&vid)?.group?;
        self.caller(id)
            .filter(|caller| self.mobs.get(caller).is_some_and(|mob| !mob.is_stone()))
    }

    /// The monsters of `vid`'s pack, in its order, then those they called
    /// to their side; the dead too.
    pub(super) fn kin(&self, vid: u32) -> Vec<u32> {
        let first = self.caller_of(vid).unwrap_or(vid);
        let Some(id) = self.mobs.get(&first).and_then(|mob| mob.group) else {
            return Vec::new();
        };
        let mut kin = self.members(id);
        let called: Vec<_> = kin
            .iter()
            .filter_map(|member| self.mobs.get(member))
            .filter(|mob| !mob.is_stone())
            .flat_map(|mob| mob.called.iter().copied())
            .collect();
        for id in called {
            kin.extend(self.members(id));
        }
        kin
    }

    /// Those of monster `vid`'s pack that stand and can bring it back, with
    /// their chance to.
    fn saviours(&self, vid: u32) -> Vec<i64> {
        self.kin(vid)
            .into_iter()
            .filter(|kin| *kin != vid)
            .filter_map(|kin| self.mobs.get(&kin))
            .filter(|mob| mob.alive())
            .filter_map(|mob| self.content.monster(mob.vnum()))
            .filter(|monster| monster.revives > 0)
            .map(|monster| i64::from(monster.revives))
            .collect()
    }

    /// Whether one of its pack brings monster `vid`, dying now, back: each
    /// has its chance, once in a monster's life.
    pub(super) fn is_brought_back(&mut self, vid: u32) -> bool {
        if self.mobs.get(&vid).is_none_or(|mob| mob.risen) {
            return false;
        }
        let saviours = self.saviours(vid);
        saviours.into_iter().any(|chance| self.chance(chance))
    }

    /// Monster `vid`, dead for [`crate::Config::rise_after`], stands up with
    /// all its health and looks for players, as an aggressive one does; the
    /// players that see it see it go and come. With nobody left to bring it
    /// back it lies as the dead do.
    pub(super) fn rise(&mut self, vid: u32, now: Millis) {
        let saved = !self.saviours(vid).is_empty();
        let Some(mob) = self.mobs.get_mut(&vid) else {
            return;
        };
        mob.rises = false;
        if !saved {
            let left = self.config.corpse_time;
            let left = left.saturating_sub(self.config.rise_after);
            self.hold_mob(vid, now.plus(left.max(1)));
            return;
        }
        mob.stands_up(now);
        for conn in mob.watchers.clone() {
            self.unlink_mob(conn, vid);
        }
        self.show_mob(vid, now);
        self.settle_down(vid, now);
    }

    /// Each hit on a monster that drains it costs the player on `conn`
    /// `mana`, down to nothing.
    pub(super) fn drain(&mut self, conn: ConnId, mana: u32) {
        if let Some(player) = self.player_mut(conn)
            && mana > 0
            && player.character.sp > 0
        {
            player.character.sp = player.character.sp.saturating_sub(mana);
            self.send_points(conn);
        }
    }
}

impl Mob {
    /// Whether its health is below `percent` of its maximum.
    pub(super) fn weaker_than(&self, percent: u8) -> bool {
        let (hp, max) = self.health();
        u64::from(hp) * 100 < u64::from(max) * u64::from(percent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resistances_take_less_and_weaknesses_more() {
        for (damage, percent, left) in [
            (200, 0, 200),
            (200, 15, 170),
            (200, -25, 250),
            (200, -100, 400),
            (3, 50, 1),
            (200, 100, 1),
            (0, 50, 0),
        ] {
            assert_eq!(resisted(damage, percent), left, "{damage} at {percent} %");
        }
    }

    #[test]
    fn magic_lands_critically_less_often() {
        for (percent, chance) in [(0, 0), (1, 0), (5, 2), (9, 4), (10, 5), (20, 7), (50, 15)] {
            assert_eq!(magic_chance(percent), chance, "{percent} %");
        }
    }
}
