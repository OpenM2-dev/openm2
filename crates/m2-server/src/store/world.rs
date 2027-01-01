//! The save's file, `world.json` (`docs/specs/server/storage.md`, "In a
//! save folder"): the store in memory's data written whole, and read back
//! with every rule a database's constraints would keep. No I/O: a save's
//! folder (`file.rs`) and a world in a browser's page (`crate::page`) read
//! and write the bytes.

use std::collections::{BTreeMap, BTreeSet};

use m2_content::{Rolled, RolledBonus, Start, StartItem};
use m2_server_core::rules::{
    GUILD_MARK, GUILD_POSTS, GUILD_RANKS, MAX_CHARACTERS, valid_character_name, valid_guild_name,
    valid_guild_post, valid_rank_name,
};
use m2_server_core::{
    Account, AccountId, Character, Economy, Grown, KeptDrop, KeptGood, Loot, PlaceKind, Placement,
    QuickSlot, StoredGuild, StoredGuildMember, StoredItem, StoredPost, StoredRank, StoredSkill,
};
use serde::{Deserialize, Serialize};

use super::memory::{MemoryData, check_guilds};

/// The save's file, in its folder.
pub const WORLD_FILE: &str = "world.json";
/// Where a write goes before it takes the save's place.
pub const TEMP_FILE: &str = "world.json.tmp";
/// What a server holds while it runs on the save.
pub const LOCK_FILE: &str = "world.lock";
/// The newest format this server reads and writes: 5 holds the bonuses of
/// copies of items. A world is written in the oldest format that holds it,
/// which an older server still reads.
pub(crate) const FORMAT: u32 = 5;
/// The format of a world whose items have none: it holds what lies in
/// accounts' storerooms, and guilds.
const FORMAT_SHARED: u32 = 4;
/// The format of a world with nothing in a storeroom and no guild: it holds
/// what a character's levels gave it, the quarters of its level it has had and
/// what takes its next death's price.
const FORMAT_GROWN: u32 = 3;
/// The format of a world whose characters have none of those: it holds what
/// builders made (Build mode: placements, shops, loot and the start).
const FORMAT_BUILT: u32 = 2;
/// The format of a world nobody built.
const FORMAT_NOT_BUILT: u32 = 1;
/// The most goods in a shop, items in a monster's loot and items new
/// characters start with: as many as their messages carry.
const MAX_SHOP: usize = 40;
const MAX_LOOT: usize = 100;
const MAX_START: usize = 90;
/// A certain chance, in parts per million.
const CERTAIN: u32 = 1_000_000;
/// The largest file read, in bytes.
pub(crate) const MAX_SIZE: u64 = 64 * 1024 * 1024;
/// The most quickslots' places (four pages of eight).
const QUICKSLOTS: u8 = 32;

/// The file's bytes for `data`, as a save's folder and a page write them.
pub(crate) fn to_bytes(data: &MemoryData) -> Result<Vec<u8>, serde_json::Error> {
    serde_json::to_vec_pretty(&WorldFile::of(data))
}

/// Why a save's bytes are not a world this server takes.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ParseError {
    /// Written by a newer server, in this format.
    Newer(u32),
    /// Not a save, or it breaks a rule: what is wrong.
    Damaged(String),
}

/// Only the format, read first, so a newer file is told from a damaged one.
#[derive(Deserialize)]
struct Format {
    format: u32,
}

/// The world in a save's bytes, at most [`MAX_SIZE`] of them (the caller
/// checks), once every rule holds.
pub(crate) fn parse(bytes: &[u8]) -> Result<MemoryData, ParseError> {
    let damaged = |why: String| ParseError::Damaged(why);
    let Format { format } =
        serde_json::from_slice(bytes).map_err(|error| damaged(error.to_string()))?;
    if format > FORMAT {
        return Err(ParseError::Newer(format));
    }
    if format < FORMAT_NOT_BUILT {
        return Err(damaged(format!("format {format}")));
    }
    let file: WorldFile =
        serde_json::from_slice(bytes).map_err(|error| damaged(error.to_string()))?;
    if format == FORMAT_NOT_BUILT && file.is_built() {
        return Err(damaged(
            "placements, shops, loot or a start in a world of format 1".to_owned(),
        ));
    }
    if format < FORMAT && file.has_bonuses() {
        return Err(damaged(format!(
            "bonuses of items in a world of format {format}"
        )));
    }
    if format < FORMAT_SHARED && !file.storerooms.is_empty() {
        return Err(damaged(format!("storerooms in a world of format {format}")));
    }
    if format < FORMAT_SHARED && !file.guilds.is_empty() {
        return Err(damaged(format!("guilds in a world of format {format}")));
    }
    if format < FORMAT_GROWN && file.characters.iter().any(CharacterRow::has_grown) {
        return Err(damaged(format!(
            "what a character's levels gave it in a world of format {format}"
        )));
    }
    file.into_data().map_err(damaged)
}

/// The save as written: `docs/specs/server/storage.md`, "In a save folder".
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WorldFile {
    format: u32,
    next_account: u64,
    next_character: u32,
    accounts: Vec<AccountRow>,
    identities: Vec<IdentityRow>,
    characters: Vec<CharacterRow>,
    /// Each friendship once, the lower character number first.
    friendships: Vec<[u32; 2]>,
    /// What builders placed (Build mode), by number; only in format 2.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    placements: Vec<PlacementRow>,
    /// The shops builders changed, by NPC; only in format 2.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    shops: Vec<ShopRow>,
    /// The monsters whose loot builders changed; only in format 2.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    loot: Vec<LootRow>,
    /// What builders said new characters start with; only in format 2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    start: Option<StartRow>,
    /// What lies in accounts' storerooms, by account, those with nothing
    /// left out; only from format 4.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    storerooms: Vec<StoreroomRow>,
    /// Guilds, by number; only from format 4.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    guilds: Vec<GuildRow>,
}

