//! What deaths give and cost (`docs/specs/server/world.md`, "Experience and
//! levels", "Dying"): a monster's experience and loot, shared by the players
//! who hurt it, and what a player's own death takes from its level.

use std::cmp::Reverse;

use m2_protocol::profile::openm2::{Flight, ServerMessage};

use super::grid::within;
use super::items::Held;
use super::mobs::below;
use super::parties::Claim;
use super::{Server, Stage};
use crate::time::{ConnId, Millis};

/// Flight's kind for the experience a kill gave.
const FLIGHT_EXPERIENCE: u8 = 0;
/// Who did the most damage gets one part in this many of a kill's
/// experience first; the rest is shared by damage.
const MOST_DAMAGE_PART: u64 = 5;
/// One kill gives a player at most one part in this many of what its level
/// needs.
const LEVEL_PART: u32 = 10;
/// Who did at least one part in this many of the damage gets some of the
/// loot.
const LOOT_PART: u64 = 10;

/// The players who hurt a monster, near enough to get something of it, with
/// the damage each did: the most first.
pub(super) type Killers = Vec<(ConnId, u64)>;

/// The percent of its experience a monster gives a player `difference`
/// levels below it (above it when negative): 5 more for each level the
/// monster is above, 180 from 15 on. One level below gives it all, each
/// further one 2 less down to 90 at six, then 10 less each; from 15 on, 1.
fn percent_by_level(difference: i64) -> u64 {
    let percent = match difference {
        15.. => 180,
        0..=14 => 100 + 5 * difference,
        -6..=-1 => 100 + 2 * (difference + 1),
        -14..=-7 => 90 + 10 * (difference + 6),
        _ => 1,
    };
    percent.unsigned_abs()
}

/// What a share of `experience` of a monster of `monster_level` is worth to
/// a player of `level`, rounded down.
fn worth(experience: u64, monster_level: u8, level: u8) -> u32 {
    let difference = i64::from(monster_level) - i64::from(level);
    let worth = experience.saturating_mul(percent_by_level(difference)) / 100;
    u32::try_from(worth).unwrap_or(u32::MAX)
}

/// `experience` shared by the damage each player did, the first the most:
/// it gets a fifth, and all of them their part of the rest, rounded down.
fn split(experience: u64, damage: &[u64]) -> Vec<u64> {
    let whole: u128 = damage.iter().copied().map(u128::from).sum();
    let first = experience / MOST_DAMAGE_PART;
    let rest = u128::from(experience - first);
    damage
        .iter()
        .enumerate()
        .map(|(place, done)| {
            let part = (rest * u128::from(*done)).checked_div(whole).unwrap_or(0);
            let part = u64::try_from(part).unwrap_or(u64::MAX);
            part.saturating_add(if place == 0 { first } else { 0 })
        })
        .collect()
}

/// Whose the loot is, in turn: who did a tenth of the damage or more, the
/// most first; the most always. `last` when nobody who hurt it is near.
pub(super) fn loot_owners(killers: &Killers, last: ConnId) -> Vec<ConnId> {
    let whole: u64 = killers.iter().map(|(_, damage)| damage).sum();
    let mut owners: Vec<ConnId> = killers
        .iter()
        .enumerate()
        .filter(|(place, (_, damage))| *place == 0 || damage.saturating_mul(LOOT_PART) >= whole)
        .map(|(_, (conn, _))| *conn)
        .collect();
    if owners.is_empty() {
        owners.push(last);
    }
    owners
}

/// The percent of what its level needs a death takes from a player of
/// `level`: 4 from level 10, 1 less every 18 levels, at least 1 (openm2).
fn death_percent(level: u8) -> u64 {
    4u64.saturating_sub(u64::from(level.saturating_sub(10)) / 18)
        .max(1)
}

