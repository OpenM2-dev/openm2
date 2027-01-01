//! Emotes, alone and between two players, and the requests a player
//! refuses (`docs/specs/server/emotes.md`).

use m2_protocol::profile::openm2::{
    AnswerEmote, Emote, EmoteAsked, EmoteNotice, EntityEmote, EntityMove, ServerMessage,
};

use super::grid::within;
use super::walk::{DIRECTIONS, Walk, degrees, direction, length, remaining, walk_duration};
use super::world::WALK;
use super::{Event, Server, Stage};
use crate::time::{ConnId, Millis};

/// The emotes a player does alone, and those two do together, as the
/// client's files number them.
const ALONE: std::ops::RangeInclusive<u8> = 1..=18;
const TOGETHER: std::ops::RangeInclusive<u8> = 51..=53;

/// How far from the other the one that asked stands for an emote together,
/// in world units.
const BESIDE: f64 = 100.0;
/// Nearer than this, the way from one player to the other says nothing.
const SAME_PLACE: f64 = 10.0;

/// The requests a player refuses, a bit each (SetRefusals).
pub(super) mod refusals {
    /// To trade.
    pub const TRADES: u8 = 1;
    /// To come into a party.
    pub const INVITATIONS: u8 = 2;
    /// To join its party.
    pub const JOINING: u8 = 4;
    /// To be friends.
    pub const FRIENDS: u8 = 8;
    /// Whispers.
    pub const WHISPERS: u8 = 16;
    /// Emotes together.
    pub const EMOTES: u8 = 32;
    /// To come into a guild.
    pub const GUILDS: u8 = 64;
}

/// EmoteNotice's notices (`emotes.md`).
mod notice {
    /// Our request went out.
    pub const SENT: u8 = 1;
    /// Nobody we see is that player.
    pub const NOT_FOUND: u8 = 2;
    /// They are too far away.
    pub const TOO_FAR: u8 = 3;
    /// They can't now.
    pub const BUSY: u8 = 4;
    /// Too many requests: ours in a short time, or waiting for them.
    pub const TOO_MANY: u8 = 5;
    /// They declined.
    pub const DECLINED: u8 = 6;
    /// Our request ended unanswered.
    pub const UNANSWERED: u8 = 7;
    /// Their request to us ended, or there was none to answer.
    pub const ENDED: u8 = 8;
    /// They take no such requests.
    pub const REFUSED: u8 = 9;
    /// We ride.
    pub const RIDING: u8 = 10;
    /// Something is in the way.
    pub const BLOCKED: u8 = 11;
}

/// A request to do an emote together waiting for its answer, under (the
/// asked character, the asker) in [`Server::emote_asks`]. Both are in the
/// game while it waits.
#[derive(Debug, Clone, Copy)]
pub(super) struct EmoteAsk {
    asked: ConnId,
    asker: ConnId,
    emote: u8,
    /// When it ends unanswered.
    expires: Millis,
}

/// Whether there is an emote of that number, for a quickslot.
pub(super) fn is_emote(number: u8) -> bool {
    ALONE.contains(&number) || TOGETHER.contains(&number)
}

impl Server {
    /// SetRefusals: the requests the player on `conn` refuses from now on,
    /// until it leaves the game. What waits for its answer already waits on.
    pub(super) fn set_refusals(&mut self, now: Millis, conn: ConnId, refusals: u8) {
        if self.stage(conn) != Some(Stage::Game) {
            self.close(now, conn, "refusals outside the game");
            return;
        }
        if let Some(player) = self.player_mut(conn) {
            player.refusals = refusals;
        }
    }

    /// Whether the player on `conn` refuses `what` ([`refusals`]).
    pub(super) fn refuses(&self, conn: ConnId, what: u8) -> bool {
        self.player(conn)
            .is_some_and(|player| player.refusals & what != 0)
    }

    /// The number and the name of the character on `conn`, in the game.
    fn emoter(&self, conn: ConnId) -> Option<(u32, String)> {
        if self.stage(conn) != Some(Stage::Game) {
            return None;
        }
        let character = &self.player(conn)?.character;
        Some((character.id, character.name.clone()))
    }

    /// Whether the player on `conn` can do an emote: alive, on its feet and
    /// not on a mount, using no attack skill and keeping no stall.
    fn may_emote(&self, conn: ConnId, now: Millis) -> bool {
        let up = !self.riding(conn) && !self.lies(conn, now) && !self.stunned(conn, now);
        up && !self.keeps_stall(conn)
            && self.player(conn).is_some_and(|player| {
                player.alive() && !player.cast.as_ref().is_some_and(|cast| cast.runs(now))
            })
    }