/// A guild.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct GuildRow {
    id: u32,
    name: String,
    /// From the leader's down.
    ranks: Vec<RankRow>,
    members: Vec<MemberRow>,
    /// The oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    posts: Vec<PostRow>,
    /// 16 × 12 pixels of four bytes in hex, left out when none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    mark: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RankRow {
    name: String,
    rights: u8,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct MemberRow {
    character: u32,
    rank: u8,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PostRow {
    id: u32,
    writer: u32,
    text: String,
    #[serde(default, skip_serializing_if = "none")]
    announcement: bool,
}

impl GuildRow {
    fn of(guild: &StoredGuild) -> Self {
        Self {
            id: guild.id,
            name: guild.name.clone(),
            ranks: guild
                .ranks
                .iter()
                .map(|rank| RankRow {
                    name: rank.name.clone(),
                    rights: rank.rights,
                })
                .collect(),
            members: guild
                .members
                .iter()
                .map(|member| MemberRow {
                    character: member.character,
                    rank: member.rank,
                })
                .collect(),
            posts: guild
                .posts
                .iter()
                .map(|post| PostRow {
                    id: post.id,
                    writer: post.writer,
                    text: post.text.clone(),
                    announcement: post.announcement,
                })
                .collect(),
            mark: guild
                .mark
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect(),
        }
    }

    /// The guild, once its fields are a guild's; else what is wrong.
    fn into_guild(self) -> Result<StoredGuild, String> {
        let id = self.id;
        let bad = |what: &str| Err(format!("guild {id}'s {what}"));
        if id == 0 || !valid_guild_name(&self.name) {
            return bad("number is 0, or its name is not 2 to 12 letters and digits");
        }
        if self.ranks.len() != usize::from(GUILD_RANKS)
            || !self.ranks.iter().all(|rank| valid_rank_name(&rank.name))
        {
            return bad("ranks are not 15 with a name each");
        }
        let leaders = self.members.iter().filter(|member| member.rank == 1);
        if leaders.count() != 1
            || !self
                .members
                .iter()
                .all(|member| (1..=GUILD_RANKS).contains(&member.rank))
        {
            return bad("members are not one leader and others of rank 2 to 15");
        }
        let mut posts = BTreeSet::new();
        if self.posts.len() > GUILD_POSTS || !self.posts.iter().all(|post| posts.insert(post.id)) {
            return bad("board is not at most 12 messages, each with a number of its own");
        }
        if !self.posts.iter().all(|post| valid_guild_post(&post.text)) {
            return bad("board has a message that is not 1 to 50 characters");
        }
        let Some(mark) = mark_of(&self.mark) else {
            return bad("mark is not 16 by 12 pixels");
        };
        Ok(StoredGuild {
            id,
            name: self.name,
            ranks: self
                .ranks
                .into_iter()
                .map(|rank| StoredRank {
                    name: rank.name,
                    rights: rank.rights,
                })
                .collect(),
            members: self
                .members
                .into_iter()
                .map(|member| StoredGuildMember {
                    character: member.character,
                    name: String::new(),
                    class: 0,
                    level: 0,
                    rank: member.rank,
                })
                .collect(),
            posts: self
                .posts
                .into_iter()
                .map(|post| StoredPost {
                    id: post.id,
                    writer: post.writer,
                    name: String::new(),
                    text: post.text,
                    announcement: post.announcement,
                })
                .collect(),
            mark,
        })
    }
}

/// A mark's bytes from its hex: as many as a mark has, or none.
fn mark_of(hex: &str) -> Option<Vec<u8>> {
    if !(hex.is_empty() || hex.len() == GUILD_MARK * 2) || !hex.is_ascii() {
        return None;
    }
    (0..hex.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(hex.get(at..at + 2)?, 16).ok())
        .collect()
}

/// What lies in an account's storeroom.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoreroomRow {
    account: u64,
    items: Vec<ItemRow>,
}

/// What an NPC's shop sells, in order.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ShopRow {
    npc: u32,
    goods: Vec<GoodRow>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct GoodRow {
    item: u32,
    count: u8,
    price: u32,
}

/// What a monster leaves; chances in parts per million.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LootRow {
    monster: u32,
    gold: [u32; 2],
    gold_chance: u32,
    drops: Vec<DropRow>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DropRow {
    item: u32,
    count: u8,
    chance: u32,
}

/// What new characters start with, as `start.toml` says it.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StartRow {
    level: u8,
    gold: u32,
    items: Vec<StartItemRow>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StartItemRow {
    item: u32,
    count: u8,
    /// Who gets it, 0 to 7; empty for all.
    races: Vec<u8>,
    wear: bool,
}

/// The rows of `economy`.
fn economy_rows(economy: &Economy) -> (Vec<ShopRow>, Vec<LootRow>, Option<StartRow>) {
    let shops = economy
        .shops
        .iter()
        .map(|(npc, goods)| ShopRow {
            npc: *npc,
            goods: goods
                .iter()
                .map(|good| GoodRow {
                    item: good.item,
                    count: good.count,
                    price: good.price,
                })
                .collect(),
        })
        .collect();
    let loot = economy
        .loots
        .iter()
        .map(|(monster, loot)| LootRow {
            monster: *monster,
            gold: loot.gold,
            gold_chance: loot.gold_chance,
            drops: loot
                .drops
                .iter()
                .map(|drop| DropRow {
                    item: drop.item,
                    count: drop.count,
                    chance: drop.chance,
                })
                .collect(),
        })
        .collect();
    let start = economy.start.as_ref().map(|start| StartRow {
        level: start.level,
        gold: start.gold,
        items: start
            .items
            .iter()
            .map(|item| StartItemRow {
                item: item.item,
                count: item.count,
                races: item.races.clone(),
                wear: item.wear,
            })
            .collect(),
    });
    (shops, loot, start)
}

/// The economy of these rows, once each has what its message could carry;
/// else what is wrong. Whether the content has its items, NPCs and
/// monsters is the server's to see.
fn economy_of(
    shops: Vec<ShopRow>,
    loot: Vec<LootRow>,
    start: Option<StartRow>,
) -> Result<Economy, String> {
    let mut economy = Economy::default();
    let chance = |ppm: u32| (1..=CERTAIN).contains(&ppm);
    for row in shops {
        let npc = row.npc;
        if row.goods.len() > MAX_SHOP || row.goods.iter().any(|g| g.item == 0 || g.count == 0) {
            return Err(format!("the shop of NPC {npc} does not fit a shop"));
        }
        let goods = row.goods.iter().map(|good| KeptGood {
            item: good.item,
            count: good.count,
            price: good.price,
        });
        if economy.shops.insert(npc, goods.collect()).is_some() {
            return Err(format!("two shops of NPC {npc}"));
        }
    }
    for row in loot {
        let monster = row.monster;
        let drops_fit = row.drops.len() <= MAX_LOOT
            && row
                .drops
                .iter()
                .all(|drop| drop.item != 0 && drop.count != 0 && chance(drop.chance));
        if !drops_fit || row.gold[0] > row.gold[1] || !chance(row.gold_chance) {
            return Err(format!("the loot of monster {monster} does not fit"));
        }
        let loot = Loot {
            gold: row.gold,
            gold_chance: row.gold_chance,
            drops: row
                .drops
                .iter()
                .map(|drop| KeptDrop {
                    item: drop.item,
                    count: drop.count,
                    chance: drop.chance,
                })
                .collect(),
        };
        if economy.loots.insert(monster, loot).is_some() {
            return Err(format!("the loot of monster {monster} twice"));
        }
    }
    if let Some(row) = start {
        let items_fit = row.items.len() <= MAX_START
            && row.items.iter().all(|item| {
                item.item != 0 && item.count != 0 && item.races.iter().all(|race| *race < 8)
            });
        if row.level == 0 || !items_fit {
            return Err("what new characters start with does not fit".to_owned());
        }
        economy.start = Some(Start {
            level: row.level,
            gold: row.gold,
            items: row
                .items
                .into_iter()
                .map(|item| StartItem {
                    item: item.item,
                    count: item.count,
                    races: item.races,
                    wear: item.wear,
                })
                .collect(),
        });
    }
    Ok(economy)
}

