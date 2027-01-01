//! What the core asks of storage and what comes back
//! (`docs/specs/server/storage.md`).
//!
//! The core never waits: it returns a [`StoreRequest`] in an effect, the edge
//! carries it out (a database, or memory in tests) and hands the
//! [`StoreAnswer`] back as an input with the same [`RequestId`].

use std::collections::BTreeMap;

use m2_content::{Rolled, Start};

/// Numbers one store request and its answer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct RequestId(pub u64);

/// An account's number in storage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct AccountId(pub u64);

/// An account that signed in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    /// Its number.
    pub id: AccountId,
    /// Its name as stored: the provider's id, `:` and 13 letters and digits
    /// (printable ASCII, at most 30 bytes).
    pub name: String,
    /// The empire of its characters, once it has one.
    pub empire: Option<u8>,
}

/// A character as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Character {
    /// Its number in storage, never 0 (the character list uses 0 for an
    /// empty slot).
    pub id: u32,
    /// Its place in the account's list, 0 to 3.
    pub slot: u8,
    /// Its name: 1 to 24 ASCII letters and digits.
    pub name: String,
    /// Class and gender, 0 to 7.
    pub class: u8,
    /// Level.
    pub level: u8,
    /// Strength.
    pub st: u8,
    /// Vitality.
    pub ht: u8,
    /// Dexterity.
    pub dx: u8,
    /// Intelligence.
    pub iq: u8,
    /// Where it stands, east.
    pub x: i32,
    /// Where it stands, south.
    pub y: i32,
    /// Its empire, 1 to 3.
    pub empire: u8,
    /// Seconds played.
    pub playtime: u64,
    /// Health; 0 while dead. Above the maximum it enters with the
    /// maximum (storage gives characters from before health was kept the
    /// most it holds).
    pub hp: u32,
    /// Mana, likewise.
    pub sp: u32,
    /// Experience gathered towards the next level.
    pub exp: u32,
    /// The quarters of its level it has had the status points of, 0 to 3:
    /// kept, as a death may take it back below one.
    pub quarters: u8,
    /// The health and mana its levels gave it; `None` for a character from
    /// before they were kept, whose levels then count as average ones.
    pub grown: Option<Grown>,
    /// The item it used that takes the price of its next death; 0 for none.
    pub guard: u32,
    /// Gold.
    pub gold: u32,
    /// Status points not spent yet.
    pub stat_points: u16,
    /// Skill points not spent yet.
    pub skill_points: u16,
    /// How many times it was saved. Storage keeps a save only when this is
    /// higher than what it holds, so an older save that arrives late never
    /// overwrites a newer one.
    pub saves: u64,
    /// Its items, by place.
    pub items: Vec<StoredItem>,
    /// Its quickslots that hold something.
    pub quickslots: Vec<QuickSlot>,
    /// Its skill group: 0 before one is chosen, then 1 or 2.
    pub skill_group: u8,
    /// The skills it has learned.
    pub skills: Vec<StoredSkill>,
    /// The percent added to its next skill book's or soul stone's chance,
    /// 0 to 100.
    pub read_bonus: u8,
    /// Its friends, by name in lowercase. Loaded with it; saves and new
    /// characters never write them: friendships are written on their own
    /// ([`StoreRequest::AddFriendship`], [`StoreRequest::RemoveFriendship`]).
    pub friends: Vec<StoredFriend>,
    /// Its mount's level: 0 for none.
    pub mount_level: u8,
    /// Its mount's stamina.
    pub mount_stamina: u16,
    /// Horseback skill points not spent yet.
    pub mount_skill_points: u8,
    /// A game master's character whose mark doesn't show (`/gm off`).
    pub incognito: bool,
}

/// The health and mana a character's levels gave it, over its class's
/// start.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Grown {
    /// Health.
    pub hp: u32,
    /// Mana.
    pub sp: u32,
}

/// A friend of a character, as loaded with it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct StoredFriend {
    /// The friend's number in storage.
    pub id: u32,
    /// Its name, as it was created.
    pub name: String,
    /// Its account: the core finds the friend's connection by it. It never
    /// goes on the wire.
    pub account: AccountId,
}

/// A skill a character has learned, as stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct StoredSkill {
    /// The skill's number in the content's skills; never 0.
    pub skill: u8,
    /// Its level, 1 to 40.
    pub level: u8,
    /// When it may train again with a book or a soul stone, in Unix
    /// seconds; 0 for any time.
    pub next_read: u64,
}

/// An item a character holds, as stored. Storage checks only that the
/// numbers fit; the core checks where items may be when it loads them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct StoredItem {
    /// Its place: 0 to 89 in the bag, 90 and up worn (90 + its position).
    pub slot: u16,
    /// Its number in the content's items; never 0.
    pub vnum: u32,
    /// How many; never 0.
    pub count: u8,
    /// Its socket numbers: a fishing pole's points and bait, or the spirit
    /// stones in it.
    pub sockets: [u32; 3],
    /// The bonuses of this copy of it.
    pub bonuses: Rolled,
}

