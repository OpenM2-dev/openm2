//! Parties (`docs/specs/server/parties.md`): inviting and asking to join,
//! the leader's orders, who is near the leader and what that gives, and who
//! shares a kill, its gold and its loot. A party lives in memory only: it
//! ends with its last member's stay in the game.

use std::collections::BTreeMap;

use m2_content::{LEADERSHIP, ONE, skill_power};
use m2_protocol::profile::openm2::{
    AnswerParty, Chat, Party as WholeParty, PartyAsked, PartyEnded, PartyMember,
    PartyMemberChanged, PartyMemberHealth, PartyMemberLeft, PartyNotice, PartyRoles, PartyShare,
    ServerMessage,
};

use super::emotes::refusals;
use super::grid::within;
use super::skills::level_of;
use super::{Event, Holder, Server, Stage};
use crate::time::{ConnId, Millis};

/// The most members a Party message carries, and so the most a party has,
/// whatever [`crate::Config::max_party`] says.
pub const MAX_PARTY: usize = 8;

/// What a member is in its party (PartyMember's `role`).
pub(super) mod role {
    /// Without a role.
    pub const NONE: u8 = 0;
    /// The leader.
    pub const LEADER: u8 = 1;
    /// More attack.
    pub const ATTACKER: u8 = 2;
    /// More health.
    pub const TANK: u8 = 3;
    /// Its skills last longer.
    pub const BUFFER: u8 = 4;
    /// More mana.
    pub const SKILL_MASTER: u8 = 5;
    /// Attacks faster.
    pub const BERSERKER: u8 = 6;
    /// More defence.
    pub const DEFENDER: u8 = 7;
}

/// PartyNotice's notices (`parties.md`).
mod notice {
    /// Our invitation went out.
    pub const INVITED: u8 = 1;
    /// Our request to join went out, to the leader named.
    pub const ASKED_TO_JOIN: u8 = 2;
    /// Nobody we see is that player.
    pub const NOT_FOUND: u8 = 3;
    /// They are in a party.
    pub const IN_PARTY: u8 = 4;
    /// They are in none.
    pub const IN_NO_PARTY: u8 = 5;
    /// Only the leader invites.
    pub const NOT_LEADER: u8 = 6;
    /// The party is full.
    pub const FULL: u8 = 7;
    /// The levels are too far apart.
    pub const LEVELS_APART: u8 = 8;
    /// They are of another empire.
    pub const OTHER_EMPIRE: u8 = 9;
    /// Too many requests: ours in a short time, or waiting for them.
    pub const TOO_MANY: u8 = 10;
    /// They declined.
    pub const DECLINED: u8 = 11;
    /// Ours ended unanswered.
    pub const UNANSWERED: u8 = 12;
    /// Theirs to us ended.
    pub const ENDED: u8 = 13;
    /// The leader is out of the game.
    pub const LEADER_AWAY: u8 = 14;
    /// The role is not open, or another has it.
    pub const ROLE_NOT_OPEN: u8 = 15;
    /// They take no invitations, or no requests to join.
    pub const REFUSED: u8 = 16;
}

/// PartyEnded's reasons.
mod ending {
    /// The party ended.
    pub const ENDED: u8 = 0;
    /// We left it.
    pub const LEFT: u8 = 1;
    /// The leader sent us away.
    pub const SENT_AWAY: u8 = 2;
}

/// The chat kind of a party's lines (`chat.md`).
pub(super) const PARTY_CHAT: u8 = 3;

/// A party's number, given as it is made and to none after it.
pub(super) type PartyId = u32;

/// An invitation or a request to join waiting for its answer, under (the
/// asked character, the asker) in [`Server::party_asks`]. Both are in the
/// game while it waits.
#[derive(Debug, Clone, Copy)]
pub(super) struct PartyAsk {
    /// The asked player's connection.
    asked: ConnId,
    /// The asker's connection.
    asker: ConnId,
    /// True when the asker wants to join the asked one's party, false when
    /// it invites.
    join: bool,
    /// When it ends unanswered.
    expires: Millis,
}

/// A party.
#[derive(Debug)]
pub(super) struct Party {
    /// Its members by their numbers, in the order they joined.
    members: BTreeMap<u16, Member>,
    /// The leader's number.
    leader: u16,
    /// The last number given.
    last: u16,
    /// Its experience is shared evenly, not by level.
    even: bool,
    /// When it was made.
    since: Millis,
    /// Its members were told that they are together long enough for more
    /// experience.
    long: bool,
    /// The percent of experience more its kills give now.
    experience: u8,
    /// The number of the last member whose turn it was to own a drop.
    turn: u16,
    /// The roles its leader was last told it may give.
    open: Vec<u8>,
}

/// A member of a party.
#[derive(Debug, Clone)]
struct Member {
    character: u32,
    name: String,
    /// Its connection while it is in the game with that character.
    conn: Option<ConnId>,
    level: u8,
    /// Its health in percent, as last told.
    health: u8,
    role: u8,
    /// It is near the leader.
    near: bool,
    /// What its role gives it now.
    bonus: u16,
}

/// Who gets a part of a kill: a player on its own, or a party.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Claim {
    /// The player on this connection.
    Player(ConnId),
    /// This party's members near enough.
    Party(PartyId),
}

