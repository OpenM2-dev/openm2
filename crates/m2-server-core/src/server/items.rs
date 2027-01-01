//! A player's items (`docs/specs/server/world.md`, "Items"): the bag and
//! what it wears, using and moving items, what gear gives, quickslots.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use m2_content::{Bonuses, Content, Item, ItemUse, Resists, Rolled, WeaponDamage, bonus, wear};
use m2_protocol::profile::openm2::{
    ClearQuickSlot, EntityUpdate, ItemSet, MoveItem, QuickSlotCleared, QuickSlotSet,
    QuickSlotsSwapped, ServerMessage, SetQuickSlot, SwapQuickSlots, UseItem,
};

use super::bonuses::shown_bonuses;
use super::emotes::is_emote;
use super::mobs::slower;
use super::parties::role;
use super::points::{EFFECT_HEALTH_POTION, EFFECT_MANA_POTION, defence};
use super::skills::{Boost, Buff};
use super::sockets::shown_sockets;
use super::storerooms::STOREROOM;
use super::{Player, Server, Stage};
use crate::config::Config;
use crate::store::{Character, QuickSlot, StoredItem};
use crate::time::{ConnId, Millis};

/// The window of the bag and of what is worn (`inventory.md`).
pub(super) const INVENTORY: u8 = 1;
/// The bag's places: two pages of 5 × 9, numbered page by page, row by
/// row, left to right.
pub(super) const BAG: u16 = 90;
/// The places of a page, here and in a storeroom.
pub(super) const PAGE: u16 = 45;
const COLUMNS: u16 = 5;
const ROWS: u16 = 9;
/// The place of what is worn at position 0; position `n` is at 90 + `n`.
const WORN_FROM: u16 = 90;
/// The tallest item, in places: the client draws none taller.
const TALLEST: u8 = 3;
/// The flag of a skill that is on the weapon in its user's hand, such as a
/// sword's aura: it ends with that weapon.
const ON_WEAPON: &str = "on_weapon";
/// The quickslots (four pages of eight), and what they may hold.
pub(super) const QUICKSLOTS: usize = 32;
const QUICK_ITEM: u8 = 1;
pub(super) const QUICK_SKILL: u8 = 2;
const QUICK_EMOTE: u8 = 3;

/// An item in a place: its number, how many, its sockets, and the bonuses of
/// this copy of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Held {
    pub vnum: u32,
    pub count: u8,
    pub sockets: [u32; 3],
    pub bonuses: Rolled,
}

impl Held {
    /// `count` of item `vnum`, with nothing in its sockets and no bonuses
    /// of its own.
    pub fn new(vnum: u32, count: u8) -> Self {
        Self {
            vnum,
            count,
            sockets: [0; 3],
            bonuses: Rolled::default(),
        }
    }

    /// An item as stored.
    pub fn of(stored: &StoredItem) -> Self {
        Self {
            vnum: stored.vnum,
            count: stored.count,
            sockets: stored.sockets,
            bonuses: stored.bonuses,
        }
    }

    /// It, as stored at `slot`.
    pub fn stored(self, slot: u16) -> StoredItem {
        StoredItem {
            slot,
            vnum: self.vnum,
            count: self.count,
            sockets: self.sockets,
            bonuses: self.bonuses,
        }
    }

    /// Whether nothing sets it apart from any other of its number: its
    /// sockets hold nothing, and it has no bonuses of its own.
    pub fn is_plain(&self) -> bool {
        self.sockets == [0; 3] && self.bonuses.is_empty()
    }

    /// Whether it may stack with `other`: the same item with the same
    /// sockets and bonuses.
    pub fn stacks_with(&self, other: &Held) -> bool {
        (self.vnum, self.sockets, self.bonuses) == (other.vnum, other.sockets, other.bonuses)
    }

    /// `count` of it, and what is left. `None` when it can't be parted so:
    /// none of it, more than there is, or some of a stack that something
    /// sets apart (a pole's bait, which would be there twice).
    pub fn parts(self, count: u8) -> Option<(Held, Option<Held>)> {
        if count == self.count {
            return Some((self, None));
        }
        if count == 0 || count > self.count || !self.is_plain() {
            return None;
        }
        let left = Held {
            count: self.count - count,
            ..self
        };
        Some((Held { count, ..self }, Some(left)))
    }
}

/// A quickslot's content: what it holds and where.
pub(super) type Quick = Option<(u8, u8)>;

/// The bag and what is worn, by place.
#[derive(Debug, Clone, Default)]
pub(super) struct Bag {
    items: BTreeMap<u16, Held>,
    /// The places whose items are in a trade (`trades.rs`) or in a stall
    /// (`stalls.rs`): what takes from the bag or adds to its stacks by itself
    /// passes them over.
    held: BTreeSet<u16>,
}

/// How many places item `vnum` covers, from its top one down: its size,
/// 1 to 3; 1 for an item the content does not know.
pub(super) fn size_of(content: &Content, vnum: u32) -> u16 {
    u16::from(
        content
            .item(vnum)
            .map_or(1, |item| item.size.clamp(1, TALLEST)),
    )
}

/// The places an item of `size` covers from `slot` down, if they are all
/// in the bag and on one page.
fn cells(slot: u16, size: u16) -> Option<impl Iterator<Item = u16>> {
    cells_in(BAG, slot, size)
}

/// The places an item of `size` covers from `slot` down, if they are all
/// among the first `places` and on one page.
pub(super) fn cells_in(
    places: u16,
    slot: u16,
    size: u16,
) -> Option<impl Iterator<Item = u16> + use<>> {
    let row = (slot % PAGE) / COLUMNS;
    (slot < places && row + size <= ROWS).then(|| (0..size).map(move |k| slot + k * COLUMNS))
}

/// The places among the first `places` that `items` cover, leaving out the
/// item at `except`.
pub(super) fn covered<'a>(
    content: &Content,
    places: u16,
    items: impl Iterator<Item = (&'a u16, &'a Held)>,
    except: Option<u16>,
) -> BTreeSet<u16> {
    let mut taken = BTreeSet::new();
    for (slot, held) in items.filter(|(slot, _)| Some(**slot) != except) {
        match cells_in(places, *slot, size_of(content, held.vnum)) {
            Some(covers) => taken.extend(covers),
            None => {
                taken.insert(*slot);
            }
        }
    }
    taken
}

/// The place of worn position `position`.
fn worn_slot(position: u8) -> u16 {
    WORN_FROM + u16::from(position)
}

/// The worn position of place `slot`, if it is one.
pub(super) fn position_of(slot: u16) -> Option<u8> {
    let position = slot.checked_sub(WORN_FROM)?;
    u8::try_from(position)
        .ok()
        .filter(|position| *position < wear::POSITIONS)
}