/// An account's characters and its storeroom, as loaded.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AccountCharacters {
    /// The characters.
    pub characters: Vec<Character>,
    /// What lies in the storeroom they share, by place.
    pub storeroom: Vec<StoredItem>,
}

/// A character to store as it is now: everything but its name, class, slot
/// and empire, its items, quickslots and skills in place of the stored ones,
/// and only if its save count is higher than the one stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Save {
    /// Whose.
    pub account: AccountId,
    /// The character as it is now.
    pub character: Character,
    /// What lies in the account's storeroom now, if it changed since it was
    /// loaded: stored in place of what lay there, in the same write as the
    /// character and only with it. An item that went from the one into the
    /// other is then never stored in both, nor in neither.
    pub storeroom: Option<Vec<StoredItem>>,
}

/// A quickslot that holds something, as stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct QuickSlot {
    /// Which, 0 to 7.
    pub index: u8,
    /// What it holds: 1 an item of the bag, 2 a skill.
    pub kind: u8,
    /// The item's place in the bag, or the skill.
    pub position: u8,
}

/// What the core asks of storage.
#[derive(Debug)]
pub enum StoreRequest {
    /// The account a provider's player signed in to: found by the issuer
    /// and subject, or made for them at their first sign-in. Never found by
    /// name or e-mail.
    IdentityLogin {
        /// The provider's id on this server, for a new account's name.
        provider: String,
        /// The provider's issuer.
        issuer: String,
        /// The player's id at the issuer.
        subject: String,
    },
    /// The account's characters and its storeroom.
    LoadCharacters {
        /// Whose.
        account: AccountId,
    },
    /// Store a new character (its `id` is 0 and is given by storage) with
    /// its items. The name must be unique, compared without case, and the
    /// slot free. The account takes the character's empire if it has none
    /// yet.
    CreateCharacter {
        /// Whose.
        account: AccountId,
        /// The character, with `id` 0.
        character: Character,
    },
    /// Store a character as it is now ([`Save`]), all at once.
    SaveCharacter {
        /// The character, and its account's storeroom.
        save: Save,
    },
    /// Store several characters as they are now, as
    /// [`StoreRequest::SaveCharacter`] does each, all or none: what one gave
    /// another (a trade) is never kept twice, nor lost.
    SaveTogether {
        /// Each with its account.
        saves: Vec<Save>,
    },
    /// Two characters become friends, both ways at once. The order does
    /// not matter, and a friendship that is stored already stays as it is.
    /// The same character twice, or one that does not exist, is an error.
    AddFriendship {
        /// The two characters' numbers.
        characters: [u32; 2],
    },
    /// Two characters stop being friends, both ways at once. The order
    /// does not matter; a friendship that is not stored is no error.
    RemoveFriendship {
        /// The two characters' numbers.
        characters: [u32; 2],
    },
    /// Guilds as they are now, each in place of the one stored with its
    /// number, if there is one; those gone; and the characters that paid for
    /// one, as [`StoreRequest::SaveCharacter`] does each: all or none. The
    /// core asks for one such write at a time. A member, or a message's
    /// writer, that is no character is an error, as is a name another guild
    /// has.
    SaveGuilds {
        /// The guilds.
        guilds: Vec<StoredGuild>,
        /// The numbers of those that are no more; one that is not stored is
        /// no error.
        gone: Vec<u32>,
        /// Who paid, each with its account.
        saves: Vec<Save>,
    },
    /// The world's placements (Build mode) as they are now, in place of the
    /// stored ones, all at once. Kept by a save's folder and the store in
    /// memory; a database refuses them (`storage.md`, "Placements").
    SavePlacements {
        /// Every placement, by number.
        placements: Vec<Placement>,
    },
    /// The world's own economy (Build mode) as it is now, in place of the
    /// stored one, all at once. Kept and refused as the placements are
    /// (`storage.md`, "The economy").
    SaveEconomy {
        /// All of it.
        economy: Economy,
    },
}

/// A guild as stored (`docs/specs/server/guilds.md`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredGuild {
    /// Its number; never 0.
    pub id: u32,
    /// Its name, which no other guild has in any case.
    pub name: String,
    /// Its ranks, from the leader's down.
    pub ranks: Vec<StoredRank>,
    /// Its members. A character is in one guild at most.
    pub members: Vec<StoredGuildMember>,
    /// What is on its board, the oldest first.
    pub posts: Vec<StoredPost>,
    /// Its mark: 16 × 12 pixels of four bytes, or none.
    pub mark: Vec<u8>,
}

/// A rank of a guild, as stored.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StoredRank {
    /// Its name.
    pub name: String,
    /// What it may do, a bit each.
    pub rights: u8,
}

/// A member of a guild: storage keeps its number and its rank, and adds the
/// rest from the character as it loads the guild.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredGuildMember {
    /// The character's number.
    pub character: u32,
    /// Its name.
    pub name: String,
    /// Class and gender, 0 to 7.
    pub class: u8,
    /// Its level, as last saved.
    pub level: u8,
    /// Its rank, 1 the leader's.
    pub rank: u8,
}