/// A character in the game, as parties know it.
struct Me {
    id: u32,
    name: String,
    level: u8,
    empire: u8,
    health: u8,
}

impl Party {
    /// The connections of its members in the game.
    fn conns(&self) -> Vec<ConnId> {
        self.members.values().filter_map(|m| m.conn).collect()
    }

    /// Its leader's connection while it is in the game.
    fn leader_conn(&self) -> Option<ConnId> {
        self.members.get(&self.leader)?.conn
    }

    /// The next number for a member: never one that a member has.
    fn next_number(&mut self) -> u16 {
        loop {
            self.last = self.last.wrapping_add(1);
            if self.last != 0 && !self.members.contains_key(&self.last) {
                return self.last;
            }
        }
    }

    /// Those it holds of `role` but member `besides`.
    fn holding(&self, role: u8, besides: u16) -> usize {
        self.members
            .iter()
            .filter(|(number, member)| **number != besides && member.role == role)
            .count()
    }
}

impl Server {
    // Who is in what.

    /// The party of the player on `conn` and its number there.
    fn party_of(&self, conn: ConnId) -> Option<(PartyId, u16)> {
        let character = self.player(conn)?.character.id;
        self.party_members.get(&character).copied()
    }

    /// Whether the player on `conn` is in a party.
    pub(super) fn in_party(&self, conn: ConnId) -> bool {
        self.party_of(conn).is_some()
    }

    /// Whether the two players are in one party.
    pub(super) fn same_party(&self, a: ConnId, b: ConnId) -> bool {
        let of = |conn| self.party_of(conn).map(|(party, _)| party);
        of(a).is_some_and(|party| of(b) == Some(party))
    }

    /// What the player on `conn` is in its party and what that gives it
    /// now, if anything.
    pub(super) fn party_bonus(&self, conn: ConnId) -> Option<(u8, u16)> {
        let (id, number) = self.party_of(conn)?;
        let member = self.parties.get(&id)?.members.get(&number)?;
        (member.bonus > 0).then_some((member.role, member.bonus))
    }

    /// The seconds the skills of the player on `conn` last longer: a
    /// buffer's.
    pub(super) fn longer_skills(&self, conn: ConnId) -> i64 {
        self.party_bonus(conn)
            .filter(|(role, _)| *role == role::BUFFER)
            .map_or(0, |(_, seconds)| i64::from(seconds))
    }

    /// The character the player on `conn` plays, in the game.
    fn party_me(&self, conn: ConnId) -> Option<Me> {
        if self.stage(conn) != Some(Stage::Game) {
            return None;
        }
        let player = self.player(conn)?;
        Some(Me {
            id: player.character.id,
            name: player.character.name.clone(),
            level: player.character.level,
            empire: player.character.empire,
            health: player.health_percent(),
        })
    }

    /// The members of party `id` in the game within `reach` of `at`, with
    /// their numbers.
    fn members_near(
        &self,
        id: PartyId,
        at: (i32, i32),
        reach: i32,
        now: Millis,
    ) -> Vec<(u16, ConnId)> {
        let Some(party) = self.parties.get(&id) else {
            return Vec::new();
        };
        party
            .members
            .iter()
            .filter_map(|(number, member)| Some((*number, member.conn?)))
            .filter(|(_, conn)| {
                self.player(*conn)
                    .is_some_and(|player| within(player.position(now), at, reach))
            })
            .collect()
    }

    // Asking and answering.

    /// Whether the player on `conn` may ask about parties now: in the game
    /// (else its connection closes), and not too often
    /// ([`crate::Config::party_ask_burst`]).
    fn may_ask_about_party(&mut self, now: Millis, conn: ConnId) -> bool {
        if self.stage(conn) != Some(Stage::Game) {
            self.close(now, conn, "a party request outside the game");
            return false;
        }
        let (burst, window) = (self.config.party_ask_burst, self.config.party_ask_window);
        let Some(state) = self.conns.get_mut(&conn) else {
            return false;
        };
        state.party_asked_at.retain(|at| now.since(*at) < window);
        if state.party_asked_at.len() >= burst {
            self.party_notice(conn, "", notice::TOO_MANY);
            return false;
        }
        state.party_asked_at.push(now);
        true
    }

    /// Whether what the player on `conn` asks of the one with `vid`, to
    /// join its party with `join` or else to come into ours, waits for an
    /// answer already: it hears so again, and it is no other request.
    fn asked_already(&mut self, conn: ConnId, vid: u32, join: bool) -> bool {
        let asked = self.player_seen(conn, vid).and_then(|other| {
            if !join {
                return Some(other);
            }
            let (id, _) = self.party_of(other)?;
            self.parties.get(&id)?.leader_conn()
        });
        let Some((them, me)) = asked
            .and_then(|c| self.party_me(c))
            .zip(self.party_me(conn))
        else {
            return false;
        };
        let waiting = self.party_asks.get(&(them.id, me.id));
        if waiting.is_none_or(|ask| ask.join != join) {
            return false;
        }
        let sent = if join {
            notice::ASKED_TO_JOIN
        } else {
            notice::INVITED
        };
        self.party_notice(conn, &them.name, sent);
        true
    }