impl Server {
    /// The players who hurt monster `vid` in this fight and are in game
    /// within [`crate::Config::kill_reach`] of it. Of equals, the one whose
    /// blow killed it (`last`) comes first.
    pub(super) fn killers(&self, vid: u32, last: ConnId, now: Millis) -> Killers {
        let Some(mob) = self.mobs.get(&vid) else {
            return Vec::new();
        };
        let here = mob.position(now);
        let mut killers: Killers = mob
            .hurt_by()
            .filter(|(conn, who, _)| {
                self.stage(*conn) == Some(Stage::Game)
                    && self.player(*conn).is_some_and(|player| {
                        player.character.id == *who
                            && within(here, player.position(now), self.config.kill_reach)
                    })
            })
            .map(|(conn, _, damage)| (conn, damage))
            .collect();
        killers.sort_by_key(|(conn, damage)| (Reverse(*damage), *conn != last, *conn));
        killers
    }

    /// The `experience` of monster `vid`, of `level`, dead at `at`, shared
    /// by `killers`: those of one party have a part together, shared again
    /// by its members near enough ([`Self::party_parts`]). Each part by its
    /// player's level, more by what the player wears, at most a tenth of
    /// what its level needs. It flies to each of them, for the players that
    /// see the monster, however much it was: none at all, a high level's
    /// 1 % rounded down, or at the highest level. What kills give back by
    /// what a player wears goes to the first of the killers.
    pub(super) fn share_experience(
        &mut self,
        vid: u32,
        level: u8,
        experience: u64,
        killers: &Killers,
        at: (i32, i32),
        now: Millis,
    ) {
        if let Some((most, _)) = killers.first() {
            self.kill_gives_back(*most);
        }
        let claims = self.claims(killers);
        let damage: Vec<u64> = claims.iter().map(|(_, damage)| *damage).collect();
        // Everyone's part before anyone gets it: a level gained changes no
        // other's.
        let parts: Vec<(ConnId, u64)> = claims
            .iter()
            .zip(split(experience, &damage))
            .flat_map(|((claim, _), part)| match claim {
                Claim::Player(conn) => vec![(*conn, part)],
                Claim::Party(id) => self.party_parts(*id, part, at, now),
            })
            .collect();
        for (conn, part) in parts {
            let own_level = self.player(conn).map_or(1, |p| p.character.level);
            let gained = self.more_experience(conn, worth(part, level, own_level));
            let most = self
                .experience_needed(own_level)
                .map_or(0, |needed| (needed / LEVEL_PART).max(1));
            self.gain_experience(conn, gained.min(most));
            self.experience_flies(vid, conn);
        }
    }

    /// The experience monster `vid` gave the player on `to` flies to it
    /// (Flight of kind 0), for the players that see the monster.
    fn experience_flies(&mut self, vid: u32, to: ConnId) {
        let Some(to) = self.player(to).map(|p| p.vid) else {
            return;
        };
        let watchers = self
            .mobs
            .get(&vid)
            .map(|mob| mob.watchers.clone())
            .unwrap_or_default();
        let flight = Flight {
            kind: FLIGHT_EXPERIENCE,
            from: vid,
            to,
        };
        for watcher in watchers {
            self.send(watcher, ServerMessage::Flight(flight.clone()));
        }
    }

    /// What getting up again costs the player on `conn`, from
    /// [`crate::Config::death_loss_from`]: nothing in town; where it fell,
    /// one time in [`crate::Config::death_loss_one_in`], [`death_percent`]
    /// of what its level needs, at most [`crate::Config::max_death_loss`]
    /// and at most what it has (a level is never lost). What it used
    /// against that ([`Self::use_guard`]) takes the loss once, and stays
    /// when there is nothing to lose. A line always says which.
    pub(super) fn pay_for_death(&mut self, now: Millis, conn: ConnId, town: bool) {
        let Some((level, has, guard)) = self
            .player(conn)
            .map(|p| (p.character.level, p.character.exp, p.character.guard))
        else {
            return;
        };
        let Some(needed) = self.experience_needed(level) else {
            return;
        };
        let most = self.config.max_death_loss;
        if level < self.config.death_loss_from || most == 0 {
            return;
        }
        if town {
            self.info(conn, "Back in town: your death cost no experience.");
            return;
        }
        let loss = u64::from(needed) * death_percent(level) / 100;
        let loss = u32::try_from(loss).unwrap_or(u32::MAX).min(most).min(has);
        if loss == 0 {
            self.info(conn, "You had no experience to lose.");
            return;
        }
        if below(&mut self.world_rng, self.config.death_loss_one_in) != 0 {
            self.info(conn, "You were lucky: your death cost no experience.");
            return;
        }
        if guard != 0 {
            if let Some(player) = self.player_mut(conn) {
                player.character.guard = 0;
            }
            self.send_item_boosts(now, conn);
            let name = self.item_name(guard);
            let line = format!("The {name} took your death's price: no experience lost.");
            self.info(conn, &line);
            return;
        }
        if let Some(player) = self.player_mut(conn) {
            player.character.exp = has - loss;
        }
        self.info(conn, &format!("Your death cost you {loss} experience."));
    }