    /// Emote: one for a player alone is shown at once, one for two is asked
    /// of the other. One that is none is ignored, and so is any the player
    /// can't do now, but on a mount: then it hears why not.
    pub(super) fn emote(&mut self, now: Millis, conn: ConnId, emote: Emote) {
        if self.stage(conn) != Some(Stage::Game) {
            self.close(now, conn, "an emote outside the game");
            return;
        }
        let known = if emote.vid == 0 { ALONE } else { TOGETHER };
        if known.contains(&emote.emote) && self.riding(conn) {
            self.emote_notice(conn, "", notice::RIDING);
        } else if !known.contains(&emote.emote) || !self.may_emote(conn, now) {
            self.event(Event::Ignored {
                conn,
                message: "Emote",
            });
        } else if emote.vid == 0 {
            self.emote_alone(now, conn, emote.emote);
        } else {
            self.ask_for_emote(now, conn, emote);
        }
    }

    /// An emote alone, where the player stands: to it and the players that
    /// see it. One sooner than [`crate::Config::emote_wait`] after the last
    /// is ignored.
    fn emote_alone(&mut self, now: Millis, conn: ConnId, emote: u8) {
        let wait = self.config.emote_wait;
        let soon = self
            .player(conn)
            .and_then(|player| player.emoted)
            .is_some_and(|at| now.since(at) < wait);
        if soon {
            self.event(Event::Ignored {
                conn,
                message: "Emote",
            });
            return;
        }
        self.stand_for_emote(now, conn);
        let Some(player) = self.player_mut(conn) else {
            return;
        };
        player.emoted = Some(now);
        let (x, y) = player.at();
        let message = ServerMessage::EntityEmote(EntityEmote {
            vid: player.vid,
            emote,
            other: 0,
            x,
            y,
            walk: 0,
        });
        self.send(conn, message.clone());
        for watcher in self.watchers_of(conn) {
            self.send(watcher, message.clone());
        }
    }

    /// The player on `conn` stops what an emote is not done with: walking
    /// and fishing.
    fn stand_for_emote(&mut self, now: Millis, conn: ConnId) {
        self.stop_fishing(conn);
        let walks = self
            .player(conn)
            .is_some_and(|player| remaining(player.walk, now) > 0);
        if walks {
            self.stand_still(now, conn);
        }
        if let Some(player) = self.player_mut(conn) {
            player.swing = None;
        }
    }

    /// Whether two players are near enough for an emote together
    /// ([`crate::Config::emote_reach`]).
    fn near_for_emote(&self, now: Millis, [a, b]: [ConnId; 2]) -> bool {
        let at = |conn| self.player(conn).map(|player| player.position(now));
        at(a)
            .zip(at(b))
            .is_some_and(|(a, b)| within(a, b, self.config.emote_reach))
    }

    /// An emote for two: a player we see, near enough and able to, is asked.
    /// One that waits for our answer about the same emote is accepted by it;
    /// one asked already is not asked twice, but for another emote, which
    /// takes the first one's place.
    fn ask_for_emote(&mut self, now: Millis, conn: ConnId, emote: Emote) {
        let other = self
            .player_seen(conn, emote.vid)
            .and_then(|other| Some((other, self.emoter(other)?)));
        let me = self.emoter(conn);
        if let (Some((_, (them, name))), Some((me, _))) = (&other, &me)
            && let Some(ask) = self.emote_asks.get(&(*them, *me))
            && ask.emote == emote.emote
        {
            let name = name.clone();
            self.emote_notice(conn, &name, notice::SENT);
            return;
        }
        let (burst, window) = (self.config.emote_ask_burst, self.config.emote_ask_window);
        let Some(state) = self.conns.get_mut(&conn) else {
            return;
        };
        state.emote_asked_at.retain(|at| now.since(*at) < window);
        if state.emote_asked_at.len() >= burst {
            self.emote_notice(conn, "", notice::TOO_MANY);
            return;
        }
        state.emote_asked_at.push(now);
        let (Some((other, (them, name))), Some((me, my_name))) = (other, me) else {
            self.emote_notice(conn, "", notice::NOT_FOUND);
            return;
        };
        let refusal = if !self.may_emote(other, now) {
            Some(notice::BUSY)
        } else if !self.near_for_emote(now, [conn, other]) {
            Some(notice::TOO_FAR)
        } else {
            None
        };
        if let Some(refusal) = refusal {
            self.emote_notice(conn, &name, refusal);
            return;
        }
        let theirs = self.emote_asks.get(&(me, them));
        if theirs.is_some_and(|ask| ask.emote == emote.emote) {
            // They asked us first for the same: asking them back accepts.
            self.emote_asks.remove(&(me, them));
            if let Err(why) = self.emote_together(now, other, conn, emote.emote) {
                self.emote_notice(conn, &name, why);
                self.emote_notice(other, &my_name, why);
            }
            return;
        }
        if self.refuses(other, refusals::EMOTES) {
            self.emote_notice(conn, &name, notice::REFUSED);
            return;
        }
        let waiting = self
            .emote_asks
            .keys()
            .filter(|(asked, asker)| *asked == them && *asker != me);
        if waiting.count() >= self.config.max_emote_asks {
            self.emote_notice(conn, &name, notice::TOO_MANY);
            return;
        }
        let ask = EmoteAsk {
            asked: other,
            asker: conn,
            emote: emote.emote,
            expires: now.plus(self.config.emote_ask_time),
        };
        self.emote_asks.insert((them, me), ask);
        let asked = EmoteAsked {
            name: my_name,
            emote: emote.emote,
        };
        self.send(other, ServerMessage::EmoteAsked(asked));
        self.emote_notice(conn, &name, notice::SENT);
    }