    /// The other player with `vid` that the player on `conn` sees.
    pub(super) fn player_seen(&self, conn: ConnId, vid: u32) -> Option<ConnId> {
        let seen = self.player(conn)?.seen.contains(&vid);
        match self.vids.get(&vid) {
            Some(Holder::Player(other)) if seen && *other != conn => Some(*other),
            _ => None,
        }
    }

    /// Why `guest` may not join the party `leader` leads or would make, if
    /// it may not: of another empire, levels too far apart
    /// ([`crate::Config::party_levels`]), or no room.
    fn why_not_together(&self, leader: ConnId, guest: ConnId) -> Option<u8> {
        let (them, me) = (self.party_me(leader)?, self.party_me(guest)?);
        if them.empire != me.empire {
            return Some(notice::OTHER_EMPIRE);
        }
        if them.level.abs_diff(me.level) > self.config.party_levels {
            return Some(notice::LEVELS_APART);
        }
        let size = self
            .party_of(leader)
            .and_then(|(id, _)| self.parties.get(&id))
            .map_or(1, |party| party.members.len());
        (size >= self.config.max_party.min(MAX_PARTY)).then_some(notice::FULL)
    }

    /// Whether the player on `conn` may take someone in: it leads its party
    /// or is in none.
    fn may_lead(&self, conn: ConnId) -> bool {
        self.party_of(conn).is_none_or(|(id, number)| {
            self.parties
                .get(&id)
                .is_some_and(|party| party.leader == number)
        })
    }

    /// InviteToParty: a player we see, into the party we lead or one made
    /// with us when it accepts. One that waits for our answer is accepted
    /// by it; one invited already is not asked twice.
    pub(super) fn invite_to_party(&mut self, now: Millis, conn: ConnId, vid: u32) {
        if self.asked_already(conn, vid, false) || !self.may_ask_about_party(now, conn) {
            return;
        }
        let other = self.player_seen(conn, vid);
        let Some((other, them)) = other.and_then(|c| Some((c, self.party_me(c)?))) else {
            self.party_notice(conn, "", notice::NOT_FOUND);
            return;
        };
        let refusal = if !self.may_lead(conn) {
            Some(notice::NOT_LEADER)
        } else if self.in_party(other) {
            Some(notice::IN_PARTY)
        } else {
            self.why_not_together(conn, other)
        };
        if let Some(refusal) = refusal {
            self.party_notice(conn, &them.name, refusal);
            return;
        }
        self.ask_for_party(now, conn, other, false);
    }

    /// AskToJoinParty: the leader of the party a player we see is in, while
    /// we are in none. An invitation of that leader waiting is accepted by
    /// it.
    pub(super) fn ask_to_join_party(&mut self, now: Millis, conn: ConnId, vid: u32) {
        if self.asked_already(conn, vid, true) || !self.may_ask_about_party(now, conn) {
            return;
        }
        if self.in_party(conn) {
            self.event(Event::Ignored {
                conn,
                message: "AskToJoinParty",
            });
            return;
        }
        let other = self.player_seen(conn, vid);
        let Some((other, them)) = other.and_then(|c| Some((c, self.party_me(c)?))) else {
            self.party_notice(conn, "", notice::NOT_FOUND);
            return;
        };
        let party = self
            .party_of(other)
            .and_then(|(id, _)| self.parties.get(&id));
        let Some(party) = party else {
            self.party_notice(conn, &them.name, notice::IN_NO_PARTY);
            return;
        };
        let name = party
            .members
            .get(&party.leader)
            .map(|leader| leader.name.clone())
            .unwrap_or_default();
        let Some(leader) = party.leader_conn() else {
            self.party_notice(conn, &name, notice::LEADER_AWAY);
            return;
        };
        if let Some(refusal) = self.why_not_together(leader, conn) {
            self.party_notice(conn, &name, refusal);
            return;
        }
        self.ask_for_party(now, conn, leader, true);
    }

    /// The player on `asker` asks the one on `asked`, both in the game:
    /// with `join` to be let into its party, else to come into ours.
    fn ask_for_party(&mut self, now: Millis, asker: ConnId, asked: ConnId, join: bool) {
        let (Some(me), Some(them)) = (self.party_me(asker), self.party_me(asked)) else {
            return;
        };
        if let Some(theirs) = self.party_asks.remove(&(me.id, them.id)) {
            // They asked us first: asking them back accepts.
            let (leader, guest) = if theirs.join {
                (asker, asked)
            } else {
                (asked, asker)
            };
            if !self.let_in(now, asker, leader, guest) {
                // It is over all the same.
                self.party_notice(asker, &them.name, notice::ENDED);
            }
            return;
        }
        let sent = if join {
            notice::ASKED_TO_JOIN
        } else {
            notice::INVITED
        };
        let refused = if join {
            refusals::JOINING
        } else {
            refusals::INVITATIONS
        };
        if self.refuses(asked, refused) {
            self.party_notice(asker, &them.name, notice::REFUSED);
            return;
        }
        let waiting = self
            .party_asks
            .keys()
            .filter(|(asked, _)| *asked == them.id)
            .count();
        if waiting >= self.config.max_party_asks {
            self.party_notice(asker, &them.name, notice::TOO_MANY);
            return;
        }
        let expires = now.plus(self.config.party_ask_time);
        self.party_asks.insert(
            (them.id, me.id),
            PartyAsk {
                asked,
                asker,
                join,
                expires,
            },
        );
        let name = me.name;
        self.send(asked, ServerMessage::PartyAsked(PartyAsked { name, join }));
        self.party_notice(asker, &them.name, sent);
    }

