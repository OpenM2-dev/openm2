//! Duels between two players (`docs/specs/server/duels.md`): asking for
//! one, agreeing, and the revenge of who lost. While two fight, each may
//! hit the other: what those hits do is in `rivals.rs`.

use m2_protocol::profile::openm2::{Duel as DuelStands, ServerMessage};

use super::{Event, Player, Server, Stage};
use crate::time::{ConnId, Millis};

/// Duel's stages (`docs/specs/protocol/openm2/duels.md`).
mod stage {
    /// There is none any more.
    pub const NONE: u8 = 0;
    /// We asked for it.
    pub const ASKED: u8 = 1;
    /// They asked us.
    pub const ASKS: u8 = 2;
    /// We fight.
    pub const FIGHT: u8 = 3;
    /// They won, and we may take revenge.
    pub const LOST: u8 = 4;
    /// We won, and they may.
    pub const WON: u8 = 5;
}

/// Why there is none any more.
mod why {
    /// Neither did anything about it for too long.
    pub const IDLE: u8 = 1;
    /// They left the game.
    pub const LEFT: u8 = 2;
    /// Both are in one party now.
    pub const PARTY: u8 = 3;
}

/// Two players, the one that connected first before the other.
pub(super) type Pair = (ConnId, ConnId);

/// `a` and `b` in the order duels are kept under.
fn pair(a: ConnId, b: ConnId) -> Pair {
    (a.min(b), a.max(b))
}

/// The one of `pair` that isn't `conn`.
fn other_of(pair: Pair, conn: ConnId) -> ConnId {
    if pair.0 == conn { pair.1 } else { pair.0 }
}

/// How far a duel has come.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// This one asked, and the other may agree.
    Asked(ConnId),
    /// Each may hit the other.
    Fight,
    /// This one lost, and may take revenge.
    Lost(ConnId),
}

/// A duel of two players that are in the game, under [`pair`] in
/// [`Server::duels`].
#[derive(Debug, Clone)]
pub(super) struct Duel {
    phase: Phase,
    /// When one of them last did something about it: asked, agreed, or hit
    /// the other.
    last: Millis,
    /// When each last hit the other, in the pair's order.
    hits: [Option<Millis>; 2],
}

impl Server {
    // Who duels.

    /// Whether the two fight a duel.
    pub(super) fn duelling(&self, a: ConnId, b: ConnId) -> bool {
        self.duels
            .get(&pair(a, b))
            .is_some_and(|duel| duel.phase == Phase::Fight)
    }

    /// When the player on `conn` last hit the one on `other` in their duel.
    pub(super) fn last_duel_hit(&self, conn: ConnId, other: ConnId) -> Option<Millis> {
        let pair = pair(conn, other);
        let [first, second] = self.duels.get(&pair)?.hits;
        if pair.0 == conn { first } else { second }
    }

    /// The player on `conn` hit the one on `other`: their duel goes on.
    pub(super) fn duel_hit(&mut self, now: Millis, conn: ConnId, other: ConnId) {
        let pair = pair(conn, other);
        if let Some(duel) = self.duels.get_mut(&pair) {
            duel.last = now;
            let [first, second] = &mut duel.hits;
            *if pair.0 == conn { first } else { second } = Some(now);
        }
    }

    /// Whether the player on `conn` may begin a duel: alive, with no shop of
    /// its own open.
    fn may_duel(&self, conn: ConnId) -> bool {
        !self.keeps_stall(conn) && self.player(conn).is_some_and(Player::alive)
    }

    /// The vid and the name of the character on `conn`, in the game.
    fn duellist(&self, conn: ConnId) -> Option<(u32, String)> {
        if self.stage(conn) != Some(Stage::Game) {
            return None;
        }
        let player = self.player(conn)?;
        Some((player.vid, player.character.name.clone()))
    }

    // Asking and agreeing.

    /// AskToDuel: with no duel between the two it asks the other player for
    /// one; it agrees to the one the other asked for, and takes revenge for
    /// the one the other won: then they fight. Who asked already, or won,
    /// has nothing to ask for: that is ignored. A refusal says why in a
    /// line.
    pub(super) fn ask_to_duel(&mut self, now: Millis, conn: ConnId, vid: u32) {
        if self.stage(conn) != Some(Stage::Game) {
            self.close(now, conn, "a request for a duel outside the game");
            return;
        }
        let waits = |duel: &Duel| match duel.phase {
            Phase::Asked(by) => by == conn,
            Phase::Fight => true,
            Phase::Lost(by) => by != conn,
        };
        let other = self
            .player_seen(conn, vid)
            .and_then(|other| Some((other, self.duellist(other)?.1)));
        let between = other
            .as_ref()
            .and_then(|(other, _)| self.duels.get(&pair(conn, *other)));
        let begins = between.is_some();
        if !self.may_duel(conn) || between.is_some_and(waits) {
            self.event(Event::Ignored {
                conn,
                message: "AskToDuel",
            });
            return;
        }
        if !begins && !self.may_ask_to_duel(now, conn) {
            self.info(conn, "You ask for too many duels: wait a moment.");
            return;
        }
        let Some((other, name)) = other else {
            self.info(conn, "There is nobody to duel with.");
            return;
        };
        if self.same_party(conn, other) {
            self.info(conn, "You cannot duel with a member of your party.");
            return;
        }
        if !self.may_duel(other) {
            let line = format!("{name} cannot duel now.");
            self.info(conn, &line);
            return;
        }
        if begins {
            self.begin_duel(now, conn, other);
            return;
        }
        let asked = self
            .duels
            .iter()
            .filter(|((a, b), duel)| {
                let theirs = *a == other || *b == other;
                theirs && matches!(duel.phase, Phase::Asked(by) if by != other)
            })
            .count();
        if asked >= self.config.max_duel_asks {
            let line = format!("{name} has too many duels to answer.");
            self.info(conn, &line);
            return;
        }
        let duel = Duel {
            phase: Phase::Asked(conn),
            last: now,
            hits: [None; 2],
        };
        self.duels.insert(pair(conn, other), duel);
        self.tell_duel(pair(conn, other));
    }