    /// AnswerEmote: the player that asked us for that very emote must be
    /// waiting for it, else we get `ENDED` (our question is out of date),
    /// or nothing when it asks for another by now: that question is on its
    /// way to us, and `ENDED` would take it away.
    /// Declining tells it; accepting is checked again from scratch.
    pub(super) fn answer_emote(&mut self, now: Millis, conn: ConnId, answer: AnswerEmote) {
        if self.stage(conn) != Some(Stage::Game) {
            self.close(now, conn, "an answer to an emote outside the game");
            return;
        }
        let Some((me, my_name)) = self.emoter(conn) else {
            return;
        };
        let asker = self
            .in_game(&answer.name)
            .and_then(|other| Some((other, self.emoter(other)?)))
            .and_then(|(other, (them, name))| {
                let ask = self.emote_asks.get(&(me, them))?;
                Some((other, them, name, ask.emote))
            });
        let Some((asker, them, name, emote)) = asker else {
            self.emote_notice(conn, &answer.name, notice::ENDED);
            return;
        };
        if emote != answer.emote {
            return;
        }
        self.emote_asks.remove(&(me, them));
        if !answer.accept {
            self.emote_notice(asker, &my_name, notice::DECLINED);
            return;
        }
        let refusal = if self.riding(conn) {
            Some([notice::RIDING, notice::BUSY])
        } else if self.riding(asker) {
            Some([notice::BUSY, notice::RIDING])
        } else if !self.may_emote(conn, now) || !self.may_emote(asker, now) {
            Some([notice::BUSY, notice::BUSY])
        } else if self.player_seen(conn, self.vid_of(asker)).is_none()
            || !self.near_for_emote(now, [conn, asker])
        {
            Some([notice::TOO_FAR, notice::TOO_FAR])
        } else {
            self.emote_together(now, asker, conn, answer.emote)
                .err()
                .map(|why| [why, why])
        };
        if let Some([ours, theirs]) = refusal {
            self.emote_notice(conn, &name, ours);
            self.emote_notice(asker, &my_name, theirs);
        }
    }

    fn vid_of(&self, conn: ConnId) -> u32 {
        self.player(conn).map_or(0, |player| player.vid)
    }

    /// The players on `asker` and `other` do `emote`: both stand, the one
    /// that asked walks up to a metre from the other on the way it comes
    /// from, and both face each other. To both and the players that see
    /// both; who sees only the one that walks sees it walk. The notice why
    /// not when a wall is in the way: then neither has moved.
    fn emote_together(
        &mut self,
        now: Millis,
        asker: ConnId,
        other: ConnId,
        emote: u8,
    ) -> Result<(), u8> {
        let at = |conn| {
            self.player(conn)
                .map(|player| (player.position(now), player.angle))
        };
        let (Some((from, faces)), Some((there, _))) = (at(asker), at(other)) else {
            return Err(notice::NOT_FOUND);
        };
        let to = beside(there, from, faces);
        if self.passable(from, to).is_err() || self.passable(to, there).is_err() {
            return Err(notice::BLOCKED);
        }
        for conn in [asker, other] {
            self.stand_for_emote(now, conn);
        }
        let pace = (self.run_speed(asker), self.gear(asker).move_speed);
        let (dx, dy) = (
            i64::from(to.0) - i64::from(from.0),
            i64::from(to.1) - i64::from(from.1),
        );
        let duration = walk_duration(length(dx, dy), pace.0, pace.1);
        let their_vid = self.vid_of(other);
        if let Some(player) = self.player_mut(other) {
            player.angle = degrees(direction(there, to));
        }
        let Some(player) = self.player_mut(asker) else {
            return Err(notice::NOT_FOUND);
        };
        player.walk = (duration > 0).then_some(Walk {
            from,
            started: now,
            duration,
            glide: false,
        });
        player.character.x = to.0;
        player.character.y = to.1;
        player.angle = degrees(direction(to, there));
        player.moved_at = now;
        player.stirred = now;
        player.pace = pace;
        let message = ServerMessage::EntityEmote(EntityEmote {
            vid: player.vid,
            emote,
            other: their_vid,
            x: to.0,
            y: to.1,
            walk: duration,
        });
        let walks = ServerMessage::EntityMove(EntityMove {
            vid: player.vid,
            kind: WALK,
            argument: 0,
            angle: player.angle,
            x: to.0,
            y: to.1,
            duration,
        });
        // The asker sees the other, so the other is among its watchers.
        let see_both = self.watchers_of(other);
        self.send(asker, message.clone());
        for watcher in self.watchers_of(asker) {
            let both = watcher == other || see_both.contains(&watcher);
            let told = if both { &message } else { &walks };
            self.send(watcher, told.clone());
        }
        Ok(())
    }

