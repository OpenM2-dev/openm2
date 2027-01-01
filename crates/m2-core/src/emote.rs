//! Emotes, and the requests of other players we refuse
//! (`docs/specs/protocol/openm2/emotes.md`).

use crate::time::Millis;
use crate::world::{Entity, Point, World};

/// Requests to do an emote together kept waiting for our answer in
/// [`crate::World::emote_asks`]; past it, the oldest goes.
pub const EMOTE_ASKS: usize = 8;

/// An emote. Values as on the wire, the client's files' own numbers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[allow(missing_docs)] // what each is, its name says
pub enum Emote {
    Clap,
    Congratulate,
    Forgive,
    Angry,
    Flirt,
    Sad,
    Shy,
    CheerUp,
    Tease,
    Joy,
    Cheer1,
    Cheer2,
    Dance1,
    Dance2,
    Dance3,
    Dance4,
    Dance5,
    Dance6,
    /// With another player, as the two after it.
    Kiss,
    FrenchKiss,
    /// The one that asks slaps the other.
    Slap,
}

impl Emote {
    /// Those a player does alone, by number from 1.
    pub const ALONE: [Emote; 18] = [
        Emote::Clap,
        Emote::Congratulate,
        Emote::Forgive,
        Emote::Angry,
        Emote::Flirt,
        Emote::Sad,
        Emote::Shy,
        Emote::CheerUp,
        Emote::Tease,
        Emote::Joy,
        Emote::Cheer1,
        Emote::Cheer2,
        Emote::Dance1,
        Emote::Dance2,
        Emote::Dance3,
        Emote::Dance4,
        Emote::Dance5,
        Emote::Dance6,
    ];

    /// Those two players do together, by number from 51.
    pub const TOGETHER: [Emote; 3] = [Emote::Kiss, Emote::FrenchKiss, Emote::Slap];

    /// Reads the wire value.
    pub fn from_wire(value: u8) -> Option<Self> {
        let alone = value.checked_sub(1).map(usize::from);
        let together = value.checked_sub(51).map(usize::from);
        alone
            .and_then(|n| Self::ALONE.get(n))
            .or_else(|| together.and_then(|n| Self::TOGETHER.get(n)))
            .copied()
    }

    /// The wire value.
    pub fn to_wire(self) -> u8 {
        let numbered = |emotes: &[Emote], from: u8| {
            (from..)
                .zip(emotes)
                .find(|(_, emote)| **emote == self)
                .map(|(number, _)| number)
        };
        numbered(&Self::ALONE, 1)
            .or_else(|| numbered(&Self::TOGETHER, 51))
            .unwrap_or_default()
    }

    /// Whether it takes another player.
    pub fn together(self) -> bool {
        Self::TOGETHER.contains(&self)
    }
}

/// An emote an entity does, until it moves or does something else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Emoting {
    /// The emote.
    pub emote: Emote,
    /// The player it does it with.
    pub with: Option<u32>,
    /// Of two, the one that asked for it.
    pub asked: bool,
    /// When it starts: once the one that asked has walked there.
    pub starts: Millis,
    /// Where the entity stands for it.
    pub at: Point,
}

impl Entity {
    /// The emote it does at `now`, begun: it stands where it does it. What
    /// else it does ends it ([`World::end_emote`]).
    fn emotes(&self, now: Millis) -> Option<Emoting> {
        self.emote
            .filter(|emoting| now >= emoting.starts && !self.track.is_moving(now))
    }
}

impl World {
    /// Entity `vid` does something else: its emote is over, and one for two
    /// for the other too, also once `vid` is out of our sight.
    pub(crate) fn end_emote(&mut self, vid: u32) {
        let over = self.entities.get_mut(&vid).and_then(|e| e.emote.take());
        let Some(over) = over else {
            return;
        };
        let other = over.with.and_then(|other| self.entities.get_mut(&other));
        if let Some(other) = other {
            let same = |theirs: &Emoting| theirs.with == Some(vid) && theirs.starts == over.starts;
            other.emote = other.emote.filter(|theirs| !same(theirs));
        }
    }