    /// AnswerParty: a player that invited us, or asked to join our party,
    /// must be waiting for it, else we get `ENDED` (our question is out of
    /// date). Declining tells it; accepting is checked again from scratch.
    pub(super) fn answer_party(&mut self, now: Millis, conn: ConnId, answer: AnswerParty) {
        if self.stage(conn) != Some(Stage::Game) {
            self.close(now, conn, "a party answer outside the game");
            return;
        }
        let Some(me) = self.party_me(conn) else {
            return;
        };
        let ask = self
            .in_game(&answer.name)
            .and_then(|c| self.party_me(c))
            .and_then(|asker| self.party_asks.remove(&(me.id, asker.id)));
        let Some(ask) = ask else {
            self.party_notice(conn, &answer.name, notice::ENDED);
            return;
        };
        let (leader, guest) = if ask.join {
            (conn, ask.asker)
        } else {
            (ask.asker, conn)
        };
        if answer.accept {
            self.let_in(now, conn, leader, guest);
        } else {
            self.party_notice(ask.asker, &me.name, notice::DECLINED);
        }
    }

    /// The player on `guest` joins the party of the one on `leader`, made
    /// now if it has none. `who` of the two accepted; both hear why when it
    /// cannot be, as the request is over. Returns whether it joined.
    fn let_in(&mut self, now: Millis, who: ConnId, leader: ConnId, guest: ConnId) -> bool {
        let other = if who == leader { guest } else { leader };
        let (Some(accepts), Some(asked)) = (self.party_me(who), self.party_me(other)) else {
            return false;
        };
        let refusal = if !self.may_lead(leader) {
            // It joined another's party since it asked.
            Some(notice::ENDED)
        } else if self.in_party(guest) {
            Some(notice::IN_PARTY)
        } else {
            self.why_not_together(leader, guest)
        };
        match refusal {
            Some(refusal) => {
                self.party_notice(who, &asked.name, refusal);
                let theirs = match refusal {
                    // Its own doing: to it, the request came to nothing.
                    notice::ENDED | notice::IN_PARTY => notice::UNANSWERED,
                    refusal => refusal,
                };
                self.party_notice(other, &accepts.name, theirs);
                false
            }
            None => {
                self.join_party(now, leader, guest);
                true
            }
        }
    }

    /// Requests whose time is up end: the asker gets `UNANSWERED`, the
    /// asked `ENDED`.
    fn expire_party_asks(&mut self, now: Millis) {
        self.end_party_asks(None, |_, ask| now >= ask.expires);
    }

    /// Ends the requests `which` picks by (asked, asker) and what they are:
    /// each side in the game hears of it by the other's name, but the one
    /// `leaving`.
    fn end_party_asks(
        &mut self,
        leaving: Option<ConnId>,
        which: impl Fn((u32, u32), &PartyAsk) -> bool,
    ) {
        let ended: Vec<PartyAsk> = self
            .party_asks
            .extract_if(.., |key, ask| which(*key, ask))
            .map(|(_, ask)| ask)
            .collect();
        for ask in ended {
            let (Some(asked), Some(asker)) = (self.party_me(ask.asked), self.party_me(ask.asker))
            else {
                continue;
            };
            if leaving != Some(ask.asker) {
                self.party_notice(ask.asker, &asked.name, notice::UNANSWERED);
            }
            if leaving != Some(ask.asked) {
                self.party_notice(ask.asked, &asker.name, notice::ENDED);
            }
        }
    }

    fn party_notice(&mut self, conn: ConnId, name: &str, notice: u8) {
        let name = name.to_owned();
        self.send(
            conn,
            ServerMessage::PartyNotice(PartyNotice { name, notice }),
        );
    }

    // Joining and leaving.

    /// Member `me` on `conn`, in the game, with `role`.
    fn new_member(me: Me, conn: ConnId, role: u8) -> Member {
        Member {
            character: me.id,
            name: me.name,
            conn: Some(conn),
            level: me.level,
            health: me.health,
            role,
            near: false,
            bonus: 0,
        }
    }

    /// The player on `guest`, in no party, joins the one the player on
    /// `leader` leads, made now if there is none.
    fn join_party(&mut self, now: Millis, leader: ConnId, guest: ConnId) {
        let (Some(them), Some(me)) = (self.party_me(leader), self.party_me(guest)) else {
            return;
        };
        let (leads, joins) = (them.id, me.id);
        let made = self.party_of(leader).is_none();
        let id = match self.party_of(leader) {
            Some((id, _)) => id,
            None => {
                self.last_party = self.last_party.wrapping_add(1);
                let id = self.last_party;
                self.party_members.insert(leads, (id, 1));
                self.parties.insert(
                    id,
                    Party {
                        members: [(1, Self::new_member(them, leader, role::LEADER))].into(),
                        leader: 1,
                        last: 1,
                        even: false,
                        since: now,
                        long: false,
                        experience: 0,
                        turn: 0,
                        open: Vec::new(),
                    },
                );
                self.event(Event::PartyJoined {
                    party: id,
                    character: leads,
                });
                id
            }
        };
        let Some(party) = self.parties.get_mut(&id) else {
            return;
        };
        let number = party.next_number();
        party
            .members
            .insert(number, Self::new_member(me, guest, role::NONE));
        self.party_members.insert(joins, (id, number));
        self.event(Event::PartyJoined {
            party: id,
            character: joins,
        });
        // Who joined is asked no more, and asks nobody; who leads now is no
        // longer invited by others.
        self.end_party_asks(None, |(asked, asker), ask| {
            asked == joins || asker == joins || (asked == leads && !ask.join)
        });
        if made {
            self.send_party(leader);
            self.send_update(leader);
        }
        self.tell_member(id, number, Some(guest));
        self.send_party(guest);
        self.send_update(guest);
        self.settle_party(now, id);
        self.duels_joined_party(guest);
    }