/// A message on a guild's board, as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredPost {
    /// Its number on the board.
    pub id: u32,
    /// The number of the character that wrote it.
    pub writer: u32,
    /// That character's name: added as the guild loads, not stored with it.
    pub name: String,
    /// What it says.
    pub text: String,
    /// Whether it is an announcement.
    pub announcement: bool,
}

/// What builders changed of the world's shops, loot and start (Build
/// mode), in place of what the content says, as stored
/// (`docs/specs/server/session.md`, "Build mode").
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Economy {
    /// What the shop of every NPC of a number sells, in order, by the
    /// NPC's number; empty: it has no shop.
    pub shops: BTreeMap<u32, Vec<KeptGood>>,
    /// What every monster of a number leaves, by the monster's number.
    pub loots: BTreeMap<u32, Loot>,
    /// What new characters start with.
    pub start: Option<Start>,
}

impl Economy {
    /// True while everything is as the content says.
    pub fn is_empty(&self) -> bool {
        self.shops.is_empty() && self.loots.is_empty() && self.start.is_none()
    }
}

/// Something a builder's shop sells, as stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeptGood {
    /// The item's number.
    pub item: u32,
    /// How many come in one purchase; never 0.
    pub count: u8,
    /// The gold the whole stack costs.
    pub price: u32,
}

/// What a monster leaves on the ground, as a builder said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Loot {
    /// The least and the most gold; none when the most is 0.
    pub gold: [u32; 2],
    /// The gold's chance, in parts per million.
    pub gold_chance: u32,
    /// The items, each by its own chance.
    pub drops: Vec<KeptDrop>,
}

/// An item a monster may leave, as a builder said.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeptDrop {
    /// The item's number.
    pub item: u32,
    /// How many; never 0.
    pub count: u8,
    /// Its chance, in parts per million; never 0.
    pub chance: u32,
}

/// What a placement puts in the world.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaceKind {
    /// A group of this monster or stone.
    Monster(u32),
    /// A group of packs of this number.
    Pack(u32),
    /// This NPC.
    Npc(u32),
}

impl PlaceKind {
    /// The kind on the wire (`Placement`'s `kind`) and its number.
    pub fn wire(self) -> (u8, u32) {
        match self {
            PlaceKind::Monster(number) => (0, number),
            PlaceKind::Pack(number) => (1, number),
            PlaceKind::Npc(number) => (2, number),
        }
    }

    /// The kind of `kind` and `number` on the wire; `None` for a kind that
    /// is none of the three.
    pub fn from_wire(kind: u8, number: u32) -> Option<Self> {
        match kind {
            0 => Some(PlaceKind::Monster(number)),
            1 => Some(PlaceKind::Pack(number)),
            2 => Some(PlaceKind::Npc(number)),
            _ => None,
        }
    }
}

/// Something a builder placed in the world (Build mode), as stored: a
/// group of a monster or of packs, or an NPC
/// (`docs/specs/server/session.md`, "Build mode").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placement {
    /// Its number in the world, from 1.
    pub id: u32,
    /// What it puts in the world.
    pub kind: PlaceKind,
    /// Its centre, in world units (centimetres east and south).
    pub at: (i32, i32),
    /// The way they face, in degrees (0 south, 90 east, below 360); each
    /// a random way without it. An NPC always has one.
    pub rotation: Option<u16>,
    /// How many monsters or packs; 1 for an NPC.
    pub count: u8,
    /// The radius of the area they stand and stroll in, in world units; 0
    /// for an NPC.
    pub radius: u16,
    /// Seconds from the removal of a group's last monster to its return; 0
    /// for an NPC.
    pub respawn: u32,
}

/// Why a character was not created.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CreateRefusal {
    /// Another character has that name.
    NameTaken,
    /// The slot is taken or the account has four characters.
    NoRoom,
    /// Storage could not answer.
    Unavailable,
}

/// Storage could not do what was asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreError(pub String);

/// What storage answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreAnswer {
    /// The answer to [`StoreRequest::IdentityLogin`].
    LoginChecked(Result<Account, StoreError>),
    /// The answer to [`StoreRequest::LoadCharacters`].
    Characters(Result<AccountCharacters, StoreError>),
    /// The answer to [`StoreRequest::CreateCharacter`]: the character with
    /// its new `id`.
    CharacterCreated(Result<Character, CreateRefusal>),
    /// The answer to [`StoreRequest::SaveCharacter`] and
    /// [`StoreRequest::SaveTogether`]; a save older than the one stored is
    /// skipped and answers `Ok`.
    Saved(Result<(), StoreError>),
    /// The answer to [`StoreRequest::AddFriendship`] and
    /// [`StoreRequest::RemoveFriendship`].
    FriendshipWritten(Result<(), StoreError>),
    /// The answer to [`StoreRequest::SaveGuilds`].
    GuildsSaved(Result<(), StoreError>),
    /// The answer to [`StoreRequest::SavePlacements`].
    PlacementsSaved(Result<(), StoreError>),
    /// The answer to [`StoreRequest::SaveEconomy`].
    EconomySaved(Result<(), StoreError>),
}
