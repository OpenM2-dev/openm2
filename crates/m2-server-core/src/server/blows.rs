//! What hits do besides their damage (`docs/specs/server/world.md`, "Hits
//! that push and throw down"): they push monsters away and throw them down,
//! and monsters' heavy attacks, and other players' in a duel, throw players
//! down. The client's motions say
//! how far and how long, through the content; the server decides, and tells
//! everyone who sees it.

use std::sync::Arc;

use m2_content::{Blow, Falls, Monster, MonsterAttack, Skill};
use m2_protocol::profile::openm2::{EntityPushed, ServerMessage};

use super::grid::within;
use super::mobs::{below, reach_to_bite};
use super::skills::{GRAND_MASTER, level_of};
use super::walk::{Walk, degrees, length, remaining};
use super::{Server, Stage};
use crate::time::{ConnId, Millis};

/// The item kind of weapons.
const WEAPON: u8 = 1;
/// The flag of a skill that keeps who uses it on its feet, from grand
/// master on.
const KEEPS_FEET: &str = "keeps_feet";

/// Someone thrown down: it lies, then gets up. What it does as it gets up
/// cuts that short, but nothing throws it down again before its time.
#[derive(Debug, Clone, Copy)]
pub(super) struct Fall {
    /// The hit came from behind.
    behind: bool,
    /// When it may get up.
    pub until: Millis,
    /// When it stands, if it does nothing before.
    stands: Millis,
}

impl Fall {
    fn new(falls: Falls, behind: bool, now: Millis) -> Self {
        let (lies, rises) = falls.times(behind);
        let until = now.plus(lies);
        Self {
            behind,
            until,
            stands: until.plus(rises),
        }
    }

    /// The fall of one that slides for `slide` milliseconds from `now`: it
    /// lies at least as long.
    fn sliding(mut self, slide: u32, now: Millis) -> Self {
        let longer = now.plus(slide.into()).since(self.until);
        self.until = self.until.plus(longer);
        self.stands = self.stands.plus(longer);
        self
    }

    /// It gets up at `now`: a player that walks off.
    pub fn ends(&mut self, now: Millis) {
        self.until = self.until.min(now);
    }

    /// Whether it still lies at `now`.
    pub fn lies(&self, now: Millis) -> bool {
        now < self.until
    }

    /// Whether it still lies or gets up at `now`: nothing throws it down
    /// again before it stands.
    fn down(&self, now: Millis) -> bool {
        now < self.stands
    }
}

/// A player's last swing: which step of its combo, and when.
#[derive(Debug, Clone)]
pub(super) struct Swing {
    /// From 1; 0 for a step that came out of turn, which does nothing.
    step: u8,
    at: Millis,
    /// Who it did something to: each once.
    struck: Vec<u32>,
}

/// How long after a step of a combo the next one follows it.
const CHAIN: u64 = 3_000;
/// How soon after a swing the next one is too soon to be one: the client's
/// quickest combos leave 400 ms.
const QUICKEST: u64 = 250;
/// How long after it began a swing's hits do what it does: no swing of the
/// client's takes longer.
const SWINGS: u64 = 2_000;
/// The most one swing does something to.
const MOST_STRUCK: usize = 32;

impl Swing {
    /// The swing of combo step `step` at `now` after `last`: a combo goes
    /// step by step from the first, and no quicker than anyone swings,
    /// whatever the client says.
    pub fn after(last: Option<&Self>, step: u8, now: Millis) -> Self {
        let follows = last.is_none_or(|last| {
            let since = now.since(last.at);
            let next = last.step.checked_add(1) == Some(step) && since < CHAIN;
            since >= QUICKEST && (step <= 1 || next)
        }) && (step <= 1 || last.is_some());
        Self {
            step: if follows { step } else { 0 },
            at: now,
            struck: Vec::new(),
        }
    }

    /// The step whose blow lands on `vid` at `now`: once on each,
    /// while the swing lasts.
    fn strikes(&mut self, vid: u32, now: Millis) -> Option<u8> {
        let lands = now.since(self.at) < SWINGS
            && self.struck.len() < MOST_STRUCK
            && !self.struck.contains(&vid);
        lands.then(|| {
            self.struck.push(vid);
            self.step
        })
    }
}

/// True if who faces `struck` degrees is hit from behind by who faces
/// `striker` degrees: both face the same way, more or less.
fn from_behind(striker: u16, struck: u16) -> bool {
    let apart = (i32::from(striker) - i32::from(struck)).rem_euclid(360);
    !(91..270).contains(&apart)
}