/// Whether a player of race `race` and level `level` may use `item`: its
/// anti flags and level limit (QCX).
fn may_use(item: &Item, race: u8, level: u8) -> bool {
    !item.refuses(race) && i32::from(level) >= item.level_limit()
}

/// Why a character of `race` and `level` may not wear `item`, as a line for
/// the chat; `None` when it may (openm2: QCX says nothing).
fn why_not(item: &Item, race: u8, level: u8) -> Option<String> {
    if item.refuses(race) {
        return Some("Your character cannot wear this.".to_owned());
    }
    let limit = item.level_limit();
    (i32::from(level) < limit).then(|| format!("You need level {limit} to wear this."))
}

/// An item's number as EntityInfo's parts carry it; 0 past 16 bits.
fn part(vnum: u32) -> u16 {
    u16::try_from(vnum).unwrap_or(0)
}

/// The ItemSet that puts `held` at `slot`, or empties it. Its sockets say
/// which are free for a stone ([`shown_sockets`]).
pub(super) fn item_set(content: &Content, slot: u16, held: Option<Held>) -> ServerMessage {
    item_set_in(content, INVENTORY, slot, held)
}

/// [`item_set`] for a slot of `window`.
pub(super) fn item_set_in(
    content: &Content,
    window: u8,
    slot: u16,
    held: Option<Held>,
) -> ServerMessage {
    let (vnum, count, sockets) = held.map_or((0, 0, [0; 3]), |held| {
        (held.vnum, held.count, shown_sockets(content, held))
    });
    let bonuses = held.map(shown_bonuses).unwrap_or_default();
    ServerMessage::ItemSet(ItemSet {
        window,
        slot,
        vnum,
        count,
        flags: 0,
        anti_flags: 0,
        sockets,
        bonuses,
    })
}

impl Bag {
    /// The worn items.
    pub fn worn_items(&self) -> impl Iterator<Item = &Held> {
        self.items.range(WORN_FROM..).map(|(_, held)| held)
    }

    /// What the worn items add, summed.
    pub fn bonuses(&self, content: &Content) -> Bonuses {
        let mut worn = Bonuses::default();
        for item in self.worn_with_stones(content) {
            worn.wear(item);
        }
        for held in self
            .worn_items()
            .filter(|held| content.item(held.vnum).is_some())
        {
            worn.wear_rolled(&held.bonuses);
        }
        worn
    }

    /// The worn items the content has, each followed by the spirit stones
    /// in it: what adds to the wearer.
    pub fn worn_with_stones<'a>(&'a self, content: &'a Content) -> impl Iterator<Item = &'a Item> {
        self.worn_items().flat_map(|held| {
            let item = content.item(held.vnum);
            item.into_iter().chain(
                item.into_iter()
                    .flat_map(|gear| content.stones_in(gear, held.sockets)),
            )
        })
    }

    /// A bag of stored items. An item that cannot lie where it was stored
    /// (its places taken or off the bag, or worn where it does not suit)
    /// goes to the first free place; the items with no place at all are
    /// returned.
    pub fn from_stored(content: &Content, stored: &[StoredItem]) -> (Bag, Vec<StoredItem>) {
        let mut bag = Bag::default();
        let mut homeless = Vec::new();
        for item in stored {
            let held = Held::of(item);
            if item.vnum != 0 && item.count != 0 && bag.may_lie(content, item.slot, held) {
                bag.items.insert(item.slot, held);
            } else {
                homeless.push(*item);
            }
        }
        let mut lost = Vec::new();
        for item in homeless {
            let place = (item.vnum != 0 && item.count != 0)
                .then(|| bag.free_place(content, size_of(content, item.vnum), None))
                .flatten();
            match place {
                Some(slot) => {
                    bag.items.insert(slot, Held::of(&item));
                }
                None => lost.push(item),
            }
        }
        (bag, lost)
    }

    /// Whether `held` may lie at `slot`: in the bag where its places are
    /// free, or worn at a free position that suits it.
    fn may_lie(&self, content: &Content, slot: u16, held: Held) -> bool {
        match position_of(slot) {
            Some(position) => {
                !self.items.contains_key(&slot)
                    && content
                        .item(held.vnum)
                        .is_none_or(|item| item.suits(position))
            }
            None => self.fits(content, slot, size_of(content, held.vnum), None),
        }
    }

    /// The items as stored, by place.
    pub fn stored(&self) -> Vec<StoredItem> {
        self.items
            .iter()
            .map(|(slot, held)| held.stored(*slot))
            .collect()
    }