/// A placement as written: its point in world units, as the server keeps
/// it (`docs/specs/server/storage.md`, "In a save folder").
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PlacementRow {
    id: u32,
    /// `monster` (a group of a monster or stone), `pack` or `npc`.
    kind: String,
    number: u32,
    x: i32,
    y: i32,
    rotation: Option<u16>,
    count: u8,
    radius: u16,
    respawn: u32,
}

impl PlacementRow {
    fn of(placement: &Placement) -> Self {
        let (kind, number) = match placement.kind {
            PlaceKind::Monster(number) => ("monster", number),
            PlaceKind::Pack(number) => ("pack", number),
            PlaceKind::Npc(number) => ("npc", number),
        };
        Self {
            id: placement.id,
            kind: kind.to_owned(),
            number,
            x: placement.at.0,
            y: placement.at.1,
            rotation: placement.rotation,
            count: placement.count,
            radius: placement.radius,
            respawn: placement.respawn,
        }
    }

    /// The placement, once its fields fit its kind; else what is wrong.
    fn into_placement(self) -> Result<Placement, String> {
        let id = self.id;
        if id == 0 {
            return Err("a placement has number 0".to_owned());
        }
        let kind = match self.kind.as_str() {
            "monster" => PlaceKind::Monster(self.number),
            "pack" => PlaceKind::Pack(self.number),
            "npc" => PlaceKind::Npc(self.number),
            other => return Err(format!("placement {id}'s kind {other:?} is none")),
        };
        if self.rotation.is_some_and(|rotation| rotation >= 360) {
            return Err(format!("placement {id}'s rotation is not below 360"));
        }
        let fits = match kind {
            PlaceKind::Npc(_) => {
                self.rotation.is_some() && self.count == 1 && self.radius == 0 && self.respawn == 0
            }
            PlaceKind::Monster(_) | PlaceKind::Pack(_) => self.count >= 1,
        };
        if !fits {
            return Err(format!(
                "placement {id}'s count, radius, respawn or rotation does not fit its kind"
            ));
        }
        Ok(Placement {
            id,
            kind,
            at: (self.x, self.y),
            rotation: self.rotation,
            count: self.count,
            radius: self.radius,
            respawn: self.respawn,
        })
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct AccountRow {
    id: u64,
    name: String,
    empire: Option<u8>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct IdentityRow {
    issuer: String,
    subject: String,
    account: u64,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CharacterRow {
    account: u64,
    id: u32,
    slot: u8,
    name: String,
    class: u8,
    level: u8,
    st: u8,
    ht: u8,
    dx: u8,
    iq: u8,
    x: i32,
    y: i32,
    empire: u8,
    playtime: u64,
    hp: u32,
    sp: u32,
    exp: u32,
    gold: u32,
    stat_points: u16,
    skill_points: u16,
    saves: u64,
    items: Vec<ItemRow>,
    quickslots: Vec<QuickSlotRow>,
    skill_group: u8,
    skills: Vec<SkillRow>,
    read_bonus: u8,
    mount_level: u8,
    mount_stamina: u16,
    mount_skill_points: u8,
    incognito: bool,
    /// The health and mana its levels gave it, left out at level 1 and for
    /// a character from before they were kept; only in format 3, as are the
    /// next two.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    grown: Option<[u32; 2]>,
    /// The quarters of its level it has had, left out when none.
    #[serde(default, skip_serializing_if = "none")]
    quarters: u8,
    /// The item that takes its next death's price, left out when none.
    #[serde(default, skip_serializing_if = "none")]
    guard: u32,
}

/// Whether a number is 0: a field left out of the save.
fn none<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

impl CharacterRow {
    /// Whether it has anything only format 3 holds.
    fn has_grown(&self) -> bool {
        self.grown.is_some() || self.quarters != 0 || self.guard != 0
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ItemRow {
    slot: u16,
    vnum: u32,
    count: u8,
    sockets: [u32; 3],
    /// A number and what it adds for each of its bonuses, left out when it
    /// has none; only in format 5.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    bonuses: Vec<(u8, u16)>,
}

impl ItemRow {
    fn of(item: &StoredItem) -> Self {
        Self {
            slot: item.slot,
            vnum: item.vnum,
            count: item.count,
            sockets: item.sockets,
            bonuses: item.bonuses.iter().map(|b| (b.kind, b.value)).collect(),
        }
    }

    /// Its bonuses, those that are none or twice there left out.
    fn rolled(&self) -> Rolled {
        let bonuses = self.bonuses.iter();
        Rolled::of(bonuses.map(|&(kind, value)| RolledBonus { kind, value }))
    }

    fn into_item(self) -> StoredItem {
        StoredItem {
            slot: self.slot,
            vnum: self.vnum,
            count: self.count,
            sockets: self.sockets,
            bonuses: self.rolled(),
        }
    }
}

/// Whether `items` are each a number and a count in a place of their own,
/// with at most five bonuses, each of another number.
fn items_fit(items: &[ItemRow]) -> bool {
    let mut places = BTreeSet::new();
    let mut each = items.iter();
    each.all(|item| {
        item.vnum != 0
            && item.count != 0
            && item.rolled().len() == item.bonuses.len()
            && places.insert(item.slot)
    })
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct QuickSlotRow {
    index: u8,
    kind: u8,
    position: u8,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SkillRow {
    skill: u8,
    level: u8,
    next_read: u64,
}

impl WorldFile {
    /// Whether builders made anything of it (Build mode).
    fn is_built(&self) -> bool {
        !(self.placements.is_empty()
            && self.shops.is_empty()
            && self.loot.is_empty()
            && self.start.is_none())
    }

    /// Whether an item in it has bonuses of its own.
    fn has_bonuses(&self) -> bool {
        let worn = self.characters.iter().flat_map(|c| &c.items);
        let stored = self.storerooms.iter().flat_map(|room| &room.items);
        worn.chain(stored).any(|item| !item.bonuses.is_empty())
    }

    fn of(data: &MemoryData) -> Self {
        let (shops, loot, start) = economy_rows(&data.economy);
        let mut world = Self {
            format: if data.placements.is_empty() && data.economy.is_empty() {
                FORMAT_NOT_BUILT
            } else {
                FORMAT_BUILT
            },
            next_account: data.next_account,
            next_character: data.next_character,
            accounts: data
                .accounts
                .values()
                .map(|account| AccountRow {
                    id: account.id.0,
                    name: account.name.clone(),
                    empire: account.empire,
                })
                .collect(),
            identities: data
                .identities
                .iter()
                .map(|((issuer, subject), account)| IdentityRow {
                    issuer: issuer.clone(),
                    subject: subject.clone(),
                    account: *account,
                })
                .collect(),
            characters: data
                .characters
                .values()
                .map(|(account, c)| CharacterRow {
                    account: *account,
                    id: c.id,
                    slot: c.slot,
                    name: c.name.clone(),
                    class: c.class,
                    level: c.level,
                    st: c.st,
                    ht: c.ht,
                    dx: c.dx,
                    iq: c.iq,
                    x: c.x,
                    y: c.y,
                    empire: c.empire,
                    playtime: c.playtime,
                    hp: c.hp,
                    sp: c.sp,
                    exp: c.exp,
                    gold: c.gold,
                    stat_points: c.stat_points,
                    skill_points: c.skill_points,
                    saves: c.saves,
                    items: c.items.iter().map(ItemRow::of).collect(),
                    quickslots: c
                        .quickslots
                        .iter()
                        .map(|q| QuickSlotRow {
                            index: q.index,
                            kind: q.kind,
                            position: q.position,
                        })
                        .collect(),
                    skill_group: c.skill_group,
                    skills: c
                        .skills
                        .iter()
                        .map(|s| SkillRow {
                            skill: s.skill,
                            level: s.level,
                            next_read: s.next_read,
                        })
                        .collect(),
                    read_bonus: c.read_bonus,
                    mount_level: c.mount_level,
                    mount_stamina: c.mount_stamina,
                    mount_skill_points: c.mount_skill_points,
                    incognito: c.incognito,
                    grown: c
                        .grown
                        .filter(|grown| c.level > 1 || *grown != Grown::default())
                        .map(|grown| [grown.hp, grown.sp]),
                    quarters: c.quarters,
                    guard: c.guard,
                })
                .collect(),
            friendships: data.friendships.iter().map(|&(a, b)| [a, b]).collect(),
            placements: data.placements.iter().map(PlacementRow::of).collect(),
            shops,
            loot,
            start,
            storerooms: data
                .storerooms
                .iter()
                .filter(|(_, items)| !items.is_empty())
                .map(|(account, items)| StoreroomRow {
                    account: *account,
                    items: items.iter().map(ItemRow::of).collect(),
                })
                .collect(),
            guilds: data.guilds.values().map(GuildRow::of).collect(),
        };
        if world.characters.iter().any(CharacterRow::has_grown) {
            world.format = FORMAT_GROWN;
        }
        if !world.storerooms.is_empty() || !world.guilds.is_empty() {
            world.format = FORMAT_SHARED;
        }
        if world.has_bonuses() {
            world.format = FORMAT;
        }
        world
    }

    /// The data, once every rule a database's constraints would keep
    /// holds; else what breaks first.
    fn into_data(self) -> Result<MemoryData, String> {
        let mut data = MemoryData {
            next_account: self.next_account,
            next_character: self.next_character,
            ..MemoryData::default()
        };
        let mut names = BTreeSet::new();
        for row in self.accounts {
            let id = row.id;
            if id == 0 || id > self.next_account {
                return Err(format!(
                    "account {id} is not between 1 and next_account ({})",
                    self.next_account
                ));
            }
            if !(1..=30).contains(&row.name.len())
                || !row.name.bytes().all(|b| b.is_ascii_graphic())
            {
                return Err(format!(
                    "account {id}'s name is not 1 to 30 printable characters"
                ));
            }
            if !names.insert(row.name.to_ascii_lowercase()) {
                return Err(format!("two accounts are named {}", row.name));
            }
            if row.empire.is_some_and(|empire| !(1..=3).contains(&empire)) {
                return Err(format!("account {id}'s empire is not 1 to 3"));
            }
            let account = Account {
                id: AccountId(id),
                name: row.name,
                empire: row.empire,
            };
            if data.accounts.insert(id, account).is_some() {
                return Err(format!("two accounts are number {id}"));
            }
        }
        for row in self.identities {
            if !(1..=512).contains(&row.issuer.len()) || !(1..=255).contains(&row.subject.len()) {
                return Err(format!(
                    "an identity of account {} is not an issuer of 1 to 512 bytes and a subject of 1 to 255",
                    row.account
                ));
            }
            if !data.accounts.contains_key(&row.account) {
                return Err(format!("an identity names no account {}", row.account));
            }
            let key = (row.issuer, row.subject);
            if data.identities.insert(key, row.account).is_some() {
                return Err("two identities are the same".to_owned());
            }
        }
        let mut character_names = BTreeSet::new();
        let mut slots: BTreeMap<u64, BTreeSet<u8>> = BTreeMap::new();
        for row in self.characters {
            let id = row.id;
            let character = row.into_character(self.next_character)?;
            if !data.accounts.contains_key(&character.0) {
                return Err(format!("character {id} names no account {}", character.0));
            }
            if !character_names.insert(character.1.name.to_ascii_lowercase()) {
                return Err(format!("two characters are named {}", character.1.name));
            }
            let taken = slots.entry(character.0).or_default();
            if !taken.insert(character.1.slot) || taken.len() > MAX_CHARACTERS {
                return Err(format!(
                    "account {} has two characters in slot {}, or more than {MAX_CHARACTERS}",
                    character.0, character.1.slot
                ));
            }
            if data.characters.insert(id, character).is_some() {
                return Err(format!("two characters are number {id}"));
            }
        }
        for StoreroomRow { account, items } in self.storerooms {
            if !data.accounts.contains_key(&account) {
                return Err(format!("a storeroom names no account {account}"));
            }
            if items.is_empty() || !items_fit(&items) {
                return Err(format!(
                    "the items in account {account}'s storeroom are not each a number and a count in a place of their own with up to five bonuses, or there are none"
                ));
            }
            let items = items.into_iter().map(ItemRow::into_item).collect();
            if data.storerooms.insert(account, items).is_some() {
                return Err(format!("two storerooms of account {account}"));
            }
        }
        for [a, b] in self.friendships {
            if a >= b {
                return Err(format!("the friendship {a}, {b} is not lower first"));
            }
            if !data.characters.contains_key(&a) || !data.characters.contains_key(&b) {
                return Err(format!("the friendship {a}, {b} names no such character"));
            }
            if !data.friendships.insert((a, b)) {
                return Err(format!("the friendship {a}, {b} is there twice"));
            }
        }
        for row in self.guilds {
            let guild = row.into_guild()?;
            if let Some(twice) = data.guilds.insert(guild.id, guild) {
                return Err(format!("two guilds are number {}", twice.id));
            }
        }
        check_guilds(&data.guilds, |character| {
            data.characters.contains_key(&character)
        })?;
        let mut numbers = BTreeSet::new();
        for row in self.placements {
            let placement = row.into_placement()?;
            if !numbers.insert(placement.id) {
                return Err(format!("two placements are number {}", placement.id));
            }
            data.placements.push(placement);
        }
        data.placements.sort_by_key(|placement| placement.id);
        data.economy = economy_of(self.shops, self.loot, self.start)?;
        Ok(data)
    }
}

impl CharacterRow {
    fn into_character(self, next: u32) -> Result<(u64, Character), String> {
        let id = self.id;
        let bad = |what: &str| Err(format!("character {id}'s {what}"));
        if id == 0 || id > next {
            return Err(format!(
                "character {id} is not between 1 and next_character ({next})"
            ));
        }
        if !valid_character_name(self.name.as_bytes()) {
            return bad("name is not 1 to 24 letters and digits");
        }
        if usize::from(self.slot) >= MAX_CHARACTERS {
            return bad("slot is not 0 to 3");
        }
        if self.class > 7 {
            return bad("class is not 0 to 7");
        }
        if self.level == 0 {
            return bad("level is 0");
        }
        if !(1..=3).contains(&self.empire) {
            return bad("empire is not 1 to 3");
        }
        if self.skill_group > 2 {
            return bad("skill group is not 0 to 2");
        }
        if self.read_bonus > 100 {
            return bad("read bonus is over 100");
        }
        if !items_fit(&self.items) {
            return bad(
                "items are not each a number and a count in a place of their own, with up to five bonuses",
            );
        }
        let mut indices = BTreeSet::new();
        for quickslot in &self.quickslots {
            if quickslot.index >= QUICKSLOTS || !indices.insert(quickslot.index) {
                return bad("quickslots are not each in a place of their own, 0 to 31");
            }
        }
        let mut learned = BTreeSet::new();
        for skill in &self.skills {
            if skill.skill == 0 || !(1..=40).contains(&skill.level) || !learned.insert(skill.skill)
            {
                return bad("skills are not each learned once at a level of 1 to 40");
            }
        }
        if self.quarters > 3 {
            return bad("the quarters of a level are not 0 to 3");
        }
        let character = Character {
            id,
            slot: self.slot,
            name: self.name,
            class: self.class,
            level: self.level,
            st: self.st,
            ht: self.ht,
            dx: self.dx,
            iq: self.iq,
            x: self.x,
            y: self.y,
            empire: self.empire,
            playtime: self.playtime,
            hp: self.hp,
            sp: self.sp,
            exp: self.exp,
            gold: self.gold,
            stat_points: self.stat_points,
            skill_points: self.skill_points,
            saves: self.saves,
            items: self.items.into_iter().map(ItemRow::into_item).collect(),
            quickslots: self
                .quickslots
                .into_iter()
                .map(|q| QuickSlot {
                    index: q.index,
                    kind: q.kind,
                    position: q.position,
                })
                .collect(),
            skill_group: self.skill_group,
            skills: self
                .skills
                .into_iter()
                .map(|s| StoredSkill {
                    skill: s.skill,
                    level: s.level,
                    next_read: s.next_read,
                })
                .collect(),
            read_bonus: self.read_bonus,
            friends: Vec::new(),
            mount_level: self.mount_level,
            mount_stamina: self.mount_stamina,
            mount_skill_points: self.mount_skill_points,
            incognito: self.incognito,
            grown: self.grown.map(|[hp, sp]| Grown { hp, sp }),
            quarters: self.quarters,
            guard: self.guard,
        };
        Ok((self.account, character))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn world(characters: &str) -> String {
        format!(
            r#"{{"format": 1, "next_account": 1, "next_character": 1,
            "accounts": [{{"id": 1, "name": "key:abcdefghijklm", "empire": 3}}],
            "identities": [{{"issuer": "openm2:key", "subject": "ed25519:00", "account": 1}}],
            "characters": [{characters}],
            "friendships": []}}"#
        )
    }

    const HERO: &str = r#"{"account": 1, "id": 1, "slot": 0, "name": "Hero", "class": 0,
        "level": 1, "st": 6, "ht": 4, "dx": 3, "iq": 3, "x": 963400, "y": 278200,
        "empire": 3, "playtime": 0, "hp": 100, "sp": 50, "exp": 0, "gold": 0,
        "stat_points": 0, "skill_points": 0, "saves": 0,
        "items": [{"slot": 0, "vnum": 27001, "count": 5, "sockets": [0, 0, 0]}],
        "quickslots": [{"index": 0, "kind": 1, "position": 0}],
        "skill_group": 0, "skills": [{"skill": 1, "level": 1, "next_read": 0}],
        "read_bonus": 0, "mount_level": 0, "mount_stamina": 0, "mount_skill_points": 0,
        "incognito": false}"#;

    #[test]
    fn a_save_is_read_and_written_back_the_same() {
        let data = parse(world(HERO).as_bytes()).unwrap();
        assert_eq!(data.accounts.len(), 1);
        assert_eq!(data.characters.len(), 1);
        let written = serde_json::to_vec(&WorldFile::of(&data)).unwrap();
        assert_eq!(parse(&written).unwrap(), data);
    }

    #[test]
    fn the_specs_example_is_a_save_that_opens() {
        let spec = include_str!("../../../../docs/specs/server/storage.md");
        let (_, example) = spec.split_once("```json").unwrap();
        let (example, _) = example.split_once("```").unwrap();
        let data = parse(example.as_bytes()).unwrap();
        assert_eq!((data.characters.len(), data.placements.len()), (1, 1));
    }

    #[test]
    fn what_levels_gave_is_read_and_written_back_in_format_3() {
        let old = parse(world(HERO).as_bytes()).unwrap();
        let hero = |data: &MemoryData| data.characters.values().next().unwrap().1.clone();
        // From before they were kept: nothing said, and written so.
        assert_eq!((hero(&old).grown, hero(&old).quarters), (None, 0));
        assert_eq!(WorldFile::of(&old).format, FORMAT_NOT_BUILT);
        let grown = |fields: &str, format: u32| {
            let hero = HERO.replacen("\"incognito\": false", fields, 1);
            world(&hero).replacen("\"format\": 1,", &format!("\"format\": {format},"), 1)
        };
        let fields = r#""incognito": false, "grown": [812, 401], "quarters": 2, "guard": 71004"#;
        let data = parse(grown(fields, 3).as_bytes()).unwrap();
        let c = hero(&data);
        assert_eq!(c.grown, Some(Grown { hp: 812, sp: 401 }));
        assert_eq!((c.quarters, c.guard), (2, 71_004));
        let file = WorldFile::of(&data);
        assert_eq!(file.format, FORMAT_GROWN);
        let written = serde_json::to_vec(&file).unwrap();
        assert_eq!(parse(&written).unwrap(), data);
        // Any of them alone needs the format; level 1's nothing doesn't.
        for (field, format) in [
            (r#""grown": [812, 401]"#, FORMAT_GROWN),
            (r#""quarters": 1"#, FORMAT_GROWN),
            (r#""guard": 1"#, FORMAT_GROWN),
            (r#""grown": [0, 0]"#, FORMAT_NOT_BUILT),
        ] {
            let fields = format!("\"incognito\": false, {field}");
            let data = parse(grown(&fields, 3).as_bytes()).unwrap();
            assert_eq!(WorldFile::of(&data).format, format, "{field}");
            assert!(matches!(
                parse(grown(&fields, 2).as_bytes()),
                Err(ParseError::Damaged(_))
            ));
        }
        // Past level 1 nothing given is said too, not taken for unknown.
        let none = grown(r#""incognito": false, "grown": [0, 0]"#, 3).replacen(
            "\"level\": 1,",
            "\"level\": 2,",
            1,
        );
        let data = parse(none.as_bytes()).unwrap();
        let written = serde_json::to_vec(&WorldFile::of(&data)).unwrap();
        assert_eq!(parse(&written).unwrap(), data);
        assert_eq!(hero(&data).grown, Some(Grown::default()));
        let past = r#""incognito": false, "quarters": 4"#;
        assert!(matches!(
            parse(grown(past, 3).as_bytes()),
            Err(ParseError::Damaged(_))
        ));
    }

    #[test]
    fn a_newer_format_is_told_apart_from_damage() {
        assert_eq!(
            parse(br#"{"format": 6, "whatever": true}"#),
            Err(ParseError::Newer(6))
        );
        assert!(matches!(parse(b"not json"), Err(ParseError::Damaged(_))));
        assert!(matches!(
            parse(br#"{"format": 0}"#),
            Err(ParseError::Damaged(_))
        ));
        let unknown = world(HERO).replacen("\"format\": 1,", "\"format\": 1, \"extra\": 1,", 1);
        assert!(matches!(
            parse(unknown.as_bytes()),
            Err(ParseError::Damaged(_))
        ));
    }

    const PLACEMENTS: &str = r#"[
        {"id": 2, "kind": "npc", "number": 9001, "x": 100, "y": 200, "rotation": 90,
         "count": 1, "radius": 0, "respawn": 0},
        {"id": 5, "kind": "pack", "number": 7, "x": -100, "y": 300, "rotation": null,
         "count": 3, "radius": 800, "respawn": 60}
    ]"#;

    /// A world of format 2 with these placements.
    fn placed(placements: &str) -> String {
        world(HERO)
            .replacen("\"format\": 1,", "\"format\": 2,", 1)
            .replace(
                "\"friendships\": []",
                &format!("\"friendships\": [], \"placements\": {placements}"),
            )
    }

    #[test]
    fn placements_are_read_and_written_back_in_format_2() {
        let data = parse(placed(PLACEMENTS).as_bytes()).unwrap();
        assert_eq!(
            data.placements,
            [
                Placement {
                    id: 2,
                    kind: PlaceKind::Npc(9001),
                    at: (100, 200),
                    rotation: Some(90),
                    count: 1,
                    radius: 0,
                    respawn: 0,
                },
                Placement {
                    id: 5,
                    kind: PlaceKind::Pack(7),
                    at: (-100, 300),
                    rotation: None,
                    count: 3,
                    radius: 800,
                    respawn: 60,
                },
            ]
        );
        let written = WorldFile::of(&data);
        assert_eq!(written.format, 2);
        let written = serde_json::to_vec(&written).unwrap();
        assert_eq!(parse(&written).unwrap(), data);
    }

    /// A world of format 4 with these storerooms.
    fn with_storerooms(storerooms: &str) -> String {
        world(HERO)
            .replacen("\"format\": 1,", "\"format\": 4,", 1)
            .replace(
                "\"friendships\": []",
                &format!("\"friendships\": [], \"storerooms\": {storerooms}"),
            )
    }

    const STOREROOM: &str = r#"[{"account": 1, "items": [
        {"slot": 0, "vnum": 19, "count": 1, "sockets": [0, 0, 0]},
        {"slot": 134, "vnum": 27001, "count": 200, "sockets": [1, 28430, 0]}]}]"#;

    /// Bonuses of a copy of an item, in a bag or in a storeroom.
    #[test]
    fn bonuses_are_read_and_written_back_in_format_5() {
        let hers = |bonuses: &str, format: u32| {
            let item = r#""count": 5, "sockets": [0, 0, 0]"#;
            let hero = HERO.replacen(item, &format!("{item}{bonuses}"), 1);
            world(&hero).replacen("\"format\": 1,", &format!("\"format\": {format},"), 1)
        };
        let keen = r#", "bonuses": [[15, 8], [1, 500]]"#;
        let data = parse(hers(keen, 5).as_bytes()).unwrap();
        let (_, hero) = data.characters.values().next().unwrap();
        let bonuses: Vec<_> = hero.items[0].bonuses.iter().collect();
        assert_eq!(bonuses.len(), 2);
        assert_eq!((bonuses[0].kind, bonuses[1].value), (15, 500));
        assert_eq!(WorldFile::of(&data).format, FORMAT);
        assert_eq!(parse(&to_bytes(&data).unwrap()), Ok(data));
        // An older server would refuse it as damaged: it says it is newer.
        let refused = |text: String| match parse(text.as_bytes()) {
            Err(ParseError::Damaged(why)) => why,
            other => panic!("{other:?}"),
        };
        assert_eq!(
            refused(hers(keen, 4)),
            "bonuses of items in a world of format 4"
        );
        for wrong in [
            "[[15, 8], [15, 9]]",
            "[[0, 8]]",
            "[[15, 0]]",
            "[[1, 1], [2, 1], [3, 1], [4, 1], [5, 1], [6, 1]]",
        ] {
            let why = refused(hers(&format!(", \"bonuses\": {wrong}"), 5));
            assert!(why.contains("with up to five bonuses"), "{why}");
        }
        // None of them needs no newer format.
        let none = parse(hers(", \"bonuses\": []", 5).as_bytes()).unwrap();
        assert_eq!(WorldFile::of(&none).format, FORMAT_NOT_BUILT);
        // So in a storeroom.
        let room = STOREROOM.replacen("[1, 28430, 0]", "[1, 28430, 0], \"bonuses\": [[9, 9]]", 1);
        let data = parse(
            with_storerooms(&room)
                .replacen("\"format\": 4,", "\"format\": 5,", 1)
                .as_bytes(),
        )
        .unwrap();
        assert_eq!(data.storerooms[&1][1].bonuses.len(), 1);
        assert_eq!(WorldFile::of(&data).format, FORMAT);
    }

    #[test]
    fn a_storeroom_is_read_and_written_back_in_format_4() {
        let data = parse(with_storerooms(STOREROOM).as_bytes()).unwrap();
        let items = data.storerooms.get(&1).unwrap();
        assert_eq!((items.len(), items[1].slot, items[1].count), (2, 134, 200));
        assert_eq!(items[1].sockets, [1, 28_430, 0]);
        assert_eq!(WorldFile::of(&data).format, FORMAT_SHARED);
        assert_eq!(parse(&to_bytes(&data).unwrap()), Ok(data.clone()));
        // Emptied, a server from before storerooms reads it again.
        let mut emptied = data;
        emptied.storerooms.insert(1, Vec::new());
        assert_eq!(WorldFile::of(&emptied).format, FORMAT_NOT_BUILT);
        let written = to_bytes(&emptied).unwrap();
        assert!(!String::from_utf8(written).unwrap().contains("storerooms"));
    }

    #[test]
    fn a_storeroom_that_breaks_a_rule_is_damage() {
        let one = |from: &str, to: &str| with_storerooms(&STOREROOM.replacen(from, to, 1));
        let twice = STOREROOM.trim_start_matches('[').trim_end_matches(']');
        for (what, text) in [
            (
                "a storeroom in format 3",
                with_storerooms(STOREROOM).replace("\"format\": 4,", "\"format\": 3,"),
            ),
            ("no such account", one("\"account\": 1", "\"account\": 2")),
            ("item 0", one("\"vnum\": 19", "\"vnum\": 0")),
            ("none of it", one("\"count\": 1,", "\"count\": 0,")),
            ("two in a place", one("\"slot\": 134", "\"slot\": 0")),
            (
                "nothing in it",
                with_storerooms(r#"[{"account": 1, "items": []}]"#),
            ),
            (
                "two of an account",
                with_storerooms(&format!("[{twice}, {twice}]")),
            ),
        ] {
            assert!(
                matches!(parse(text.as_bytes()), Err(ParseError::Damaged(_))),
                "{what}: {text}"
            );
        }
    }

    /// A guild of the hero alone, with a message, and a mark of 768 bytes.
    fn a_guild() -> String {
        let ranks = vec![r#"{"name": "Member", "rights": 1}"#; 15].join(", ");
        format!(
            r#"{{"id": 3, "name": "Dragons", "ranks": [{ranks}],
            "members": [{{"character": 1, "rank": 1}}],
            "posts": [{{"id": 8, "writer": 1, "text": "Hi", "announcement": true}}],
            "mark": "{}"}}"#,
            "0aff".repeat(384)
        )
    }

    /// A world of format 4 with these guilds.
    fn with_guilds(guilds: &str) -> String {
        world(HERO)
            .replacen("\"format\": 1,", "\"format\": 4,", 1)
            .replace(
                "\"friendships\": []",
                &format!("\"friendships\": [], \"guilds\": [{guilds}]"),
            )
    }

    #[test]
    fn a_guild_is_read_and_written_back_in_format_4() {
        let data = parse(with_guilds(&a_guild()).as_bytes()).unwrap();
        // Its members and writers are named from the characters.
        let guilds = data.guilds();
        let guild = &guilds[0];
        assert_eq!((guild.id, guild.name.as_str()), (3, "Dragons"));
        assert_eq!((guild.ranks.len(), guild.ranks[14].rights), (15, 1));
        let member = &guild.members[0];
        assert_eq!((member.name.as_str(), member.level), ("Hero", 1));
        assert!(guild.posts[0].announcement);
        let longest = a_guild().replace("\"Hi\"", &format!("\"{}\"", "ă".repeat(50)));
        assert!(parse(with_guilds(&longest).as_bytes()).is_ok());
        assert_eq!(guild.posts[0].name, "Hero");
        assert_eq!((guild.mark.len(), &guild.mark[..2]), (768, &[10, 255][..]));
        assert_eq!(WorldFile::of(&data).format, FORMAT_SHARED);
        assert_eq!(parse(&to_bytes(&data).unwrap()), Ok(data.clone()));
        // Without one, a server from before guilds reads it again.
        let mut ended = data;
        ended.guilds.clear();
        assert_eq!(WorldFile::of(&ended).format, FORMAT_NOT_BUILT);
        let written = to_bytes(&ended).unwrap();
        assert!(!String::from_utf8(written).unwrap().contains("guilds"));
    }

    #[test]
    fn a_guild_that_breaks_a_rule_is_damage() {
        let good = a_guild();
        let one = |from: &str, to: &str| {
            assert!(good.contains(from), "{from}");
            with_guilds(&good.replacen(from, to, 1))
        };
        let other = good.replacen("\"id\": 3", "\"id\": 4", 1);
        for (what, text) in [
            (
                "a guild in format 3",
                with_guilds(&good).replace("\"format\": 4,", "\"format\": 3,"),
            ),
            ("number 0", one("\"id\": 3", "\"id\": 0")),
            ("a name of one letter", one("Dragons", "D")),
            ("a rank without a name", one("\"Member\"", "\"\"")),
            (
                "fourteen ranks",
                one("{\"name\": \"Member\", \"rights\": 1}, ", ""),
            ),
            ("no leader", one("\"rank\": 1", "\"rank\": 2")),
            ("nobody", one("{\"character\": 1, \"rank\": 1}", "")),
            (
                "a rank past 15",
                one(
                    "{\"character\": 1, \"rank\": 1}",
                    "{\"character\": 1, \"rank\": 1}, {\"character\": 1, \"rank\": 16}",
                ),
            ),
            (
                "one in it twice",
                one(
                    "{\"character\": 1, \"rank\": 1}",
                    "{\"character\": 1, \"rank\": 1}, {\"character\": 1, \"rank\": 2}",
                ),
            ),
            (
                "no such character",
                one("\"character\": 1", "\"character\": 2"),
            ),
            ("no such writer", one("\"writer\": 1", "\"writer\": 2")),
            ("a message without text", one("\"Hi\"", "\"\"")),
            (
                "a message of 51 characters",
                one("\"Hi\"", &format!("\"{}\"", "ă".repeat(51))),
            ),
            ("a message of two lines", one("\"Hi\"", "\"Hi\\nall\"")),
            ("a mark cut short", one("0aff", "0a")),
            ("a mark that isn't hex", one("0aff", "0agf")),
            ("two of a number", with_guilds(&format!("{good}, {good}"))),
            (
                "a character in two",
                with_guilds(&format!("{good}, {}", other.replace("Dragons", "Wolves"))),
            ),
            ("two of a name", with_guilds(&format!("{good}, {other}"))),
        ] {
            assert!(
                matches!(parse(text.as_bytes()), Err(ParseError::Damaged(_))),
                "{what}: {text}"
            );
        }
    }

    #[test]
    fn a_world_without_placements_stays_in_format_1() {
        let data = parse(world(HERO).as_bytes()).unwrap();
        let written = serde_json::to_string(&WorldFile::of(&data)).unwrap();
        assert!(written.starts_with("{\"format\":1,"), "{written}");
        assert!(!written.contains("placements"), "{written}");
        let none = placed("[]");
        assert_eq!(
            parse(none.as_bytes()).unwrap(),
            data,
            "an empty list in format 2"
        );
    }

    const SHOPS: &str = r#"[{"npc": 9001, "goods": [{"item": 27001, "count": 5, "price": 100}]},
        {"npc": 9002, "goods": []}]"#;
    const LOOT: &str = r#"[{"monster": 101, "gold": [1, 9], "gold_chance": 500000,
        "drops": [{"item": 10, "count": 1, "chance": 1}]}]"#;
    const START: &str = r#"{"level": 5, "gold": 1000,
        "items": [{"item": 10, "count": 1, "races": [0, 4], "wear": true}]}"#;

    /// A world of format 2 with this economy.
    fn with_economy(shops: &str, loot: &str, start: &str) -> String {
        placed("[]").replace(
            "\"placements\": []",
            &format!("\"shops\": {shops}, \"loot\": {loot}, \"start\": {start}"),
        )
    }

    #[test]
    fn an_economy_is_read_and_written_back_in_format_2() {
        let data = parse(with_economy(SHOPS, LOOT, START).as_bytes()).unwrap();
        let economy = &data.economy;
        assert_eq!(economy.shops.len(), 2);
        assert_eq!(economy.shops[&9001][0].price, 100);
        assert_eq!(economy.loots[&101].drops[0].chance, 1);
        assert_eq!(economy.start.as_ref().unwrap().items[0].races, [0, 4]);
        let written = WorldFile::of(&data);
        assert_eq!(written.format, 2);
        let written = serde_json::to_vec(&written).unwrap();
        assert_eq!(parse(&written).unwrap(), data);
    }

    #[test]
    fn an_economy_that_breaks_a_rule_is_damage() {
        let shops = |from: &str, to: &str| with_economy(&SHOPS.replace(from, to), LOOT, START);
        let loot = |from: &str, to: &str| with_economy(SHOPS, &LOOT.replace(from, to), START);
        let start = |from: &str, to: &str| with_economy(SHOPS, LOOT, &START.replace(from, to));
        let good = r#"{"item": 10, "count": 1, "price": 1}"#;
        let crowded = format!("[{}]", vec![good; 41].join(", "));
        for (what, broken) in [
            (
                "a shop in format 1",
                with_economy(SHOPS, "[]", "null").replace("\"format\": 2,", "\"format\": 1,"),
            ),
            ("two shops of one NPC", shops("9002", "9001")),
            ("a good of none", shops("\"count\": 5", "\"count\": 0")),
            (
                "more goods than places",
                shops("\"goods\": []", &format!("\"goods\": {crowded}")),
            ),
            ("the least gold above the most", loot("[1, 9]", "[10, 9]")),
            ("no chance", loot("\"chance\": 1}", "\"chance\": 0}")),
            ("more than certain", loot("500000", "1000001")),
            ("level 0", start("\"level\": 5", "\"level\": 0")),
            ("a race that is none", start("[0, 4]", "[0, 8]")),
            ("an unknown field", start("\"wear\"", "\"worn\"")),
        ] {
            assert!(
                matches!(parse(broken.as_bytes()), Err(ParseError::Damaged(_))),
                "{what}"
            );
        }
    }

    #[test]
    fn placements_that_break_a_rule_are_damage() {
        let in_format_1 = world(HERO).replace(
            "\"friendships\": []",
            &format!("\"friendships\": [], \"placements\": {PLACEMENTS}"),
        );
        for (what, broken) in [
            ("placements in format 1", in_format_1),
            (
                "number 0",
                placed(&PLACEMENTS.replace("\"id\": 5", "\"id\": 0")),
            ),
            (
                "the same number twice",
                placed(&PLACEMENTS.replace("\"id\": 5", "\"id\": 2")),
            ),
            (
                "an unknown kind",
                placed(&PLACEMENTS.replace("\"pack\"", "\"tree\"")),
            ),
            (
                "a rotation of 360",
                placed(&PLACEMENTS.replace("\"rotation\": 90", "\"rotation\": 360")),
            ),
            (
                "an NPC without a rotation",
                placed(&PLACEMENTS.replace("\"rotation\": 90", "\"rotation\": null")),
            ),
            (
                "two NPCs in one",
                placed(&PLACEMENTS.replace("\"count\": 1", "\"count\": 2")),
            ),
            (
                "a group of none",
                placed(&PLACEMENTS.replace("\"count\": 3", "\"count\": 0")),
            ),
        ] {
            assert!(
                matches!(parse(broken.as_bytes()), Err(ParseError::Damaged(_))),
                "{what}"
            );
        }
    }

    #[test]
    fn what_a_database_would_refuse_is_damage() {
        for (what, broken) in [
            (
                "a slot past 3",
                HERO.replace("\"slot\": 0, \"name\"", "\"slot\": 4, \"name\""),
            ),
            ("an empty name", HERO.replace("\"Hero\"", "\"\"")),
            (
                "a class past 7",
                HERO.replace("\"class\": 0", "\"class\": 8"),
            ),
            (
                "empire 0",
                HERO.replace("\"empire\": 3, \"playtime\"", "\"empire\": 0, \"playtime\""),
            ),
            (
                "no such account",
                HERO.replace("\"account\": 1, \"id\"", "\"account\": 9, \"id\""),
            ),
            (
                "an item without a count",
                HERO.replace("\"count\": 5", "\"count\": 0"),
            ),
            (
                "a skill at level 41",
                HERO.replace(
                    "\"level\": 1, \"next_read\"",
                    "\"level\": 41, \"next_read\"",
                ),
            ),
            (
                "a quickslot past 31",
                HERO.replace("\"index\": 0", "\"index\": 32"),
            ),
            (
                "a number past next_character",
                HERO.replace("\"id\": 1, \"slot\"", "\"id\": 2, \"slot\""),
            ),
        ] {
            assert!(
                matches!(
                    parse(world(&broken).as_bytes()),
                    Err(ParseError::Damaged(_))
                ),
                "{what}"
            );
        }
        let twice = format!("{HERO}, {HERO}");
        assert!(
            matches!(parse(world(&twice).as_bytes()), Err(ParseError::Damaged(_))),
            "the same character twice"
        );
        let friends = world(HERO).replace("\"friendships\": []", "\"friendships\": [[1, 1]]");
        assert!(matches!(
            parse(friends.as_bytes()),
            Err(ParseError::Damaged(_))
        ));
    }
}
