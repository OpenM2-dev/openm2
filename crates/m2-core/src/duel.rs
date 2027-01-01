//! Duels between our character and other players, as the server tells them
//! (`docs/specs/protocol/openm2/duels.md`).

/// How a duel between us and another player stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DuelStage {
    /// We asked for it, and they may agree.
    Asked,
    /// They asked us, and we may.
    Asks,
    /// We fight: each may hit the other.
    Fight,
    /// They won, and we may take revenge.
    Lost,
    /// We won, and they may.
    Won,
}

impl DuelStage {
    /// Reads the wire value; `None` for 0, no duel any more, and for values
    /// this build does not know.
    pub fn from_wire(value: u8) -> Option<Self> {
        match value {
            1 => Some(DuelStage::Asked),
            2 => Some(DuelStage::Asks),
            3 => Some(DuelStage::Fight),
            4 => Some(DuelStage::Lost),
            5 => Some(DuelStage::Won),
            _ => None,
        }
    }

    /// Whether asking this player for a duel does something: agrees to
    /// theirs, or takes our revenge.
    pub fn is_ours_to_begin(self) -> bool {
        matches!(self, DuelStage::Asks | DuelStage::Lost)
    }
}

/// Why there is no duel any more (Duel's `why`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DuelEnd {
    /// 1: neither did anything about it for too long.
    Idle,
    /// 2: they left the game.
    Left,
    /// 3: we are in one party now.
    Party,
    /// Any other value.
    Other(u8),
}

impl DuelEnd {
    /// Reads the wire value.
    pub fn from_wire(value: u8) -> Self {
        match value {
            1 => DuelEnd::Idle,
            2 => DuelEnd::Left,
            3 => DuelEnd::Party,
            other => DuelEnd::Other(other),
        }
    }
}

/// A duel between us and another player.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Duel {
    /// The other player's name.
    pub name: String,
    /// How it stands.
    pub stage: DuelStage,
}
