//! The session's part in parties (`docs/specs/protocol/openm2/parties.md`):
//! the commands, and what the server says of ours ([`crate::World::party`]).

use m2_protocol::profile::openm2::{self as msg, ClientMessage};

use super::{Effect, Event, Session, ignored};
use crate::party::{
    PARTY_ASKS, Party, PartyAsk, PartyChange, PartyEnd, PartyMember, PartyNotice, PartyRole,
    PartyShare,
};
use crate::world::EntityKind;

impl Session {
    /// Invites player `vid`, or with `join` asks to join its party: a
    /// player we see.
    pub(super) fn ask_about_party(&mut self, vid: u32, join: bool, out: &mut Vec<Effect>) {
        let (what, message) = if join {
            let ask = msg::AskToJoinParty { vid };
            ("AskToJoinParty", ClientMessage::AskToJoinParty(ask))
        } else {
            let invite = msg::InviteToParty { vid };
            ("InviteToParty", ClientMessage::InviteToParty(invite))
        };
        let own = self.world.me.as_ref().is_some_and(|me| me.vid == vid);
        let player = self.world.entities.get(&vid).is_some_and(|entity| {
            matches!(
                entity.kind,
                EntityKind::Player | EntityKind::TransformedPlayer
            )
        });
        if own || !player {
            out.push(ignored(what, "no other player we see has that vid"));
            return;
        }
        self.send_in_game(what, message, out);
    }

    /// Answers a player that invited us or asked to join: it waits no more.
    pub(super) fn answer_party(&mut self, name: String, accept: bool, out: &mut Vec<Effect>) {
        if self.names_someone_else("AnswerParty", &name, out) {
            self.forget_party_ask(&name);
            let answer = msg::AnswerParty { name, accept };
            self.send_in_game("AnswerParty", ClientMessage::AnswerParty(answer), out);
        }
    }

    /// Sends what only a member of a party may ask, and with `leads` only
    /// its leader.
    pub(super) fn send_in_party(
        &mut self,
        what: &'static str,
        leads: bool,
        message: ClientMessage,
        out: &mut Vec<Effect>,
    ) {
        match &self.world.party {
            None => out.push(ignored(what, "we are in no party")),
            Some(party) if leads && !party.leads() => {
                out.push(ignored(what, "only the party's leader may"));
            }
            Some(_) => self.send_in_game(what, message, out),
        }
    }

    fn forget_party_ask(&mut self, name: &str) {
        self.world
            .party_asks
            .retain(|ask| !ask.name.eq_ignore_ascii_case(name));
    }

    /// A player invites us, or asks to join our party: it waits for our
    /// answer, the oldest going past [`PARTY_ASKS`].
    pub(super) fn on_party_asked(&mut self, asked: msg::PartyAsked, out: &mut Vec<Effect>) {
        self.forget_party_ask(&asked.name);
        let asks = &mut self.world.party_asks;
        if asks.len() >= PARTY_ASKS {
            asks.remove(0);
        }
        let msg::PartyAsked { name, join } = asked;
        asks.push(PartyAsk {
            name: name.clone(),
            join,
        });
        out.push(Effect::Event(Event::PartyAsked { name, join }));
    }

    /// What became of an invitation or a request; one to us that ended is
    /// forgotten.
    pub(super) fn on_party_notice(&mut self, notice: msg::PartyNotice, out: &mut Vec<Effect>) {
        let what = PartyNotice::from_wire(notice.notice);
        if what == PartyNotice::Ended {
            self.forget_party_ask(&notice.name);
        }
        out.push(Effect::Event(Event::PartyNotice {
            name: notice.name,
            notice: what,
        }));
    }

    /// The party we are in now, whole.
    pub(super) fn on_party(&mut self, party: msg::Party, out: &mut Vec<Effect>) {
        let names = party.members.iter().map(|m| m.name.clone()).collect();
        self.world.party = Some(Party {
            you: party.you,
            share: PartyShare::from_wire(party.share),
            members: party
                .members
                .into_iter()
                .map(PartyMember::from_message)
                .collect(),
            open_roles: Vec::new(),
        });
        // Who is in a party is invited no more: the one it joined by, and
        // the others, whose end the server says.
        self.world.party_asks.retain(|ask| ask.join);
        out.push(Effect::Event(Event::PartyJoined { members: names }));
    }

    /// A member joined, or something of one changed: an event for what a
    /// player would hear of.
    pub(super) fn on_party_member(
        &mut self,
        changed: msg::PartyMemberChanged,
        out: &mut Vec<Effect>,
    ) {
        let Some(party) = &mut self.world.party else {
            out.push(ignored("PartyMemberChanged", "we are in no party"));
            return;
        };
        let (number, member) = PartyMember::from_message(changed.member);
        let name = member.name.clone();
        let (online, role) = (member.vid.is_some(), member.role);
        let mut tell = |change| {
            out.push(Effect::Event(Event::PartyMember {
                name: name.clone(),
                change,
            }));
        };
        match party.members.insert(number, member) {
            None => {
                tell(PartyChange::Joined);
                // What it asked us came true, however it was accepted.
                self.forget_party_ask(&name);
            }
            Some(before) => {
                if before.vid.is_some() != online {
                    tell(if online {
                        PartyChange::Online
                    } else {
                        PartyChange::Offline
                    });
                }
                if before.role != role {
                    tell(PartyChange::Role(role));
                }
            }
        }
    }

    /// A member's health changed.
    pub(super) fn on_party_health(&mut self, told: &msg::PartyMemberHealth, out: &mut Vec<Effect>) {
        let member = self
            .world
            .party
            .as_mut()
            .and_then(|party| party.members.get_mut(&told.member));
        match member {
            Some(member) => member.health = told.health.min(100),
            None => out.push(ignored("PartyMemberHealth", "no such member")),
        }
    }

    /// A member left our party.
    pub(super) fn on_party_left(&mut self, left: &msg::PartyMemberLeft, out: &mut Vec<Effect>) {
        let member = self
            .world
            .party
            .as_mut()
            .and_then(|party| party.members.remove(&left.member));
        out.push(match member {
            Some(member) => Effect::Event(Event::PartyMember {
                name: member.name,
                change: PartyChange::Left,
            }),
            None => ignored("PartyMemberLeft", "no such member"),
        });
    }

    /// We are in no party any more; nor does anyone wait to join it.
    pub(super) fn on_party_ended(&mut self, ended: &msg::PartyEnded, out: &mut Vec<Effect>) {
        self.world.party = None;
        self.world.party_asks.retain(|ask| !ask.join);
        out.push(Effect::Event(Event::PartyEnded(PartyEnd::from_wire(
            ended.reason,
        ))));
    }

    /// How our party's experience is shared changed.
    pub(super) fn on_party_share(&mut self, share: &msg::PartyShare, out: &mut Vec<Effect>) {
        let share = PartyShare::from_wire(share.share);
        match &mut self.world.party {
            Some(party) => {
                party.share = share;
                out.push(Effect::Event(Event::PartyShare(share)));
            }
            None => out.push(ignored("PartyShare", "we are in no party")),
        }
    }

    /// The roles we may give, as our party's leader.
    pub(super) fn on_party_roles(&mut self, roles: &msg::PartyRoles, out: &mut Vec<Effect>) {
        match &mut self.world.party {
            Some(party) => {
                party.open_roles = roles
                    .roles
                    .iter()
                    .map(|role| PartyRole::from_wire(*role))
                    .collect();
            }
            None => out.push(ignored("PartyRoles", "we are in no party")),
        }
    }
}
