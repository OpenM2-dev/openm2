//! Deterministic client state machine: messages and commands in, effects out.
//!
//! Core never touches sockets, threads or the clock. The caller passes the time
//! in (`now: Millis`) and carries out the returned effects (send a message, open
//! or close a connection, show an event). The same inputs always give the same
//! outputs, which is what makes the scenario tests reliable. This crate's
//! `AGENTS.md` has the rules.
//!
//! - [`session`]: the login → character select (or create) → game flow
//!   ([`Session::step`]).
//! - [`guild`]: the guild our character is in, and those of others.
//! - [`party`]: the party our character is in.
//! - [`trade`]: the trade our character is in.
//! - [`world`]: what the session has learned (characters, our character,
//!   chat, the entities around us and how they move, points, items,
//!   quickslots, the items on the ground, the open shop, skills).

#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

pub mod duel;
pub mod emote;
pub mod guild;
pub mod party;
pub mod session;
pub mod time;
pub mod trade;
pub mod world;

pub use duel::{Duel, DuelEnd, DuelStage};
pub use emote::{EMOTE_ASKS, Emote, EmoteAsk, EmoteNotice, Emoting, Refusals};
pub use guild::{
    GUILD_ASKS, GUILD_LEADER, GUILD_MARK, GUILD_NAME, GUILD_POST, GUILD_RANKS, Guild, GuildAsk,
    GuildChange, GuildEnd, GuildMember, GuildNotice, GuildPost, GuildRank, GuildRights, KnownGuild,
    is_mark,
};
pub use party::{
    PARTY_ASKS, Party, PartyAsk, PartyChange, PartyEnd, PartyMember, PartyNotice, PartyRole,
    PartyShare,
};
pub use session::{
    BUILD, CharacterChoice, Command, ConfigError, Effect, Event, FriendChange, Input, LoginRefusal,
    NewCharacter, Phase, Refusal, ServerKind, Session, SessionConfig, SessionError, ShopRefusal,
    SignInCode, SignInOffer, SignInProvider, Stage, valid_character_name, walk_duration,
    walk_time_percent,
};
pub use time::{ConnId, Millis};
pub use trade::{
    TRADE_ASKS, TRADE_COLUMNS, TRADE_PLACES, Trade, TradeEnd, TradeItem, TradeNotice, TradeSide,
};
pub use world::{
    Affect, BAG_SLOTS, BonusOffer, BonusWork, Build, CharacterClass, CharacterSummary, ChatKind,
    ChatLine, Conversation, EconomyOf, Empire, Entity, EntityEffectKind, EntityInfo, EntityKind,
    EntityState, FRIEND_REQUESTS, Fall, FishingLine, FishingStep, FlightKind, Friend, FriendNotice,
    GOLD_POINT, GOLD_VNUM, GROUP_SKILLS, GroundItem, Item, ItemBoost, Leg, Loot, LootDrop,
    MAX_LOOT_DROPS, MAX_OFFERS, MAX_PLACEABLES, MAX_SIGN, MAX_SKILL_LEVEL, MAX_START_ITEMS,
    MAX_WEARABLES, Me, Mount, MountCost, MountOffer, MoveKind, Pace, PaletteTab, Path, PlaceKind,
    Placeable, Placement, Point, QUICK_PAGE_SLOTS, QUICK_PAGES, QUICK_SLOTS, QuickSlot,
    QuickSlotKind, SHOP_PLACES, SHOP_WIDTH, SKILL_POINT, STOREROOM_PAGE_SLOTS, STOREROOM_PAGES,
    ServerClock, Shop, ShopGood, ShopOffer, Skill, SkillChoice, SocketOffer, SocketWork, Stable,
    Stall, StallOffer, StallSign, StartItem, StartKit, Storeroom, Teacher, Told, Track,
    UpgradeCost, UpgradeFailure, UpgradeOffer, WHISPER_CONVERSATIONS, WHISPER_LINES, WORN_FROM,
    WORN_SLOTS, Wearable, WhisperKind, WhisperLine, WhisperRefusal, Window, World, degrees,
    group_skills, skill_motion, skill_of_motion,
};