    /// Ends the requests `which` picks: each side in the game hears of it by
    /// the other's name, but the one `leaving`.
    fn end_emote_asks(&mut self, leaving: Option<ConnId>, which: impl Fn(&EmoteAsk) -> bool) {
        let ended: Vec<EmoteAsk> = self
            .emote_asks
            .extract_if(.., |_, ask| which(ask))
            .map(|(_, ask)| ask)
            .collect();
        for ask in ended {
            let (Some((_, asked)), Some((_, asker))) =
                (self.emoter(ask.asked), self.emoter(ask.asker))
            else {
                continue;
            };
            if leaving != Some(ask.asker) {
                self.emote_notice(ask.asker, &asked, notice::UNANSWERED);
            }
            if leaving != Some(ask.asked) {
                self.emote_notice(ask.asked, &asker, notice::ENDED);
            }
        }
    }

    /// The player on `conn` leaves the game: its requests end.
    pub(super) fn emotes_left_game(&mut self, conn: ConnId) {
        self.end_emote_asks(Some(conn), |ask| ask.asked == conn || ask.asker == conn);
    }

    /// Requests whose time is up end.
    pub(super) fn emote_tick(&mut self, now: Millis) {
        self.end_emote_asks(None, |ask| now >= ask.expires);
    }

    fn emote_notice(&mut self, conn: ConnId, name: &str, notice: u8) {
        let name = name.to_owned();
        self.send(
            conn,
            ServerMessage::EmoteNotice(EmoteNotice { name, notice }),
        );
    }
}

/// Where who comes from `from`, facing `faces` degrees, stands for an emote
/// with who is at `there`: [`BESIDE`] from it, on its own side of it; both
/// at the same place, it backs off.
fn beside(there: (i32, i32), from: (i32, i32), faces: u16) -> (i32, i32) {
    let (dx, dy) = (
        i64::from(from.0) - i64::from(there.0),
        i64::from(from.1) - i64::from(there.1),
    );
    let far = length(dx, dy);
    let (east, south) = if far < SAME_PLACE {
        let facing = DIRECTIONS.get(usize::from(faces % 360) / 5);
        let (east, south) = facing.copied().unwrap_or((0, 10_000));
        (-f64::from(east) / 10_000.0, -f64::from(south) / 10_000.0)
    } else {
        (dx as f64 / far, dy as f64 / far)
    };
    let step = |from: i32, by: f64| from.saturating_add((by * BESIDE).round() as i32);
    (step(there.0, east), step(there.1, south))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_asked_stands_a_metre_away_on_its_own_side() {
        assert_eq!(beside((1_000, 1_000), (1_400, 1_000), 0), (1_100, 1_000));
        assert_eq!(beside((1_000, 1_000), (1_000, 970), 0), (1_000, 900));
        // Three by four by five.
        assert_eq!(beside((0, 0), (300, -400), 0), (60, -80));
        // At the same place, behind where it faces: south, then east.
        assert_eq!(beside((0, 0), (0, 0), 0), (0, -100));
        assert_eq!(beside((0, 0), (3, 0), 90), (-100, 0));
        assert_eq!(beside((0, 0), (0, 0), 359), (9, -100));
    }

    #[test]
    fn only_the_clients_emotes_are_some() {
        let some: Vec<u8> = (0..=255).filter(|n| is_emote(*n)).collect();
        assert_eq!(some.len(), 21);
        assert!(!is_emote(0) && !is_emote(19) && !is_emote(50) && !is_emote(54));
    }
}
