//! Our party, as the server tells it (`docs/specs/protocol/openm2/parties.md`):
//! its members, what each role gives, who invites us and who asks to join.

use std::collections::BTreeMap;

use m2_protocol::profile::openm2 as msg;

/// Invitations and requests to join kept waiting for our answer in
/// [`crate::World::party_asks`]; past it, the oldest goes.
pub const PARTY_ASKS: usize = 8;

/// What a member of a party is in it. Values as on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum PartyRole {
    /// 0: a member without a role.
    None,
    /// 1: the leader.
    Leader,
    /// 2: more attack.
    Attacker,
    /// 3: more health.
    Tank,
    /// 4: its skills last longer on others and itself.
    Buffer,
    /// 5: more mana.
    SkillMaster,
    /// 6: attacks faster.
    Berserker,
    /// 7: more defence.
    Defender,
    /// Any other value.
    Other(u8),
}

impl PartyRole {
    /// The roles a leader gives, in the order its leadership opens them.
    pub const GIVEN: [PartyRole; 6] = [
        PartyRole::Attacker,
        PartyRole::Berserker,
        PartyRole::Tank,
        PartyRole::Buffer,
        PartyRole::SkillMaster,
        PartyRole::Defender,
    ];

    /// Reads the wire value.
    pub fn from_wire(value: u8) -> Self {
        match value {
            0 => PartyRole::None,
            1 => PartyRole::Leader,
            2 => PartyRole::Attacker,
            3 => PartyRole::Tank,
            4 => PartyRole::Buffer,
            5 => PartyRole::SkillMaster,
            6 => PartyRole::Berserker,
            7 => PartyRole::Defender,
            other => PartyRole::Other(other),
        }
    }

    /// The wire value.
    pub fn to_wire(self) -> u8 {
        match self {
            PartyRole::None => 0,
            PartyRole::Leader => 1,
            PartyRole::Attacker => 2,
            PartyRole::Tank => 3,
            PartyRole::Buffer => 4,
            PartyRole::SkillMaster => 5,
            PartyRole::Berserker => 6,
            PartyRole::Defender => 7,
            PartyRole::Other(value) => value,
        }
    }
}

/// How a party's experience is shared. Values as on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartyShare {
    /// 0: the higher a member's level, the more of it.
    Level,
    /// 1: as much to each.
    Even,
    /// Any other value.
    Other(u8),
}

impl PartyShare {
    /// Reads the wire value.
    pub fn from_wire(value: u8) -> Self {
        match value {
            0 => PartyShare::Level,
            1 => PartyShare::Even,
            other => PartyShare::Other(other),
        }
    }

    /// The wire value.
    pub fn to_wire(self) -> u8 {
        match self {
            PartyShare::Level => 0,
            PartyShare::Even => 1,
            PartyShare::Other(value) => value,
        }
    }
}

/// A member of our party.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartyMember {
    /// Its character's name.
    pub name: String,
    /// Its character; `None` while it is out of the game.
    pub vid: Option<u32>,
    /// Its level.
    pub level: u8,
    /// Its health in percent; 0 for the dead.
    pub health: u8,
    /// What it is in the party.
    pub role: PartyRole,
    /// What its role gives it now ([`PartyRole`] says of what); 0 without
    /// one, or away from the leader.
    pub bonus: u16,
    /// The percent of experience more it gets from the party's kills now.
    pub experience: u8,
}

impl PartyMember {
    /// Its number and the rest of it, from the wire.
    pub(crate) fn from_message(member: msg::PartyMember) -> (u16, Self) {
        let number = member.member;
        let member = Self {
            name: member.name,
            vid: (member.vid != 0).then_some(member.vid),
            level: member.level,
            health: member.health.min(100),
            role: PartyRole::from_wire(member.role),
            bonus: member.bonus,
            experience: member.experience,
        };
        (number, member)
    }
}

/// The party our character is in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Party {
    /// Our own number in it.
    pub you: u16,
    /// How its experience is shared.
    pub share: PartyShare,
    /// Its members, us among them, by their numbers: in the order they
    /// joined.
    pub members: BTreeMap<u16, PartyMember>,
    /// The roles we may give now, as its leader; none for the others.
    pub open_roles: Vec<PartyRole>,
}

impl Party {
    /// Whether we lead it.
    pub fn leads(&self) -> bool {
        self.members
            .get(&self.you)
            .is_some_and(|me| me.role == PartyRole::Leader)
    }

    /// Its leader, with its number.
    pub fn leader(&self) -> Option<(u16, &PartyMember)> {
        self.members
            .iter()
            .find(|(_, member)| member.role == PartyRole::Leader)
            .map(|(number, member)| (*number, member))
    }

    /// The member playing character `vid`, with its number.
    pub fn member_of(&self, vid: u32) -> Option<(u16, &PartyMember)> {
        self.members
            .iter()
            .find(|(_, member)| member.vid == Some(vid))
            .map(|(number, member)| (*number, member))
    }