    /// Every item, by place: the bag's, then what is worn.
    pub fn items(&self) -> impl Iterator<Item = (u16, Held)> + '_ {
        self.items.iter().map(|(slot, held)| (*slot, *held))
    }

    /// The item at `slot` is in a trade, or in a stall.
    pub fn hold(&mut self, slot: u16) {
        self.held.insert(slot);
    }

    /// Whether the item at `slot` is in a trade, or in a stall.
    pub fn holds(&self, slot: u16) -> bool {
        self.held.contains(&slot)
    }

    /// The item at `slot` is in no trade or stall any more.
    pub fn release(&mut self, slot: u16) {
        self.held.remove(&slot);
    }

    /// Nothing is in a trade any more.
    pub fn release_all(&mut self) {
        self.held.clear();
    }

    /// The bag's stacks of item `vnum` that are in no trade, by place; worn
    /// items are none of them.
    fn free_stacks(&self, vnum: u32) -> impl Iterator<Item = (u16, Held)> + '_ {
        self.items
            .range(..BAG)
            .filter(move |(slot, held)| held.vnum == vnum && !self.held.contains(slot))
            .map(|(slot, held)| (*slot, *held))
    }

    /// How many of item `vnum` the bag holds, worn items and those in a
    /// trade not counting.
    pub fn count_of(&self, vnum: u32) -> u32 {
        self.free_stacks(vnum)
            .map(|(_, held)| u32::from(held.count))
            .sum()
    }

    /// The first stack of item `vnum` in the bag, and its place.
    pub fn first_of(&self, vnum: u32) -> Option<(u16, Held)> {
        self.free_stacks(vnum).next()
    }

    /// Takes `count` of item `vnum` out of the bag, from its first places
    /// on; `false`, and nothing taken, when it holds fewer.
    pub fn take(&mut self, vnum: u32, count: u8) -> bool {
        if self.count_of(vnum) < u32::from(count) {
            return false;
        }
        let mut left = count;
        let slots: Vec<(u16, Held)> = self.free_stacks(vnum).collect();
        for (slot, held) in slots {
            if left == 0 {
                break;
            }
            let taken = held.count.min(left);
            left -= taken;
            let after = held.count - taken;
            self.set(
                slot,
                (after > 0).then_some(Held {
                    count: after,
                    ..held
                }),
            );
        }
        true
    }

    /// The places that hold something else than in `before`, with what they
    /// hold now.
    pub fn changes(&self, before: &Bag) -> Vec<(u16, Option<Held>)> {
        let slots: BTreeSet<u16> = self
            .items
            .keys()
            .chain(before.items.keys())
            .copied()
            .collect();
        slots
            .into_iter()
            .filter_map(|slot| {
                let now = self.items.get(&slot).copied();
                (now != before.items.get(&slot).copied()).then_some((slot, now))
            })
            .collect()
    }

    /// The item at `slot`.
    pub fn get(&self, slot: u16) -> Option<Held> {
        self.items.get(&slot).copied()
    }

    /// Puts `held` at `slot`, or empties it.
    pub fn set(&mut self, slot: u16, held: Option<Held>) {
        match held {
            Some(held) => self.items.insert(slot, held),
            None => self.items.remove(&slot),
        };
    }

    /// The item worn at `position`.
    pub fn worn(&self, position: u8) -> Option<Held> {
        self.get(worn_slot(position))
    }

    /// The bag's places that items cover, leaving out the item at `except`.
    fn taken(&self, content: &Content, except: Option<u16>) -> BTreeSet<u16> {
        covered(content, BAG, self.items.range(..BAG), except)
    }

    /// Whether an item of `size` fits at `slot`: all its places in the bag,
    /// on one page and free, the item at `except` not counting.
    pub fn fits(&self, content: &Content, slot: u16, size: u16, except: Option<u16>) -> bool {
        let Some(mut covered) = cells(slot, size) else {
            return false;
        };
        let taken = self.taken(content, except);
        covered.all(|cell| !taken.contains(&cell))
    }

    /// The first place an item of `size` fits: page 0 then 1, rows top to
    /// bottom, left to right (QCX), the item at `except` not counting.
    pub fn free_place(&self, content: &Content, size: u16, except: Option<u16>) -> Option<u16> {
        let taken = self.taken(content, except);
        (0..BAG).find(|slot| {
            cells(*slot, size).is_some_and(|mut covered| covered.all(|cell| !taken.contains(&cell)))
        })
    }

    /// Puts `count` of item `vnum` in the bag: onto its stacks of that item
    /// first (openm2: QCX never merges), then at the first free place.
    /// Returns the places it changed, or `None` with nothing changed when
    /// it does not all fit.
    pub fn give(&mut self, content: &Content, vnum: u32, count: u8) -> Option<Vec<(u16, Held)>> {
        let stack = content.item(vnum).map_or(1, Item::stack);
        let mut left = count;
        let mut changes = Vec::new();
        if stack > 1 {
            for (slot, there) in self.free_stacks(vnum) {
                if left == 0 {
                    break;
                }
                if !there.is_plain() || there.count >= stack {
                    continue;
                }
                let moved = (stack - there.count).min(left);
                left -= moved;
                changes.push((
                    slot,
                    Held {
                        count: there.count + moved,
                        ..there
                    },
                ));
            }
        }
        if left > 0 {
            let slot = self.free_place(content, size_of(content, vnum), None)?;
            changes.push((slot, Held::new(vnum, left)));
        }
        for (slot, held) in &changes {
            self.items.insert(*slot, *held);
        }
        Some(changes)
    }

    /// Puts `held` in the bag as [`Bag::give`] does, its sockets and
    /// bonuses kept: an item with any takes the first free place of its own.
    pub fn give_held(&mut self, content: &Content, held: Held) -> Option<Vec<(u16, Held)>> {
        if held.is_plain() {
            return self.give(content, held.vnum, held.count);
        }
        let slot = self.free_place(content, size_of(content, held.vnum), None)?;
        self.items.insert(slot, held);
        Some(vec![(slot, held)])
    }

    /// The position `item` goes to when put on: its own, or the second
    /// unique place when the first is taken and the second free.
    fn position_for(&self, item: &Item) -> Option<u8> {
        let position = item.wear_position()?;
        if position == wear::UNIQUE
            && self.worn(wear::UNIQUE).is_some()
            && self.worn(wear::UNIQUE_2).is_none()
        {
            return Some(wear::UNIQUE_2);
        }
        Some(position)
    }

    /// Puts on `count` of item `vnum` straight away, for a new character of
    /// `race` and `level`: only at a free position, and only if they may.
    /// Returns whether it did.
    pub fn put_on_new(
        &mut self,
        content: &Content,
        vnum: u32,
        count: u8,
        (race, level): (u8, u8),
    ) -> bool {
        let Some(item) = content.item(vnum) else {
            return false;
        };
        let Some(position) = self.position_for(item) else {
            return false;
        };
        if !may_use(item, race, level) || self.worn(position).is_some() {
            return false;
        }
        self.items
            .insert(worn_slot(position), Held::new(vnum, count));
        true
    }
}

/// What a player's worn items give.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Gear {
    /// The numbers of the worn armour and weapon, 0 for none: what others
    /// see (EntityInfo's parts).
    pub armour: u32,
    pub weapon: u32,
    /// The defence of the worn armour (QCX) and what items and skills add.
    pub defence: u32,
    /// Attack and movement speed, after the worn items' applies (QCX).
    pub attack_speed: u8,
    pub move_speed: u8,
    /// The worn weapon's damage; `None` bare-handed.
    pub damage: Option<WeaponDamage>,
    /// The worn weapon is a bow.
    pub bow: bool,
    /// The subtype of the worn weapon; `None` bare-handed.
    pub weapon_kind: Option<u8>,
    /// What the worn arrows add to its attack; `None` without a bow or
    /// without arrows.
    pub arrow: Option<u32>,
    /// What items and skills add to the attack grade.
    pub attack_grade: u32,
    /// The level of the mount it rides; `None` on foot.
    pub mount: Option<u8>,
    /// What the worn items add, summed.
    pub bonuses: Bonuses,
}

impl Gear {
    /// EntityInfo's and EntityUpdate's parts: armour, weapon, no helmet,
    /// no hair (QCX).
    pub fn parts(&self) -> [u16; 4] {
        [part(self.armour), part(self.weapon), 0, 0]
    }
}

impl Gear {
    /// Adds what `role` in a party gives, `by` how much. A buffer's is for
    /// its skills ([`Server::longer_skills`]).
    fn lift(&mut self, role: u8, by: u16) {
        match role {
            role::ATTACKER => self.attack_grade = self.attack_grade.saturating_add(by.into()),
            role::DEFENDER => self.defence = self.defence.saturating_add(by.into()),
            role::BERSERKER => {
                let speed = u16::from(self.attack_speed).saturating_add(by);
                self.attack_speed = u8::try_from(speed).unwrap_or(u8::MAX);
            }
            role::TANK => self.bonuses.add(bonus::MAX_HEALTH, by.into()),
            role::SKILL_MASTER => self.bonuses.add(bonus::MAX_MANA, by.into()),
            _ => {}
        }
    }