    /// An item that keeps the experience a death would take, at bag `slot`:
    /// used up, it does so once, whenever that comes (it is saved with the
    /// character). One at a time.
    pub(super) fn use_guard(&mut self, now: Millis, conn: ConnId, slot: u16, held: Held) {
        let Some(player) = self.player_mut(conn) else {
            return;
        };
        if player.character.guard != 0 {
            self.info(conn, "Your next loss is covered already.");
            return;
        }
        player.character.guard = held.vnum;
        self.use_one(conn, slot, held);
        self.send_item_boosts(now, conn);
        let name = self.item_name(held.vnum);
        let line = format!("The {name} will take the price of one death.");
        self.info(conn, &line);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kills_give_more_above_and_less_below() {
        assert_eq!(worth(100, 5, 5), 100);
        assert_eq!(worth(100, 7, 5), 110);
        assert_eq!(worth(100, 19, 5), 170);
        assert_eq!(worth(100, 20, 5), 180);
        assert_eq!(worth(100, 40, 5), 180);
        // One level below gives it all, six 90 %, fourteen 10 %.
        assert_eq!(worth(100, 4, 5), 100);
        assert_eq!(worth(100, 14, 20), 90);
        assert_eq!(worth(100, 13, 20), 80);
        assert_eq!(worth(100, 6, 20), 10);
        assert_eq!(worth(100, 5, 20), 1);
        assert_eq!(worth(100, 1, 90), 1);
        assert_eq!(worth(10, 1, 90), 0);
        assert_eq!(worth(u64::MAX, 99, 1), u32::MAX);
    }

    #[test]
    fn the_most_damage_gets_a_fifth_and_its_part() {
        // One player gets it all.
        assert_eq!(split(1_000, &[40]), [1_000]);
        // 200 first, then 800 by damage.
        assert_eq!(split(1_000, &[75, 25]), [800, 200]);
        assert_eq!(split(1_000, &[50, 50]), [600, 400]);
        assert_eq!(split(7, &[1, 1, 1]), [3, 2, 2]);
        assert_eq!(split(0, &[3, 2]), [0, 0]);
        assert_eq!(split(100, &[0, 0]), [20, 0]);
        assert_eq!(split(1_000, &[]), Vec::<u64>::new());
        let most = split(u64::MAX, &[u64::MAX, u64::MAX]);
        assert!(most[0] > most[1]);
    }

    #[test]
    fn loot_goes_to_a_tenth_of_the_damage_or_more() {
        let conn = ConnId;
        let last = conn(9);
        assert_eq!(loot_owners(&vec![], last), [last]);
        let killers = vec![(conn(1), 80), (conn(2), 11), (conn(3), 9)];
        assert_eq!(loot_owners(&killers, last), [conn(1), conn(2)]);
        // The most gets it even below a tenth.
        let crowd: Killers = (0..20).map(|n| (conn(n), 5)).collect();
        assert_eq!(loot_owners(&crowd, last), [conn(0)]);
    }

    #[test]
    fn a_death_takes_less_of_a_higher_level() {
        let at = |level| death_percent(level);
        assert_eq!(
            [at(10), at(27), at(28), at(46), at(64), at(99)],
            [4, 4, 3, 2, 1, 1]
        );
    }
}
