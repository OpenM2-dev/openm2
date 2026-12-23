//! The save's file, `world.json` (`docs/specs/server/storage.md`, "In a
//! save folder"): the store in memory's data written whole, and read back
//! with every rule a database's constraints would keep. No I/O: a save's
//! folder (`file.rs`) and a world in a browser's page (`crate::page`) read
//! and write the bytes.

use std::collections::{BTreeMap, BTreeSet};

use m2_server_core::rules::{MAX_CHARACTERS, valid_character_name};
use m2_server_core::{
    Account, AccountId, Character, PlaceKind, Placement, QuickSlot, StoredItem, StoredSkill,
};
use serde::{Deserialize, Serialize};

use super::memory::MemoryData;

/// The save's file, in its folder.
pub const WORLD_FILE: &str = "world.json";
/// Where a write goes before it takes the save's place.
pub const TEMP_FILE: &str = "world.json.tmp";
/// What a server holds while it runs on the save.
pub const LOCK_FILE: &str = "world.lock";
/// The newest format this server reads and writes: 2 holds placements
/// (Build mode). A world without placements is written in format 1, which
/// an older server still reads.
pub(crate) const FORMAT: u32 = 2;
/// The format of a world without placements.
const FORMAT_WITHOUT_PLACEMENTS: u32 = 1;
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
    if format < FORMAT_WITHOUT_PLACEMENTS {
        return Err(damaged(format!("format {format}")));
    }
    let file: WorldFile =
        serde_json::from_slice(bytes).map_err(|error| damaged(error.to_string()))?;
    if format == FORMAT_WITHOUT_PLACEMENTS && !file.placements.is_empty() {
        return Err(damaged("placements in a world of format 1".to_owned()));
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
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ItemRow {
    slot: u16,
    vnum: u32,
    count: u8,
    sockets: [u32; 3],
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
    fn of(data: &MemoryData) -> Self {
        Self {
            format: if data.placements.is_empty() {
                FORMAT_WITHOUT_PLACEMENTS
            } else {
                FORMAT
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
                    items: c
                        .items
                        .iter()
                        .map(|item| ItemRow {
                            slot: item.slot,
                            vnum: item.vnum,
                            count: item.count,
                            sockets: item.sockets,
                        })
                        .collect(),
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
                })
                .collect(),
            friendships: data.friendships.iter().map(|&(a, b)| [a, b]).collect(),
            placements: data.placements.iter().map(PlacementRow::of).collect(),
        }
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
        let mut numbers = BTreeSet::new();
        for row in self.placements {
            let placement = row.into_placement()?;
            if !numbers.insert(placement.id) {
                return Err(format!("two placements are number {}", placement.id));
            }
            data.placements.push(placement);
        }
        data.placements.sort_by_key(|placement| placement.id);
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
        let mut places = BTreeSet::new();
        for item in &self.items {
            if item.vnum == 0 || item.count == 0 || !places.insert(item.slot) {
                return bad("items are not each a number and a count in a place of their own");
            }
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
            items: self
                .items
                .into_iter()
                .map(|item| StoredItem {
                    slot: item.slot,
                    vnum: item.vnum,
                    count: item.count,
                    sockets: item.sockets,
                })
                .collect(),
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
    fn a_newer_format_is_told_apart_from_damage() {
        assert_eq!(
            parse(br#"{"format": 3, "whatever": true}"#),
            Err(ParseError::Newer(3))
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