    /// LeaveParty: a member leaves; the party ends with its leader, or when
    /// one would be left alone.
    pub(super) fn leave_party(&mut self, now: Millis, conn: ConnId) {
        if let Some((id, number)) = self.my_party(now, conn, "LeaveParty") {
            self.part_with(now, id, number, ending::LEFT);
        }
    }

    /// RemoveFromParty: the leader sends a member away, in the game or not.
    pub(super) fn remove_from_party(&mut self, now: Millis, conn: ConnId, member: u16) {
        let Some(id) = self.my_led_party(now, conn, "RemoveFromParty") else {
            return;
        };
        let party = self.parties.get(&id);
        if party.is_some_and(|p| p.leader != member && p.members.contains_key(&member)) {
            self.part_with(now, id, member, ending::SENT_AWAY);
        } else {
            self.event(Event::Ignored {
                conn,
                message: "RemoveFromParty",
            });
        }
    }

    /// The party of the player on `conn`, which sent `message` in the game
    /// (else its connection closes); in none, that is ignored.
    fn my_party(
        &mut self,
        now: Millis,
        conn: ConnId,
        message: &'static str,
    ) -> Option<(PartyId, u16)> {
        if self.stage(conn) != Some(Stage::Game) {
            self.close(now, conn, "a party message outside the game");
            return None;
        }
        let party = self.party_of(conn);
        if party.is_none() {
            self.event(Event::Ignored { conn, message });
        }
        party
    }

    /// As [`Self::my_party`], for what only its leader may.
    fn my_led_party(
        &mut self,
        now: Millis,
        conn: ConnId,
        message: &'static str,
    ) -> Option<PartyId> {
        let (id, _) = self.my_party(now, conn, message)?;
        if !self.may_lead(conn) {
            self.event(Event::Ignored { conn, message });
            return None;
        }
        Some(id)
    }

    /// Member `number` of party `id` goes, for `reason`: the party with it
    /// when it led, or when one would be left alone.
    fn part_with(&mut self, now: Millis, id: PartyId, number: u16, reason: u8) {
        let Some(party) = self.parties.get_mut(&id) else {
            return;
        };
        if party.leader == number || party.members.len() <= 2 {
            self.end_party(id, Some((number, reason)));
            return;
        }
        let Some(member) = party.members.remove(&number) else {
            return;
        };
        for other in party.conns() {
            self.send(
                other,
                ServerMessage::PartyMemberLeft(PartyMemberLeft { member: number }),
            );
        }
        self.forget_member(id, &member, reason);
        self.settle_party(now, id);
    }

    /// `member` of party `id` is in it no more: it hears why, loses what
    /// its role gave it, and shows as a player in no party.
    fn forget_member(&mut self, id: PartyId, member: &Member, reason: u8) {
        self.party_members.remove(&member.character);
        self.event(Event::PartyLeft {
            party: id,
            character: member.character,
        });
        let Some(conn) = member.conn else {
            return;
        };
        self.send(conn, ServerMessage::PartyEnded(PartyEnded { reason }));
        if member.bonus > 0 {
            self.gear_changed(conn);
        } else {
            self.send_update(conn);
        }
    }

    /// Party `id` ends for everyone; `parted`'s reason is its own. Who
    /// asked to join it is told that it ended unanswered.
    fn end_party(&mut self, id: PartyId, parted: Option<(u16, u8)>) {
        let Some(party) = self.parties.remove(&id) else {
            return;
        };
        for (number, member) in &party.members {
            let reason = parted
                .filter(|(who, _)| who == number)
                .map_or(ending::ENDED, |(_, reason)| reason);
            self.forget_member(id, member, reason);
        }
        if let Some(leader) = party.members.get(&party.leader) {
            let leader = leader.character;
            self.end_party_asks(None, |(asked, _), ask| ask.join && asked == leader);
        }
    }

    // The leader's orders.