    /// The defence of `character`, its stats as items raise them: its own,
    /// what it wears and skills add, and the percent more it wears.
    pub fn whole_defence(&self, character: &Character) -> u32 {
        let defence = defence(character).saturating_add(self.defence);
        more_by(defence, self.bonuses.of(bonus::DEFENCE_PERCENT))
    }

    /// What of its weapon's hits `resists` takes, in percent.
    pub fn weapon_resist(&self, resists: &Resists) -> i8 {
        self.weapon_kind.map_or(0, |kind| resists.weapon(kind))
    }
}

/// What the worn items of `bag` give, with what skills raise (`buffs`).
pub(super) fn gear_of(content: &Content, config: &Config, bag: &Bag, buffs: &[Buff]) -> Gear {
    let mut gear = Gear::default();
    for (slot, held) in bag.items.range(WORN_FROM..) {
        let (Some(position), Some(item)) = (position_of(*slot), content.item(held.vnum)) else {
            continue;
        };
        if position == wear::BODY {
            gear.armour = held.vnum;
        }
        if position == wear::WEAPON {
            gear.weapon = held.vnum;
            gear.damage = item.weapon_damage();
            gear.bow = item.is_bow();
            gear.weapon_kind = gear.damage.map(|_| item.subtype);
        }
        if position == wear::ARROW {
            gear.arrow = item.arrow_attack();
        }
        gear.defence = gear.defence.saturating_add(item.defence());
    }
    gear.bonuses = bag.bonuses(content);
    gear.arrow = gear.arrow.filter(|_| gear.bow);
    let worn = &gear.bonuses;
    let mut attack = worn.of(bonus::ATTACK_SPEED);
    let mut moving = worn.of(bonus::MOVE_SPEED);
    let mut grade = worn.of(bonus::ATTACK);
    let mut defence = worn.of(bonus::DEFENCE) + worn.of(bonus::DEFENCE_TOO);
    for buff in buffs {
        let value = i64::from(buff.value);
        match buff.boost {
            Boost::AttackSpeed => attack = attack.saturating_add(value),
            Boost::MoveSpeed => moving = moving.saturating_add(value),
            Boost::AttackGrade => grade = grade.saturating_add(value),
            Boost::Defence => defence = defence.saturating_add(value),
            // How hits and bites land (`effects.rs`).
            Boost::Resistance
            | Boost::Reflection
            | Boost::Critical
            | Boost::Dodge
            | Boost::HealthFromHits
            | Boost::ManaShield
            | Boost::CastingSpeed
            | Boost::Hidden
            | Boost::MagicResistance
            // The fight's stats (`effects.rs`, `Server::fighter`).
            | Boost::Strength
            | Boost::Dexterity => {}
        }
    }
    gear.attack_grade = u32::try_from(grade.max(0)).unwrap_or(u32::MAX);
    gear.defence = u32::try_from((i64::from(gear.defence) + defence).max(0)).unwrap_or(u32::MAX);
    gear.attack_speed = scaled(config.attack_speed, attack);
    gear.move_speed = scaled(config.move_speed, moving);
    gear
}

/// `value` and `percent` of it more, or less below 0; never below 0.
pub(super) fn more_by(value: u32, percent: i64) -> u32 {
    let percent = 100 + percent.clamp(-100, 1_000_000);
    u32::try_from(i64::from(value).saturating_mul(percent) / 100).unwrap_or(u32::MAX)
}

/// `base` × (100 + `percent`) / 100, from 1 to 255 (QCX caps it at 255).
fn scaled(base: u8, percent: i64) -> u8 {
    let value = i64::from(base) * (100 + percent.clamp(-1_000, 1_000)) / 100;
    u8::try_from(value.clamp(1, 255)).unwrap_or(u8::MAX)
}

/// Stored quickslots as a player keeps them: indices 0 to 31 holding an
/// item of the bag or a skill.
pub(super) fn quickslots_of(stored: &[QuickSlot]) -> [Quick; QUICKSLOTS] {
    let mut slots = [None; QUICKSLOTS];
    for quick in stored {
        if valid_quick(quick.kind, quick.position)
            && let Some(slot) = slots.get_mut(usize::from(quick.index))
        {
            *slot = Some((quick.kind, quick.position));
        }
    }
    slots
}

/// Quickslots as stored.
pub(super) fn stored_quickslots(slots: &[Quick; QUICKSLOTS]) -> Vec<QuickSlot> {
    (0u8..)
        .zip(slots)
        .filter_map(|(index, quick)| {
            quick.map(|(kind, position)| QuickSlot {
                index,
                kind,
                position,
            })
        })
        .collect()
}

/// Whether a quickslot may hold `kind` at `position`: an item of the bag, a
/// skill or an emote there is (openm2: QCX stores anything).
fn valid_quick(kind: u8, position: u8) -> bool {
    match kind {
        QUICK_ITEM => u16::from(position) < BAG,
        QUICK_SKILL => true,
        QUICK_EMOTE => is_emote(position),
        _ => false,
    }
}

impl Server {
    /// What the player on `conn` wears gives, with what its skills raise.
    pub(super) fn gear(&self, conn: ConnId) -> Gear {
        let mut gear = self
            .player(conn)
            .map(|player| gear_of(&self.content, &self.config, &player.bag, &player.buffs))
            .unwrap_or_default();
        if let Some(speed) = self.riding_move_speed(conn) {
            gear.move_speed = speed;
        }
        gear.mount = self
            .player(conn)
            .filter(|player| player.mount.riding)
            .map(|player| player.character.mount_level);
        if self
            .player(conn)
            .is_some_and(|player| player.slowed.is_some())
        {
            gear.move_speed = slower(gear.move_speed, self.config.slowness.amount);
        }
        if let Some((role, bonus)) = self.party_bonus(conn) {
            gear.lift(role, bonus);
        }
        // Past 255, the most EntityUpdate carries, the run speed takes the
        // rest (`Server::run_speed`).
        if let Some(speed) = self.player(conn).and_then(|player| player.speed) {
            gear.move_speed = u8::try_from(speed).unwrap_or(u8::MAX);
        }
        gear
    }

    /// The body part the character list shows for a stored character: its
    /// armour's number.
    pub(super) fn stored_armour(&self, items: &[StoredItem]) -> u16 {
        items
            .iter()
            .find(|item| item.slot == worn_slot(wear::BODY))
            .map_or(0, |item| part(item.vnum))
    }

