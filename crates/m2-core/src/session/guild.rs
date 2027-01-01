//! The session's part in guilds (`docs/specs/protocol/openm2/guilds.md`):
//! the commands, and what the server says of ours ([`crate::World::guild`])
//! and of the others we see ([`crate::World::guilds`]).

use m2_protocol::profile::openm2::{self as msg, ClientMessage};

use super::{Effect, Event, Session, ignored};
use crate::guild::{
    GUILD_ASKS, GUILD_LEADER, GUILD_POST, Guild, GuildAsk, GuildChange, GuildEnd, GuildMember,
    GuildNotice, GuildPost, GuildRank, GuildRights, KnownGuild, is_mark,
};
use crate::world::EntityKind;

/// The bytes of a name a message carries at most.
const NAME_BYTES: usize = 24;

/// What the server says of a name it can't take, for one too long to send.
fn bad_name() -> Effect {
    Effect::Event(Event::GuildNotice {
        name: String::new(),
        notice: GuildNotice::BadName,
    })
}

impl Session {
    /// Founds a guild at NPC `vid`, which offered it.
    pub(super) fn found_guild(&mut self, vid: u32, name: String, out: &mut Vec<Effect>) {
        if name.len() > NAME_BYTES {
            out.push(bad_name());
        } else if self.world.guild.is_some() {
            out.push(ignored("FoundGuild", "we are in a guild"));
        } else {
            let found = msg::FoundGuild { vid, name };
            self.send_in_game("FoundGuild", ClientMessage::FoundGuild(found), out);
        }
    }

    /// Invites player `vid`, one we see, to our guild.
    pub(super) fn invite_to_guild(&mut self, vid: u32, out: &mut Vec<Effect>) {
        let own = self.world.me.as_ref().is_some_and(|me| me.vid == vid);
        let player = self.world.entities.get(&vid).is_some_and(|entity| {
            matches!(
                entity.kind,
                EntityKind::Player | EntityKind::TransformedPlayer
            )
        });
        if own || !player {
            out.push(ignored(
                "InviteToGuild",
                "no other player we see has that vid",
            ));
            return;
        }
        let invite = ClientMessage::InviteToGuild(msg::InviteToGuild { vid });
        self.send_in_guild("InviteToGuild", invite, out);
    }

    /// Answers a player that invited us: it waits no more.
    pub(super) fn answer_guild(&mut self, name: String, accept: bool, out: &mut Vec<Effect>) {
        if self.names_someone_else("AnswerGuild", &name, out) {
            self.forget_guild_ask(&name);
            let answer = msg::AnswerGuild { name, accept };
            self.send_in_game("AnswerGuild", ClientMessage::AnswerGuild(answer), out);
        }
    }

    /// Sends what only a member of a guild may ask. What takes a right goes
    /// all the same: the server says that we have it not.
    pub(super) fn send_in_guild(
        &mut self,
        what: &'static str,
        message: ClientMessage,
        out: &mut Vec<Effect>,
    ) {
        if self.world.guild.is_none() {
            out.push(ignored(what, "we are in no guild"));
        } else {
            self.send_in_game(what, message, out);
        }
    }

    /// Names a rank of our guild and says what it may do.
    pub(super) fn set_guild_rank(
        &mut self,
        rank: u8,
        name: String,
        rights: GuildRights,
        out: &mut Vec<Effect>,
    ) {
        if name.len() > NAME_BYTES {
            out.push(bad_name());
            return;
        }
        let rights = rights.to_wire();
        let set = msg::SetGuildRank { rank, name, rights };
        self.send_in_guild("SetGuildRank", ClientMessage::SetGuildRank(set), out);
    }

    /// Writes on our guild's board.
    pub(super) fn post_to_guild(
        &mut self,
        text: String,
        announcement: bool,
        out: &mut Vec<Effect>,
    ) {
        if !(1..=GUILD_POST).contains(&text.chars().count()) {
            out.push(ignored("PostToGuild", "no message, or one too long"));
            return;
        }
        let post = msg::PostToGuild { text, announcement };
        self.send_in_guild("PostToGuild", ClientMessage::PostToGuild(post), out);
    }

    /// Gives our guild a mark, or none.
    pub(super) fn set_guild_mark(&mut self, mark: Vec<u8>, out: &mut Vec<Effect>) {
        if !mark.is_empty() && !is_mark(&mark) {
            out.push(ignored("SetGuildMark", "a mark is 16 by 12 pixels"));
            return;
        }
        let set = ClientMessage::SetGuildMark(msg::SetGuildMark { mark });
        self.send_in_guild("SetGuildMark", set, out);
    }

    fn forget_guild_ask(&mut self, name: &str) {
        self.world
            .guild_asks
            .retain(|ask| !ask.name.eq_ignore_ascii_case(name));
    }

    /// The name and the mark of a guild, one we see or ours.
    pub(super) fn on_guild_shown(&mut self, shown: msg::GuildShown) {
        let known = KnownGuild::from_message(shown.name, shown.mark);
        self.world.guilds.insert(shown.guild, known);
    }