/// EntityPushed: `vid` slides to `to` in `slide` milliseconds, and lies as
/// `fall` says.
fn pushed(vid: u32, to: (i32, i32), slide: u32, fall: Option<Fall>, now: Millis) -> ServerMessage {
    let lies = |fall: Fall| u32::try_from(fall.until.since(now)).unwrap_or(u32::MAX);
    ServerMessage::EntityPushed(EntityPushed {
        vid,
        x: to.0,
        y: to.1,
        slide,
        fall: fall.map_or(0, |fall| if fall.behind { 2 } else { 1 }),
        lies: fall.map_or(0, lies),
    })
}

impl Server {
    /// What the swing the player on `conn` last began does to `vid`, by its
    /// race, its weapon and the combo's step.
    pub(super) fn swing_blow(&mut self, conn: ConnId, vid: u32, now: Millis) -> Blow {
        let step = self
            .player_mut(conn)
            .and_then(|player| player.swing.as_mut()?.strikes(vid, now));
        let blow = || {
            let step = step?;
            let player = self.player(conn)?;
            let held = player.bag.worn(m2_content::wear::WEAPON)?;
            let item = self.content.item(held.vnum)?;
            let race = self.content.race(player.character.class)?;
            (item.kind == WEAPON)
                .then(|| race.swing(item.subtype, player.mount.riding, step))
                .flatten()
        };
        blow().unwrap_or_default()
    }

    /// What the `hit`th hit (from 0) of skill `data` on someone does: its
    /// motion's, else, for one with `crush`, a push of
    /// [`crate::Config::crush_reach`] that throws down (`crush_long` twice
    /// as far).
    pub(super) fn skill_blow(&self, data: &Skill, hit: u8) -> Blow {
        let blow = data
            .blows
            .get(usize::from(hit))
            .or(data.blows.last())
            .copied()
            .unwrap_or_default();
        let far = data.has_flag("crush_long");
        if blow.push > 0.0 || !(far || data.has_flag("crush")) {
            return blow;
        }
        let reach = f64::from(self.config.crush_reach) / 100.0;
        Blow {
            push: if far { 2.0 * reach } else { reach },
            throws: true,
        }
    }

    /// Whether a hit's push still slides the player on `conn`.
    pub(super) fn slides(&self, conn: ConnId, now: Millis) -> bool {
        self.player(conn)
            .is_some_and(|player| remaining(player.walk.filter(|walk| walk.glide), now) > 0)
    }

    /// Whether the player on `conn` lies on the ground.
    pub(super) fn lies(&self, conn: ConnId, now: Millis) -> bool {
        self.player(conn)
            .and_then(|player| player.fall)
            .is_some_and(|fall| fall.lies(now))
    }

    /// `blow` of the player on `conn` lands on monster `vid`: it slides
    /// away from the player, or half or a quarter as far when a wall is in
    /// the way, still facing the same way, and falls if the blow throws.
    /// - One that never moves, or is `firm`, stays as it is.
    /// - Only one player at a time pushes a monster: the first to hit it
    ///   from within [`crate::Config::push_from`], until it hasn't for
    ///   [`crate::Config::push_held`]. What hits from `afar` pushes whoever
    ///   pushes it now.
    /// - One that lies or gets up isn't thrown down again.
    pub(super) fn blow_lands(
        &mut self,
        now: Millis,
        conn: ConnId,
        vid: u32,
        blow: Blow,
        afar: bool,
    ) {
        let content = Arc::clone(&self.content);
        let Some((from, faces)) = self.player(conn).map(|p| (p.position(now), p.angle)) else {
            return;
        };
        let (push_from, held, slide) = (
            self.config.push_from,
            self.config.push_held,
            self.config.push_time,
        );
        let Some(mob) = self.mobs.get_mut(&vid) else {
            return;
        };
        let Some(monster) = content.monster(mob.vnum()) else {
            return;
        };
        if !mob.moves() || monster.firm {
            return;
        }
        let here = mob.position(now);
        let pusher = mob
            .pusher
            .filter(|(_, at)| now.since(*at) < held)
            .map(|(who, _)| who);
        let pushes = pusher.map_or(within(from, here, push_from), |who| who == conn);
        if pushes {
            mob.pusher = Some((conn, now));
        }
        let pushes = pushes || afar;
        let fall = monster
            .falls
            .filter(|_| blow.throws && !mob.fall.is_some_and(|fall| fall.down(now)))
            .map(|falls| Fall::new(falls, from_behind(faces, degrees(mob.rotation)), now));
        let to = pushes
            .then(|| self.pushed_to(from, here, blow.push_cm()))
            .flatten();
        if to.is_none() && fall.is_none() {
            return;
        }
        let Some(mob) = self.mobs.get_mut(&vid) else {
            return;
        };
        let before = mob.at;
        mob.at = to.unwrap_or(here);
        mob.walk = to.map(|_| Walk {
            from: here,
            started: now,
            duration: slide,
            glide: true,
        });
        mob.fall = fall.or(mob.fall);
        let at = mob.at;
        self.grid.move_mob(vid, before, at);
        if fall.is_some() {
            self.hold_down(vid, now);
        }
        let slide = if to.is_some() { slide } else { 0 };
        self.mob_moved(vid, now, &pushed(vid, at, slide, fall, now));
    }