    /// The bag of a new character of race `race`: the starting items for
    /// it, worn where they say so and may be at the level it starts with,
    /// the rest in the bag in order; what does not fit is left out.
    pub(super) fn starting_items(&self, race: u8) -> Vec<StoredItem> {
        let content = &self.content;
        let kit = self.start_kit();
        let who = (race, kit.level.max(1));
        let mut bag = Bag::default();
        for start in kit.items.iter().filter(|s| s.for_race(race)) {
            if start.wear && bag.put_on_new(content, start.item, start.count, who) {
                continue;
            }
            let _ = bag.give(content, start.item, start.count);
        }
        bag.stored()
    }

    /// ItemSet for each item the player holds: the bag's, then what it
    /// wears (QCX's order).
    pub(super) fn send_items(&mut self, conn: ConnId) {
        let items: Vec<(u16, Held)> = self
            .player(conn)
            .map(|player| player.bag.items().collect())
            .unwrap_or_default();
        for (slot, held) in items {
            self.send(conn, item_set(&self.content, slot, Some(held)));
        }
    }

    /// QuickSlotSet for each quickslot that holds something.
    pub(super) fn send_quickslots(&mut self, conn: ConnId) {
        let slots = self.player(conn).map(|player| player.quickslots);
        for (index, quick) in (0u8..).zip(slots.unwrap_or_default()) {
            if let Some((kind, position)) = quick {
                self.send(
                    conn,
                    ServerMessage::QuickSlotSet(QuickSlotSet {
                        index,
                        kind,
                        position,
                    }),
                );
            }
        }
    }

    /// What the player wears or its skills raise changed: its EntityUpdate
    /// (parts and speeds) to it and the players that see it, then the
    /// points that changed (QCX's order).
    pub(super) fn gear_changed(&mut self, conn: ConnId) {
        if self.player(conn).is_none() {
            return;
        }
        self.settle_maxima(conn);
        self.send_update(conn);
        self.send_points(conn);
        self.check_line(conn);
    }

    /// The player put something on or took it off: `weapon`, what it holds
    /// in its hand. The skills it had on that weapon end then
    /// ([`ON_WEAPON`]), if the new one is just like it too.
    fn worn_changed(&mut self, now: Millis, conn: ConnId, weapon: bool) {
        let content = Arc::clone(&self.content);
        let on_weapon = |skill: u8| {
            let skill = content.skill(u32::from(skill));
            skill.is_some_and(|skill| skill.has_flag(ON_WEAPON))
        };
        let ended = self
            .player_mut(conn)
            .filter(|_| weapon)
            .is_some_and(|player| {
                let before = player.buffs.len() + player.toggles.len();
                player.buffs.retain(|buff| !on_weapon(buff.skill));
                player.toggles.retain(|skill, _| !on_weapon(*skill));
                player.buffs.len() + player.toggles.len() != before
            });
        if ended {
            self.buffs_changed(now, conn);
        } else {
            self.gear_changed(conn);
        }
    }

    /// The player's EntityUpdate (parts, speeds, state) to it and the
    /// players that see it.
    pub(super) fn send_update(&mut self, conn: ConnId) {
        let Some(vid) = self.player(conn).map(|player| player.vid) else {
            return;
        };
        let gear = self.gear(conn);
        if let Some(player) = self.player_mut(conn) {
            player.repace = true;
        }
        let update = ServerMessage::EntityUpdate(EntityUpdate {
            vid,
            parts: gear.parts(),
            move_speed: gear.move_speed,
            attack_speed: gear.attack_speed,
            state: self.state_of(conn),
            affects: self.affects_of(conn),
            guild: self.guild_shown(conn),
        });
        self.show_guild(conn, conn);
        self.send(conn, update.clone());
        for watcher in self.watchers_of(conn) {
            self.show_guild(conn, watcher);
            self.send(watcher, update.clone());
        }
    }

    /// Whether the player on `conn` may handle its items: it is in game
    /// (anything else closes the connection) and alive (openm2: QCX lets
    /// the dead).
    pub(super) fn may_handle_items(&mut self, now: Millis, conn: ConnId) -> bool {
        if self.stage(conn) != Some(Stage::Game) {
            self.close(now, conn, "a game message outside the game");
            return false;
        }
        self.player(conn).is_some_and(Player::alive)
    }

    /// UseItem: a worn item comes off, an item that is worn goes on, a
    /// potion is drunk, a skill book is read, a book that forgets makes
    /// the character forget, a soul stone offers the skills it trains, an
    /// item that helps training helps (`training.rs`), the mount's call
    /// calls the mount or sends it away, mount food feeds it (`mounts.rs`),
    /// an upgrade scroll says it goes onto an item (`upgrades.rs`), and so
    /// does a spirit stone (`sockets.rs`) and an item that adds or changes
    /// bonuses (`bonuses.rs`), one that opens a stall sets it up
    /// (`stalls.rs`);
    /// anything else does nothing: each item has one use
    /// (`Content::item_use`). Refusals are silent unless the bag is full or
    /// a line says why.
    pub(super) fn use_item(&mut self, now: Millis, conn: ConnId, used: UseItem) {
        if !self.may_handle_items(now, conn) || used.window != INVENTORY {
            return;
        }
        let slot = used.slot;
        let Some(held) = self.player(conn).and_then(|player| player.bag.get(slot)) else {
            return;
        };
        if position_of(slot).is_some() {
            self.take_off(now, conn, slot, held);
            return;
        }
        let content = Arc::clone(&self.content);
        let Some(item) = content.item(held.vnum) else {
            return;
        };
        match content.item_use(held.vnum) {
            Some(ItemUse::Wear(_)) => self.put_on(now, conn, slot, held, item),
            Some(ItemUse::Potion {
                hp,
                sp,
                hp_percent,
                sp_percent,
            }) => {
                let (max_hp, max_sp) = self
                    .player(conn)
                    .map_or((0, 0), |player| (player.max_hp, player.max_sp));
                let hp = hp.saturating_add(max_hp / 100 * u32::from(hp_percent));
                let sp = sp.saturating_add(max_sp / 100 * u32::from(sp_percent));
                self.drink(conn, slot, held, hp, sp);
            }
            Some(ItemUse::SkillBook) => self.read_book(now, conn, slot, held, item.book_skill()),
            Some(ItemUse::Forget) => self.forget_skills(conn, slot, held),
            Some(ItemUse::Manual(manual)) => self.read_manual(now, conn, slot, held, manual),
            Some(ItemUse::SoulStone) => self.offer_stone(now, conn, slot),
            Some(ItemUse::Help) => {
                if let Some(help) = content.help(held.vnum).copied() {
                    self.use_help(now, conn, slot, held, help);
                }
            }
            Some(ItemUse::CallMount) => self.use_mount_call(now, conn),
            Some(ItemUse::FeedMount(stamina)) => self.feed_mount(conn, slot, held, stamina),
            Some(ItemUse::UpgradeScroll) => {
                self.info(conn, "Put the scroll onto the item you want to upgrade.");
            }
            Some(ItemUse::Bait(_)) => self.use_bait(conn, slot, held),
            Some(ItemUse::Open) => self.open_item(conn, slot, held),
            Some(ItemUse::Fire) => self.light_fire(now, conn, slot, held),
            Some(ItemUse::Boost(boost)) => self.use_boost(now, conn, slot, held, boost),
            Some(ItemUse::Hide) => self.use_hiding(now, conn, slot, held),
            Some(ItemUse::Cure) => self.use_cure(conn, slot, held),
            Some(ItemUse::Guard) => self.use_guard(now, conn, slot, held),
            Some(ItemUse::Sockets(work)) => self.say_where_it_goes(conn, held, work),
            Some(ItemUse::Bonuses(work)) => self.say_bonuses_go_onto_gear(conn, work),
            Some(ItemUse::Stall) => self.set_up_stall(now, conn, slot),
            None => {}
        }
    }