    /// The guild we are in now, whole. We joined it just now if our
    /// character wasn't of it yet: as we enter the game, its EntityInfo says
    /// so before this.
    pub(super) fn on_guild(&mut self, guild: msg::Guild, out: &mut Vec<Effect>) {
        let id = guild.guild;
        let me = self.world.me.as_ref().map(|me| me.vid);
        let before = me
            .and_then(|vid| self.world.entities.get(&vid))
            .and_then(|entity| entity.info.as_ref())
            .is_some_and(|info| info.guild == id);
        self.world.guild = Some(Guild {
            id,
            you: guild.you,
            most: guild.most,
            ranks: guild
                .ranks
                .into_iter()
                .map(GuildRank::from_message)
                .collect(),
            members: guild
                .members
                .into_iter()
                .map(GuildMember::from_message)
                .collect(),
            board: Vec::new(),
        });
        // Who is in a guild is invited no more.
        self.world.guild_asks.clear();
        if !before {
            let name = self.guild_name(id);
            out.push(Effect::Event(Event::GuildJoined { name }));
        }
    }

    fn guild_name(&self, id: u32) -> String {
        self.world
            .guilds
            .get(&id)
            .map(|guild| guild.name.clone())
            .unwrap_or_default()
    }

    /// A member joined, or something of one changed: an event for what a
    /// player would hear of.
    pub(super) fn on_guild_member(&mut self, member: msg::GuildMember, out: &mut Vec<Effect>) {
        let Some(guild) = &mut self.world.guild else {
            out.push(ignored("GuildMemberChanged", "we are in no guild"));
            return;
        };
        let (number, member) = GuildMember::from_message(member);
        let now = member.clone();
        let change = match guild.members.insert(number, member) {
            None => Some(GuildChange::Joined),
            Some(before) if before.rank != now.rank => Some(if now.rank == GUILD_LEADER {
                GuildChange::Leads
            } else {
                let rank = guild.rank(now.rank).map(|rank| rank.name.clone());
                GuildChange::Rank(rank.unwrap_or_default())
            }),
            Some(before) if before.online != now.online => Some(if now.online {
                GuildChange::Online
            } else {
                GuildChange::Offline
            }),
            Some(_) => None,
        };
        if let Some(change) = change {
            let name = now.name;
            out.push(Effect::Event(Event::GuildMember { name, change }));
        }
    }

    /// A member is in our guild no more.
    pub(super) fn on_guild_left(&mut self, left: &msg::GuildMemberLeft, out: &mut Vec<Effect>) {
        let member = self
            .world
            .guild
            .as_mut()
            .and_then(|guild| guild.members.remove(&left.member));
        out.push(match member {
            Some(member) => Effect::Event(Event::GuildMember {
                name: member.name,
                change: if left.removed {
                    GuildChange::Removed
                } else {
                    GuildChange::Left
                },
            }),
            None => ignored("GuildMemberLeft", "no such member"),
        });
    }

    /// We are in no guild any more.
    pub(super) fn on_guild_ended(&mut self, ended: &msg::GuildEnded, out: &mut Vec<Effect>) {
        let Some(guild) = self.world.guild.take() else {
            out.push(ignored("GuildEnded", "we are in no guild"));
            return;
        };
        out.push(Effect::Event(Event::GuildEnded {
            name: self.guild_name(guild.id),
            end: GuildEnd::from_wire(ended.reason),
        }));
    }

    /// A rank of our guild changed.
    pub(super) fn on_guild_rank(&mut self, changed: msg::GuildRankChanged, out: &mut Vec<Effect>) {
        let place = usize::from(changed.rank).checked_sub(1);
        let guild = self.world.guild.as_mut();
        match guild.and_then(|guild| guild.ranks.get_mut(place?)) {
            Some(rank) => *rank = GuildRank::from_message(changed.now),
            None => out.push(ignored("GuildRankChanged", "no such rank")),
        }
    }

    /// What is on our guild's board now.
    pub(super) fn on_guild_board(&mut self, board: msg::GuildBoard, out: &mut Vec<Effect>) {
        match &mut self.world.guild {
            Some(guild) => {
                let posts = board.posts.into_iter();
                guild.board = posts.map(GuildPost::from_message).collect();
            }
            None => out.push(ignored("GuildBoard", "we are in no guild")),
        }
    }

    /// A player invites us to its guild: it waits for our answer, the
    /// oldest going past [`GUILD_ASKS`].
    pub(super) fn on_guild_asked(&mut self, asked: msg::GuildAsked, out: &mut Vec<Effect>) {
        self.forget_guild_ask(&asked.name);
        let msg::GuildAsked { name, guild } = asked;
        let asks = &mut self.world.guild_asks;
        if asks.len() >= GUILD_ASKS {
            asks.remove(0);
        }
        asks.push(GuildAsk {
            name: name.clone(),
            guild: guild.clone(),
        });
        out.push(Effect::Event(Event::GuildAsked { name, guild }));
    }

    /// What became of something we asked; an invitation to us that ended is
    /// forgotten.
    pub(super) fn on_guild_notice(&mut self, notice: msg::GuildNotice, out: &mut Vec<Effect>) {
        let what = GuildNotice::from_wire(notice.notice);
        if what == GuildNotice::Ended {
            self.forget_guild_ask(&notice.name);
        }
        out.push(Effect::Event(Event::GuildNotice {
            name: notice.name,
            notice: what,
        }));
    }
}
