//! The items Build mode's window gives (`docs/specs/ui.md`, "Build
//! mode"): the asset folder's, one entry for all the upgrades of one item
//! (Sword+0 to Sword+9), found by kind, name and number. No GPU, no
//! window.

use m2_assets::actor::WEAPON;
use m2_assets::items::Items;
use m2_ui::Colour;

use crate::interface::text;
use crate::item_values::value_lines;

/// Item type 2, an armour, a helmet, a shield or something else worn, and
/// type 9, money, which is given another way (the client's numbering).
const ARMOUR: u8 = 2;
const MONEY: u8 = 9;

/// Which items the list shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum ItemKind {
    #[default]
    All,
    Weapons,
    Armour,
    /// Neither.
    Other,
}

/// One item with its upgrades, whose numbers follow each other.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Family {
    /// The number of the first, the item as it is before any upgrade.
    pub first: u32,
    /// Its icon, a path of the asset folder.
    pub icon: String,
    /// How many there are, itself among them.
    count: u32,
    /// Its name; without its `+0` when there are upgrades.
    name: String,
    /// The name in lower case, to search.
    lower: String,
    kind: ItemKind,
}

impl Family {
    /// The number of upgrade `upgrade`, or of the highest there is.
    pub fn vnum(&self, upgrade: u32) -> u32 {
        self.first + self.step(upgrade)
    }

    /// The name of upgrade `upgrade`, or of the highest there is.
    pub fn name(&self, upgrade: u32) -> String {
        if self.count > 1 {
            format!("{}+{}", self.name, self.step(upgrade))
        } else {
            self.name.clone()
        }
    }

    /// Its name without an upgrade, if it has one.
    fn base(&self) -> Option<&str> {
        if self.count > 1 {
            Some(&self.name)
        } else {
            self.name.strip_suffix("+0")
        }
    }

    fn step(&self, upgrade: u32) -> u32 {
        upgrade.min(self.count - 1)
    }

    /// True if its name, or the number of one of its upgrades, has `query`
    /// (in lower case; `sword+7` finds the sword).
    fn matches(&self, query: &str) -> bool {
        let name = query
            .rsplit_once('+')
            .filter(|(_, upgrade)| upgrade.bytes().all(|b| b.is_ascii_digit()))
            .map_or(query, |(name, _)| name);
        self.lower.contains(name)
            || (query.bytes().all(|b| b.is_ascii_digit())
                && (self.first..self.first + self.count)
                    .any(|vnum| vnum.to_string().contains(query)))
    }
}

/// The items there are to give, by number.
#[derive(Debug, Default)]
pub(crate) struct ItemList {
    families: Vec<Family>,
    /// The asset folder's items, for what each does.
    items: Items,
}

impl ItemList {
    /// The items of `items` that have an icon, but money.
    pub fn new(items: &Items) -> Self {
        let mut families: Vec<Family> = Vec::new();
        for info in items.iter() {
            let record = &info.record;
            let Some(icon) = info.icon.as_deref().filter(|_| record.kind != MONEY) else {
                continue;
            };
            let full = text(record.locale_name.as_bytes());
            // `Sword+3`, its number ending in 3.
            let upgrade = full.rsplit_once('+').and_then(|(name, upgrade)| {
                let upgrade = upgrade.parse::<u32>().ok()?;
                (upgrade < 10 && upgrade == record.vnum % 10).then_some((name, upgrade))
            });
            if let (Some((name, upgrade)), Some(last)) = (upgrade, families.last_mut())
                && last.count == upgrade
                && last.first + upgrade == record.vnum
                && last.base() == Some(name)
            {
                last.count += 1;
                last.name = name.to_owned();
                continue;
            }
            families.push(Family {
                first: record.vnum,
                icon: String::from_utf8_lossy(icon).into_owned(),
                count: 1,
                lower: full.to_lowercase(),
                name: full,
                kind: match record.kind {
                    WEAPON => ItemKind::Weapons,
                    ARMOUR => ItemKind::Armour,
                    _ => ItemKind::Other,
                },
            });
        }
        Self {
            families,
            items: items.clone(),
        }
    }

    /// Those of `kind` whose name or number has `query`, in lower case.
    pub fn find(&self, kind: ItemKind, query: &str) -> Vec<&Family> {
        self.families
            .iter()
            .filter(|family| kind == ItemKind::All || family.kind == kind)
            .filter(|family| query.is_empty() || family.matches(query))
            .collect()
    }