    /// Takes off the item worn at `slot`, to the first free place; with no
    /// room it stays on and the player hears why (QCX).
    fn take_off(&mut self, now: Millis, conn: ConnId, slot: u16, held: Held) {
        let content = Arc::clone(&self.content);
        let Some(player) = self.player_mut(conn) else {
            return;
        };
        let Some(to) = player
            .bag
            .free_place(&content, size_of(&content, held.vnum), None)
        else {
            self.info(conn, "Your bag is full.");
            return;
        };
        player.bag.set(slot, None);
        player.bag.set(to, Some(held));
        self.worn_changed(now, conn, slot == worn_slot(wear::WEAPON));
        // What lies there now: a line out ended with the pole may
        // have taken its bait.
        let held = self.player(conn).and_then(|player| player.bag.get(to));
        self.send(conn, item_set(&self.content, slot, None));
        self.send(conn, item_set(&self.content, to, held));
    }

    /// Puts on the item at `slot`, if the player's race and level may
    /// (QCX). What was worn there goes back to the bag: to the used item's
    /// place if it fits there, else the first free place (QCX puts it at
    /// both); with no room nothing changes and the player hears why.
    fn put_on(&mut self, now: Millis, conn: ConnId, slot: u16, held: Held, item: &Item) {
        let content = Arc::clone(&self.content);
        let Some(player) = self.player_mut(conn) else {
            return;
        };
        let (race, level) = (player.character.class, player.character.level);
        let Some(position) = player.bag.position_for(item) else {
            return;
        };
        if let Some(line) = why_not(item, race, level) {
            self.info(conn, &line);
            return;
        }
        let target = worn_slot(position);
        let mut back = None;
        if let Some(old) = player.bag.get(target) {
            let size = size_of(&content, old.vnum);
            let to = if player.bag.fits(&content, slot, size, Some(slot)) {
                Some(slot)
            } else {
                player.bag.free_place(&content, size, Some(slot))
            };
            let Some(to) = to else {
                self.info(conn, "Your bag is full.");
                return;
            };
            back = Some((to, old));
        }
        player.bag.set(slot, None);
        player.bag.set(target, Some(held));
        if let Some((to, old)) = back {
            player.bag.set(to, Some(old));
        }
        self.worn_changed(now, conn, position == wear::WEAPON);
        // What lies there now: a line out ended with the pole may
        // have taken its bait.
        let now_at = |server: &Self, place: u16| server.player(conn).and_then(|p| p.bag.get(place));
        self.send(conn, item_set(&self.content, slot, None));
        self.send(conn, item_set(&self.content, target, now_at(self, target)));
        if let Some((to, _)) = back {
            self.send(conn, item_set(&self.content, to, now_at(self, to)));
        }
    }

    /// One of the arrows the player on `conn` wears is shot. After the last
    /// it wears the first stack of the same arrows in its bag.
    pub(super) fn use_arrow(&mut self, conn: ConnId) {
        let slot = worn_slot(wear::ARROW);
        let Some(player) = self.player_mut(conn) else {
            return;
        };
        let Some(held) = player.bag.get(slot) else {
            return;
        };
        let left = held.count.saturating_sub(1);
        let mut from = None;
        let after = if left > 0 {
            Some(Held {
                count: left,
                ..held
            })
        } else {
            from = player.bag.first_of(held.vnum);
            from.map(|(_, held)| held)
        };
        if let Some((place, _)) = from {
            player.bag.set(place, None);
        }
        player.bag.set(slot, after);
        if after.is_none() {
            self.gear_changed(conn);
        }
        if let Some((place, _)) = from {
            self.send(conn, item_set(&self.content, place, None));
        }
        self.send(conn, item_set(&self.content, slot, after));
    }

    /// Drinks one of the potions at `slot`: health and mana back, more by
    /// what the player wears for potions, up to their maxima (openm2: QCX
    /// has no potions). A potion that would give
    /// nothing back is kept. What it gave back shows on the player, for it
    /// and the players that see it: health, mana or both.
    fn drink(&mut self, conn: ConnId, slot: u16, held: Held, hp: u32, sp: u32) {
        let watchers = self.watchers_of(conn);
        let more = self.gear(conn).bonuses.of(bonus::POTIONS);
        let (hp, sp) = (more_by(hp, more), more_by(sp, more));
        let Some(player) = self.player_mut(conn) else {
            return;
        };
        let character = &mut player.character;
        let new_hp = character.hp.saturating_add(hp).min(player.max_hp);
        let new_sp = character.sp.saturating_add(sp).min(player.max_sp);
        if (new_hp, new_sp) == (character.hp, character.sp) {
            return;
        }
        let shown = [
            (new_hp > character.hp, EFFECT_HEALTH_POTION),
            (new_sp > character.sp, EFFECT_MANA_POTION),
        ];
        character.hp = new_hp;
        character.sp = new_sp;
        let left = held.count.saturating_sub(1);
        let after = (left > 0).then_some(Held {
            count: left,
            ..held
        });
        player.bag.set(slot, after);
        let (vid, percent) = (player.vid, player.health_percent());
        self.send(conn, item_set(&self.content, slot, after));
        self.send_points(conn);
        self.tell_targeters(vid, watchers, percent);
        for (gave, kind) in shown {
            if gave {
                self.show_effect(conn, kind);
            }
        }
    }

