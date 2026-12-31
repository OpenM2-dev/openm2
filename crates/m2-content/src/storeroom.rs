//! Storerooms (`docs/specs/server/content.md`, "Storerooms"):
//! `storeroom.toml`, the operator's file, which the import never writes.

use std::collections::BTreeSet;

use serde::Deserialize;

/// The most pages a storeroom has: as many as the client files' window
/// shows.
pub const MAX_STOREROOM_PAGES: u8 = 3;

fn all_pages() -> u8 {
    MAX_STOREROOM_PAGES
}

/// How large every account's storeroom is (`[storeroom]`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoreroomRules {
    /// Its pages, 1 to [`MAX_STOREROOM_PAGES`].
    #[serde(default = "all_pages")]
    pub pages: u8,
}

impl Default for StoreroomRules {
    fn default() -> Self {
        Self { pages: all_pages() }
    }
}

/// An NPC where players open their account's storeroom (`[[keeper]]`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Keeper {
    /// The NPC's monster number.
    pub npc: u32,
}

/// `storeroom.toml`'s entries, for [`crate::Parts`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StoreroomParts {
    /// `[storeroom]`.
    pub rules: Option<StoreroomRules>,
    /// The keepers.
    pub keepers: Vec<Keeper>,
}

/// The storerooms, checked: without keepers nobody opens one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Storerooms {
    pub(crate) rules: StoreroomRules,
    pub(crate) keepers: BTreeSet<u32>,
}

impl Storerooms {
    /// Whether the content says anything of them.
    pub(crate) fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// The pages of every storeroom, 1 to [`MAX_STOREROOM_PAGES`].
    pub fn pages(&self) -> u8 {
        self.rules.pages
    }

    /// Whether NPCs numbered `npc` keep the storerooms.
    pub fn is_keeper(&self, npc: u32) -> bool {
        self.keepers.contains(&npc)
    }

    /// The keepers' NPC numbers.
    pub fn keepers(&self) -> impl Iterator<Item = u32> + '_ {
        self.keepers.iter().copied()
    }
}
