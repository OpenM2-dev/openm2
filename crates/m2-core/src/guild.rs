//! Our guild and those of the players around us, as the server tells them
//! (`docs/specs/protocol/openm2/guilds.md`).

use std::collections::BTreeMap;
use std::sync::Arc;

use m2_protocol::profile::openm2 as msg;

/// Invitations to guilds kept waiting for our answer in
/// [`crate::World::guild_asks`]; past it, the oldest goes.
pub const GUILD_ASKS: usize = 8;
/// A guild's ranks: 1 the leader's, and the lowest, a new member's.
pub const GUILD_RANKS: u8 = 15;
/// The rank of a guild's leader.
pub const GUILD_LEADER: u8 = 1;
/// How wide and how high a guild's mark is, in pixels.
pub const GUILD_MARK: (u32, u32) = (16, 12);
/// The characters a message on a guild's board has at most.
pub const GUILD_POST: usize = 50;
/// The letters and digits a guild's name has at most, and a rank's.
pub const GUILD_NAME: usize = 12;

/// A mark's bytes: four a pixel.
const MARK_BYTES: usize = (GUILD_MARK.0 * GUILD_MARK.1 * 4) as usize;

/// What a rank may do. Bits as on the wire.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GuildRights {
    /// 1: invite players.
    pub invite: bool,
    /// 2: remove members.
    pub remove: bool,
    /// 4: post announcements and choose the guild's mark.
    pub announce: bool,
}

impl GuildRights {
    /// Reads the wire's bits; those this build doesn't know are nothing.
    pub fn from_wire(bits: u8) -> Self {
        Self {
            invite: bits & 1 != 0,
            remove: bits & 2 != 0,
            announce: bits & 4 != 0,
        }
    }

    /// The wire's bits.
    pub fn to_wire(self) -> u8 {
        u8::from(self.invite) | u8::from(self.remove) << 1 | u8::from(self.announce) << 2
    }
}

/// A rank of our guild.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GuildRank {
    /// Its name.
    pub name: String,
    /// What it may do.
    pub rights: GuildRights,
}

impl GuildRank {
    pub(crate) fn from_message(rank: msg::GuildRank) -> Self {
        Self {
            name: rank.name,
            rights: GuildRights::from_wire(rank.rights),
        }
    }
}

/// A member of our guild.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuildMember {
    /// Its character's name.
    pub name: String,
    /// Class and gender, 0 to 7.
    pub class: u8,
    /// Its level.
    pub level: u8,
    /// Its rank: 1 the leader's, to [`GUILD_RANKS`].
    pub rank: u8,
    /// Whether it is in the game.
    pub online: bool,
}

impl GuildMember {
    /// Its number and the rest of it, from the wire.
    pub(crate) fn from_message(member: msg::GuildMember) -> (u16, Self) {
        let number = member.member;
        let member = Self {
            name: member.name,
            class: member.class,
            level: member.level,
            rank: member.rank,
            online: member.online,
        };
        (number, member)
    }
}

/// A message on our guild's board.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuildPost {
    /// Its number on the board.
    pub post: u32,
    /// The name of who wrote it.
    pub writer: String,
    /// What it says.
    pub text: String,
    /// Whether it is an announcement.
    pub announcement: bool,
}

impl GuildPost {
    pub(crate) fn from_message(post: msg::GuildPost) -> Self {
        Self {
            post: post.post,
            writer: post.writer,
            text: post.text,
            announcement: post.announcement,
        }
    }
}

/// The guild our character is in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Guild {
    /// Its number, under which [`crate::World::guilds`] has its name.
    pub id: u32,
    /// Our own number in it.
    pub you: u16,
    /// The most members it may have.
    pub most: u8,
    /// Its ranks, from the leader's down.
    pub ranks: Vec<GuildRank>,
    /// Its members, us among them, by their numbers.
    pub members: BTreeMap<u16, GuildMember>,
    /// What is on its board, the newest first.
    pub board: Vec<GuildPost>,
}

impl Guild {
    /// Us in it.
    pub fn me(&self) -> Option<&GuildMember> {
        self.members.get(&self.you)
    }

    /// Whether we lead it.
    pub fn leads(&self) -> bool {
        self.me().is_some_and(|me| me.rank == GUILD_LEADER)
    }

    /// Its leader, with its number.
    pub fn leader(&self) -> Option<(u16, &GuildMember)> {
        self.members
            .iter()
            .find(|(_, member)| member.rank == GUILD_LEADER)
            .map(|(number, member)| (*number, member))
    }

    /// Rank `number`, 1 to [`GUILD_RANKS`].
    pub fn rank(&self, number: u8) -> Option<&GuildRank> {
        self.ranks.get(usize::from(number).checked_sub(1)?)
    }

    /// What we may do in it.
    pub fn rights(&self) -> GuildRights {
        self.me()
            .and_then(|me| self.rank(me.rank))
            .map(|rank| rank.rights)
            .unwrap_or_default()
    }

    /// Its members as they are listed: by their ranks, then by their names.
    pub fn listed(&self) -> Vec<(u16, &GuildMember)> {
        let mut members: Vec<(u16, &GuildMember)> = self
            .members
            .iter()
            .map(|(n, member)| (*n, member))
            .collect();
        members.sort_by_key(|(_, member)| (member.rank, member.name.to_ascii_lowercase()));
        members
    }
}

/// A guild the server told us of: ours, or that of a player we saw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownGuild {
    /// Its name.
    pub name: String,
    /// Its mark: [`GUILD_MARK`] pixels, row by row from the top, each red,
    /// green, blue and alpha.
    pub mark: Option<Arc<[u8]>>,
}

