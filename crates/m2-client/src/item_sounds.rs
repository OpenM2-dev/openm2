//! What items sound like (`docs/specs/audio.md`, "The interface"): put down
//! or landing on the ground, and used, by their kind, as the client's
//! scripts and program pick them.

use m2_assets::folder::InterfaceSound;
use m2_assets::items::Items;

/// The client's numbering of the kinds and subtypes heard here.
const WEAPON: u8 = 1;
const BOW: u8 = 2;
const ARROW: u8 = 6;
const ARMOUR: u8 = 2;
const BODY: u8 = 0;
const NECKLACE: u8 = 5;
const EARRINGS: u8 = 6;
const USE: u8 = 3;
const POTION: u8 = 0;
const POTION_AT_ONCE: u8 = 11;
const TALISMAN: u8 = 1;
const ABILITY: u8 = 7;

/// Item `vnum` put down somewhere, or landing on the ground: metal, a
/// string, a chain, or anything else.
pub(crate) fn put_down(items: &Items, vnum: u32) -> InterfaceSound {
    match kind(items, vnum) {
        (WEAPON, BOW) => InterfaceSound::Bow,
        (WEAPON, ARROW) => InterfaceSound::Put,
        (WEAPON, _) => InterfaceSound::Weapon,
        (ARMOUR, BODY) => InterfaceSound::Armour,
        (ARMOUR, NECKLACE | EARRINGS) => InterfaceSound::Jewel,
        _ => InterfaceSound::Put,
    }
}

/// Item `vnum` used: put on, taken off, drunk, read. None for a potion: it
/// is heard when the server says it gave something back.
pub(crate) fn used(items: &Items, vnum: u32) -> Option<InterfaceSound> {
    match kind(items, vnum) {
        (USE, POTION | POTION_AT_ONCE) => None,
        (USE, TALISMAN) => Some(InterfaceSound::Scroll),
        (USE, ABILITY) => Some(InterfaceSound::Drink),
        _ => Some(put_down(items, vnum)),
    }
}

/// The kind and subtype of an item; one the table doesn't have is of no
/// kind.
fn kind(items: &Items, vnum: u32) -> (u8, u8) {
    items
        .get(vnum)
        .map_or((0, 0), |info| (info.record.kind, info.record.subtype))
}

#[cfg(test)]
mod tests {
    use super::*;
    use m2_formats::ItemRecord;

    #[test]
    fn items_sound_by_their_kind() {
        use InterfaceSound as Sound;
        let cases = [
            // A sword, a bow, arrows.
            (WEAPON, 0, Sound::Weapon, Some(Sound::Weapon)),
            (WEAPON, BOW, Sound::Bow, Some(Sound::Bow)),
            (WEAPON, ARROW, Sound::Put, Some(Sound::Put)),
            // A body armour, a helmet, a necklace, earrings.
            (ARMOUR, BODY, Sound::Armour, Some(Sound::Armour)),
            (ARMOUR, 1, Sound::Put, Some(Sound::Put)),
            (ARMOUR, NECKLACE, Sound::Jewel, Some(Sound::Jewel)),
            (ARMOUR, EARRINGS, Sound::Jewel, Some(Sound::Jewel)),
            // Potions, a scroll, a juice, a book.
            (USE, POTION, Sound::Put, None),
            (USE, POTION_AT_ONCE, Sound::Put, None),
            (USE, TALISMAN, Sound::Put, Some(Sound::Scroll)),
            (USE, ABILITY, Sound::Put, Some(Sound::Drink)),
            (17, 0, Sound::Put, Some(Sound::Put)),
        ];
        let records = (1..)
            .zip(cases)
            .map(|(vnum, (kind, subtype, ..))| ItemRecord {
                vnum,
                kind,
                subtype,
                ..ItemRecord::default()
            })
            .collect();
        let items = Items::new(records, &[]);
        for (vnum, (kind, subtype, down, use_it)) in (1..).zip(cases) {
            assert_eq!(put_down(&items, vnum), down, "{kind} {subtype}");
            assert_eq!(used(&items, vnum), use_it, "{kind} {subtype}");
        }
        assert_eq!(put_down(&items, 99), Sound::Put, "one it doesn't know");
    }
}