    /// MoveItem: the whole stack moves when the count is 0 or no less than
    /// the stack's (which an arrow just shot may have made smaller than the
    /// client knew); a smaller count splits it: that many move, the rest
    /// stays ([`Held::parts`]). Into the bag where all its places are free, its own not
    /// counting when nothing stays there (openm2: QCX counts them); onto
    /// the body only at a free position that suits it and that the player's
    /// race and level may wear (QCX); a stackable item onto the same item,
    /// in the bag or worn, adds to that stack (openm2). Anything else is
    /// ignored.
    /// To or from the storeroom: [`Server::move_stored`].
    pub(super) fn move_item(&mut self, now: Millis, conn: ConnId, moved: MoveItem) {
        if [moved.from_window, moved.to_window].contains(&STOREROOM) {
            self.move_stored(now, conn, moved);
            return;
        }
        if !self.may_handle_items(now, conn)
            || moved.from_window != INVENTORY
            || moved.to_window != INVENTORY
        {
            return;
        }
        let (from, to) = (moved.from_slot, moved.to_slot);
        let content = Arc::clone(&self.content);
        let Some(player) = self.player_mut(conn) else {
            return;
        };
        let Some(held) = player.bag.get(from) else {
            return;
        };
        let item = content.item(held.vnum);
        if from == to {
            return;
        }
        let moving = match moved.count {
            0 => held.count,
            count => count.min(held.count),
        };
        // What stays where it was, and what goes.
        let Some((goes, stays)) = held.parts(moving) else {
            return;
        };
        if let (Some(there), Some(item)) = (player.bag.get(to), item)
            && there.stacks_with(&held)
            && item.stackable()
        {
            self.merge(now, conn, (from, held), (to, there), moving, item.stack());
            return;
        }
        let worn_before = position_of(from).is_some();
        let (race, level) = (player.character.class, player.character.level);
        let mut why = None;
        let allowed = match (position_of(from), position_of(to)) {
            (None, Some(position)) => item.is_some_and(|item| {
                let fits = player.bag.get(to).is_none() && item.suits(position);
                why = fits.then(|| why_not(item, race, level)).flatten();
                fits && why.is_none()
            }),
            (Some(_), Some(_)) => false,
            (_, None) => player.bag.fits(
                &content,
                to,
                size_of(&content, held.vnum),
                stays.is_none().then_some(from),
            ),
        };
        if !allowed {
            if let Some(line) = why {
                self.info(conn, &line);
            }
            return;
        }
        player.bag.set(from, stays);
        player.bag.set(to, Some(goes));
        if worn_before || position_of(to).is_some() {
            let hand = worn_slot(wear::WEAPON);
            let another = to == hand || (from == hand && stays.is_none());
            self.worn_changed(now, conn, another);
        }
        // What lies there now: a line out ended with the pole may
        // have taken its bait.
        let held = self.player(conn).and_then(|player| player.bag.get(to));
        self.send(conn, item_set(&self.content, from, stays));
        self.send(conn, item_set(&self.content, to, held));
    }

    /// `moving` of a stackable item (its place and what lies there) moved
    /// onto the same item: as many of them as that `stack` takes move onto
    /// it, the rest stays; none where it can't be parted so
    /// ([`Held::parts`]).
    fn merge(
        &mut self,
        now: Millis,
        conn: ConnId,
        (from, held): (u16, Held),
        (to, there): (u16, Held),
        moving: u8,
        stack: u8,
    ) {
        let moved = stack.saturating_sub(there.count).min(moving);
        if moved == 0 {
            return;
        }
        let Some((_, left)) = held.parts(moved) else {
            return;
        };
        let onto = Held {
            count: there.count + moved,
            ..there
        };
        let Some(player) = self.player_mut(conn) else {
            return;
        };
        player.bag.set(from, left);
        player.bag.set(to, Some(onto));
        if left.is_none() && position_of(from).is_some() {
            self.worn_changed(now, conn, from == worn_slot(wear::WEAPON));
        }
        self.send(conn, item_set(&self.content, from, left));
        self.send(conn, item_set(&self.content, to, Some(onto)));
    }

    /// SetQuickSlot: quickslot 0 to 31 holds an item of the bag, a skill or an emote,
    /// echoed by QuickSlotSet (QCX); anything else is ignored.
    pub(super) fn set_quickslot(&mut self, now: Millis, conn: ConnId, set: SetQuickSlot) {
        if !self.quickslot_stage(now, conn) || !valid_quick(set.kind, set.position) {
            return;
        }
        let Some(slot) = self
            .player_mut(conn)
            .and_then(|player| player.quickslots.get_mut(usize::from(set.index)))
        else {
            return;
        };
        *slot = Some((set.kind, set.position));
        self.send(
            conn,
            ServerMessage::QuickSlotSet(QuickSlotSet {
                index: set.index,
                kind: set.kind,
                position: set.position,
            }),
        );
    }

    /// ClearQuickSlot: quickslot 0 to 31 holds nothing, echoed by
    /// QuickSlotCleared (QCX).
    pub(super) fn clear_quickslot(&mut self, now: Millis, conn: ConnId, clear: ClearQuickSlot) {
        if !self.quickslot_stage(now, conn) {
            return;
        }
        let Some(slot) = self
            .player_mut(conn)
            .and_then(|player| player.quickslots.get_mut(usize::from(clear.index)))
        else {
            return;
        };
        *slot = None;
        self.send(
            conn,
            ServerMessage::QuickSlotCleared(QuickSlotCleared { index: clear.index }),
        );
    }

    /// SwapQuickSlots: two of quickslots 0 to 31 trade places, echoed by
    /// QuickSlotsSwapped (QCX).
    pub(super) fn swap_quickslots(&mut self, now: Millis, conn: ConnId, swap: SwapQuickSlots) {
        if !self.quickslot_stage(now, conn) {
            return;
        }
        let (first, second) = (usize::from(swap.first), usize::from(swap.second));
        let Some(player) = self.player_mut(conn) else {
            return;
        };
        if first >= QUICKSLOTS || second >= QUICKSLOTS {
            return;
        }
        player.quickslots.swap(first, second);
        self.send(
            conn,
            ServerMessage::QuickSlotsSwapped(QuickSlotsSwapped {
                first: swap.first,
                second: swap.second,
            }),
        );
    }