    /// Whether a member in the game has this name.
    pub fn has_in_game(&self, name: &str) -> bool {
        self.members
            .values()
            .any(|member| member.vid.is_some() && member.name.eq_ignore_ascii_case(name))
    }
}

/// A player waiting for our answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartyAsk {
    /// Its name.
    pub name: String,
    /// True when it asks to join our party, false when it invites us to
    /// its own.
    pub join: bool,
}

/// What became of an invitation or a request to join (PartyNotice's
/// notice).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartyNotice {
    /// 1: our invitation went out.
    Invited,
    /// 2: our request to join went out, to the leader named.
    AskedToJoin,
    /// 3: nobody we see is that player.
    NotFound,
    /// 4: they are in a party already.
    InParty,
    /// 5: they are in no party.
    InNoParty,
    /// 6: only the leader invites.
    NotLeader,
    /// 7: the party is full.
    Full,
    /// 8: the levels are too far apart.
    LevelsApart,
    /// 9: they are of another empire.
    OtherEmpire,
    /// 10: too many requests.
    TooMany,
    /// 11: they declined.
    Declined,
    /// 12: ours ended unanswered.
    Unanswered,
    /// 13: theirs to us ended.
    Ended,
    /// 14: the party's leader is out of the game.
    LeaderAway,
    /// 15: the role is not open, or another has it.
    RoleNotOpen,
    /// 16: they take no invitations, or no requests to join.
    Refused,
    /// Any other value.
    Other(u8),
}

impl PartyNotice {
    /// Reads the wire value.
    pub fn from_wire(value: u8) -> Self {
        match value {
            1 => PartyNotice::Invited,
            2 => PartyNotice::AskedToJoin,
            3 => PartyNotice::NotFound,
            4 => PartyNotice::InParty,
            5 => PartyNotice::InNoParty,
            6 => PartyNotice::NotLeader,
            7 => PartyNotice::Full,
            8 => PartyNotice::LevelsApart,
            9 => PartyNotice::OtherEmpire,
            10 => PartyNotice::TooMany,
            11 => PartyNotice::Declined,
            12 => PartyNotice::Unanswered,
            13 => PartyNotice::Ended,
            14 => PartyNotice::LeaderAway,
            15 => PartyNotice::RoleNotOpen,
            16 => PartyNotice::Refused,
            other => PartyNotice::Other(other),
        }
    }
}

/// Why we are in no party any more (PartyEnded's reason).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartyEnd {
    /// 0: the party ended.
    Ended,
    /// 1: we left it.
    Left,
    /// 2: the leader sent us away.
    SentAway,
    /// Any other value.
    Other(u8),
}

impl PartyEnd {
    /// Reads the wire value.
    pub fn from_wire(value: u8) -> Self {
        match value {
            0 => PartyEnd::Ended,
            1 => PartyEnd::Left,
            2 => PartyEnd::SentAway,
            other => PartyEnd::Other(other),
        }
    }
}

/// What changed of a member of our party ([`crate::Event::PartyMember`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PartyChange {
    /// It joined.
    Joined,
    /// It left, or was sent away.
    Left,
    /// It came into the game.
    Online,
    /// It left the game.
    Offline,
    /// It has another role.
    Role(PartyRole),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_values_read_back() {
        for value in 0..=u8::MAX {
            assert_eq!(PartyRole::from_wire(value).to_wire(), value);
            assert_eq!(PartyShare::from_wire(value).to_wire(), value);
        }
        assert!(!PartyRole::GIVEN.contains(&PartyRole::Leader));
        assert_eq!(PartyNotice::from_wire(16), PartyNotice::Refused);
        assert_eq!(PartyNotice::from_wire(17), PartyNotice::Other(17));
        assert_eq!(PartyEnd::from_wire(3), PartyEnd::Other(3));
    }

    #[test]
    fn a_party_knows_its_leader_and_who_plays_whom() {
        let member = |number, name: &str, vid, role| {
            PartyMember::from_message(msg::PartyMember {
                member: number,
                name: name.to_owned(),
                vid,
                level: 30,
                health: 250,
                role,
                bonus: 0,
                experience: 12,
            })
        };
        let party = Party {
            you: 2,
            share: PartyShare::Level,
            members: [member(1, "Ann", 57, 1), member(2, "Bob", 0, 0)].into(),
            open_roles: Vec::new(),
        };
        assert!(!party.leads());
        assert_eq!(
            party.leader().map(|(n, m)| (n, m.name.as_str())),
            Some((1, "Ann"))
        );
        assert_eq!(party.member_of(57).map(|(n, _)| n), Some(1));
        // Out of the game: nobody's character, whatever its health said.
        assert_eq!(party.member_of(0), None);
        assert_eq!(party.members[&2].vid, None);
        assert_eq!(party.members[&2].health, 100);
        assert!(party.has_in_game("ann") && !party.has_in_game("Cid"));
        assert!(!party.has_in_game("Bob"), "out of the game");
        let leading = Party { you: 1, ..party };
        assert!(leading.leads());
    }
}