    /// The one whose first number is `first`.
    pub fn get(&self, first: u32) -> Option<&Family> {
        let at = self
            .families
            .binary_search_by_key(&first, |family| family.first);
        self.families.get(at.ok()?)
    }

    /// What item `vnum` does, a line each.
    pub fn values(&self, vnum: u32) -> Vec<(String, Colour)> {
        value_lines(&self.items, vnum)
    }

    /// The one item `vnum` is an upgrade of.
    fn family_of(&self, vnum: u32) -> Option<&Family> {
        let after = self.families.partition_point(|family| family.first <= vnum);
        self.families
            .get(after.checked_sub(1)?)
            .filter(|family| vnum - family.first < family.count)
    }

    /// The name of item `vnum`, else its number.
    pub fn name(&self, vnum: u32) -> String {
        self.family_of(vnum).map_or_else(
            || format!("Item {vnum}"),
            |family| family.name(vnum - family.first),
        )
    }

    /// The icon of item `vnum`.
    pub fn icon(&self, vnum: u32) -> Option<String> {
        self.family_of(vnum).map(|family| family.icon.clone())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use m2_formats::script::item_list::ItemLine;
    use m2_formats::{ItemRecord, RawStr};

    use super::*;

    /// A sword and its upgrades to +9, a helmet, a potion, money, and an
    /// item without an icon.
    pub(crate) fn items() -> Items {
        let mut named: Vec<(u32, String, u8)> = (0..10)
            .map(|n| (10 + n, format!("Sword+{n}"), WEAPON))
            .collect();
        named.push((1, "Yang".to_owned(), MONEY));
        named.push((12_200, "Cap+0".to_owned(), ARMOUR));
        named.push((27_001, "Red Potion".to_owned(), 3));
        named.push((27_002, "Nothing".to_owned(), 3));
        let line = |vnum: u32| ItemLine {
            vnum,
            kind: RawStr::from("ETC"),
            icon: RawStr::from(format!("icon/item/{vnum}.tga").as_str()),
            model: None,
        };
        let lines: Vec<ItemLine> = named
            .iter()
            .filter(|(vnum, ..)| *vnum != 27_002)
            .map(|(vnum, ..)| line(*vnum))
            .collect();
        let records = named
            .into_iter()
            .map(|(vnum, name, kind)| ItemRecord {
                vnum,
                kind,
                locale_name: RawStr::from(name.as_str()),
                values: [if vnum == 27_001 { 300 } else { 0 }, 0, 0, 0, 0, 0],
                ..ItemRecord::default()
            })
            .collect();
        Items::new(records, &lines)
    }

    #[test]
    fn upgrades_of_one_item_are_one_entry() {
        let list = ItemList::new(&items());
        let firsts: Vec<u32> = list
            .find(ItemKind::All, "")
            .iter()
            .map(|family| family.first)
            .collect();
        assert_eq!(firsts, [10, 12_200, 27_001], "no money, none without icon");
        let sword = list.get(10).unwrap();
        assert_eq!((sword.vnum(0), sword.name(0)), (10, "Sword+0".to_owned()));
        assert_eq!((sword.vnum(7), sword.name(7)), (17, "Sword+7".to_owned()));
        // One without upgrades is what it is.
        let cap = list.get(12_200).unwrap();
        assert_eq!((cap.vnum(7), cap.name(7)), (12_200, "Cap+0".to_owned()));
        assert_eq!(list.get(11), None);
        // Any item by its own number.
        assert_eq!(list.name(17), "Sword+7");
        assert_eq!(list.icon(17).as_deref(), Some("icon/item/10.tga"));
        assert_eq!((list.name(20), list.icon(20)), ("Item 20".to_owned(), None));
        assert_eq!(list.name(5), "Item 5");
    }

    #[test]
    fn they_are_found_by_kind_name_and_number() {
        let list = ItemList::new(&items());
        let found = |kind, query: &str| -> Vec<u32> {
            list.find(kind, query).iter().map(|f| f.first).collect()
        };
        assert_eq!(found(ItemKind::Weapons, ""), [10]);
        assert_eq!(found(ItemKind::Armour, ""), [12_200]);
        assert_eq!(found(ItemKind::Other, ""), [27_001]);
        assert_eq!(found(ItemKind::All, "red p"), [27_001]);
        assert_eq!(found(ItemKind::All, "sword+7"), [10]);
        assert_eq!(found(ItemKind::All, "17"), [10], "an upgrade's number");
        assert!(found(ItemKind::Armour, "sword").is_empty());
    }
}