    /// SetPartyRole: a member's role, or none. The role must be open by the
    /// leader's leadership and free ([`Self::free_roles`]), else `ROLE_NOT_OPEN`.
    pub(super) fn set_party_role(&mut self, now: Millis, conn: ConnId, member: u16, role: u8) {
        let Some(id) = self.my_led_party(now, conn, "SetPartyRole") else {
            return;
        };
        let known = self.config.party_roles.iter().any(|rule| rule.role == role);
        let Some((name, has)) = self
            .parties
            .get(&id)
            .filter(|party| party.leader != member && (known || role == role::NONE))
            .and_then(|party| party.members.get(&member))
            .map(|m| (m.name.clone(), m.role))
        else {
            self.event(Event::Ignored {
                conn,
                message: "SetPartyRole",
            });
            return;
        };
        if has == role {
            return;
        }
        if role != role::NONE && !self.free_roles(id, member).contains(&role) {
            self.party_notice(conn, &name, notice::ROLE_NOT_OPEN);
            return;
        }
        let mut lost = None;
        if let Some(member) = self
            .parties
            .get_mut(&id)
            .and_then(|party| party.members.get_mut(&member))
        {
            member.role = role;
            if std::mem::take(&mut member.bonus) > 0 {
                lost = member.conn;
            }
        }
        // Its new bonus is worked out with everyone's. When it gets none,
        // what the old one gave goes, and the others still hear of the role.
        if !self.settle_party(now, id).contains(&member) {
            self.tell_member(id, member, None);
        }
        let gives = self
            .parties
            .get(&id)
            .and_then(|party| party.members.get(&member))
            .is_some_and(|member| member.bonus > 0);
        if let Some(conn) = lost.filter(|_| !gives) {
            self.gear_changed(conn);
        }
    }

    /// The roles the leader of party `id` may give member `besides` (0 for
    /// anyone): those its leadership opens
    /// ([`crate::Config::party_roles`]) that no other member has, in the
    /// order they open; none while it is out of the game.
    fn free_roles(&self, id: PartyId, besides: u16) -> Vec<u8> {
        let Some(party) = self.parties.get(&id) else {
            return Vec::new();
        };
        let leadership = party.leader_conn().map_or(0, |conn| self.leadership(conn));
        let mut free = Vec::new();
        for (at, rule) in self.config.party_roles.iter().enumerate() {
            if leadership < rule.from {
                continue;
            }
            // The nth of the same role is free while fewer than n have it.
            let nth = self
                .config
                .party_roles
                .iter()
                .take(at)
                .filter(|before| before.role == rule.role && leadership >= before.from)
                .count();
            if party.holding(rule.role, besides) <= nth {
                free.push(rule.role);
            }
        }
        free
    }

    /// The leadership of the player on `conn`: the level of its skill.
    fn leadership(&self, conn: ConnId) -> u8 {
        self.player(conn)
            .map_or(0, |player| level_of(&player.character, LEADERSHIP))
    }

    /// SetPartyShare: experience by level (0) or evenly (1), told to every
    /// member; another number is ignored.
    pub(super) fn set_party_share(&mut self, now: Millis, conn: ConnId, share: u8) {
        let Some(id) = self.my_led_party(now, conn, "SetPartyShare") else {
            return;
        };
        if share > 1 {
            self.event(Event::Ignored {
                conn,
                message: "SetPartyShare",
            });
            return;
        }
        let Some(party) = self.parties.get_mut(&id) else {
            return;
        };
        if party.even == (share == 1) {
            return;
        }
        party.even = share == 1;
        for member in party.conns() {
            self.send(member, ServerMessage::PartyShare(PartyShare { share }));
        }
    }

    // Coming and going.

    /// The player on `conn` entered the game: one in a party gets it whole,
    /// and the others see it come.
    pub(super) fn party_entered(&mut self, now: Millis, conn: ConnId) {
        let (Some((id, number)), Some(me)) = (self.party_of(conn), self.party_me(conn)) else {
            return;
        };
        let Some(party) = self.parties.get_mut(&id) else {
            return;
        };
        if let Some(member) = party.members.get_mut(&number) {
            member.conn = Some(conn);
            member.level = me.level;
            member.health = me.health;
        }
        if party.leader == number {
            // It hears of the roles again.
            party.open.clear();
        }
        self.tell_member(id, number, Some(conn));
        self.send_party(conn);
        self.settle_party(now, id);
    }

    /// The player on `conn` leaves the game: the requests it made or was
    /// asked end, and it stays in its party, out of the game. A party with
    /// nobody left in the game is forgotten.
    pub(super) fn party_left_game(&mut self, now: Millis, conn: ConnId) {
        let Some(me) = self.party_me(conn) else {
            return;
        };
        self.end_party_asks(Some(conn), |(asked, asker), _| {
            asked == me.id || asker == me.id
        });
        let Some((id, number)) = self.party_of(conn) else {
            return;
        };
        let Some(party) = self.parties.get_mut(&id) else {
            return;
        };
        if let Some(member) = party.members.get_mut(&number) {
            member.conn = None;
            member.near = false;
            member.bonus = 0;
        }
        if party.conns().is_empty() {
            self.end_party(id, None);
            return;
        }
        self.tell_member(id, number, None);
        self.settle_party(now, id);
    }

    /// The health or the level of the player on `conn` may have changed:
    /// its party hears of it when it did.
    pub(super) fn tell_party_health(&mut self, conn: ConnId) {
        let Some((id, number)) = self.party_of(conn) else {
            return;
        };
        let Some(me) = self.party_me(conn) else {
            return;
        };
        let Some(party) = self.parties.get_mut(&id) else {
            return;
        };
        let Some(member) = party.members.get_mut(&number) else {
            return;
        };
        let levelled = member.level != me.level;
        if !levelled && member.health == me.health {
            return;
        }
        member.level = me.level;
        member.health = me.health;
        if levelled {
            self.tell_member(id, number, None);
            return;
        }
        let health = PartyMemberHealth {
            member: number,
            health: me.health,
        };
        for other in party.conns() {
            self.send(other, ServerMessage::PartyMemberHealth(health.clone()));
        }
    }