    /// Monster `vid`, which lies or is stunned, does nothing until both
    /// end.
    pub(super) fn hold_down(&mut self, vid: u32, now: Millis) {
        if let Some(until) = self.mobs.get(&vid).and_then(|mob| mob.held(now)) {
            self.hold_mob(vid, until);
        }
    }

    /// Whether monster `vid` slides or lies at `now`.
    pub(super) fn is_down(&self, vid: u32, now: Millis) -> bool {
        self.mobs.get(&vid).is_some_and(|mob| {
            let slides = remaining(mob.walk.filter(|walk| walk.glide), now) > 0;
            slides || mob.fall.is_some_and(|fall| fall.lies(now))
        })
    }

    /// Where a push of `reach` away from `from` takes who is at `here`: as
    /// far as nothing is in the way, half or a quarter of it otherwise.
    fn pushed_to(&self, from: (i32, i32), here: (i32, i32), reach: i32) -> Option<(i32, i32)> {
        let (dx, dy) = (
            i64::from(here.0) - i64::from(from.0),
            i64::from(here.1) - i64::from(from.1),
        );
        let away = length(dx, dy);
        if away < 1.0 || reach <= 0 {
            return None;
        }
        [reach, reach / 2, reach / 4].into_iter().find_map(|reach| {
            let step = f64::from(reach) / away;
            let to = (
                here.0.saturating_add((dx as f64 * step) as i32),
                here.1.saturating_add((dy as f64 * step) as i32),
            );
            (to != here && self.passable(here, to).is_ok()).then_some(to)
        })
    }

    /// What a player that comes to see monster `vid` is told besides its
    /// spawn when it slides or lies: the rest of it.
    pub(super) fn mob_down(&self, vid: u32, now: Millis) -> Option<ServerMessage> {
        let mob = self.mobs.get(&vid)?;
        let slide = mob.walk.filter(|walk| walk.glide);
        let slide = remaining(slide, now);
        let fall = mob.fall.filter(|fall| fall.lies(now));
        (slide > 0 || fall.is_some()).then(|| pushed(vid, mob.at, slide, fall, now))
    }

    /// What is left of the push and the fall of the player on `of`, if it
    /// slides or lies, to the player on `to`, who comes to see it.
    pub(super) fn show_fall(&mut self, of: ConnId, to: ConnId, now: Millis) {
        let message = self.player(of).and_then(|player| {
            let slide = remaining(player.walk.filter(|walk| walk.glide), now);
            let fall = player.fall.filter(|fall| fall.lies(now));
            (slide > 0 || fall.is_some()).then(|| pushed(player.vid, player.at(), slide, fall, now))
        });
        if let Some(message) = message {
            self.send(to, message);
        }
    }

    /// One of `monster`'s attacks, as likely as its weight (all alike when
    /// the weights are 0), and its number from 1; `None` when the content
    /// tells none apart.
    pub(super) fn pick_attack(&mut self, monster: &Monster) -> Option<(u8, MonsterAttack)> {
        let attacks = &monster.attacks;
        let total = attacks
            .iter()
            .fold(0u32, |sum, attack| sum.saturating_add(attack.weight));
        let even = total == 0;
        let count = u32::try_from(attacks.len())
            .ok()
            .filter(|count| *count > 0)?;
        let mut left = below(&mut self.world_rng, if even { count } else { total });
        for (number, attack) in (1u8..).zip(attacks) {
            let weight = if even { 1 } else { attack.weight };
            if left < weight {
                return Some((number, *attack));
            }
            left -= weight;
        }
        None
    }

    /// The heavy attacks of monsters that land by `now` do.
    pub(super) fn land_blows(&mut self, now: Millis) {
        while let Some(&(at, vid, conn)) = self.landing.first() {
            if at > now {
                break;
            }
            self.landing.pop_first();
            self.throw_player(vid, conn, now);
        }
    }

