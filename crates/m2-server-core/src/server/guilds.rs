//! Guilds (`docs/specs/server/guilds.md`): founding one at a registrar,
//! inviting, ranks and their rights, the board, the mark, and who is told
//! of what. The server holds every guild of the world, from its start on,
//! whether or not a member is in the game, and storage keeps them as they
//! change, all changes of a moment at once.

use std::collections::{BTreeMap, BTreeSet};

use m2_protocol::profile::openm2::{
    self as msg, AnswerGuild, Chat, FoundGuild, GuildAsked, GuildBoard, GuildEnded, GuildMember,
    GuildMemberChanged, GuildMemberLeft, GuildNotice, GuildOffer, GuildPost, GuildRankChanged,
    GuildShown, PostToGuild, ServerMessage, SetGuildRank,
};

use super::emotes::refusals;
use super::grid::within;
use super::{Event, Server, Stage, Waiter};
use crate::store::{
    AccountId, Save, StoreError, StoreRequest, StoredGuild, StoredGuildMember, StoredPost,
    StoredRank,
};
use crate::time::{ConnId, Millis};

/// A guild's ranks: 1 the leader's, and the lowest, a new member's.
pub const GUILD_RANKS: u8 = 15;
const LEADER: u8 = 1;
/// The messages a board holds: past them the oldest goes.
pub const GUILD_POSTS: usize = 12;
/// A mark's bytes: 16 × 12 pixels of red, green, blue and alpha.
pub const GUILD_MARK: usize = 16 * 12 * 4;
/// The characters a message on the board has at most.
const MAX_POST: usize = 50;
/// The letters a guild's name has, and those a rank's has at most.
const NAME: std::ops::RangeInclusive<usize> = 2..=12;
const MAX_RANK_NAME: usize = 12;

/// The chat kind of a guild's lines (`chat.md`).
pub(super) const GUILD_CHAT: u8 = 4;

/// What a rank may do, a bit each (GuildRank's `rights`).
mod rights {
    /// Invite players.
    pub const INVITE: u8 = 1;
    /// Remove members.
    pub const REMOVE: u8 = 2;
    /// Post announcements and choose the mark.
    pub const ANNOUNCE: u8 = 4;
    /// All there are.
    pub const ALL: u8 = INVITE | REMOVE | ANNOUNCE;
}

/// GuildNotice's notices (`guilds.md`).
mod notice {
    /// Our invitation went out.
    pub const INVITED: u8 = 1;
    /// Nobody we see is that player.
    pub const NOT_FOUND: u8 = 2;
    /// They are in a guild; without a name, we are.
    pub const IN_GUILD: u8 = 3;
    /// Our rank may not do that.
    pub const NO_RIGHT: u8 = 4;
    /// The guild is full.
    pub const FULL: u8 = 5;
    /// They are of another empire.
    pub const OTHER_EMPIRE: u8 = 6;
    /// Too many requests, or messages.
    pub const TOO_MANY: u8 = 7;
    /// They declined.
    pub const DECLINED: u8 = 8;
    /// Our invitation ended unanswered.
    pub const UNANSWERED: u8 = 9;
    /// Theirs to us ended.
    pub const ENDED: u8 = 10;
    /// They take no invitations.
    pub const REFUSED: u8 = 11;
    /// No guild or rank may have that name.
    pub const BAD_NAME: u8 = 12;
    /// Another guild has it.
    pub const NAME_TAKEN: u8 = 13;
    /// Our level is too low.
    pub const LOW_LEVEL: u8 = 14;
    /// We have not enough gold.
    pub const LITTLE_GOLD: u8 = 15;
    /// Not now: in a moment.
    pub const NOT_NOW: u8 = 16;
    /// A leader can't leave its guild.
    pub const LEADS: u8 = 17;
}

/// GuildEnded's reasons.
mod ending {
    /// The leader disbanded it.
    pub const DISBANDED: u8 = 0;
    /// We left it.
    pub const LEFT: u8 = 1;
    /// We were removed.
    pub const REMOVED: u8 = 2;
}

/// A guild's number, in storage too.
pub(super) type GuildId = u32;

/// An invitation waiting for its answer, under (the asked character, the
/// asker) in [`Server::guild_asks`]. Both are in the game while it waits.
#[derive(Debug, Clone, Copy)]
pub(super) struct GuildAsk {
    /// The asked player's connection.
    asked: ConnId,
    /// The asker's connection.
    asker: ConnId,
    /// The guild it is for.
    guild: GuildId,
    /// When it ends unanswered.
    expires: Millis,
}

/// A guild.
#[derive(Debug)]
pub(super) struct Guild {
    name: String,
    /// From the leader's down.
    ranks: [StoredRank; GUILD_RANKS as usize],
    /// Its members by their numbers, given as they joined or as the server
    /// started.
    members: BTreeMap<u16, Member>,
    /// The last number given. They run on, so that one that left passes its
    /// own on only after all others were given.
    last: u16,
    /// The board, the oldest first.
    posts: Vec<StoredPost>,
    /// The last number given to a message.
    last_post: u32,
    /// [`GUILD_MARK`] bytes, or none.
    mark: Vec<u8>,
}

/// A member of a guild.
#[derive(Debug, Clone)]
struct Member {
    character: u32,
    name: String,
    class: u8,
    level: u8,
    rank: u8,
    /// Its connection while it is in the game with that character.
    conn: Option<ConnId>,
}

/// What of the guilds isn't in storage yet: written all at once, one write
/// at a time, so that storage has every guild as it was at one moment and
/// no character in two.
#[derive(Debug, Default)]
pub(super) struct Writes {
    /// The guilds that changed since they were last handed to storage.
    changed: BTreeSet<GuildId>,
    /// Those disbanded since.
    gone: BTreeSet<GuildId>,
    /// Who paid for a guild that isn't stored yet. Its saves wait here and
    /// go into the guilds' writes alone, so that storage never has a guild
    /// unpaid, nor one paid for and not there. Its characters are not loaded
    /// again meanwhile.
    unpaid: BTreeMap<AccountId, Payment>,
    /// The write under way, and what is in it.
    under_way: Option<Batch>,
    /// When to write again, after a write that failed.
    again: Option<Millis>,
}