    /// Quickslots change only in game (anything else closes the
    /// connection); the dead may change them too.
    fn quickslot_stage(&mut self, now: Millis, conn: ConnId) -> bool {
        if self.stage(conn) != Some(Stage::Game) {
            self.close(now, conn, "a game message outside the game");
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stack_is_parted_but_not_what_its_sockets_hold() {
        let stack = Held::new(5, 10);
        assert_eq!(stack.parts(10), Some((stack, None)));
        assert_eq!(
            stack.parts(4),
            Some((Held::new(5, 4), Some(Held::new(5, 6))))
        );
        assert_eq!((stack.parts(0), stack.parts(11)), (None, None));
        // Two poles with one bait on them: together only.
        let baited = Held {
            sockets: [3, 0, 7],
            ..Held::new(6, 2)
        };
        assert_eq!(baited.parts(2), Some((baited, None)));
        assert_eq!(baited.parts(1), None);
    }
    use m2_content::{Parts, STACKABLE};

    fn content() -> Content {
        let item = |vnum, size, flags, wear_flags| Item {
            vnum,
            name: format!("item {vnum}"),
            kind: 0,
            subtype: 0,
            size,
            anti_flags: 0,
            flags,
            wear_flags,
            immune_flags: 0,
            buy_price: 0,
            sell_price: 0,
            limits: Vec::new(),
            applies: Vec::new(),
            values: [0; 6],
            sockets: [0; 3],
            upgrade: 0,
            upgrade_set: 0,
            magic_percent: 0,
            socket_percent: 0,
            specular: 0,
            teaches: 0,
            stall: 0,
            stall_lasts: false,
            gear_up_to: 0,
        };
        Content::build(Parts {
            name: "bag".to_owned(),
            items: vec![
                item(10, 1, 0, 0),
                item(20, 3, 0, 16),
                item(30, 1, STACKABLE, 0),
                item(40, 1, 0, 128),
            ],
            ..Parts::default()
        })
        .unwrap()
    }

    #[test]
    fn tall_items_cover_the_places_below_on_one_page() {
        assert_eq!(cells(0, 3).unwrap().collect::<Vec<_>>(), [0, 5, 10]);
        // Row 7 of page 0: a size 3 item would cross onto page 1.
        assert!(cells(35, 3).is_none());
        assert_eq!(cells(35, 2).unwrap().collect::<Vec<_>>(), [35, 40]);
        assert_eq!(cells(45, 3).unwrap().collect::<Vec<_>>(), [45, 50, 55]);
        assert!(cells(BAG, 1).is_none());
        assert_eq!(
            (position_of(90), position_of(100), position_of(101)),
            (Some(0), Some(10), None)
        );
    }

    #[test]
    fn free_places_go_page_by_page_and_row_by_row() {
        let content = content();
        let mut bag = Bag::default();
        bag.set(0, Some(Held::new(20, 1)));
        assert_eq!(bag.free_place(&content, 3, None), Some(1));
        for slot in 1..5 {
            bag.set(slot, Some(Held::new(20, 1)));
        }
        // The first row's items cover rows 0 to 2.
        assert_eq!(bag.free_place(&content, 1, None), Some(15));
        assert!(!bag.fits(&content, 5, 1, None));
        // An item's own places do not count against it.
        assert!(bag.fits(&content, 5, 3, Some(0)));
        assert!(!bag.fits(&content, 5, 3, None));
    }

    #[test]
    fn stacks_fill_before_free_places() {
        let content = content();
        let mut bag = Bag::default();
        bag.set(3, Some(Held::new(30, 190)));
        let changes = bag.give(&content, 30, 15).unwrap();
        assert_eq!(changes, [(3, Held::new(30, 200)), (0, Held::new(30, 5))]);
        // Items that do not stack take a place each.
        assert_eq!(bag.give(&content, 10, 1).unwrap(), [(1, Held::new(10, 1))]);
        for slot in 0..BAG {
            bag.set(slot, Some(Held::new(10, 1)));
        }
        assert_eq!(bag.give(&content, 10, 1), None);
        assert_eq!(bag.items().filter(|(slot, _)| *slot < BAG).count(), 90);
    }

    #[test]
    fn stored_items_out_of_place_move_or_are_left_out() {
        let content = content();
        let stored = [
            StoredItem {
                slot: 0,
                vnum: 20,
                count: 1,
                sockets: [0; 3],
                bonuses: Rolled::default(),
            },
            // Overlaps the first: moves to the first free place.
            StoredItem {
                slot: 5,
                vnum: 10,
                count: 1,
                sockets: [0; 3],
                bonuses: Rolled::default(),
            },
            // A weapon worn as a weapon, a stackable item worn as armour.
            StoredItem {
                slot: 94,
                vnum: 20,
                count: 1,
                sockets: [0; 3],
                bonuses: Rolled::default(),
            },
            StoredItem {
                slot: 90,
                vnum: 30,
                count: 4,
                sockets: [0; 3],
                bonuses: Rolled::default(),
            },
            StoredItem {
                slot: 500,
                vnum: 10,
                count: 1,
                sockets: [0; 3],
                bonuses: Rolled::default(),
            },
            StoredItem {
                slot: 7,
                vnum: 10,
                count: 0,
                sockets: [0; 3],
                bonuses: Rolled::default(),
            },
        ];
        let (bag, lost) = Bag::from_stored(&content, &stored);
        let places: Vec<u16> = bag.items().map(|(slot, _)| slot).collect();
        assert_eq!(places, [0, 1, 2, 3, 94]);
        assert_eq!(
            lost,
            [StoredItem {
                slot: 7,
                vnum: 10,
                count: 0,
                sockets: [0; 3],
                bonuses: Rolled::default(),
            }]
        );
    }

    #[test]
    fn unique_items_take_the_second_place_when_the_first_is_taken() {
        let content = content();
        let mut bag = Bag::default();
        assert!(bag.put_on_new(&content, 40, 1, (0, 1)));
        assert!(bag.put_on_new(&content, 40, 1, (0, 1)));
        assert!(!bag.put_on_new(&content, 40, 1, (0, 1)));
        assert!(!bag.put_on_new(&content, 10, 1, (0, 1)));
        let places: Vec<u16> = bag.items().map(|(slot, _)| slot).collect();
        assert_eq!(places, [97, 98]);
    }

    #[test]
    fn speeds_scale_by_percent_within_a_byte() {
        assert_eq!(scaled(100, 22), 122);
        assert_eq!(scaled(100, 0), 100);
        assert_eq!(scaled(200, 50), 255);
        assert_eq!(scaled(100, -500), 1);
    }

    #[test]
    fn quickslots_hold_bag_items_skills_and_emotes() {
        let stored = [
            QuickSlot {
                index: 0,
                kind: 1,
                position: 4,
            },
            QuickSlot {
                index: 1,
                kind: 1,
                position: 95,
            },
            QuickSlot {
                index: 2,
                kind: 2,
                position: 200,
            },
            QuickSlot {
                index: 3,
                kind: 7,
                position: 1,
            },
            // A slap, and no emote.
            QuickSlot {
                index: 4,
                kind: 3,
                position: 53,
            },
            QuickSlot {
                index: 5,
                kind: 3,
                position: 19,
            },
            // The last page's last slot, and one past it.
            QuickSlot {
                index: 31,
                kind: 1,
                position: 1,
            },
            QuickSlot {
                index: 32,
                kind: 1,
                position: 1,
            },
        ];
        let slots = quickslots_of(&stored);
        assert_eq!(slots[0], Some((1, 4)));
        assert_eq!(slots[2], Some((2, 200)));
        assert_eq!(slots[31], Some((1, 1)));
        assert_eq!(slots[4], Some((3, 53)));
        assert_eq!(slots.iter().flatten().count(), 4);
        assert_eq!(stored_quickslots(&slots).len(), 4);
    }
}