    /// Monster `vid`'s heavy attack lands on the player on `conn`, if the
    /// monster still fights it and it is still in reach: it stops where it
    /// is and falls ([`Self::throw_down`]).
    fn throw_player(&mut self, vid: u32, conn: ConnId, now: Millis) {
        let content = Arc::clone(&self.content);
        let Some(mob) = self.mobs.get(&vid) else {
            return;
        };
        let Some(monster) = content.monster(mob.vnum()) else {
            return;
        };
        let (at, faces) = (mob.position(now), degrees(mob.rotation));
        if !mob.fights(conn) || mob.held(now).is_some() || self.stage(conn) != Some(Stage::Game) {
            return;
        }
        let Some(here) = self.player(conn).map(|player| player.position(now)) else {
            return;
        };
        if !within(at, here, reach_to_bite(monster)) || self.passable(here, at).is_err() {
            return;
        }
        self.throw_down(now, conn, at, faces, 0);
    }

    /// Whether who hits from `from` pushes who is at `here`: near enough
    /// ([`crate::Config::push_from`]).
    pub(super) fn near_to_push(&self, from: (i32, i32), here: (i32, i32)) -> bool {
        within(from, here, self.config.push_from)
    }

    /// The player on `conn` is thrown down by a hit from `from`, by who
    /// faces `faces` degrees: it stops and falls where it is, or slides
    /// there `push` centimetres away, as far as nothing is in the way. A
    /// rider, one using an attack skill, one whose skill keeps it on its
    /// feet (a grand master's) and one that lies or gets up do not fall.
    pub(super) fn throw_down(
        &mut self,
        now: Millis,
        conn: ConnId,
        from: (i32, i32),
        faces: u16,
        push: i32,
    ) {
        let Some(player) = self.player(conn) else {
            return;
        };
        let steady = player.buffs.iter().any(|buff| {
            level_of(&player.character, buff.skill) >= GRAND_MASTER
                && self
                    .content
                    .skill(u32::from(buff.skill))
                    .is_some_and(|skill| skill.has_flag(KEEPS_FEET))
        });
        let Some(falls) = self
            .content
            .race(player.character.class)
            .and_then(|race| race.falls)
        else {
            return;
        };
        if !player.alive()
            || player.mount.riding
            || self.keeps_stall(conn)
            || player.cast.as_ref().is_some_and(|cast| cast.runs(now))
            || player.fall.is_some_and(|fall| fall.down(now))
            || steady
        {
            return;
        }
        let here = player.position(now);
        let to = self.pushed_to(from, here, push);
        let slide = to.map_or(0, |_| self.config.push_time);
        self.stop_fishing(conn);
        let Some(player) = self.player_mut(conn) else {
            return;
        };
        let fall = Fall::new(falls, from_behind(faces, player.angle), now).sliding(slide, now);
        let there = to.unwrap_or(here);
        player.stop_walking(now);
        player.character.x = there.0;
        player.character.y = there.1;
        player.walk = to.map(|_| Walk {
            from: here,
            started: now,
            duration: slide,
            glide: true,
        });
        player.moved_at = now;
        player.swing = None;
        player.fall = Some(fall);
        let message = pushed(player.vid, there, slide, Some(fall), now);
        self.send(conn, message.clone());
        for watcher in self.watchers_of(conn) {
            self.send(watcher, message.clone());
        }
        self.look_from(conn, here, now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_faces_the_striker_is_hit_from_the_front() {
        for (striker, struck, behind) in [
            (0, 180, false),
            (180, 0, false),
            (350, 170, false),
            (10, 110, false),
            (0, 0, true),
            (350, 10, true),
            (90, 0, true),
            (0, 90, true),
        ] {
            assert_eq!(from_behind(striker, struck), behind, "{striker} {struck}");
        }
    }

    #[test]
    fn a_combo_goes_step_by_step() {
        let mut swing = None;
        for (step, at, does) in [
            // From the first on, each soon after the last.
            (1, 0, 1),
            (2, 700, 2),
            (3, 1_400, 3),
            (4, 2_100, 4),
            // Again and again its last: nothing.
            (4, 2_800, 0),
            (4, 3_500, 0),
            (1, 4_000, 1),
            // Too late to follow.
            (2, 7_000, 0),
            // Quicker than anyone swings, and what follows it.
            (1, 8_000, 1),
            (2, 8_100, 0),
            (3, 8_800, 0),
            (1, 8_900, 0),
            (1, 9_150, 1),
        ] {
            let next = Swing::after(swing.as_ref(), step, Millis(at));
            assert_eq!(next.step, does, "step {step} at {at}");
            swing = Some(next);
        }
    }

    #[test]
    fn a_swing_does_something_to_each_monster_once() {
        let mut swing = Swing::after(None, 1, Millis(1_000));
        assert_eq!(swing.strikes(7, Millis(1_300)), Some(1));
        assert_eq!(swing.strikes(8, Millis(1_300)), Some(1));
        assert_eq!(swing.strikes(7, Millis(1_500)), None);
        // Long over.
        assert_eq!(swing.strikes(9, Millis(3_000)), None);
    }
}