    /// Member `number` of `party` as the messages tell it.
    fn told(&self, party: &Party, number: u16, member: &Member) -> PartyMember {
        PartyMember {
            member: number,
            name: member.name.clone(),
            vid: member
                .conn
                .and_then(|conn| self.player(conn))
                .map_or(0, |player| player.vid),
            level: member.level,
            health: member.health,
            role: member.role,
            bonus: member.bonus,
            experience: if member.near { party.experience } else { 0 },
        }
    }

    /// PartyMemberChanged of member `number` to every member in the game but
    /// the one on `besides`.
    fn tell_member(&mut self, id: PartyId, number: u16, besides: Option<ConnId>) {
        let Some(party) = self.parties.get(&id) else {
            return;
        };
        let Some(member) = party.members.get(&number) else {
            return;
        };
        let changed = PartyMemberChanged {
            member: self.told(party, number, member),
        };
        for other in party.conns() {
            if Some(other) != besides {
                self.send(other, ServerMessage::PartyMemberChanged(changed.clone()));
            }
        }
    }

    /// Party, whole, to the member on `conn`.
    fn send_party(&mut self, conn: ConnId) {
        let Some((id, you)) = self.party_of(conn) else {
            return;
        };
        let Some(party) = self.parties.get(&id) else {
            return;
        };
        let whole = WholeParty {
            you,
            share: u8::from(party.even),
            members: party
                .members
                .iter()
                .map(|(number, member)| self.told(party, *number, member))
                .collect(),
        };
        self.send(conn, ServerMessage::Party(whole));
    }

    // Who is near the leader, and what that gives.

    /// The parties' part of a tick: requests end unanswered, and every
    /// [`crate::Config::party_every`] each party is settled again.
    pub(super) fn party_tick(&mut self, now: Millis) {
        self.expire_party_asks(now);
        if now < self.next_parties {
            return;
        }
        self.next_parties = now.plus(self.config.party_every.max(1));
        let ids: Vec<PartyId> = self.parties.keys().copied().collect();
        for id in ids {
            self.settle_party(now, id);
        }
    }

    /// Works out who of party `id` is near its leader
    /// ([`crate::Config::party_reach`]) and what that gives: more experience
    /// for each of them past one, and each role its bonus. Nobody is near a
    /// leader out of the game or alone. Members whose lot changed get their
    /// new points, and everyone hears of them; the leader hears of the
    /// roles it may give. Returns the numbers of those told of.
    fn settle_party(&mut self, now: Millis, id: PartyId) -> Vec<u16> {
        let Some(party) = self.parties.get(&id) else {
            return Vec::new();
        };
        let leader = party.leader_conn();
        let centre = leader
            .and_then(|conn| self.player(conn))
            .map(|player| player.position(now));
        let near: Vec<u16> = centre
            .map(|at| self.members_near(id, at, self.config.party_reach, now))
            .filter(|near| near.len() > 1)
            .unwrap_or_default()
            .into_iter()
            .map(|(number, _)| number)
            .collect();
        let long = now.since(party.since) >= self.config.party_long_time;
        let experience = match near.len() {
            0 => 0,
            count => {
                let others = u32::try_from(count - 1).unwrap_or(u32::MAX);
                let each = u32::from(self.config.party_experience);
                let longer = if long {
                    self.config.party_long_experience
                } else {
                    0
                };
                let percent = each.saturating_mul(others).saturating_add(longer.into());
                u8::try_from(percent).unwrap_or(u8::MAX)
            }
        };
        let leadership = leader.map_or(0, |conn| self.leadership(conn));
        let gives: BTreeMap<u8, u16> = self
            .config
            .party_roles
            .iter()
            .map(|rule| (rule.role, rule.gives(leadership, self.config.skill_power)))
            .collect();
        let open = self.free_roles(id, 0);
        let Some(party) = self.parties.get_mut(&id) else {
            return Vec::new();
        };
        let raised = party.experience != experience;
        party.experience = experience;
        let mut changed = Vec::new();
        let mut stronger = Vec::new();
        for (number, member) in &mut party.members {
            let is_near = near.contains(number);
            let bonus = if is_near {
                gives.get(&member.role).copied().unwrap_or(0)
            } else {
                0
            };
            if member.bonus != bonus {
                stronger.extend(member.conn);
            }
            if member.bonus != bonus || member.near != is_near || (raised && is_near) {
                changed.push(*number);
            }
            member.near = is_near;
            member.bonus = bonus;
        }
        let lasting = long && !party.long && !near.is_empty();
        party.long |= lasting;
        let opened = party.open != open;
        party.open.clone_from(&open);
        for conn in stronger {
            self.gear_changed(conn);
        }
        for number in &changed {
            self.tell_member(id, *number, None);
        }
        if let Some(leader) = leader.filter(|_| opened) {
            self.send(
                leader,
                ServerMessage::PartyRoles(PartyRoles { roles: open }),
            );
        }
        if lasting {
            let more = self.config.party_long_experience;
            let line = format!("Your party has stayed together: {more}% more experience.");
            for conn in self.parties.get(&id).map(Party::conns).unwrap_or_default() {
                self.info(conn, &line);
            }
        }
        changed
    }

    // Sharing.

