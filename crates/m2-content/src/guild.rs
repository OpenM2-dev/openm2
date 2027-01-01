//! Guilds (`docs/specs/server/content.md`, "Guilds"): `guild.toml`, the
//! operator's file, which the import never writes.

use std::collections::BTreeSet;

use serde::Deserialize;

/// The most members a guild may have: as many as the protocol's Guild
/// carries.
pub const MAX_GUILD_MEMBERS: u8 = 100;

fn usual_level() -> u8 {
    40
}

fn usual_gold() -> u32 {
    200_000
}

fn usual_members() -> u8 {
    32
}

/// What founding a guild takes and how large guilds are (`[guild]`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GuildRules {
    /// The level a player founds one from, 1 to 255.
    #[serde(default = "usual_level")]
    pub level: u8,
    /// The gold it costs, at most [`crate::MAX_PRICE`].
    #[serde(default = "usual_gold")]
    pub gold: u32,
    /// The most members, 2 to [`MAX_GUILD_MEMBERS`].
    #[serde(default = "usual_members")]
    pub members: u8,
}

impl Default for GuildRules {
    fn default() -> Self {
        Self {
            level: usual_level(),
            gold: usual_gold(),
            members: usual_members(),
        }
    }
}

/// An NPC where players found guilds (`[[registrar]]`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Registrar {
    /// The NPC's monster number.
    pub npc: u32,
}

/// `guild.toml`'s entries, for [`crate::Parts`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GuildParts {
    /// `[guild]`.
    pub rules: Option<GuildRules>,
    /// The registrars.
    pub registrars: Vec<Registrar>,
}

/// The guilds' rules, checked: without registrars nobody founds one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Guilds {
    pub(crate) rules: GuildRules,
    pub(crate) registrars: BTreeSet<u32>,
}

impl Guilds {
    /// Whether the content says anything of them.
    pub(crate) fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// What founding one takes, and how large they are.
    pub fn rules(&self) -> GuildRules {
        self.rules
    }

    /// Whether players found guilds at NPCs numbered `npc`.
    pub fn is_registrar(&self, npc: u32) -> bool {
        self.registrars.contains(&npc)
    }

    /// The registrars' NPC numbers.
    pub fn registrars(&self) -> impl Iterator<Item = u32> + '_ {
        self.registrars.iter().copied()
    }
}