    /// The emote entity `vid` does at `now`. One for two starts once both
    /// stand, and ends for both ([`World::end_emote`]).
    pub fn emoting(&self, vid: u32, now: Millis) -> Option<Emoting> {
        let emoting = self.entities.get(&vid)?.emotes(now)?;
        let other = emoting.with.and_then(|other| self.entities.get(&other));
        let together = other.is_none_or(|other| {
            other
                .emotes(now)
                .is_some_and(|theirs| theirs.with == Some(vid) && theirs.starts == emoting.starts)
        });
        together.then_some(emoting)
    }
}

/// A player asking us to do an emote with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmoteAsk {
    /// Its name.
    pub name: String,
    /// The emote.
    pub emote: Emote,
}

/// What became of a request to do an emote together, ours or one to us, or
/// why we do none (EmoteNotice).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmoteNotice {
    /// 1: our request went out.
    Sent,
    /// 2: nobody we see is that player.
    NotFound,
    /// 3: they are too far away.
    TooFar,
    /// 4: they can't now: they ride, lie on the ground or are dead.
    Busy,
    /// 5: too many requests, ours in a short time or waiting for them.
    TooMany,
    /// 6: they declined.
    Declined,
    /// 7: our request ended unanswered.
    Unanswered,
    /// 8: their request to us ended, or there was none to answer.
    Ended,
    /// 9: they take no such requests.
    Refused,
    /// 10: we ride.
    Riding,
    /// 11: something is in the way.
    Blocked,
    /// Any other value.
    Other(u8),
}

impl EmoteNotice {
    /// Reads the wire value.
    pub fn from_wire(value: u8) -> Self {
        match value {
            1 => EmoteNotice::Sent,
            2 => EmoteNotice::NotFound,
            3 => EmoteNotice::TooFar,
            4 => EmoteNotice::Busy,
            5 => EmoteNotice::TooMany,
            6 => EmoteNotice::Declined,
            7 => EmoteNotice::Unanswered,
            8 => EmoteNotice::Ended,
            9 => EmoteNotice::Refused,
            10 => EmoteNotice::Riding,
            11 => EmoteNotice::Blocked,
            other => EmoteNotice::Other(other),
        }
    }
}

/// Which requests of other players the server refuses for us.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Refusals {
    /// To trade.
    pub trades: bool,
    /// To come into a party.
    pub invitations: bool,
    /// To join our party.
    pub joining: bool,
    /// To be friends.
    pub friends: bool,
    /// Whispers.
    pub whispers: bool,
    /// Emotes together.
    pub emotes: bool,
    /// To come into a guild.
    pub guilds: bool,
}

impl Refusals {
    /// The wire value: a bit each.
    pub fn to_wire(self) -> u8 {
        let bits = [
            self.trades,
            self.invitations,
            self.joining,
            self.friends,
            self.whispers,
            self.emotes,
            self.guilds,
        ];
        (0..)
            .zip(bits)
            .fold(0, |wire, (bit, on)| wire | (u8::from(on) << bit))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_emote_has_its_number() {
        for (number, emote) in (1..).zip(Emote::ALONE).chain((51..).zip(Emote::TOGETHER)) {
            assert_eq!(emote.to_wire(), number);
            assert_eq!(Emote::from_wire(number), Some(emote));
            assert_eq!(emote.together(), number > 50);
        }
        for none in [0, 19, 50, 54, 255] {
            assert_eq!(Emote::from_wire(none), None);
        }
    }

    #[test]
    fn each_refusal_is_a_bit() {
        assert_eq!(Refusals::default().to_wire(), 0);
        let each: [fn(&mut Refusals); 7] = [
            |r| r.trades = true,
            |r| r.invitations = true,
            |r| r.joining = true,
            |r| r.friends = true,
            |r| r.whispers = true,
            |r| r.emotes = true,
            |r| r.guilds = true,
        ];
        let mut all = Refusals::default();
        for (bit, set) in each.iter().enumerate() {
            let mut one = Refusals::default();
            set(&mut one);
            assert_eq!(one.to_wire(), 1 << bit);
            set(&mut all);
        }
        assert_eq!(all.to_wire(), 127);
    }
}