    /// `killers`, with those of one party as one claim: the damage each did,
    /// the most first; of equals, the one of who killed it (`last`).
    pub(super) fn claims(&self, killers: &[(ConnId, u64)], last: ConnId) -> Vec<(Claim, u64)> {
        let claim_of = |conn| {
            self.party_of(conn)
                .map_or(Claim::Player(conn), |(id, _)| Claim::Party(id))
        };
        let mut claims: Vec<(Claim, u64)> = Vec::new();
        for (conn, damage) in killers {
            let claim = claim_of(*conn);
            match claims.iter_mut().find(|(known, _)| *known == claim) {
                Some((_, sum)) => *sum = sum.saturating_add(*damage),
                None => claims.push((claim, *damage)),
            }
        }
        let lasts = claim_of(last);
        claims.sort_by_key(|(claim, damage)| (std::cmp::Reverse(*damage), *claim != lasts));
        claims
    }

    /// `part` of the experience of a monster that died at `at`, shared by
    /// party `id`: more by who is near the leader, when the monster was too,
    /// then to each member in the game within
    /// [`crate::Config::kill_reach`] of it, whoever hit it: evenly, or by
    /// their levels, rounded down.
    pub(super) fn party_parts(
        &self,
        id: PartyId,
        part: u64,
        at: (i32, i32),
        now: Millis,
    ) -> Vec<(ConnId, u64)> {
        let Some(party) = self.parties.get(&id) else {
            return Vec::new();
        };
        let by_leader = party
            .leader_conn()
            .and_then(|conn| self.player(conn))
            .is_some_and(|leader| within(leader.position(now), at, self.config.party_reach));
        let more = if by_leader { party.experience } else { 0 };
        let part = part.saturating_mul(100 + u64::from(more)) / 100;
        let members: Vec<(ConnId, u64)> = self
            .members_near(id, at, self.config.kill_reach, now)
            .into_iter()
            .map(|(_, conn)| {
                let level = self.player(conn).map_or(1, |p| p.character.level);
                (conn, if party.even { 1 } else { u64::from(level) })
            })
            .collect();
        let whole: u64 = members.iter().map(|(_, weight)| weight).sum();
        members
            .into_iter()
            .map(|(conn, weight)| {
                let share = u128::from(part) * u128::from(weight) / u128::from(whole.max(1));
                (conn, u64::try_from(share).unwrap_or(u64::MAX))
            })
            .collect()
    }

    /// Whose a drop is that would be the player's on `conn`, from a monster
    /// that died at `at`: in a party, its members in the game within
    /// [`crate::Config::party_loot_reach`] of there take turns.
    pub(super) fn loot_turn(&mut self, conn: ConnId, at: (i32, i32), now: Millis) -> ConnId {
        let Some((id, _)) = self.party_of(conn) else {
            return conn;
        };
        let near = self.members_near(id, at, self.config.party_loot_reach, now);
        let Some(party) = self.parties.get_mut(&id) else {
            return conn;
        };
        let next = near
            .iter()
            .find(|(number, _)| *number > party.turn)
            .or_else(|| near.first());
        match next {
            Some((number, owner)) => {
                party.turn = *number;
                *owner
            }
            None => conn,
        }
    }

    /// The connection of character `owner` when it is in the game and in the
    /// party of the player on `conn`.
    pub(super) fn fellow(&self, conn: ConnId, owner: u32) -> Option<ConnId> {
        let (id, _) = self.party_of(conn)?;
        let (theirs, number) = self.party_members.get(&owner)?;
        if *theirs != id {
            return None;
        }
        self.parties.get(&id)?.members.get(number)?.conn
    }

    /// Those who share gold the player on `conn` picks up: its party's
    /// members in the game within [`crate::Config::party_reach`] of it, the
    /// player last; itself alone without a party.
    pub(super) fn gold_shared_by(&self, conn: ConnId, now: Millis) -> Vec<ConnId> {
        let here = self.player(conn).map(|player| player.position(now));
        let mut sharers: Vec<ConnId> = self
            .party_of(conn)
            .zip(here)
            .map(|((id, _), at)| self.members_near(id, at, self.config.party_reach, now))
            .unwrap_or_default()
            .into_iter()
            .map(|(_, member)| member)
            .filter(|member| *member != conn)
            .collect();
        sharers.push(conn);
        sharers
    }

    /// A line of the party chat, to every member in the game; in no party,
    /// the player hears that instead.
    pub(super) fn party_chat(&mut self, conn: ConnId, line: &Chat) {
        let members = self
            .party_of(conn)
            .and_then(|(id, _)| self.parties.get(&id))
            .map(Party::conns);
        let Some(members) = members else {
            self.info(conn, "You are in no party.");
            return;
        };
        for member in members {
            self.send(member, ServerMessage::Chat(line.clone()));
        }
    }
}

impl crate::config::PartyRoleRule {
    /// What the role gives under a leader with skill Leadership at
    /// `leadership`, at `per_level` of skill power a level.
    fn gives(&self, leadership: u8, per_level: u32) -> u16 {
        let power = skill_power(leadership, per_level);
        let more = i64::from(self.more).saturating_mul(power) / ONE;
        let gives = i64::from(self.least).saturating_add(more);
        u16::try_from(gives.max(0)).unwrap_or(u16::MAX)
    }
}