    /// Whether the player on `conn` may ask for one more duel: at most
    /// [`crate::Config::duel_ask_burst`] in
    /// [`crate::Config::duel_ask_window`]. Counts this one.
    fn may_ask_to_duel(&mut self, now: Millis, conn: ConnId) -> bool {
        let (burst, window) = (self.config.duel_ask_burst, self.config.duel_ask_window);
        let Some(state) = self.conns.get_mut(&conn) else {
            return false;
        };
        state.duel_asked_at.retain(|at| now.since(*at) < window);
        if state.duel_asked_at.len() >= burst {
            return false;
        }
        state.duel_asked_at.push(now);
        true
    }

    /// The two fight from now on.
    fn begin_duel(&mut self, now: Millis, conn: ConnId, other: ConnId) {
        let pair = pair(conn, other);
        if let Some(duel) = self.duels.get_mut(&pair) {
            *duel = Duel {
                phase: Phase::Fight,
                last: now,
                hits: [None; 2],
            };
            self.tell_duel(pair);
        }
    }

    /// Duel to both of `pair`: how theirs stands.
    fn tell_duel(&mut self, pair: Pair) {
        let Some(phase) = self.duels.get(&pair).map(|duel| duel.phase) else {
            return;
        };
        for conn in [pair.0, pair.1] {
            let stage = match phase {
                Phase::Asked(by) if by == conn => stage::ASKED,
                Phase::Asked(_) => stage::ASKS,
                Phase::Fight => stage::FIGHT,
                Phase::Lost(by) if by == conn => stage::LOST,
                Phase::Lost(_) => stage::WON,
            };
            self.send_duel(conn, other_of(pair, conn), stage, 0);
        }
    }

    /// Duel to the player on `conn` about the one on `other`.
    fn send_duel(&mut self, conn: ConnId, other: ConnId, stage: u8, why: u8) {
        if let Some((vid, name)) = self.duellist(other) {
            let stands = DuelStands {
                vid,
                name,
                stage,
                why,
            };
            self.send(conn, ServerMessage::Duel(stands));
        }
    }

    // The end.

    /// The player on `loser` died of the one on `winner`. Their duel, if
    /// they fight one, is won, and the loser may take revenge. Such a death
    /// costs nothing ([`Server::pay_for_death`]).
    pub(super) fn duel_won(&mut self, now: Millis, winner: ConnId, loser: ConnId) {
        let pair = pair(winner, loser);
        let Some(duel) = self
            .duels
            .get_mut(&pair)
            .filter(|duel| duel.phase == Phase::Fight)
        else {
            return;
        };
        duel.phase = Phase::Lost(loser);
        duel.last = now;
        if let Some(player) = self.player_mut(loser) {
            player.spared = true;
        }
        let number = |conn| self.player(conn).map(|player| player.character.id);
        if let (Some(winner), Some(loser)) = (number(winner), number(loser)) {
            self.event(Event::DuelWon { winner, loser });
        }
        self.tell_duel(pair);
        // No fire of this fight burns on into the next.
        self.quench(winner, loser);
        self.quench(loser, winner);
    }

    /// The duel under `pair` is over, because of `why`: both hear of it, but
    /// the one `leaving`.
    fn end_duel(&mut self, pair: Pair, why: u8, leaving: Option<ConnId>) {
        if self.duels.remove(&pair).is_none() {
            return;
        }
        for conn in [pair.0, pair.1] {
            if Some(conn) != leaving {
                let other = other_of(pair, conn);
                self.send_duel(conn, other, stage::NONE, why);
                self.quench(conn, other);
            }
        }
    }

    /// The player on `conn` leaves the game: its duels are over.
    pub(super) fn duels_left_game(&mut self, conn: ConnId) {
        let theirs: Vec<Pair> = self
            .duels
            .keys()
            .filter(|pair| pair.0 == conn || pair.1 == conn)
            .copied()
            .collect();
        for pair in theirs {
            self.end_duel(pair, why::LEFT, Some(conn));
        }
    }

    /// The player on `conn` came into a party: its duels with the others in
    /// it are over.
    pub(super) fn duels_joined_party(&mut self, conn: ConnId) {
        let fellows: Vec<Pair> = self
            .duels
            .keys()
            .filter(|pair| pair.0 == conn || pair.1 == conn)
            .filter(|pair| self.same_party(pair.0, pair.1))
            .copied()
            .collect();
        for pair in fellows {
            self.end_duel(pair, why::PARTY, None);
        }
    }

    /// Duels nobody did anything about for [`crate::Config::duel_idle`] are
    /// over.
    pub(super) fn duel_tick(&mut self, now: Millis) {
        let idle = self.config.duel_idle;
        let over: Vec<Pair> = self
            .duels
            .iter()
            .filter(|(_, duel)| now.since(duel.last) >= idle)
            .map(|(pair, _)| *pair)
            .collect();
        for pair in over {
            self.end_duel(pair, why::IDLE, None);
        }
    }
}