/// What an account owes storage for a guild it founded.
#[derive(Debug, Default)]
struct Payment {
    /// Its last save since, which is its last word once its character left
    /// the game.
    held: Option<Save>,
    /// Whether the write under way has all it paid for.
    written: bool,
}

/// What one write holds.
#[derive(Debug, Default)]
struct Batch {
    changed: BTreeSet<GuildId>,
    gone: BTreeSet<GuildId>,
    /// The accounts of those who paid, with how often the character in it
    /// was saved by then.
    paid: BTreeMap<AccountId, u64>,
}

/// Whether `name` may be a guild's: 2 to 12 letters and digits.
pub fn valid_guild_name(name: &str) -> bool {
    NAME.contains(&name.len()) && name.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// Whether `name` may be a rank's: 1 to 12 letters and digits, and single
/// spaces between them.
pub fn valid_rank_name(name: &str) -> bool {
    (1..=MAX_RANK_NAME).contains(&name.len())
        && name
            .split(' ')
            .all(|word| !word.is_empty() && word.bytes().all(|b| b.is_ascii_alphanumeric()))
}

/// Whether `text` may be a message on a board: 1 to 50 characters, none
/// that is a control character.
pub fn valid_guild_post(text: &str) -> bool {
    (1..=MAX_POST).contains(&text.chars().count()) && !text.chars().any(char::is_control)
}

/// The ranks a new guild has.
fn usual_ranks() -> [StoredRank; GUILD_RANKS as usize] {
    std::array::from_fn(|place| {
        let (name, rights) = if place == 0 {
            ("Leader", rights::ALL)
        } else {
            ("Member", 0)
        };
        StoredRank {
            name: name.to_owned(),
            rights,
        }
    })
}

impl Guild {
    /// The guild storage kept: with all its ranks, one leader, and nothing
    /// out of bounds, whatever storage held. `None` without a member.
    fn from_stored(stored: StoredGuild) -> Option<Self> {
        let mut ranks = usual_ranks();
        for (rank, kept) in ranks.iter_mut().zip(stored.ranks) {
            rank.rights = kept.rights & rights::ALL;
            if valid_rank_name(&kept.name) {
                rank.name = kept.name;
            }
        }
        if let Some(first) = ranks.first_mut() {
            first.rights = rights::ALL;
        }
        let mut stored_members = stored.members;
        stored_members.sort_by_key(|member| (member.rank, member.character));
        let members: BTreeMap<u16, Member> = (1..)
            .zip(stored_members)
            .map(|(number, kept)| {
                let rank = if number == 1 {
                    LEADER
                } else {
                    kept.rank.clamp(LEADER + 1, GUILD_RANKS)
                };
                let member = Member {
                    character: kept.character,
                    name: kept.name,
                    class: kept.class,
                    level: kept.level,
                    rank,
                    conn: None,
                };
                (number, member)
            })
            .collect();
        let last = *members.last_key_value()?.0;
        let mut posts = stored.posts;
        posts.sort_by_key(|post| post.id);
        posts.drain(..posts.len().saturating_sub(GUILD_POSTS));
        let mark = if stored.mark.len() == GUILD_MARK {
            stored.mark
        } else {
            Vec::new()
        };
        Some(Self {
            name: stored.name,
            ranks,
            members,
            last,
            last_post: posts.last().map_or(0, |post| post.id),
            posts,
            mark,
        })
    }

    /// As storage keeps it.
    fn to_store(&self, id: GuildId) -> StoredGuild {
        StoredGuild {
            id,
            name: self.name.clone(),
            ranks: self.ranks.to_vec(),
            members: self
                .members
                .values()
                .map(|member| StoredGuildMember {
                    character: member.character,
                    name: member.name.clone(),
                    class: member.class,
                    level: member.level,
                    rank: member.rank,
                })
                .collect(),
            posts: self.posts.clone(),
            mark: self.mark.clone(),
        }
    }

    /// The connections of its members in the game.
    fn conns(&self) -> Vec<ConnId> {
        self.members.values().filter_map(|m| m.conn).collect()
    }

    /// Whether member `number` may do all of `what` ([`rights`]).
    fn may(&self, number: u16, what: u8) -> bool {
        self.members
            .get(&number)
            .and_then(|member| self.rank(member.rank))
            .is_some_and(|rank| rank.rights & what == what)
    }

    /// Whether member `number` leads it.
    fn led_by(&self, number: u16) -> bool {
        self.members.get(&number).is_some_and(|m| m.rank == LEADER)
    }

    /// Rank `number`, 1 to [`GUILD_RANKS`].
    fn rank(&self, number: u8) -> Option<&StoredRank> {
        self.ranks.get(usize::from(number).checked_sub(1)?)
    }

    /// Puts `member` into it under a number nobody in it has.
    fn add(&mut self, member: Member) -> u16 {
        loop {
            self.last = self.last.wrapping_add(1);
            if self.last != 0 && !self.members.contains_key(&self.last) {
                self.members.insert(self.last, member);
                return self.last;
            }
        }
    }

    /// Its board, as GuildBoard tells it.
    fn board(&self) -> ServerMessage {
        let posts = self.posts.iter().rev().map(|post| GuildPost {
            post: post.id,
            writer: post.name.clone(),
            text: post.text.clone(),
            announcement: post.announcement,
        });
        ServerMessage::GuildBoard(GuildBoard {
            posts: posts.collect(),
        })
    }
}

/// Member `number`, as GuildMember tells it.
fn told(number: u16, member: &Member) -> GuildMember {
    GuildMember {
        member: number,
        name: member.name.clone(),
        class: member.class,
        level: member.level,
        rank: member.rank,
        online: member.conn.is_some(),
    }
}

/// A rank, as GuildRank tells it.
fn told_rank(rank: &StoredRank) -> msg::GuildRank {
    msg::GuildRank {
        name: rank.name.clone(),
        rights: rank.rights,
    }
}

impl Server {
    /// The same server, with the guilds storage kept. A member another guild
    /// has already is left out. A guild without a member, as deleted
    /// accounts may leave one, ends: storage forgets it, and its name is
    /// free again. Nobody is online yet: no messages.
    #[must_use]
    pub fn with_guilds(mut self, guilds: Vec<StoredGuild>) -> Self {
        for mut stored in guilds {
            let id = stored.id;
            if id == 0 || self.guilds.contains_key(&id) {
                continue;
            }
            self.last_guild = self.last_guild.max(id);
            stored
                .members
                .retain(|member| !self.guild_members.contains_key(&member.character));
            let Some(guild) = Guild::from_stored(stored) else {
                self.guild_writes.gone.insert(id);
                continue;
            };
            for (number, member) in &guild.members {
                self.guild_members.insert(member.character, (id, *number));
            }
            self.guilds.insert(id, guild);
        }
        self
    }

    /// The guilds as storage keeps them, by number.
    pub fn guilds(&self) -> Vec<StoredGuild> {
        self.guilds
            .iter()
            .map(|(id, guild)| guild.to_store(*id))
            .collect()
    }

    // Who is in what.

    /// The guild of the player on `conn` and its number there.
    fn guild_of(&self, conn: ConnId) -> Option<(GuildId, u16)> {
        let character = self.player(conn)?.character.id;
        self.guild_members.get(&character).copied()
    }

    /// The guild of the player on `conn`, as EntityInfo tells it: 0 for
    /// none.
    pub(super) fn guild_shown(&self, conn: ConnId) -> u32 {
        self.guild_of(conn).map_or(0, |(id, _)| id)
    }

    /// The name of character `character`'s guild; empty for none.
    pub(super) fn guild_name(&self, character: u32) -> String {
        self.guild_members
            .get(&character)
            .and_then(|(id, _)| self.guilds.get(id))
            .map(|guild| guild.name.clone())
            .unwrap_or_default()
    }

    /// Tells the one on `to` the name and the mark of the guild of the
    /// player on `of`, unless it knows them: before it first hears that the
    /// player is in it.
    pub(super) fn show_guild(&mut self, of: ConnId, to: ConnId) {
        if let Some((id, _)) = self.guild_of(of) {
            let known = self
                .player_mut(to)
                .is_none_or(|player| !player.guilds_told.insert(id));
            if !known {
                self.send_guild_shown(id, to);
            }
        }
    }

    fn send_guild_shown(&mut self, id: GuildId, to: ConnId) {
        if let Some(guild) = self.guilds.get(&id) {
            let shown = GuildShown {
                guild: id,
                name: guild.name.clone(),
                mark: guild.mark.clone(),
            };
            self.send(to, ServerMessage::GuildShown(shown));
        }
    }

    /// The guild of the player on `conn` and its number there, when it sent
    /// `message` in the game (else its connection closes) and not too much
    /// else of its kind ([`crate::Config::guild_order_burst`]); in none,
    /// that is ignored.
    fn my_guild(
        &mut self,
        now: Millis,
        conn: ConnId,
        message: &'static str,
    ) -> Option<(GuildId, u16)> {
        if self.stage(conn) != Some(Stage::Game) {
            self.close(now, conn, "a guild message outside the game");
            return None;
        }
        let Some(mine) = self.guild_of(conn) else {
            self.event(Event::Ignored { conn, message });
            return None;
        };
        let (burst, window) = (
            self.config.guild_order_burst,
            self.config.guild_order_window,
        );
        let state = self.conns.get_mut(&conn)?;
        state.guild_ordered_at.retain(|at| now.since(*at) < window);
        if state.guild_ordered_at.len() >= burst {
            self.guild_notice(conn, "", notice::TOO_MANY);
            return None;
        }
        state.guild_ordered_at.push(now);
        Some(mine)
    }

    /// As [`Self::my_guild`], for what takes `right` ([`rights`]).
    fn my_guild_with(
        &mut self,
        now: Millis,
        conn: ConnId,
        message: &'static str,
        right: u8,
    ) -> Option<(GuildId, u16)> {
        let (id, number) = self.my_guild(now, conn, message)?;
        if self.guilds.get(&id).is_some_and(|g| g.may(number, right)) {
            return Some((id, number));
        }
        self.guild_notice(conn, "", notice::NO_RIGHT);
        None
    }

    /// As [`Self::my_guild`], for what only its leader may.
    fn my_led_guild(
        &mut self,
        now: Millis,
        conn: ConnId,
        message: &'static str,
    ) -> Option<(GuildId, u16)> {
        let (id, number) = self.my_guild(now, conn, message)?;
        if self.guilds.get(&id).is_some_and(|g| g.led_by(number)) {
            return Some((id, number));
        }
        self.guild_notice(conn, "", notice::NO_RIGHT);
        None
    }

    fn guild_notice(&mut self, conn: ConnId, name: &str, notice: u8) {
        let name = name.to_owned();
        self.send(
            conn,
            ServerMessage::GuildNotice(GuildNotice { name, notice }),
        );
    }

    /// Sends `message` to the members of guild `id` in the game.
    fn tell_guild(&mut self, id: GuildId, message: &ServerMessage) {
        let conns = self.guilds.get(&id).map(Guild::conns).unwrap_or_default();
        for conn in conns {
            self.send(conn, message.clone());
        }
    }

    /// Tells the members of guild `id` in the game of member `number` as it
    /// is now, but the one on `besides`.
    fn tell_guild_member(&mut self, id: GuildId, number: u16, besides: Option<ConnId>) {
        let Some(guild) = self.guilds.get(&id) else {
            return;
        };
        let Some(member) = guild.members.get(&number).map(|m| told(number, m)) else {
            return;
        };
        for conn in guild.conns() {
            if besides != Some(conn) {
                let member = member.clone();
                let changed = GuildMemberChanged { member };
                self.send(conn, ServerMessage::GuildMemberChanged(changed));
            }
        }
    }

    /// The player on `conn` gets its whole guild, and its board.
    fn send_guild(&mut self, conn: ConnId) {
        self.show_guild(conn, conn);
        let most = self.content.guilds().rules().members;
        let Some((id, you)) = self.guild_of(conn) else {
            return;
        };
        let Some(guild) = self.guilds.get(&id) else {
            return;
        };
        let whole = msg::Guild {
            guild: id,
            you,
            most,
            ranks: guild.ranks.iter().map(told_rank).collect(),
            members: guild.members.iter().map(|(n, m)| told(*n, m)).collect(),
        };
        let board = guild.board();
        self.send(conn, ServerMessage::Guild(whole));
        self.send(conn, board);
    }

    // Founding.

    /// Registrar `vid` was talked to: who is in no guild may found one, in
    /// place of any shop or storeroom open. Who is in one is told so, and
    /// what is open stays, as at a smith.
    pub(super) fn offer_guild(&mut self, now: Millis, conn: ConnId, vid: u32) {
        if self.guild_of(conn).is_some() {
            self.guild_notice(conn, "", notice::IN_GUILD);
            return;
        }
        self.close_storeroom(now, conn);
        if let Some(player) = self.player_mut(conn) {
            player.shop = None;
        }
        let rules = self.content.guilds().rules();
        let offer = GuildOffer {
            vid,
            level: rules.level,
            gold: rules.gold,
        };
        self.send(conn, ServerMessage::GuildOffer(offer));
    }

    /// Whether the player on `conn` is alive and sees registrar `vid` within
    /// [`crate::Config::shop_reach`].
    fn near_registrar(&self, now: Millis, conn: ConnId, vid: u32) -> bool {
        let Some(player) = self.player(conn) else {
            return false;
        };
        let Some(npc) = self.mobs.get(&vid) else {
            return false;
        };
        player.alive()
            && player.seen.contains(&vid)
            && self.content.guilds().is_registrar(npc.vnum())
            && within(
                player.position(now),
                npc.position(now),
                self.config.shop_reach,
            )
    }

    /// Why the player on `conn` may not found a guild called `name`.
    fn why_no_guild(&self, conn: ConnId, name: &str) -> Option<u8> {
        let rules = self.content.guilds().rules();
        let character = &self.player(conn)?.character;
        let taken = || {
            let mut guilds = self.guilds.values();
            guilds.any(|guild| guild.name.eq_ignore_ascii_case(name))
        };
        // One whose trade isn't in storage yet is stored with whom it
        // traded, and not with a guild.
        let bound = || {
            let account = self.account_of(conn);
            account.is_some_and(|account| self.bonded.contains_key(&account))
        };
        if self.guild_of(conn).is_some() {
            Some(notice::IN_GUILD)
        } else if character.level < rules.level {
            Some(notice::LOW_LEVEL)
        } else if !valid_guild_name(name) {
            Some(notice::BAD_NAME)
        } else if taken() {
            Some(notice::NAME_TAKEN)
        } else if character.gold < rules.gold {
            Some(notice::LITTLE_GOLD)
        } else if bound() {
            Some(notice::NOT_NOW)
        } else {
            None
        }
    }

    /// FoundGuild: at a registrar near enough, everything checked again.
    /// The gold goes, and the guild and who paid for it are stored together.
    pub(super) fn found_guild(&mut self, now: Millis, conn: ConnId, found: FoundGuild) {
        if self.stage(conn) != Some(Stage::Game) {
            self.close(now, conn, "a guild message outside the game");
            return;
        }
        if !self.near_registrar(now, conn, found.vid) {
            self.event(Event::Ignored {
                conn,
                message: "FoundGuild",
            });
            return;
        }
        if self.is_trading(conn) {
            self.info(conn, "Finish or close your trade first.");
            return;
        }
        if let Some(why) = self.why_no_guild(conn, &found.name) {
            self.guild_notice(conn, "", why);
            return;
        }
        let cost = self.content.guilds().rules().gold;
        let Some(player) = self.player_mut(conn) else {
            return;
        };
        player.character.gold = player.character.gold.saturating_sub(cost);
        self.send_points(conn);
        loop {
            self.last_guild = self.last_guild.wrapping_add(1);
            if self.last_guild != 0 && !self.guilds.contains_key(&self.last_guild) {
                break;
            }
        }
        let id = self.last_guild;
        self.guilds.insert(
            id,
            Guild {
                name: found.name,
                ranks: usual_ranks(),
                members: BTreeMap::new(),
                last: 0,
                posts: Vec::new(),
                last_post: 0,
                mark: Vec::new(),
            },
        );
        if let Some(account) = self.account_of(conn) {
            let payment = self.guild_writes.unpaid.entry(account).or_default();
            payment.written = false;
        }
        self.join_guild(conn, id, LEADER);
    }

    // Inviting and answering.

    /// Why `guest` may not join guild `id` over the player on `asker`, if it
    /// may not.
    fn why_not_in(&self, id: GuildId, asker: ConnId, guest: ConnId) -> Option<u8> {
        let empire = |conn| self.player(conn).map(|player| player.character.empire);
        let most = usize::from(self.content.guilds().rules().members);
        let size = self.guilds.get(&id).map_or(most, |g| g.members.len());
        if self.guild_of(guest).is_some() {
            Some(notice::IN_GUILD)
        } else if empire(asker) != empire(guest) {
            Some(notice::OTHER_EMPIRE)
        } else {
            (size >= most).then_some(notice::FULL)
        }
    }

    /// InviteToGuild: a player we see, in no guild and of our empire, for
    /// who has the right. One invited by us already is not asked twice.
    pub(super) fn invite_to_guild(&mut self, now: Millis, conn: ConnId, vid: u32) {
        let other = self.player_seen(conn, vid);
        let pair = other.and_then(|c| Some((c, self.named(c)?, self.named(conn)?)));
        if let Some((_, them, me)) = &pair
            && self.guild_asks.contains_key(&(them.0, me.0))
        {
            self.guild_notice(conn, &them.1, notice::INVITED);
            return;
        }
        let Some((id, _)) = self.my_guild_with(now, conn, "InviteToGuild", rights::INVITE) else {
            return;
        };
        let (burst, window) = (self.config.guild_ask_burst, self.config.guild_ask_window);
        let Some(state) = self.conns.get_mut(&conn) else {
            return;
        };
        state.guild_asked_at.retain(|at| now.since(*at) < window);
        if state.guild_asked_at.len() >= burst {
            self.guild_notice(conn, "", notice::TOO_MANY);
            return;
        }
        state.guild_asked_at.push(now);
        let Some((other, them, me)) = pair else {
            self.guild_notice(conn, "", notice::NOT_FOUND);
            return;
        };
        let waiting = || {
            let asks = self.guild_asks.keys();
            asks.filter(|(asked, _)| *asked == them.0).count()
        };
        let refusal = self.why_not_in(id, conn, other).or_else(|| {
            if self.refuses(other, refusals::GUILDS) {
                Some(notice::REFUSED)
            } else {
                (waiting() >= self.config.max_guild_asks).then_some(notice::TOO_MANY)
            }
        });
        if let Some(refusal) = refusal {
            self.guild_notice(conn, &them.1, refusal);
            return;
        }
        let ask = GuildAsk {
            asked: other,
            asker: conn,
            guild: id,
            expires: now.plus(self.config.guild_ask_time),
        };
        self.guild_asks.insert((them.0, me.0), ask);
        let guild = self.guild_name(me.0);
        let asked = GuildAsked { name: me.1, guild };
        self.send(other, ServerMessage::GuildAsked(asked));
        self.guild_notice(conn, &them.1, notice::INVITED);
    }

    /// The number and the name of the character on `conn`, in the game.
    fn named(&self, conn: ConnId) -> Option<(u32, String)> {
        if self.stage(conn) != Some(Stage::Game) {
            return None;
        }
        let character = &self.player(conn)?.character;
        Some((character.id, character.name.clone()))
    }

    /// AnswerGuild: a player that invited us must be waiting for it, else we
    /// get `ENDED` (our question is out of date). Declining tells it;
    /// accepting is checked again from scratch.
    pub(super) fn answer_guild(&mut self, now: Millis, conn: ConnId, answer: AnswerGuild) {
        if self.stage(conn) != Some(Stage::Game) {
            self.close(now, conn, "a guild answer outside the game");
            return;
        }
        let Some(me) = self.named(conn) else {
            return;
        };
        let ask = self
            .in_game(&answer.name)
            .and_then(|c| self.named(c))
            .and_then(|(asker, name)| Some((self.guild_asks.remove(&(me.0, asker))?, name)));
        let Some((ask, asker)) = ask else {
            self.guild_notice(conn, &answer.name, notice::ENDED);
            return;
        };
        if !answer.accept {
            self.guild_notice(ask.asker, &me.1, notice::DECLINED);
            return;
        }
        // Who asked may have lost the right since, and both may be in
        // another guild.
        let still = self.guild_of(ask.asker).is_some_and(|(id, number)| {
            id == ask.guild
                && self
                    .guilds
                    .get(&id)
                    .is_some_and(|guild| guild.may(number, rights::INVITE))
        });
        let refusal = if still {
            self.why_not_in(ask.guild, ask.asker, conn)
        } else {
            Some(notice::ENDED)
        };
        match refusal {
            None => self.join_guild(conn, ask.guild, GUILD_RANKS),
            Some(refusal) => {
                // That we are in a guild is no news of another to us.
                let ours = if refusal == notice::IN_GUILD {
                    ""
                } else {
                    &asker
                };
                self.guild_notice(conn, ours, refusal);
                let theirs = match refusal {
                    notice::ENDED => notice::UNANSWERED,
                    refusal => refusal,
                };
                self.guild_notice(ask.asker, &me.1, theirs);
            }
        }
    }

    /// Ends the invitations `which` picks by (asked, asker) and what they
    /// are: each side in the game hears of it by the other's name, but the
    /// one `leaving`.
    fn end_guild_asks(
        &mut self,
        leaving: Option<ConnId>,
        which: impl Fn((u32, u32), &GuildAsk) -> bool,
    ) {
        let ended: Vec<GuildAsk> = self
            .guild_asks
            .extract_if(.., |key, ask| which(*key, ask))
            .map(|(_, ask)| ask)
            .collect();
        for ask in ended {
            let (Some(asked), Some(asker)) = (self.named(ask.asked), self.named(ask.asker)) else {
                continue;
            };
            if leaving != Some(ask.asker) {
                self.guild_notice(ask.asker, &asked.1, notice::UNANSWERED);
            }
            if leaving != Some(ask.asked) {
                self.guild_notice(ask.asked, &asker.1, notice::ENDED);
            }
        }
    }

    // Joining and leaving.

    /// The player on `conn`, in no guild, joins guild `id` with `rank`.
    fn join_guild(&mut self, conn: ConnId, id: GuildId, rank: u8) {
        let Some(character) = self.player(conn).map(|player| &player.character) else {
            return;
        };
        let member = Member {
            character: character.id,
            name: character.name.clone(),
            class: character.class,
            level: character.level,
            rank,
            conn: Some(conn),
        };
        let joins = member.character;
        let Some(guild) = self.guilds.get_mut(&id) else {
            return;
        };
        let number = guild.add(member);
        self.guild_members.insert(joins, (id, number));
        self.guild_writes.changed.insert(id);
        self.event(Event::GuildJoined {
            guild: id,
            character: joins,
            founded: rank == LEADER,
        });
        self.end_guild_asks(None, |(asked, _), _| asked == joins);
        self.tell_guild_member(id, number, Some(conn));
        self.send_guild(conn);
        self.send_update(conn);
    }

    /// LeaveGuild: a member leaves. The leader can't: it disbands the guild,
    /// or hands it on first.
    pub(super) fn leave_guild(&mut self, now: Millis, conn: ConnId) {
        let Some((id, number)) = self.my_guild(now, conn, "LeaveGuild") else {
            return;
        };
        if self.guilds.get(&id).is_some_and(|g| g.led_by(number)) {
            self.guild_notice(conn, "", notice::LEADS);
            return;
        }
        self.part_with_guild(id, number, ending::LEFT);
    }

    /// RemoveFromGuild: a member goes, in the game or not, but never the
    /// leader, nor by its own order.
    pub(super) fn remove_from_guild(&mut self, now: Millis, conn: ConnId, member: u16) {
        let mine = self.my_guild_with(now, conn, "RemoveFromGuild", rights::REMOVE);
        let Some((id, number)) = mine else {
            return;
        };
        let guild = self.guilds.get(&id);
        if number != member
            && guild.is_some_and(|g| g.members.contains_key(&member) && !g.led_by(member))
        {
            self.part_with_guild(id, member, ending::REMOVED);
        } else {
            self.event(Event::Ignored {
                conn,
                message: "RemoveFromGuild",
            });
        }
    }

    /// Member `number` of guild `id`, not its leader, goes for `reason`.
    fn part_with_guild(&mut self, id: GuildId, number: u16, reason: u8) {
        let Some(member) = self
            .guilds
            .get_mut(&id)
            .and_then(|guild| guild.members.remove(&number))
        else {
            return;
        };
        self.guild_writes.changed.insert(id);
        let removed = reason == ending::REMOVED;
        let left = GuildMemberLeft {
            member: number,
            removed,
        };
        self.tell_guild(id, &ServerMessage::GuildMemberLeft(left));
        self.forget_guild_member(id, &member, reason);
    }

    /// `member` of guild `id` is in it no more: it hears why and shows as a
    /// player in no guild, and its invitations end.
    fn forget_guild_member(&mut self, id: GuildId, member: &Member, reason: u8) {
        let character = member.character;
        self.guild_members.remove(&character);
        self.event(Event::GuildLeft {
            guild: id,
            character,
        });
        self.end_guild_asks(None, |(_, asker), _| asker == character);
        if let Some(conn) = member.conn {
            self.send(conn, ServerMessage::GuildEnded(GuildEnded { reason }));
            self.send_update(conn);
        }
    }

    /// DisbandGuild: the guild ends for all its members.
    pub(super) fn disband_guild(&mut self, now: Millis, conn: ConnId) {
        let Some((id, _)) = self.my_led_guild(now, conn, "DisbandGuild") else {
            return;
        };
        let Some(guild) = self.guilds.remove(&id) else {
            return;
        };
        self.guild_writes.changed.remove(&id);
        self.guild_writes.gone.insert(id);
        for member in guild.members.values() {
            self.forget_guild_member(id, member, ending::DISBANDED);
        }
    }

    // The leader's orders, the board and the mark.

    /// SetMemberRank: the leader gives a member another rank. The leader's
    /// own hands the guild on: the old one has the lowest then.
    pub(super) fn set_member_rank(&mut self, now: Millis, conn: ConnId, member: u16, rank: u8) {
        let Some((id, number)) = self.my_led_guild(now, conn, "SetMemberRank") else {
            return;
        };
        let guild = self.guilds.get_mut(&id);
        let changes = guild
            .filter(|_| member != number && (LEADER..=GUILD_RANKS).contains(&rank))
            .and_then(|guild| {
                let theirs = guild.members.get_mut(&member)?;
                let changes = theirs.rank != rank;
                theirs.rank = rank;
                if rank == LEADER
                    && let Some(mine) = guild.members.get_mut(&number)
                {
                    mine.rank = GUILD_RANKS;
                }
                Some(changes)
            });
        match changes {
            Some(true) => {}
            Some(false) => return,
            None => {
                self.event(Event::Ignored {
                    conn,
                    message: "SetMemberRank",
                });
                return;
            }
        }
        self.guild_writes.changed.insert(id);
        self.tell_guild_member(id, member, None);
        if rank == LEADER {
            self.tell_guild_member(id, number, None);
        }
    }

    /// SetGuildRank: the leader names a rank and says what it may do; its
    /// own keeps every right.
    pub(super) fn set_guild_rank(&mut self, now: Millis, conn: ConnId, set: SetGuildRank) {
        let Some((id, _)) = self.my_led_guild(now, conn, "SetGuildRank") else {
            return;
        };
        if !valid_rank_name(&set.name) {
            self.guild_notice(conn, "", notice::BAD_NAME);
            return;
        }
        let place = usize::from(set.rank).checked_sub(1);
        let rank = place.and_then(|place| self.guilds.get_mut(&id)?.ranks.get_mut(place));
        let Some(rank) = rank else {
            self.event(Event::Ignored {
                conn,
                message: "SetGuildRank",
            });
            return;
        };
        let now = StoredRank {
            name: set.name,
            rights: if set.rank == LEADER {
                rights::ALL
            } else {
                set.rights & rights::ALL
            },
        };
        if *rank == now {
            return;
        }
        *rank = now.clone();
        self.guild_writes.changed.insert(id);
        let changed = GuildRankChanged {
            rank: set.rank,
            now: told_rank(&now),
        };
        self.tell_guild(id, &ServerMessage::GuildRankChanged(changed));
    }

    /// PostToGuild: any member writes on the board, an announcement with the
    /// right. Past [`GUILD_POSTS`] the oldest goes.
    pub(super) fn post_to_guild(&mut self, now: Millis, conn: ConnId, post: PostToGuild) {
        let right = if post.announcement {
            rights::ANNOUNCE
        } else {
            0
        };
        let Some((id, _)) = self.my_guild_with(now, conn, "PostToGuild", right) else {
            return;
        };
        let text = post.text.trim();
        let writer = self.named(conn);
        let guild = self.guilds.get_mut(&id);
        let (true, Some((writer, name)), Some(guild)) = (valid_guild_post(text), writer, guild)
        else {
            self.event(Event::Ignored {
                conn,
                message: "PostToGuild",
            });
            return;
        };
        guild.last_post = guild.last_post.wrapping_add(1);
        guild.posts.push(StoredPost {
            id: guild.last_post,
            writer,
            name,
            text: text.to_owned(),
            announcement: post.announcement,
        });
        let over = guild.posts.len().saturating_sub(GUILD_POSTS);
        guild.posts.drain(..over);
        let board = guild.board();
        self.guild_writes.changed.insert(id);
        self.tell_guild(id, &board);
    }

    /// RemoveGuildPost: our own, or any as the leader.
    pub(super) fn remove_guild_post(&mut self, now: Millis, conn: ConnId, post: u32) {
        let Some((id, number)) = self.my_guild(now, conn, "RemoveGuildPost") else {
            return;
        };
        let me = self.named(conn).map(|(character, _)| character);
        let Some(guild) = self.guilds.get_mut(&id) else {
            return;
        };
        let leads = guild.led_by(number);
        let Some(place) = guild.posts.iter().position(|p| p.id == post) else {
            // Someone else took it away first: its board is on its way.
            self.event(Event::Ignored {
                conn,
                message: "RemoveGuildPost",
            });
            return;
        };
        if !leads && guild.posts.get(place).map(|p| p.writer) != me {
            self.guild_notice(conn, "", notice::NO_RIGHT);
            return;
        }
        guild.posts.remove(place);
        let board = guild.board();
        self.guild_writes.changed.insert(id);
        self.tell_guild(id, &board);
    }

    /// SetGuildMark: everyone who knows the guild hears of its new mark.
    pub(super) fn set_guild_mark(&mut self, now: Millis, conn: ConnId, mark: Vec<u8>) {
        let mine = self.my_guild_with(now, conn, "SetGuildMark", rights::ANNOUNCE);
        let Some((id, _)) = mine else {
            return;
        };
        let guild = self.guilds.get_mut(&id);
        let Some(guild) = guild.filter(|_| mark.is_empty() || mark.len() == GUILD_MARK) else {
            self.event(Event::Ignored {
                conn,
                message: "SetGuildMark",
            });
            return;
        };
        if guild.mark == mark {
            return;
        }
        guild.mark = mark;
        self.guild_writes.changed.insert(id);
        let knowing: Vec<ConnId> = self
            .conns
            .iter()
            .filter(|(_, state)| {
                state.stage == Stage::Game
                    && state
                        .player
                        .as_ref()
                        .is_some_and(|player| player.guilds_told.contains(&id))
            })
            .map(|(other, _)| *other)
            .collect();
        for other in knowing {
            self.send_guild_shown(id, other);
        }
    }

    /// A line of a guild's chat goes to its members in the game.
    pub(super) fn guild_chat(&mut self, conn: ConnId, line: &Chat) {
        match self.guild_of(conn) {
            Some((id, _)) => self.tell_guild(id, &ServerMessage::Chat(line.clone())),
            None => self.info(conn, "You are in no guild."),
        }
    }

    // Coming, going and growing.

    /// The player on `conn` entered the game: its guild hears of it, and it
    /// gets the guild.
    pub(super) fn guild_entered(&mut self, conn: ConnId) {
        let Some((id, number)) = self.guild_of(conn) else {
            return;
        };
        let level = self.player(conn).map(|player| player.character.level);
        let guild = self.guilds.get_mut(&id);
        let Some(member) = guild.and_then(|guild| guild.members.get_mut(&number)) else {
            return;
        };
        member.conn = Some(conn);
        member.level = level.unwrap_or(member.level);
        self.tell_guild_member(id, number, Some(conn));
        self.send_guild(conn);
    }

    /// The player on `conn` leaves the game: the invitations it made or was
    /// asked end, and its guild hears that it went.
    pub(super) fn guild_left_game(&mut self, conn: ConnId) {
        let Some((me, _)) = self.named(conn) else {
            return;
        };
        self.end_guild_asks(Some(conn), |(asked, asker), _| asked == me || asker == me);
        let Some((id, number)) = self.guild_of(conn) else {
            return;
        };
        let guild = self.guilds.get_mut(&id);
        if let Some(member) = guild.and_then(|guild| guild.members.get_mut(&number)) {
            member.conn = None;
        }
        self.tell_guild_member(id, number, None);
    }

    /// The player on `conn` has another level: its guild hears of it. (The
    /// level is stored with the character.)
    pub(super) fn guild_levelled(&mut self, conn: ConnId) {
        let Some((id, number)) = self.guild_of(conn) else {
            return;
        };
        let level = self.player(conn).map(|player| player.character.level);
        let guild = self.guilds.get_mut(&id);
        if let Some(member) = guild.and_then(|guild| guild.members.get_mut(&number))
            && let Some(level) = level.filter(|level| *level != member.level)
        {
            member.level = level;
            self.tell_guild_member(id, number, None);
        }
    }

    /// Invitations whose time is up end.
    pub(super) fn guild_tick(&mut self, now: Millis) {
        self.end_guild_asks(None, |_, ask| now >= ask.expires);
    }

    // Storage.

    /// Hands storage what changed since the last write, once that has
    /// landed: every guild that changed and who still owes for one, all at
    /// once.
    /// Called after every step.
    pub(super) fn write_guilds(&mut self, now: Millis) {
        let writes = &mut self.guild_writes;
        let waits = writes.under_way.is_some() || writes.again.is_some_and(|again| now < again);
        let nothing =
            writes.changed.is_empty() && writes.gone.is_empty() && writes.unpaid.is_empty();
        if waits || nothing {
            return;
        }
        writes.again = None;
        let mut batch = Batch {
            changed: std::mem::take(&mut writes.changed),
            gone: std::mem::take(&mut writes.gone),
            paid: BTreeMap::new(),
        };
        let guilds: Vec<StoredGuild> = batch
            .changed
            .iter()
            .filter_map(|id| Some(self.guilds.get(id)?.to_store(*id)))
            .collect();
        let mut saves = Vec::new();
        let unpaid: Vec<AccountId> = self.guild_writes.unpaid.keys().copied().collect();
        for account in unpaid {
            // As it is now in the game, else as it left.
            let playing = self.online.get(&account).copied();
            let playing = playing.filter(|conn| self.stage(*conn) == Some(Stage::Game));
            let fresh = playing.and_then(|conn| self.save_of(now, conn));
            let Some(payment) = self.guild_writes.unpaid.get_mut(&account) else {
                continue;
            };
            payment.held = fresh.or(payment.held.take());
            payment.written = true;
            if let Some(save) = &payment.held {
                batch.paid.insert(account, save.character.saves);
                saves.push(save.clone());
            }
        }
        let what = StoreRequest::SaveGuilds {
            guilds,
            gone: batch.gone.iter().copied().collect(),
            saves,
        };
        self.guild_writes.under_way = Some(batch);
        self.store(Waiter::Guilds, what);
    }

    /// Whether `account` paid for a guild that isn't stored yet.
    pub(super) fn owes_guild(&self, account: AccountId) -> bool {
        self.guild_writes.unpaid.contains_key(&account)
    }

    /// Whether nothing may change hands between `both` now: what one paid
    /// for a guild isn't stored yet, and would be with what the other gets.
    pub(super) fn guild_binds(&self, both: [ConnId; 2]) -> bool {
        both.into_iter().any(|conn| {
            let account = self.account_of(conn);
            account.is_some_and(|account| self.owes_guild(account))
        })
    }

    /// Keeps `save` back when its account paid for a guild that isn't
    /// stored yet: the guilds' next write has it. Else gives it back.
    pub(super) fn hold_for_guild(&mut self, save: Save) -> Option<Save> {
        let Some(payment) = self.guild_writes.unpaid.get_mut(&save.account) else {
            return Some(save);
        };
        payment.held = Some(save);
        None
    }

    /// The write under way landed: who paid for a guild in it owes nothing
    /// any more, and what was kept back of it since is saved. Or it failed:
    /// what was in it is written again then ([`crate::Config::save_again`]).
    pub(super) fn guilds_saved(&mut self, now: Millis, result: Result<(), StoreError>) {
        let writes = &mut self.guild_writes;
        let Some(batch) = writes.under_way.take() else {
            return;
        };
        if let Err(error) = result {
            let there = batch
                .changed
                .into_iter()
                .filter(|id| self.guilds.contains_key(id));
            writes.changed.extend(there);
            writes.gone.extend(batch.gone);
            writes.again = Some(now.plus(self.config.save_again));
            self.event(Event::StoreFailed {
                what: "keep the guilds",
                error: error.0,
            });
            return;
        }
        for (account, saves) in batch.paid {
            // One that founded another since still owes that.
            let writes = &mut self.guild_writes;
            if writes.unpaid.get(&account).is_none_or(|p| !p.written) {
                continue;
            }
            let held = writes.unpaid.remove(&account).and_then(|p| p.held);
            match held.filter(|save| save.character.saves > saves) {
                Some(save) => self.store_save(save),
                None => self.load_deferred(account),
            }
        }
    }

    /// Whether a write of guilds failed and waits to be made again.
    pub(super) fn guilds_wait(&self) -> bool {
        self.guild_writes.again.is_some()
    }

    /// The server is stopping: what a write that failed held is written once
    /// more now.
    pub(super) fn last_guilds(&mut self) {
        self.guild_writes.again = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_letters_and_digits() {
        for good in ["Ab", "Dragons", "0123456789AB"] {
            assert!(valid_guild_name(good), "{good}");
        }
        for bad in ["", "A", "0123456789ABC", "Two Words", "Über", "a-b", "a\n"] {
            assert!(!valid_guild_name(bad), "{bad:?}");
        }
        for good in ["A", "Old Guard", "a b c d e f"] {
            assert!(valid_rank_name(good), "{good}");
        }
        for bad in ["", " ", " A", "A ", "A  B", "0123456789 AB", "Ä", "a\tb"] {
            assert!(!valid_rank_name(bad), "{bad:?}");
        }
    }

    #[test]
    fn what_storage_held_wrong_is_put_right() {
        let member = |character, rank| StoredGuildMember {
            character,
            name: format!("C{character}"),
            class: 0,
            level: 30,
            rank,
        };
        let post = |id| StoredPost {
            id,
            writer: 1,
            name: "C1".to_owned(),
            text: "Hi".to_owned(),
            announcement: false,
        };
        let rank = |name: &str, rights| StoredRank {
            name: name.to_owned(),
            rights,
        };
        let stored = StoredGuild {
            id: 3,
            name: "Dragons".to_owned(),
            ranks: vec![rank("Chief", 0), rank("  ", 0xff)],
            // Two leaders, and a rank there isn't.
            members: vec![member(9, 99), member(7, 1), member(5, 1)],
            posts: (1..=14).rev().map(post).collect(),
            mark: vec![0; 5],
        };
        let guild = Guild::from_stored(stored).unwrap();
        assert_eq!(guild.ranks.len(), 15);
        assert_eq!(guild.ranks[0], rank("Chief", rights::ALL));
        assert_eq!(guild.ranks[1], rank("Member", rights::ALL));
        assert_eq!(guild.ranks[14], rank("Member", 0));
        let ranks: Vec<(u32, u8)> = guild
            .members
            .values()
            .map(|m| (m.character, m.rank))
            .collect();
        assert_eq!(ranks, [(5, 1), (7, 2), (9, 15)]);
        let posts: Vec<u32> = guild.posts.iter().map(|p| p.id).collect();
        assert_eq!(posts, (3..=14).collect::<Vec<u32>>());
        assert_eq!((guild.last_post, guild.mark.len()), (14, 0));
        // A guild nobody is in is none.
        let empty = StoredGuild {
            id: 4,
            name: "Nobody".to_owned(),
            ranks: Vec::new(),
            members: Vec::new(),
            posts: Vec::new(),
            mark: Vec::new(),
        };
        assert!(Guild::from_stored(empty).is_none());
    }
}