impl KnownGuild {
    /// From the wire: a mark that isn't as large as one is none.
    pub(crate) fn from_message(name: String, mark: Vec<u8>) -> Self {
        Self {
            name,
            mark: is_mark(&mark).then(|| mark.into()),
        }
    }
}

/// Whether these are a mark's bytes.
pub fn is_mark(bytes: &[u8]) -> bool {
    bytes.len() == MARK_BYTES
}

/// A player that invites us to its guild.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuildAsk {
    /// Its name.
    pub name: String,
    /// The guild's.
    pub guild: String,
}

/// What became of something we asked about guilds (GuildNotice's notice).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuildNotice {
    /// 1: our invitation went out.
    Invited,
    /// 2: nobody we see is that player.
    NotFound,
    /// 3: they are in a guild already; without a name, we are.
    InGuild,
    /// 4: our rank may not do that.
    NoRight,
    /// 5: the guild is full.
    Full,
    /// 6: they are of another empire.
    OtherEmpire,
    /// 7: too many requests or messages.
    TooMany,
    /// 8: they declined.
    Declined,
    /// 9: our invitation ended unanswered.
    Unanswered,
    /// 10: theirs to us ended.
    Ended,
    /// 11: they take no invitations.
    Refused,
    /// 12: no guild or rank may have that name.
    BadName,
    /// 13: another guild has it.
    NameTaken,
    /// 14: our level is too low.
    LowLevel,
    /// 15: we have not enough gold.
    LittleGold,
    /// 16: not now, in a moment.
    NotNow,
    /// 17: a leader can't leave its guild.
    Leads,
    /// Any other value.
    Other(u8),
}

impl GuildNotice {
    /// Reads the wire value.
    pub fn from_wire(value: u8) -> Self {
        match value {
            1 => GuildNotice::Invited,
            2 => GuildNotice::NotFound,
            3 => GuildNotice::InGuild,
            4 => GuildNotice::NoRight,
            5 => GuildNotice::Full,
            6 => GuildNotice::OtherEmpire,
            7 => GuildNotice::TooMany,
            8 => GuildNotice::Declined,
            9 => GuildNotice::Unanswered,
            10 => GuildNotice::Ended,
            11 => GuildNotice::Refused,
            12 => GuildNotice::BadName,
            13 => GuildNotice::NameTaken,
            14 => GuildNotice::LowLevel,
            15 => GuildNotice::LittleGold,
            16 => GuildNotice::NotNow,
            17 => GuildNotice::Leads,
            other => GuildNotice::Other(other),
        }
    }
}

/// Why we are in no guild any more (GuildEnded's reason).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuildEnd {
    /// 0: its leader disbanded it.
    Disbanded,
    /// 1: we left it.
    Left,
    /// 2: we were removed.
    Removed,
    /// Any other value.
    Other(u8),
}

impl GuildEnd {
    /// Reads the wire value.
    pub fn from_wire(value: u8) -> Self {
        match value {
            0 => GuildEnd::Disbanded,
            1 => GuildEnd::Left,
            2 => GuildEnd::Removed,
            other => GuildEnd::Other(other),
        }
    }
}

/// What changed of a member of our guild ([`crate::Event::GuildMember`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuildChange {
    /// It joined.
    Joined,
    /// It left.
    Left,
    /// It was removed.
    Removed,
    /// It came into the game.
    Online,
    /// It left the game.
    Offline,
    /// It has another rank: its name.
    Rank(String),
    /// It leads the guild now.
    Leads,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_values_read_back() {
        for bits in 0..8 {
            assert_eq!(GuildRights::from_wire(bits).to_wire(), bits);
        }
        // Rights this build doesn't know are none.
        assert_eq!(GuildRights::from_wire(0xf8), GuildRights::default());
        assert_eq!(GuildNotice::from_wire(17), GuildNotice::Leads);
        assert_eq!(GuildNotice::from_wire(18), GuildNotice::Other(18));
        assert_eq!(GuildEnd::from_wire(2), GuildEnd::Removed);
        assert_eq!(GuildEnd::from_wire(3), GuildEnd::Other(3));
    }

    #[test]
    fn a_guild_knows_its_leader_and_what_we_may_do() {
        let member = |name: &str, rank| GuildMember {
            name: name.to_owned(),
            class: 0,
            level: 30,
            rank,
            online: true,
        };
        let rank = |bits| GuildRank {
            name: format!("R{bits}"),
            rights: GuildRights::from_wire(bits),
        };
        let guild = Guild {
            id: 7,
            you: 2,
            most: 32,
            ranks: vec![rank(7), rank(2)],
            members: [
                (1, member("zoe", 2)),
                (2, member("Bob", 2)),
                (3, member("Ann", 1)),
            ]
            .into(),
            board: Vec::new(),
        };
        assert!(!guild.leads());
        assert_eq!(guild.leader().map(|(n, _)| n), Some(3));
        let rights = guild.rights();
        assert!(rights.remove && !rights.invite && !rights.announce);
        let listed: Vec<&str> = guild
            .listed()
            .iter()
            .map(|(_, m)| m.name.as_str())
            .collect();
        assert_eq!(listed, ["Ann", "Bob", "zoe"]);
        // A rank there isn't may do nothing.
        let lost = Guild { you: 9, ..guild };
        assert_eq!(
            (lost.rights(), lost.rank(0)),
            (GuildRights::default(), None)
        );
    }

    #[test]
    fn a_mark_of_another_size_is_none() {
        let known = |bytes: usize| KnownGuild::from_message("G".to_owned(), vec![9; bytes]);
        assert_eq!(known(768).mark.map(|mark| mark.len()), Some(768));
        for bytes in [0, 1, 767, 769] {
            assert_eq!(known(bytes).mark, None, "{bytes}");
        }
    }
}
