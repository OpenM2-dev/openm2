//! The inventory and the quickslot bar of `openm2 play` (`docs/specs/ui.md`,
//! "The inventory"): what the bag, the worn slots and the quickslots show,
//! and what the player's clicks and keys ask the session for. The server
//! has the last word: a move or a use is sent, and the windows change when
//! the server's answer changes the world (`inventory.md`).
//!
//! - Left click on an item picks it up (it follows the pointer); a left click
//!   on a slot puts it there: a move in the bag, wearing it, taking it off,
//!   or a quickslot. Dragging and letting go does the same. Let go over the
//!   world, an item of the bag is dropped on the ground after a question.
//! - Shift and a left click on a stack asks how many to pick up, a click on
//!   our gold how much (`amount.rs`): that many follow the pointer, and go
//!   where they are put.
//! - An item of the bag put onto another (an upgrade scroll onto what it
//!   upgrades, a spirit stone onto what it goes into) asks the server what
//!   that does (`upgrade.rs`, `sockets.rs`); let go over an NPC, the NPC is
//!   asked about upgrading it (`play.rs`).
//! - Right click uses an item (wears it, takes it off, uses it up); while we
//!   trade, it puts one of the bag into the trade (`trading.rs`). What is in
//!   the trade lies dimmed in its slot.
//! - While our storeroom is open (`storeroom.rs`), its places take and give
//!   items as the bag's do, and a right click sends an item of either over
//!   to the other.
//! - A quickslot picked up and put on another swaps them; let go over the
//!   world, it is emptied.
//! - A skill picked up in the skills window (`skills.rs`) and put on a
//!   quickslot goes there.
//! - Keys 1 to 4 and F1 to F4 use the quickslots of the page the bar shows:
//!   an item, or a skill; I opens the inventory.
//! - The bar has four pages of eight, as the original's taskbar: its up and
//!   down buttons go to the page before and after (round from the last to
//!   the first), Shift and 1 to 4 choose one, and while Alt is held the
//!   bar shows the next one (the original's, as it shows names).

use std::collections::{BTreeMap, BTreeSet};

use m2_assets::actor::ROD;
use m2_assets::folder::InterfaceSound;
use m2_assets::items::Items;
use m2_content::{MAX_STACK, wear_position};
use m2_core::{
    BAG_SLOTS, Command, Emote, GOLD_POINT, GOLD_VNUM, Item, QUICK_PAGE_SLOTS, QUICK_PAGES,
    QuickSlot, QuickSlotKind, WORN_FROM, Window, World,
};
use m2_ui::{Colour, Cooldown, PointerButton, SlotItem, Ui, UiEvent};

use crate::bonuses::rolled_lines;
use crate::ground::item_name;
use crate::interface::ids;
use crate::item_sounds;
use crate::item_values::value_lines;
use crate::sockets::socket_lines;

/// Cells of one page of the bag (5 × 9); the bag has two.
pub(crate) const PAGE_CELLS: u16 = 45;
/// Limit type of a level limit in the item table.
const LEVEL_LIMIT: u8 = 1;
/// Colour of an item's name in its tooltip.
pub(crate) const NAME_COLOUR: Colour = [255, 225, 150, 255];
/// Colour of the other tooltip lines.
pub(crate) const DETAIL_COLOUR: Colour = [220, 220, 220, 255];

/// The worn slots: node id, wear position (`inventory.md`, "Worn items")
/// and what the slot is for.
pub(crate) const WORN: [(&str, u16, &str); 11] = [
    (ids::WORN_BODY, 0, "Armour"),
    (ids::WORN_HEAD, 1, "Helmet"),
    (ids::WORN_SHOES, 2, "Shoes"),
    (ids::WORN_BRACELET, 3, "Bracelet"),
    (ids::WORN_WEAPON, 4, "Weapon"),
    (ids::WORN_NECKLACE, 5, "Necklace"),
    (ids::WORN_EARRINGS, 6, "Earrings"),
    (ids::WORN_UNIQUE1, 7, "Unique item"),
    (ids::WORN_UNIQUE2, 8, "Unique item"),
    (ids::WORN_ARROW, 9, "Arrows"),
    (ids::WORN_SHIELD, 10, "Shield"),
];

/// A slot of a window: of [`Window::Inventory`] (the bag, then what is
/// worn) or [`Window::Storeroom`].
pub(crate) type Spot = (Window, u16);

/// What the pointer carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Held {
    /// The item in this slot (of the bag, worn, or in our storeroom): so
    /// many of its stack, all of it without a count.
    Item(Spot, Option<u8>),
    /// So much of our gold.
    Gold(u32),
    /// What this quickslot holds.
    Quick(u8),
    /// This skill, from the skills window.
    Skill(u8),
    /// This emote, from the Emotes tab.
    Emote(Emote),
}

/// What the pointer carried, for a window it was put onto.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Carried {
    /// So many of the item in this slot of the inventory window, in the bag
    /// or worn.
    Item { slot: u16, vnum: u32, count: u8 },
    /// So much of our gold.
    Gold(u32),
}

/// How a skill or an emote shows on a quickslot: its icon (a skill's at our
/// grade), and its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SkillShown {
    pub icon: String,
    pub name: String,
}

/// A place the player can point at: a slot of the inventory window or of
/// the storeroom's, or a quickslot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Slot(Spot),
    Quick(u8),
}

/// An item of the bag let go of over the world: the question asks before
/// it is dropped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Dropping {
    slot: u16,
    /// What was there and how many, when asked.
    vnum: u32,
    count: u8,
}

/// What the question before dropping asks about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asked {
    Item(Dropping),
    /// So much of our gold.
    Gold(u32),
}

/// The item kind of books that make a character forget its skills (the
/// client's numbering): `play` asks before using one.
const FORGET_KIND: u8 = 22;

/// The looks of the quickslot bar's page numbers, 1 to 4: the client's
/// taskbar digits, as its keys' labels.
const PAGE_NUMBERS: [&str; QUICK_PAGES as usize] = ["key_1", "key_2", "key_3", "key_4"];

/// The inventory's state between frames.
pub(crate) struct Inventory {
    items: Items,
    page: u16,
    held: Option<Held>,
    /// The slot grid and cell it was picked up from (letting go there
    /// keeps it on the pointer).
    held_at: Option<(String, usize)>,
    /// What the drop question asks about.
    asking: Option<Asked>,
    /// The book the question before forgetting asks about: its slot and
    /// number.
    forgetting: Option<(u16, u32)>,
    /// The world's items and quickslots as last seen.
    bag: BTreeMap<(Window, u16), Item>,
    quick: BTreeMap<u8, QuickSlot>,
    /// Our gold as last seen.
    gold: u32,
    /// The slots whose items are in our trade: they lie there, dimmed.
    offered: BTreeSet<u16>,
    /// Those whose items are in the shop of our own we set up, likewise.
    wares: BTreeSet<u16>,
    /// The pages of our storeroom while it is open, else 0, how many of them
    /// take items, and the one that shows.
    store_pages: u16,
    store_takes: u16,
    store_page: u16,
    /// Why an item stayed where it was, not taken yet.
    notice: Option<&'static str>,
    /// The quickslot bar's page, 0 to 3.
    quick_page: u8,
    /// Alt is held: the bar shows the next page.
    alt: bool,
    /// How our skills show, by number (from the skills window).
    skills: BTreeMap<u8, SkillShown>,
    /// The skills cooling down.
    cooldowns: BTreeMap<u8, Cooldown>,
    /// Skills a quickslot was used for, not taken yet.
    used_skills: Vec<u8>,
    /// How each emote shows.
    emotes: BTreeMap<Emote, SkillShown>,
    /// The emotes quickslots were used for, not taken yet.
    used_emotes: Vec<Emote>,
    /// What was heard, not taken yet.
    sounds: Vec<InterfaceSound>,
}

impl Inventory {
    pub fn new() -> Self {
        Self {
            items: Items::default(),
            page: 0,
            held: None,
            held_at: None,
            asking: None,
            forgetting: None,
            bag: BTreeMap::new(),
            quick: BTreeMap::new(),
            gold: 0,
            offered: BTreeSet::new(),
            wares: BTreeSet::new(),
            store_pages: 0,
            store_takes: 0,
            store_page: 0,
            notice: None,
            quick_page: 0,
            alt: false,
            skills: BTreeMap::new(),
            cooldowns: BTreeMap::new(),
            used_skills: Vec::new(),
            emotes: BTreeMap::new(),
            used_emotes: Vec::new(),
            sounds: Vec::new(),
        }
    }

    /// What items sounded like since the last call.
    pub fn take_sounds(&mut self) -> Vec<InterfaceSound> {
        std::mem::take(&mut self.sounds)
    }

    /// The stack in cell `cell` of slot grid `id`: its slot, its item and
    /// how many, if something of the bag, the body or the storeroom lies
    /// there.
    pub fn stack_at(&self, id: &str, cell: usize) -> Option<(Spot, u32, u8)> {
        match self.place(id, cell)? {
            Place::Slot(spot) => self.item_at(spot).map(|item| (spot, item.vnum, item.count)),
            Place::Quick(_) => None,
        }
    }

    /// Whether part of the stack at `spot` may be taken: its sockets are
    /// empty. The server moves and drops any other stack only as a whole.
    pub fn may_split(&self, spot: Spot) -> bool {
        self.item_at(spot)
            .is_some_and(|item| item.sockets == [0; 3])
    }

    /// How many of item `vnum` lie at `spot`: none when it is gone or
    /// another item lies there.
    pub fn count_at(&self, spot: Spot, vnum: u32) -> u8 {
        self.item_at(spot)
            .filter(|item| item.vnum == vnum)
            .map_or(0, |item| item.count)
    }

    /// Takes `count` of the item at `spot` onto the pointer.
    pub fn hold_some(&mut self, spot: Spot, count: u32) {
        let Some(there) = self.item_at(spot).map(|item| item.count) else {
            return;
        };
        let count = u8::try_from(count).unwrap_or(u8::MAX);
        self.held = Some(Held::Item(spot, (count < there).then_some(count)));
        self.held_at = None;
    }

    /// Takes `amount` of our gold onto the pointer.
    pub fn hold_gold(&mut self, amount: u32) {
        self.held = Some(Held::Gold(amount));
        self.held_at = None;
    }

    /// Our gold, as last seen.
    pub fn gold(&self) -> u32 {
        self.gold
    }

    /// The skills cooling down, for their quickslots.
    pub fn set_cooldowns(&mut self, cooldowns: BTreeMap<u8, Cooldown>) {
        self.cooldowns = cooldowns;
    }

    /// How our skills show on the quickslots, by number.
    pub fn set_skills(&mut self, skills: BTreeMap<u8, SkillShown>) {
        self.skills = skills;
    }

    /// Puts skill `skill` on the pointer, picked up at cell `cell` of the
    /// slot grid `id` (the skills window): a quickslot takes it.
    pub fn hold_skill(&mut self, skill: u8, id: &str, cell: usize) {
        self.held = Some(Held::Skill(skill));
        self.held_at = Some((id.to_owned(), cell));
    }

    /// How the emotes show on quickslots.
    pub fn set_emotes(&mut self, emotes: BTreeMap<Emote, SkillShown>) {
        self.emotes = emotes;
    }

    /// Puts `emote` on the pointer, picked up at cell `cell` of the slot
    /// grid `id` (the Emotes tab): a quickslot takes it.
    pub fn hold_emote(&mut self, emote: Emote, id: &str, cell: usize) {
        self.held = Some(Held::Emote(emote));
        self.held_at = Some((id.to_owned(), cell));
    }

    /// The emote on the pointer let go where it was picked up, cell `cell`
    /// of the slot grid `id`: a click, not a drag. It is off the pointer.
    pub fn click_emote(&mut self, id: &str, cell: usize) -> Option<Emote> {
        let Some(Held::Emote(emote)) = self.held else {
            return None;
        };
        let from = self.held_at.as_ref()?;
        if (from.0.as_str(), from.1) != (id, cell) {
            return None;
        }
        self.drop_held();
        Some(emote)
    }

    /// The emotes quickslots were used for since the last call.
    pub fn take_emotes(&mut self) -> Vec<Emote> {
        std::mem::take(&mut self.used_emotes)
    }

    /// Why an item stayed where it was, since the last call: a line for the
    /// chat.
    pub fn take_notice(&mut self) -> Option<&'static str> {
        self.notice.take()
    }

    /// The skills quickslots were used for since the last call.
    pub fn take_skills(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.used_skills)
    }

    /// The asset folder's items (names, sizes, icons).
    pub fn set_items(&mut self, items: Items) {
        self.items = items;
    }

    /// Forgets the game: nothing carried, the first pages (on leaving it,
    /// as on a warp: the original's game window starts again on its first
    /// quickslot page).
    pub fn reset(&mut self, ui: &mut Ui) {
        self.drop_held();
        self.asking = None;
        ui.set_visible(ids::DROP, false);
        self.page = 0;
        self.quick_page = 0;
        self.alt = false;
        self.bag.clear();
        self.quick.clear();
        self.gold = 0;
        self.offered.clear();
        self.wares.clear();
        self.store_pages = 0;
        self.store_takes = 0;
        self.store_page = 0;
        self.notice = None;
        self.used_skills.clear();
        self.used_emotes.clear();
        ui.set_held(None);
        ui.set_tooltip(Vec::new());
        ui.set_visible(ids::INVENTORY, false);
    }

    /// Opens or closes the inventory window.
    pub fn toggle(&mut self, ui: &mut Ui) {
        let open = !ui.is_visible(ids::INVENTORY);
        ui.set_visible(ids::INVENTORY, open);
        if open {
            ui.raise(ids::INVENTORY);
        } else if self.holds_a_gift() {
            self.drop_held();
        }
    }

    fn drop_held(&mut self) {
        self.held = None;
        self.held_at = None;
    }

    /// Escape: closes the drop question, else puts back what the pointer
    /// carries, else closes the inventory. False if there was none.
    pub fn cancel(&mut self, ui: &mut Ui) -> bool {
        if self.asking.take().is_some() {
            ui.set_visible(ids::DROP, false);
            true
        } else if self.forgetting.take().is_some() {
            ui.set_visible(ids::FORGET, false);
            true
        } else if self.held.is_some() {
            self.drop_held();
            true
        } else if ui.is_visible(ids::INVENTORY) {
            ui.set_visible(ids::INVENTORY, false);
            true
        } else {
            false
        }
    }

    /// True while the pointer carries something.
    pub fn holding(&self) -> bool {
        self.held.is_some()
    }

    /// True while the pointer carries an item of ours or some of our gold:
    /// what another player may be given. What lies in the storeroom is none.
    pub fn holds_a_gift(&self) -> bool {
        matches!(
            self.held,
            Some(Held::Item((Window::Inventory, _), _) | Held::Gold(_))
        )
    }

    /// The slot of the item of the bag the pointer carries, if it carries
    /// one (not a worn item, a quickslot or a skill).
    pub fn held_bag_item(&self) -> Option<u16> {
        match self.held? {
            Held::Item((Window::Inventory, slot), _) if slot < BAG_SLOTS => Some(slot),
            Held::Item(..) | Held::Gold(_) | Held::Quick(_) | Held::Skill(_) | Held::Emote(_) => {
                None
            }
        }
    }

    /// The slot of the item that covers slot `cell` of the bag or the
    /// storeroom (its top slot, or one of the cells below of a tall item),
    /// if one does.
    fn covering(&self, (window, cell): Spot) -> Option<u16> {
        let worn = |slot: u16| window == Window::Inventory && slot >= BAG_SLOTS;
        if worn(cell) {
            return None;
        }
        let page = cell / PAGE_CELLS;
        self.bag.iter().find_map(|((there, slot), item)| {
            if *there != window || worn(*slot) || *slot / PAGE_CELLS != page {
                return None;
            }
            let covers = (0..self.height(item.vnum)).any(|row| slot + row * 5 == cell);
            covers.then_some(*slot)
        })
    }

    /// Cells an item takes, from its top one down.
    fn height(&self, vnum: u32) -> u16 {
        let info = self.items.get(vnum);
        info.map_or(1, |info| u16::from(info.record.size.clamp(1, 3)))
    }

    /// Where `item` goes when it is sent into `window`: onto a stack of it
    /// that takes it all, else to the first free place, from the page that
    /// shows on.
    fn room_for(&self, item: &Item, window: Window) -> Option<u16> {
        let (pages, shown) = match window {
            Window::Storeroom => (self.store_takes, self.store_page),
            _ => (BAG_SLOTS / PAGE_CELLS, self.page),
        };
        // From the first, when the one that shows takes nothing.
        let shown = if shown < pages { shown } else { 0 };
        let info = self.items.get(item.vnum);
        if info.is_some_and(|info| m2_content::stacks(info.record.kind, info.record.flags)) {
            let onto = self.bag.iter().find(|((there, slot), other)| {
                *there == window
                    && *slot < pages * PAGE_CELLS
                    && (other.vnum, other.sockets) == (item.vnum, item.sockets)
                    && other.count.saturating_add(item.count) <= MAX_STACK
            });
            if let Some(((_, slot), _)) = onto {
                return Some(*slot);
            }
        }
        let height = self.height(item.vnum);
        (0..pages)
            .map(|n| (shown + n) % pages)
            .flat_map(|page| (0..PAGE_CELLS).map(move |cell| page * PAGE_CELLS + cell))
            .find(|slot| {
                (slot % PAGE_CELLS) / 5 + height <= PAGE_CELLS / 5
                    && (0..height).all(|row| self.covering((window, slot + row * 5)).is_none())
            })
    }

    /// The item at `from`, of the bag or the storeroom, sent over to the
    /// other. With no room there it stays, and a line says so.
    fn send_over(&mut self, from: Spot) -> Option<Command> {
        let item = self.item_at(from)?.clone();
        let (into, full) = match from.0 {
            Window::Storeroom => (Window::Inventory, "There is no room in your bag."),
            _ => (Window::Storeroom, "There is no room in your storeroom."),
        };
        let Some(to) = self.room_for(&item, into) else {
            self.notice = Some(full);
            return None;
        };
        self.move_item(from, (into, to), None)
    }

    /// True while the pointer carries something or the drop question or
    /// the one before forgetting asks: Escape is for them first.
    pub fn busy(&self) -> bool {
        self.held.is_some() || self.asking.is_some() || self.forgetting.is_some()
    }

    /// Puts back what the pointer carries (it went onto a shop): the slot
    /// of the item and how many of it were carried, if one of the bag or
    /// the body was; one of the storeroom is only put back.
    pub fn put_back(&mut self) -> Option<(u16, u8)> {
        let held = self.held?;
        self.drop_held();
        match held {
            Held::Item((Window::Inventory, slot), count) => {
                let there = self.bag_at(slot)?.count;
                Some((slot, count.unwrap_or(there).min(there)))
            }
            Held::Item(..) | Held::Gold(_) | Held::Quick(_) | Held::Skill(_) | Held::Emote(_) => {
                None
            }
        }
    }

    /// Puts back what the pointer carries, for a trade it was put onto: an
    /// item and how many of it, or our gold.
    pub fn take_carried(&mut self) -> Option<Carried> {
        if let Some(Held::Gold(gold)) = self.held {
            self.drop_held();
            return Some(Carried::Gold(gold));
        }
        let (slot, count) = self.put_back()?;
        let vnum = self.bag_at(slot)?.vnum;
        Some(Carried::Item { slot, vnum, count })
    }

    /// A press on the world (not on a window) while something is carried:
    /// an item of the bag, or some of our gold, is asked about before it is
    /// dropped, a carried quickslot is emptied, a worn item or one of the
    /// storeroom is put back.
    pub fn world_press(&mut self) -> Option<Command> {
        let held = self.held?;
        self.drop_held();
        match held {
            Held::Quick(index) => Some(Command::ClearQuickSlot { index }),
            Held::Item((Window::Inventory, slot), count) if slot < BAG_SLOTS => {
                let item = self.bag_at(slot)?;
                self.asking = Some(Asked::Item(Dropping {
                    slot,
                    vnum: item.vnum,
                    count: count.unwrap_or(item.count).min(item.count),
                }));
                self.forgetting = None;
                None
            }
            Held::Gold(amount) => {
                self.asking = Some(Asked::Gold(amount));
                self.forgetting = None;
                None
            }
            Held::Item(..) | Held::Skill(_) | Held::Emote(_) => None,
        }
    }

    /// The drop question's answer (`drop`: yes): what it asked about goes,
    /// if it is still there.
    pub fn answer_drop(&mut self, drop: bool) -> Option<Command> {
        let asked = self.asking.take().filter(|_| drop)?;
        match asked {
            Asked::Item(asked) => {
                let count = asked.count.min(self.bag_count(asked.slot, asked.vnum));
                (count > 0).then_some(Command::Drop {
                    slot: asked.slot,
                    count,
                })
            }
            Asked::Gold(amount) => (amount > 0 && amount <= self.gold).then(|| {
                self.sounds.push(InterfaceSound::Gold);
                Command::DropGold { amount }
            }),
        }
    }

    /// The answer to the question before forgetting (`forget`: yes): the
    /// book is used, if it is still there.
    pub fn answer_forget(&mut self, forget: bool) -> Option<Command> {
        let (slot, vnum) = self.forgetting.take()?;
        self.bag_at(slot).filter(|item| item.vnum == vnum)?;
        forget.then(|| {
            self.sounds.extend(item_sounds::used(&self.items, vnum));
            Command::UseItem {
                window: Window::Inventory,
                slot,
            }
        })
    }

    /// A button of the inventory or the taskbar. True if it was one.
    pub fn clicked(&mut self, ui: &mut Ui, id: &str) -> bool {
        match id {
            ids::INVENTORY_PAGE1 => self.page = 0,
            ids::INVENTORY_PAGE2 => self.page = 1,
            page if let Some(page) = ids::STOREROOM_PAGE.iter().position(|id| *id == page) => {
                self.store_page = u16::try_from(page).unwrap_or_default();
            }
            ids::INVENTORY_CLOSE | ids::TASKBAR_INVENTORY => self.toggle(ui),
            ids::TASKBAR_PAGE_UP => {
                self.set_quick_page((self.quick_page + QUICK_PAGES - 1) % QUICK_PAGES);
            }
            ids::TASKBAR_PAGE_DOWN => self.set_quick_page((self.quick_page + 1) % QUICK_PAGES),
            _ => return false,
        }
        true
    }

    /// The quickslot bar's page `page` (0 to 3: Shift and 1 to 4, the up
    /// and down buttons). Another number changes nothing.
    pub fn set_quick_page(&mut self, page: u8) {
        if page < QUICK_PAGES && page != self.quick_page {
            self.quick_page = page;
            self.bar_turned();
        }
    }

    /// Alt held (`true`) or let go: while it is held the bar shows the
    /// page after the chosen one.
    pub fn set_alt(&mut self, alt: bool) {
        if alt != self.alt {
            self.alt = alt;
            self.bar_turned();
        }
    }

    /// The page the bar shows: the chosen one, or the next while Alt is
    /// held.
    pub fn shown_quick_page(&self) -> u8 {
        (self.quick_page + u8::from(self.alt)) % QUICK_PAGES
    }

    /// The bar shows another page: a quickslot carried from it is no longer
    /// under the cell it was picked up from, so letting go there puts it
    /// on that cell's quickslot of the page now shown.
    fn bar_turned(&mut self) {
        if matches!(self.held, Some(Held::Quick(_))) {
            self.held_at = None;
        }
    }

    /// Key `key` of the bar (0 to 7: 1 to 4, then F1 to F4) used: the
    /// quickslot under it on the page shown ([`Inventory::use_quick`]).
    pub fn use_key(&mut self, key: u8) -> Option<Command> {
        if key >= QUICK_PAGE_SLOTS {
            return None;
        }
        self.use_quick(self.shown_quick_page() * QUICK_PAGE_SLOTS + key)
    }

    /// What quickslot `index` (0 to 31) is used for: its item, if it holds
    /// one that is still there. A skill on it is noted for
    /// [`Inventory::take_skills`], an emote for [`Inventory::take_emotes`].
    pub fn use_quick(&mut self, index: u8) -> Option<Command> {
        let quick = self.quick.get(&index)?;
        match quick.kind {
            QuickSlotKind::Item => self.use_slot(u16::from(quick.position)),
            QuickSlotKind::Skill => {
                self.used_skills.push(quick.position);
                None
            }
            QuickSlotKind::Emote => {
                self.used_emotes.extend(Emote::from_wire(quick.position));
                None
            }
            QuickSlotKind::Other(_) => None,
        }
    }

    /// Where a cell of a slot grid points.
    fn place(&self, id: &str, cell: usize) -> Option<Place> {
        let cell = u16::try_from(cell).ok()?;
        match id {
            ids::INVENTORY_BAG if cell < PAGE_CELLS => Some(Place::Slot((
                Window::Inventory,
                self.page * PAGE_CELLS + cell,
            ))),
            ids::STOREROOM_PLACES if cell < PAGE_CELLS && self.store_pages > 0 => Some(
                Place::Slot((Window::Storeroom, self.store_page * PAGE_CELLS + cell)),
            ),
            ids::TASKBAR_QUICK => u8::try_from(cell)
                .ok()
                .filter(|cell| *cell < QUICK_PAGE_SLOTS)
                .map(|cell| Place::Quick(self.shown_quick_page() * QUICK_PAGE_SLOTS + cell)),
            worn => WORN
                .iter()
                .find(|(node, _, _)| *node == worn)
                .map(|(_, position, _)| Place::Slot((Window::Inventory, WORN_FROM + position))),
        }
    }

    fn item_at(&self, spot: Spot) -> Option<&Item> {
        self.bag.get(&spot)
    }

    /// The item in `slot` of the bag or worn there.
    fn bag_at(&self, slot: u16) -> Option<&Item> {
        self.item_at((Window::Inventory, slot))
    }

    /// [`Inventory::count_at`] of the bag.
    fn bag_count(&self, slot: u16, vnum: u32) -> u8 {
        self.count_at((Window::Inventory, slot), vnum)
    }

    /// Using the item at `slot`: UseItem, but a book that forgets asks
    /// first.
    fn use_slot(&mut self, slot: u16) -> Option<Command> {
        let vnum = self.bag_at(slot)?.vnum;
        let forgets = self
            .items
            .get(vnum)
            .is_some_and(|info| info.record.kind == FORGET_KIND);
        if forgets && slot < BAG_SLOTS {
            self.forgetting = Some((slot, vnum));
            self.asking = None;
            return None;
        }
        self.sounds.extend(item_sounds::used(&self.items, vnum));
        Some(Command::UseItem {
            window: Window::Inventory,
            slot,
        })
    }

    /// The name of the item at bag `slot`, if there is one.
    pub fn name_at(&self, slot: u16) -> Option<String> {
        self.bag_at(slot).map(|item| self.name(item.vnum))
    }

    /// A slot event: picking up, putting down, using. Returns what to ask
    /// the session for.
    pub fn on_event(&mut self, event: &UiEvent) -> Option<Command> {
        match event {
            UiEvent::SlotPressed { id, cell, button } => {
                let place = self.place(id, *cell)?;
                match button {
                    PointerButton::Main => self.press(place, id, *cell),
                    PointerButton::Secondary => {
                        if self.held.is_some() {
                            self.drop_held();
                            return None;
                        }
                        match place {
                            Place::Slot(spot @ (Window::Storeroom, _)) => self.send_over(spot),
                            Place::Slot(spot @ (_, slot))
                                if self.store_pages > 0 && slot < BAG_SLOTS =>
                            {
                                self.send_over(spot)
                            }
                            Place::Slot((_, slot)) => self.use_slot(slot),
                            Place::Quick(index) => self.use_quick(index),
                        }
                    }
                }
            }
            UiEvent::SlotReleased { id, cell } => {
                // Let go somewhere else than where it was picked up: a drag.
                let from = self.held_at.as_ref()?;
                if (from.0.as_str(), from.1) == (id.as_str(), *cell) {
                    return None;
                }
                let place = self.place(id, *cell)?;
                self.put(place)
            }
            UiEvent::Clicked(_)
            | UiEvent::Submitted { .. }
            | UiEvent::Cancelled(_)
            | UiEvent::Changed(_) => None,
        }
    }

    fn press(&mut self, place: Place, id: &str, cell: usize) -> Option<Command> {
        if self.held.is_some() {
            return self.put(place);
        }
        let held = match place {
            Place::Slot(spot) => self.item_at(spot).map(|_| Held::Item(spot, None)),
            Place::Quick(index) => self
                .quick
                .contains_key(&index)
                .then_some(Held::Quick(index)),
        };
        if held.is_some() {
            if matches!(held, Some(Held::Item(..))) {
                self.sounds.push(InterfaceSound::PickUp);
            }
            self.held = held;
            self.held_at = Some((id.to_owned(), cell));
        }
        None
    }

    /// Puts what the pointer carries at `place`.
    fn put(&mut self, place: Place) -> Option<Command> {
        let held = self.held?;
        self.drop_held();
        match (held, place) {
            // Into, out of or within the storeroom: where it is free, or onto
            // the same item. Nothing comes out of it onto the body; what is
            // worn, the server says to take off first.
            (Held::Item(from, count), Place::Slot(to))
                if [from.0, to.0].contains(&Window::Storeroom) =>
            {
                let vnum = self.item_at(from)?.vnum;
                if to.0 == Window::Storeroom && to.1 / PAGE_CELLS >= self.store_takes {
                    self.notice = Some("This page only gives back what lies there.");
                    return None;
                }
                let onto = self.covering(to).map(|slot| (to.0, slot));
                let free = match onto {
                    Some(onto) => onto != from && self.item_at(onto)?.vnum == vnum,
                    None => to.0 == Window::Storeroom || to.1 < BAG_SLOTS,
                };
                free.then(|| self.move_item(from, to, count)).flatten()
            }
            (Held::Item((_, from), count), Place::Slot((_, to)))
                if from < BAG_SLOTS && to < BAG_SLOTS =>
            {
                let vnum = self.bag_at(from)?.vnum;
                match self.covering((Window::Inventory, to)) {
                    // Onto itself: nothing.
                    Some(onto) if onto == from => None,
                    // Onto another item: the server says what that does
                    // (an upgrade scroll offers its upgrade).
                    Some(onto) if self.bag_at(onto).is_some_and(|item| item.vnum != vnum) => {
                        Some(Command::UseItemOnItem { slot: from, onto })
                    }
                    _ => self.move_in_bag(from, to, count),
                }
            }
            // Onto a worn item, one that isn't worn itself: the server says
            // to take that off first, for a scroll or a stone.
            (Held::Item((_, from), _), Place::Slot((_, to)))
                if from < BAG_SLOTS && self.bag_at(to).is_some() && !self.is_worn(from) =>
            {
                Some(Command::UseItemOnItem {
                    slot: from,
                    onto: to,
                })
            }
            (Held::Item((_, from), count), Place::Slot((_, to))) if from != to => {
                self.move_in_bag(from, to, count)
            }
            (Held::Item((Window::Inventory, from), _), Place::Quick(index)) if from < BAG_SLOTS => {
                let position = u8::try_from(from).ok()?;
                let slot = QuickSlot {
                    kind: QuickSlotKind::Item,
                    position,
                };
                Some(Command::SetQuickSlot { index, slot })
            }
            (Held::Quick(first), Place::Quick(second)) if first != second => {
                Some(Command::SwapQuickSlots { first, second })
            }
            (Held::Skill(skill), Place::Quick(index)) => {
                let slot = QuickSlot {
                    kind: QuickSlotKind::Skill,
                    position: skill,
                };
                Some(Command::SetQuickSlot { index, slot })
            }
            (Held::Emote(emote), Place::Quick(index)) => {
                let slot = QuickSlot {
                    kind: QuickSlotKind::Emote,
                    position: emote.to_wire(),
                };
                Some(Command::SetQuickSlot { index, slot })
            }
            // Put back where it was, a worn item or one of the storeroom on
            // the quickslot bar, a quickslot or our gold in the bag:
            // nothing.
            _ => None,
        }
    }

    /// Whether the item in `slot` is one that is worn; true for one the
    /// item table doesn't have, whose use the server knows.
    fn is_worn(&self, slot: u16) -> bool {
        let info = self.bag_at(slot).and_then(|item| self.items.get(item.vnum));
        info.is_none_or(|info| wear_position(info.record.kind, info.record.wear_flags).is_some())
    }

    /// `count` of the item in slot `from` of the bag or worn, all of it
    /// without one, moved to slot `to`.
    fn move_in_bag(&mut self, from: u16, to: u16, count: Option<u8>) -> Option<Command> {
        let window = Window::Inventory;
        self.move_item((window, from), (window, to), count)
    }

    /// `count` of the item at `from`, all of it without one, moved to `to`.
    fn move_item(&mut self, from: Spot, to: Spot, count: Option<u8>) -> Option<Command> {
        let (vnum, there) = self.item_at(from).map(|item| (item.vnum, item.count))?;
        self.sounds.push(item_sounds::put_down(&self.items, vnum));
        Some(Command::MoveItem {
            from,
            to,
            count: count.unwrap_or(there).min(there),
        })
    }

    /// The icon, size and count of an item for a slot.
    fn slot_item(&self, item: &Item, dimmed: bool) -> SlotItem {
        let info = self.items.get(item.vnum);
        let icon = info
            .and_then(|info| info.icon.as_deref())
            .map(|path| String::from_utf8_lossy(path).into_owned())
            .unwrap_or_default();
        SlotItem {
            icon,
            name: self.name(item.vnum),
            count: u32::from(item.count),
            height: self.height(item.vnum),
            dimmed,
            pending: false,
            cooldown: None,
        }
    }

    /// The item at `spot` as it lies there while the pointer carries
    /// `held` (a slot, and how many of its stack): dimmed when all of it is
    /// carried or it is in our trade or shop, else what is left of it.
    fn lying(&self, spot: Spot, item: &Item, held: Option<(Spot, Option<u8>)>) -> SlotItem {
        let given = self.offered.contains(&spot.1) || self.wares.contains(&spot.1);
        if spot.0 == Window::Inventory && given {
            return self.slot_item(item, true);
        }
        match held.filter(|(from, _)| *from == spot) {
            Some((_, Some(count))) if count < item.count => SlotItem {
                count: u32::from(item.count - count),
                ..self.slot_item(item, false)
            },
            Some(_) => self.slot_item(item, true),
            None => self.slot_item(item, false),
        }
    }

    /// Gold on the pointer: the icon the item table gives it.
    fn gold_item(&self, amount: u32) -> SlotItem {
        let gold = Item {
            vnum: GOLD_VNUM,
            count: 1,
            flags: 0,
            anti_flags: 0,
            sockets: [0; 3],
            bonuses: Vec::new(),
        };
        SlotItem {
            count: amount,
            ..self.slot_item(&gold, false)
        }
    }

    /// The slots whose items are in the shop of our own we set up.
    pub fn set_wares(&mut self, slots: BTreeSet<u16>) {
        self.wares = slots;
    }

    /// Writes the bag's open page, the worn items, the quickslots, gold, the
    /// carried item and the tooltip into the windows.
    pub fn update(&mut self, ui: &mut Ui, world: &World) {
        self.bag.clone_from(&world.items);
        self.quick.clone_from(&world.quickslots);
        self.gold = world.points.get(&GOLD_POINT).copied().unwrap_or(0);
        let ours = world.trade.iter().flat_map(|t| t.ours.items.values());
        self.offered = ours.map(|item| item.slot).collect();
        self.store_pages = world.storeroom.map_or(0, |room| u16::from(room.pages));
        self.store_takes = world.storeroom.map_or(0, |room| u16::from(room.takes));
        if self.store_page >= self.store_pages {
            // Closed, or smaller: it opens on its first page.
            self.store_page = 0;
        }
        // What was picked up may be gone (used up, moved by the server).
        let still_there = match self.held {
            Some(Held::Item(spot, _)) => self.item_at(spot).is_some(),
            Some(Held::Gold(amount)) => amount <= self.gold,
            Some(Held::Quick(index)) => self.quick.contains_key(&index),
            Some(Held::Skill(_) | Held::Emote(_)) | None => true,
        };
        if !still_there {
            self.drop_held();
        }
        let held_slot = match self.held {
            Some(Held::Item(spot, count)) => Some((spot, count)),
            _ => None,
        };

        for (id, window, page) in [
            (ids::INVENTORY_BAG, Window::Inventory, self.page),
            (ids::STOREROOM_PLACES, Window::Storeroom, self.store_page),
        ] {
            ui.clear_slots(id);
            for cell in 0..PAGE_CELLS {
                let spot = (window, page * PAGE_CELLS + cell);
                if let Some(item) = self.item_at(spot) {
                    let shown = self.lying(spot, item, held_slot);
                    ui.set_slot(id, usize::from(cell), Some(shown));
                }
            }
        }
        for (page, id) in (0u16..).zip(ids::STOREROOM_PAGE) {
            // One page alone needs no tab.
            ui.set_visible(id, page < self.store_pages && self.store_pages > 1);
            ui.set_latched(id, page == self.store_page);
        }
        for (id, position, _) in WORN {
            let spot = (Window::Inventory, WORN_FROM + position);
            let shown = self
                .item_at(spot)
                .map(|item| self.lying(spot, item, held_slot));
            ui.set_slot(id, 0, shown);
        }
        let first = self.shown_quick_page() * QUICK_PAGE_SLOTS;
        for cell in 0..QUICK_PAGE_SLOTS {
            let index = first + cell;
            let dimmed = self.held == Some(Held::Quick(index));
            let shown = self
                .quick_item(index)
                .map(|(item, _)| SlotItem {
                    height: 1,
                    ..self.slot_item(item, dimmed)
                })
                .or_else(|| {
                    let cooldown = self.quick_cooldown(index);
                    self.quick_skill(index).map(|shown| SlotItem {
                        cooldown,
                        ..skill_item(shown, dimmed)
                    })
                });
            ui.set_slot(ids::TASKBAR_QUICK, usize::from(cell), shown);
        }
        ui.set_look(
            ids::TASKBAR_PAGE,
            PAGE_NUMBERS[usize::from(self.shown_quick_page())],
        );
        ui.set_text(ids::INVENTORY_GOLD, &grouped(self.gold));
        ui.set_latched(ids::INVENTORY_PAGE1, self.page == 0);
        ui.set_latched(ids::INVENTORY_PAGE2, self.page == 1);

        let held = match self.held {
            Some(Held::Item(spot, count)) => self.item_at(spot).map(|item| {
                let shown = self.slot_item(item, false);
                SlotItem {
                    count: count.map_or(shown.count, |count| shown.count.min(count.into())),
                    ..shown
                }
            }),
            Some(Held::Gold(amount)) => Some(self.gold_item(amount)),
            Some(Held::Quick(index)) => self
                .quick_item(index)
                .map(|(item, _)| SlotItem {
                    height: 1,
                    ..self.slot_item(item, false)
                })
                .or_else(|| {
                    self.quick_skill(index)
                        .map(|shown| skill_item(shown, false))
                }),
            Some(Held::Skill(skill)) => self.skills.get(&skill).map(|s| skill_item(s, false)),
            Some(Held::Emote(emote)) => self.emotes.get(&emote).map(|s| skill_item(s, false)),
            None => None,
        };
        ui.set_held(held);

        // The question goes when its item does.
        let gone = match self.asking {
            Some(Asked::Item(asked)) => self.bag_count(asked.slot, asked.vnum) == 0,
            Some(Asked::Gold(amount)) => amount > self.gold,
            None => false,
        };
        if gone {
            self.asking = None;
        }
        let asking = self.asking.map(|asked| self.drop_question(asked));
        if asking.is_some() && !ui.is_visible(ids::DROP) {
            ui.put_home(ids::DROP);
            ui.raise(ids::DROP);
        }
        ui.set_visible(ids::DROP, asking.is_some());
        if let Some(question) = asking {
            ui.set_text(ids::DROP_TEXT, &question);
        }
        if let Some((slot, vnum)) = self.forgetting
            && self.bag_at(slot).is_none_or(|item| item.vnum != vnum)
        {
            self.forgetting = None;
        }
        if self.forgetting.is_some() && !ui.is_visible(ids::FORGET) {
            ui.put_home(ids::FORGET);
            ui.raise(ids::FORGET);
        }
        ui.set_visible(ids::FORGET, self.forgetting.is_some());
        let tooltip = ui
            .hovered_slot()
            .and_then(|(id, cell)| self.tooltip(id, cell))
            .unwrap_or_default();
        ui.set_tooltip(tooltip);
    }

    /// How the skill or the emote quickslot `index` stands for shows.
    fn quick_skill(&self, index: u8) -> Option<&SkillShown> {
        let quick = self.quick.get(&index)?;
        match quick.kind {
            QuickSlotKind::Skill => self.skills.get(&quick.position),
            QuickSlotKind::Emote => self.emotes.get(&Emote::from_wire(quick.position)?),
            QuickSlotKind::Item | QuickSlotKind::Other(_) => None,
        }
    }

    /// The cooldown of the skill quickslot `index` stands for, if it is
    /// cooling down.
    fn quick_cooldown(&self, index: u8) -> Option<Cooldown> {
        let quick = self.quick.get(&index)?;
        if quick.kind != QuickSlotKind::Skill {
            return None;
        }
        self.cooldowns.get(&quick.position).copied()
    }

    /// The item quickslot `index` stands for, and its slot in the bag.
    fn quick_item(&self, index: u8) -> Option<(&Item, u16)> {
        let quick = self.quick.get(&index)?;
        if quick.kind != QuickSlotKind::Item {
            return None;
        }
        let slot = u16::from(quick.position);
        self.bag_at(slot).map(|item| (item, slot))
    }

    /// An item's name: the item table's.
    fn name(&self, vnum: u32) -> String {
        item_name(Some(&self.items), vnum)
    }

    /// The drop question: `Drop Sword+0?`, `Drop 5 Red Potion (S)?`, `Drop
    /// 1,000 gold?`.
    fn drop_question(&self, asked: Asked) -> String {
        let asked = match asked {
            Asked::Item(asked) => asked,
            Asked::Gold(amount) => return format!("Drop {} gold?", grouped(amount)),
        };
        let name = self.name(asked.vnum);
        if asked.count > 1 {
            format!("Drop {} {name}?", asked.count)
        } else {
            format!("Drop {name}?")
        }
    }

    /// The lines shown over a cell: the item's name, level and values, or what an
    /// empty worn slot is for.
    fn tooltip(&self, id: &str, cell: usize) -> Option<Vec<(String, Colour)>> {
        let item = match self.place(id, cell)? {
            Place::Slot(spot) => match self.item_at(spot) {
                Some(item) => item,
                None => {
                    let (_, _, what) = WORN.iter().find(|(node, _, _)| *node == id)?;
                    return Some(vec![((*what).to_owned(), DETAIL_COLOUR)]);
                }
            },
            Place::Quick(index) => match self.quick_item(index) {
                Some((item, _)) => item,
                None => {
                    let skill = self.quick_skill(index)?;
                    return Some(vec![(skill.name.clone(), NAME_COLOUR)]);
                }
            },
        };
        Some(item_lines(&self.items, item))
    }
}

/// The lines over an item: its name, how many, from which level it is used,
/// what it adds, the bonuses of this copy, its sockets, and what a fishing
/// pole has gathered.
pub(crate) fn item_lines(items: &Items, item: &Item) -> Vec<(String, Colour)> {
    let mut lines = Vec::new();
    let info = items.get(item.vnum);
    lines.push((item_name(Some(items), item.vnum), NAME_COLOUR));
    if item.count > 1 {
        lines.push((format!("{} pieces", item.count), DETAIL_COLOUR));
    }
    if let Some(level) = info.and_then(|info| {
        info.record
            .limits
            .iter()
            .find(|limit| limit.kind == LEVEL_LIMIT && limit.value > 0)
    }) {
        lines.push((format!("From level {}", level.value), DETAIL_COLOUR));
    }
    lines.extend(value_lines(items, item.vnum));
    lines.extend(rolled_lines(item));
    lines.extend(socket_lines(items, item.vnum, item.sockets));
    // A fishing pole: its points, the bait on it, and when it is full,
    // who betters it.
    if let Some(info) = info.filter(|info| info.record.kind == ROD) {
        let most = info
            .record
            .values
            .get(2)
            .map_or(0, |v| u32::try_from(*v).unwrap_or(0));
        let points = item.sockets[0];
        lines.push((format!("Points: {points} / {most}"), DETAIL_COLOUR));
        let bait = item.sockets[2];
        lines.push((
            if bait == 0 {
                "No bait on the hook".to_owned()
            } else {
                format!("Bait: {}", item_name(Some(items), bait))
            },
            DETAIL_COLOUR,
        ));
        if most > 0 && points >= most {
            lines.push(("Full: the Fisherman can better it.".to_owned(), NAME_COLOUR));
        }
    }
    lines
}

/// A skill's icon for a slot.
fn skill_item(shown: &SkillShown, dimmed: bool) -> SlotItem {
    SlotItem {
        icon: shown.icon.clone(),
        name: shown.name.clone(),
        count: 0,
        height: 1,
        dimmed,
        pending: false,
        cooldown: None,
    }
}

/// A number with commas between thousands: `2,000,000`.
pub(crate) fn grouped(value: u32) -> String {
    let digits = value.to_string();
    let mut out = String::new();
    for (at, digit) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interface::{GAME, INVENTORY, SKIN, STOREROOM};
    use m2_formats::script::item_list::ItemLine;
    use m2_formats::{ItemRecord, RawStr, proto::TypeValue};
    use m2_ui::{Fonts, Layout, Skins};

    fn ui() -> Ui {
        let mut ui = Ui::new(Skins::parse(SKIN).unwrap(), Fonts::empty());
        for layout in [GAME, INVENTORY, STOREROOM] {
            ui.add(&Layout::parse(layout).unwrap()).unwrap();
        }
        ui.layout(1280.0, 800.0);
        ui
    }

    fn inventory() -> Inventory {
        let sword = ItemRecord {
            vnum: 10,
            locale_name: RawStr::from_field("Sword+0 é".as_bytes()),
            size: 2,
            kind: 1,
            wear_flags: 16,
            limits: [TypeValue { kind: 1, value: 5 }, TypeValue::default()],
            values: [0, 0, 0, 13, 15, 0],
            ..ItemRecord::default()
        };
        let potion = ItemRecord {
            vnum: 27001,
            locale_name: RawStr::from("Red Potion (S)"),
            size: 1,
            ..ItemRecord::default()
        };
        let line = |vnum, icon: &str| ItemLine {
            vnum,
            kind: RawStr::from("ETC"),
            icon: RawStr::from(icon),
            model: None,
        };
        // Kind 22: a book that makes the character forget its skills.
        let book = ItemRecord {
            vnum: 70,
            locale_name: RawStr::from("Blank Book"),
            kind: FORGET_KIND,
            size: 1,
            ..ItemRecord::default()
        };
        let items = Items::new(
            vec![sword, potion, book],
            &[
                line(10, "icon/item/00010.tga"),
                line(27001, "icon/item/27001.tga"),
                line(70, "icon/item/00070.tga"),
            ],
        );
        let mut inventory = Inventory::new();
        inventory.set_items(items);
        inventory
    }

    fn item(vnum: u32, count: u8) -> Item {
        Item {
            vnum,
            count,
            flags: 0,
            anti_flags: 0,
            sockets: [0; 3],
            bonuses: Vec::new(),
        }
    }

    fn world() -> World {
        let mut world = World::default();
        world.items.insert((Window::Inventory, 0), item(10, 1));
        world.items.insert((Window::Inventory, 7), item(27001, 5));
        world.items.insert((Window::Inventory, 50), item(27001, 1));
        world.items.insert((Window::Inventory, 94), item(10, 1));
        world.quickslots.insert(
            2,
            QuickSlot {
                kind: QuickSlotKind::Item,
                position: 7,
            },
        );
        world.points.insert(GOLD_POINT, 1_234_567);
        world
    }

    fn press(id: &str, cell: usize, button: PointerButton) -> UiEvent {
        UiEvent::SlotPressed {
            id: id.to_owned(),
            cell,
            button,
        }
    }

    fn release(id: &str, cell: usize) -> UiEvent {
        UiEvent::SlotReleased {
            id: id.to_owned(),
            cell,
        }
    }

    #[test]
    fn the_windows_show_the_bag_page_the_worn_items_and_the_quickslots() {
        let (mut ui, mut inventory) = (ui(), inventory());
        inventory.update(&mut ui, &world());
        let bag = |ui: &Ui, cell| ui.slot(ids::INVENTORY_BAG, cell).cloned();
        assert_eq!(
            bag(&ui, 0),
            Some(SlotItem {
                icon: "icon/item/00010.tga".to_owned(),
                name: "Sword+0 é".to_owned(),
                count: 1,
                height: 2,
                dimmed: false,
                pending: false,
                cooldown: None,
            })
        );
        assert_eq!(bag(&ui, 7).map(|i| i.count), Some(5));
        assert!(ui.slot(ids::WORN_WEAPON, 0).is_some(), "slot 94: weapon");
        assert_eq!(
            ui.slot(ids::TASKBAR_QUICK, 2).map(|i| i.icon.as_str()),
            Some("icon/item/27001.tga")
        );
        assert_eq!(ui.text(ids::INVENTORY_GOLD), Some("1,234,567"));
        // The second page holds slot 50.
        assert!(inventory.clicked(&mut ui, ids::INVENTORY_PAGE2));
        inventory.update(&mut ui, &world());
        assert_eq!(bag(&ui, 0), None);
        assert_eq!(bag(&ui, 5).map(|i| i.count), Some(1));
    }

    /// A storeroom of so many pages, so many of which take items.
    fn open_with(pages: u8, takes: u8) -> m2_core::Storeroom {
        let vid = 9;
        m2_core::Storeroom { vid, pages, takes }
    }

    #[test]
    fn a_page_that_takes_nothing_only_gives_back() {
        let (mut ui, mut inventory) = (ui(), inventory());
        let mut world = at_the_keeper();
        world.storeroom = Some(open_with(2, 1));
        inventory.update(&mut ui, &world);
        inventory.clicked(&mut ui, ids::STOREROOM_PAGE[1]);
        inventory.update(&mut ui, &world);
        let (bag, room) = (ids::INVENTORY_BAG, ids::STOREROOM_PLACES);
        let main = PointerButton::Main;
        // Put there, it goes back, and a line says why: from the bag, and
        // within the page.
        for (from, cell) in [(bag, 7), (room, 0)] {
            inventory.on_event(&press(from, cell, main));
            assert_eq!(inventory.on_event(&release(room, 3)), None);
            assert!(!inventory.holding());
            assert_eq!(
                inventory.take_notice(),
                Some("This page only gives back what lies there.")
            );
        }
        // A right click finds a place on the page that takes items; what
        // lies here comes out.
        let right = |id, cell| press(id, cell, PointerButton::Secondary);
        let to = |command| match command {
            Some(Command::MoveItem { to, .. }) => to,
            other => panic!("{other:?}"),
        };
        let sent = inventory.on_event(&right(bag, 7));
        assert_eq!(to(sent), (Window::Storeroom, 1));
        let sent = inventory.on_event(&right(room, 0));
        assert_eq!(to(sent), (Window::Inventory, 1));
    }

    #[test]
    fn a_right_click_sends_a_stack_onto_one_that_takes_it_all() {
        let (mut ui, mut inventory) = (ui(), inventory());
        // An item that stacks: its flag says so.
        let arrows = ItemRecord {
            vnum: 8_000,
            size: 1,
            flags: m2_content::STACKABLE,
            ..ItemRecord::default()
        };
        inventory.set_items(Items::new(vec![arrows], &[]));
        let stored = |slot| (Window::Storeroom, slot);
        let sent_to = |inventory: &mut Inventory, ui: &mut Ui, count, there: Item| {
            let mut world = World {
                storeroom: Some(open_with(2, 2)),
                ..World::default()
            };
            let from = (Window::Inventory, 3);
            world.items.insert(from, item(8_000, count));
            world.items.insert(stored(60), there);
            inventory.update(ui, &world);
            let right = press(ids::INVENTORY_BAG, 3, PointerButton::Secondary);
            match inventory.on_event(&right) {
                Some(Command::MoveItem { to, .. }) => to,
                other => panic!("{other:?}"),
            }
        };
        let mut to = |count, there| sent_to(&mut inventory, &mut ui, count, there);
        assert_eq!(to(40, item(8_000, 160)), stored(60));
        // One too many, or with something else in its sockets: a place of
        // its own.
        assert_eq!(to(41, item(8_000, 160)), stored(0));
        let other = Item {
            sockets: [1, 0, 0],
            ..item(8_000, 1)
        };
        assert_eq!(to(40, other), stored(0));
    }

    /// [`world`] with our storeroom of two pages open: a sword in its slot
    /// 0, potions in 7 and, on the second page, 45.
    fn at_the_keeper() -> World {
        let mut world = world();
        world.storeroom = Some(open_with(2, 2));
        for (slot, vnum, count) in [(0, 10, 1), (7, 27_001, 9), (45, 27_001, 3)] {
            let spot = (Window::Storeroom, slot);
            world.items.insert(spot, item(vnum, count));
        }
        world
    }

    #[test]
    fn the_storeroom_shows_its_pages() {
        let (mut ui, mut inventory) = (ui(), inventory());
        let there = |ui: &Ui, cell| ui.slot(ids::STOREROOM_PLACES, cell).map(|i| i.count);
        let tabs = |ui: &Ui| ids::STOREROOM_PAGE.map(|id| ui.is_visible(id));
        inventory.update(&mut ui, &world());
        assert_eq!(there(&ui, 7), None);
        // Shut, a press there is nothing.
        let main = PointerButton::Main;
        assert_eq!(
            inventory.on_event(&press(ids::STOREROOM_PLACES, 7, main)),
            None
        );
        assert!(!inventory.holding());
        let world = at_the_keeper();
        ui.set_visible(ids::STOREROOM, true);
        inventory.update(&mut ui, &world);
        assert_eq!((there(&ui, 7), there(&ui, 0)), (Some(9), Some(1)));
        assert_eq!(tabs(&ui), [true, true, false]);
        // The bag's slot 7 is another one.
        assert_eq!(ui.slot(ids::INVENTORY_BAG, 7).map(|i| i.count), Some(5));
        assert!(inventory.clicked(&mut ui, ids::STOREROOM_PAGE[1]));
        inventory.update(&mut ui, &world);
        assert_eq!((there(&ui, 7), there(&ui, 0)), (None, Some(3)));
        // Closed and opened again, it shows its first page; one page alone
        // has no tab.
        inventory.update(&mut ui, &self::world());
        let mut one = world;
        one.storeroom = Some(open_with(1, 1));
        inventory.update(&mut ui, &one);
        assert_eq!(there(&ui, 7), Some(9));
        assert_eq!(tabs(&ui), [false; 3]);
    }

    #[test]
    fn items_go_into_the_storeroom_and_out_of_it() {
        let (mut ui, mut inventory) = (ui(), inventory());
        let world = at_the_keeper();
        inventory.update(&mut ui, &world);
        let main = PointerButton::Main;
        let mut drag = |ui: &mut Ui, from: (&str, usize), to: (&str, usize)| {
            assert_eq!(inventory.on_event(&press(from.0, from.1, main)), None);
            inventory.update(ui, &world);
            assert!(ui.held().is_some());
            assert!(ui.slot(from.0, from.1).unwrap().dimmed);
            let put = inventory.on_event(&release(to.0, to.1));
            inventory.update(ui, &world);
            assert!(ui.held().is_none() || put.is_none());
            // What was let go where it was picked up is still carried.
            let _ = inventory.put_back();
            put
        };
        let (bag, room) = (ids::INVENTORY_BAG, ids::STOREROOM_PLACES);
        let moved = |from, to, count| Some(Command::MoveItem { from, to, count });
        let of = |slot| (Window::Inventory, slot);
        let stored = |slot| (Window::Storeroom, slot);
        assert_eq!(
            drag(&mut ui, (bag, 7), (room, 12)),
            moved(of(7), stored(12), 5)
        );
        // Onto the same item, and within the storeroom.
        assert_eq!(
            drag(&mut ui, (bag, 7), (room, 7)),
            moved(of(7), stored(7), 5)
        );
        assert_eq!(
            drag(&mut ui, (room, 0), (room, 1)),
            moved(stored(0), stored(1), 1)
        );
        assert_eq!(
            drag(&mut ui, (room, 7), (bag, 12)),
            moved(stored(7), of(12), 9)
        );
        // Not onto another item, a place one covers, or the quickslots, nor
        // straight onto the body.
        for to in [
            (room, 0),
            (room, 5),
            (ids::TASKBAR_QUICK, 0),
            (ids::WORN_BODY, 0),
        ] {
            assert_eq!(drag(&mut ui, (room, 7), to), None, "{to:?}");
        }
        assert_eq!(drag(&mut ui, (bag, 7), (room, 5)), None);
        assert_eq!(drag(&mut ui, (room, 7), (bag, 5)), None);
        // What is worn: the server says to take it off.
        assert_eq!(
            drag(&mut ui, (ids::WORN_WEAPON, 0), (room, 12)),
            moved(of(94), stored(12), 1)
        );
        // Let go over the world, it goes back: nothing is dropped, and no
        // player is asked to trade for it.
        inventory.on_event(&press(room, 7, main));
        assert!(!inventory.holds_a_gift() && inventory.held_bag_item().is_none());
        assert_eq!(inventory.world_press(), None);
        assert!(!inventory.busy());
        // The bag's window closed, it stays on the pointer; the storeroom
        // closed, it doesn't.
        inventory.toggle(&mut ui);
        inventory.on_event(&press(room, 7, main));
        inventory.toggle(&mut ui);
        assert!(inventory.holding());
        inventory.update(&mut ui, &self::world());
        assert!(!inventory.holding());
    }

    #[test]
    fn a_right_click_sends_an_item_over() {
        let (mut ui, mut inventory) = (ui(), inventory());
        let mut world = at_the_keeper();
        inventory.update(&mut ui, &world);
        let right = |id, cell| press(id, cell, PointerButton::Secondary);
        let (bag, room) = (ids::INVENTORY_BAG, ids::STOREROOM_PLACES);
        let moved = |from, to, count| Some(Command::MoveItem { from, to, count });
        let of = |slot| (Window::Inventory, slot);
        let stored = |slot| (Window::Storeroom, slot);
        // This item table has no stacks: the first free place, counting what
        // tall ones cover, on the page that shows.
        assert_eq!(
            inventory.on_event(&right(bag, 7)),
            moved(of(7), stored(1), 5)
        );
        assert_eq!(
            inventory.on_event(&right(room, 7)),
            moved(stored(7), of(1), 9)
        );
        inventory.clicked(&mut ui, ids::STOREROOM_PAGE[1]);
        inventory.clicked(&mut ui, ids::INVENTORY_PAGE2);
        inventory.update(&mut ui, &world);
        assert_eq!(
            inventory.on_event(&right(bag, 5)),
            moved(of(50), stored(46), 1)
        );
        assert_eq!(
            inventory.on_event(&right(room, 0)),
            moved(stored(45), of(45), 3)
        );
        // A worn item comes off as ever, and a quickslot is used.
        let used = |slot| {
            let window = Window::Inventory;
            Some(Command::UseItem { window, slot })
        };
        assert_eq!(inventory.on_event(&right(ids::WORN_WEAPON, 0)), used(94));
        assert_eq!(inventory.on_event(&right(ids::TASKBAR_QUICK, 2)), used(7));
        assert_eq!(inventory.take_notice(), None);
        // The page that shows is full: the next one.
        for slot in 46..90 {
            world.items.insert(stored(slot), item(70, 1));
        }
        inventory.update(&mut ui, &world);
        assert_eq!(
            inventory.on_event(&right(bag, 5)),
            moved(of(50), stored(1), 1)
        );
        // No room for a sword's two places anywhere, though single ones are
        // free, and one at the foot of a page over one at the top of the
        // next: it stays, and a line says so.
        for slot in (0..45).filter(|slot| slot % 10 >= 5) {
            world.items.insert(stored(slot), item(70, 1));
        }
        world.items.remove(&stored(45));
        inventory.clicked(&mut ui, ids::INVENTORY_PAGE1);
        inventory.update(&mut ui, &world);
        assert_eq!(inventory.on_event(&right(bag, 0)), None);
        assert_eq!(
            inventory.take_notice(),
            Some("There is no room in your storeroom.")
        );
        assert_eq!(inventory.take_notice(), None);
        // Shut, a right click uses the item again.
        inventory.update(&mut ui, &self::world());
        assert_eq!(inventory.on_event(&right(bag, 7)), used(7));
    }

    #[test]
    fn items_are_picked_up_and_put_down_by_click_or_drag() {
        let (mut ui, mut inventory) = (ui(), inventory());
        inventory.update(&mut ui, &world());
        // Click, click: a move in the bag, with the whole stack.
        let main = PointerButton::Main;
        assert_eq!(
            inventory.on_event(&press(ids::INVENTORY_BAG, 7, main)),
            None
        );
        assert_eq!(inventory.on_event(&release(ids::INVENTORY_BAG, 7)), None);
        inventory.update(&mut ui, &world());
        assert!(ui.held().is_some());
        assert!(ui.slot(ids::INVENTORY_BAG, 7).unwrap().dimmed);
        assert_eq!(
            inventory.on_event(&press(ids::INVENTORY_BAG, 12, main)),
            Some(Command::MoveItem {
                from: (Window::Inventory, 7),
                to: (Window::Inventory, 12),
                count: 5
            })
        );
        inventory.update(&mut ui, &world());
        assert!(ui.held().is_none());
        // Drag the sword onto the body: wearing it is a move to slot 90.
        assert_eq!(
            inventory.on_event(&press(ids::INVENTORY_BAG, 0, main)),
            None
        );
        assert_eq!(
            inventory.on_event(&release(ids::WORN_BODY, 0)),
            Some(Command::MoveItem {
                from: (Window::Inventory, 0),
                to: (Window::Inventory, 90),
                count: 1
            })
        );
        // A bag item onto the quickslot bar.
        inventory.on_event(&press(ids::INVENTORY_BAG, 7, main));
        assert_eq!(
            inventory.on_event(&press(ids::TASKBAR_QUICK, 5, main)),
            Some(Command::SetQuickSlot {
                index: 5,
                slot: QuickSlot {
                    kind: QuickSlotKind::Item,
                    position: 7
                }
            })
        );
        // A worn item cannot go there; putting back does nothing.
        inventory.on_event(&press(ids::WORN_WEAPON, 0, main));
        assert_eq!(
            inventory.on_event(&press(ids::TASKBAR_QUICK, 0, main)),
            None
        );
        inventory.on_event(&press(ids::INVENTORY_BAG, 7, main));
        assert_eq!(
            inventory.on_event(&press(ids::INVENTORY_BAG, 7, main)),
            None
        );
        // Empty slots give nothing to pick up.
        assert_eq!(
            inventory.on_event(&press(ids::INVENTORY_BAG, 30, main)),
            None
        );
        assert!(!inventory.holding());
        assert_eq!(inventory.world_press(), None, "nothing carried");
    }

    #[test]
    fn quickslots_swap_empty_and_use() {
        let (mut ui, mut inventory) = (ui(), inventory());
        inventory.update(&mut ui, &world());
        let main = PointerButton::Main;
        assert_eq!(
            inventory.use_quick(2),
            Some(Command::UseItem {
                window: Window::Inventory,
                slot: 7
            })
        );
        assert_eq!(inventory.use_quick(3), None);
        inventory.on_event(&press(ids::TASKBAR_QUICK, 2, main));
        assert_eq!(
            inventory.on_event(&release(ids::TASKBAR_QUICK, 6)),
            Some(Command::SwapQuickSlots {
                first: 2,
                second: 6
            })
        );
        inventory.on_event(&press(ids::TASKBAR_QUICK, 2, main));
        assert!(inventory.holding());
        assert_eq!(
            inventory.world_press(),
            Some(Command::ClearQuickSlot { index: 2 })
        );
        // Right click uses: in the bag, on the body (taking it off), on the
        // bar.
        let secondary = PointerButton::Secondary;
        assert_eq!(
            inventory.on_event(&press(ids::INVENTORY_BAG, 7, secondary)),
            Some(Command::UseItem {
                window: Window::Inventory,
                slot: 7
            })
        );
        assert_eq!(
            inventory.on_event(&press(ids::WORN_WEAPON, 0, secondary)),
            Some(Command::UseItem {
                window: Window::Inventory,
                slot: 94
            })
        );
        assert_eq!(
            inventory.on_event(&press(ids::TASKBAR_QUICK, 2, secondary)),
            Some(Command::UseItem {
                window: Window::Inventory,
                slot: 7
            })
        );
        // A quickslot whose item moved away does nothing.
        let mut moved = world();
        moved.items.remove(&(Window::Inventory, 7));
        inventory.update(&mut ui, &moved);
        assert_eq!(inventory.use_quick(2), None);
        assert_eq!(ui.slot(ids::TASKBAR_QUICK, 2), None);
    }

    #[test]
    fn a_bag_item_let_go_over_the_world_is_dropped_after_asking() {
        let (mut ui, mut inventory) = (ui(), inventory());
        inventory.update(&mut ui, &world());
        let main = PointerButton::Main;
        // The potions: the question names the stack; Drop sends all five.
        inventory.on_event(&press(ids::INVENTORY_BAG, 7, main));
        assert_eq!(inventory.world_press(), None);
        assert!(!inventory.holding(), "put back while asking");
        inventory.update(&mut ui, &world());
        assert!(ui.is_visible(ids::DROP));
        assert_eq!(ui.text(ids::DROP_TEXT), Some("Drop 5 Red Potion (S)?"));
        assert_eq!(
            inventory.answer_drop(true),
            Some(Command::Drop { slot: 7, count: 5 })
        );
        inventory.update(&mut ui, &world());
        assert!(!ui.is_visible(ids::DROP));
        // Cancel, Escape: nothing goes.
        inventory.on_event(&press(ids::INVENTORY_BAG, 0, main));
        inventory.world_press();
        inventory.update(&mut ui, &world());
        assert_eq!(ui.text(ids::DROP_TEXT), Some("Drop Sword+0 é?"));
        assert_eq!(inventory.answer_drop(false), None);
        inventory.on_event(&press(ids::INVENTORY_BAG, 0, main));
        inventory.world_press();
        assert!(inventory.cancel(&mut ui));
        assert!(!ui.is_visible(ids::DROP));
        assert_eq!(inventory.answer_drop(true), None);
        // The item went meanwhile (used, moved): the question goes too.
        inventory.on_event(&press(ids::INVENTORY_BAG, 7, main));
        inventory.world_press();
        let mut moved = world();
        moved.items.remove(&(Window::Inventory, 7));
        inventory.update(&mut ui, &moved);
        assert!(!ui.is_visible(ids::DROP));
        assert_eq!(inventory.answer_drop(true), None);
        // A worn item is put back, not dropped.
        inventory.update(&mut ui, &world());
        inventory.on_event(&press(ids::WORN_WEAPON, 0, main));
        assert_eq!(inventory.world_press(), None);
        inventory.update(&mut ui, &world());
        assert!(!ui.is_visible(ids::DROP));
    }

    #[test]
    fn an_item_put_onto_another_asks_the_server() {
        let (mut ui, mut inventory) = (ui(), inventory());
        inventory.update(&mut ui, &world());
        let main = PointerButton::Main;
        // The potions onto the sword's lower half: onto the sword.
        inventory.on_event(&press(ids::INVENTORY_BAG, 7, main));
        assert_eq!(
            inventory.on_event(&press(ids::INVENTORY_BAG, 5, main)),
            Some(Command::UseItemOnItem { slot: 7, onto: 0 })
        );
        // Onto nothing they move.
        inventory.on_event(&press(ids::INVENTORY_BAG, 7, main));
        assert!(matches!(
            inventory.on_event(&press(ids::INVENTORY_BAG, 12, main)),
            Some(Command::MoveItem { .. })
        ));
        // The sword onto its own lower half: nothing.
        inventory.on_event(&press(ids::INVENTORY_BAG, 0, main));
        assert_eq!(
            inventory.on_event(&press(ids::INVENTORY_BAG, 5, main)),
            None
        );
        // What the pointer carries for an NPC: only an item of the bag.
        inventory.on_event(&press(ids::INVENTORY_BAG, 7, main));
        assert_eq!(inventory.held_bag_item(), Some(7));
        assert_eq!(inventory.put_back(), Some((7, 5)));
        inventory.on_event(&press(ids::WORN_WEAPON, 0, main));
        assert_eq!(inventory.held_bag_item(), None);
    }

    #[test]
    fn part_of_a_stack_goes_where_it_is_put() {
        let (mut ui, mut inventory) = (ui(), inventory());
        inventory.update(&mut ui, &world());
        let main = PointerButton::Main;
        let moved = |from, to, count| {
            Some(Command::MoveItem {
                from: (Window::Inventory, from),
                to: (Window::Inventory, to),
                count,
            })
        };
        assert_eq!(
            inventory.stack_at(ids::INVENTORY_BAG, 7),
            Some(((Window::Inventory, 7), 27_001, 5))
        );
        assert_eq!(inventory.stack_at(ids::INVENTORY_BAG, 8), None);
        // Two of the five, onto a free place; back onto their stack nothing.
        inventory.hold_some((Window::Inventory, 7), 2);
        assert_eq!(
            inventory.on_event(&press(ids::INVENTORY_BAG, 12, main)),
            moved(7, 12, 2)
        );
        inventory.hold_some((Window::Inventory, 7), 2);
        assert_eq!(
            inventory.on_event(&press(ids::INVENTORY_BAG, 7, main)),
            None
        );
        assert!(!inventory.holding());
        // As many as there are, or more, is the stack.
        inventory.hold_some((Window::Inventory, 7), 5);
        inventory.update(&mut ui, &world());
        assert_eq!(ui.slot(ids::INVENTORY_BAG, 7).map(|s| s.dimmed), Some(true));
        assert_eq!(
            inventory.on_event(&press(ids::INVENTORY_BAG, 12, main)),
            moved(7, 12, 5)
        );
        // Of a stack used up to less than was taken, what is left.
        inventory.hold_some((Window::Inventory, 7), 4);
        let mut used = world();
        used.items.insert((Window::Inventory, 7), item(27_001, 3));
        inventory.update(&mut ui, &used);
        assert_eq!(ui.held().map(|held| held.count), Some(3));
        let there = ui.slot(ids::INVENTORY_BAG, 7).unwrap();
        assert_eq!((there.count, there.dimmed), (3, true), "all of it is held");
        assert_eq!(
            inventory.on_event(&press(ids::INVENTORY_BAG, 12, main)),
            moved(7, 12, 3)
        );
        // On a shop or an NPC: the slot, and how many.
        inventory.hold_some((Window::Inventory, 7), 2);
        assert_eq!(inventory.held_bag_item(), Some(7));
        assert_eq!(inventory.put_back(), Some((7, 2)));
        // Nothing there: nothing is taken.
        inventory.hold_some((Window::Inventory, 33), 2);
        assert!(!inventory.holding());
    }

    #[test]
    fn items_and_gold_are_heard() {
        use InterfaceSound as Sound;
        let (mut ui, mut inventory) = (ui(), inventory());
        inventory.update(&mut ui, &world());
        let main = PointerButton::Main;
        // The sword picked up and put on; a potion used is heard when it
        // works, the sword taken off at once.
        inventory.on_event(&press(ids::INVENTORY_BAG, 0, main));
        assert_eq!(inventory.take_sounds(), [Sound::PickUp]);
        inventory.on_event(&press(ids::WORN_WEAPON, 0, main));
        assert_eq!(inventory.take_sounds(), [Sound::Weapon]);
        inventory.on_event(&press(ids::INVENTORY_BAG, 0, PointerButton::Secondary));
        assert_eq!(inventory.take_sounds(), [Sound::Weapon]);
        // Put back where it was, and off its quickslot: silent.
        inventory.on_event(&press(ids::INVENTORY_BAG, 7, main));
        inventory.on_event(&press(ids::INVENTORY_BAG, 7, main));
        assert_eq!(inventory.take_sounds(), [Sound::PickUp]);
        assert!(inventory.take_sounds().is_empty());
    }

    #[test]
    fn a_stone_put_onto_an_item_asks_the_server() {
        let (mut ui, mut inventory) = (ui(), inventory());
        let mut world = world();
        // Not worn itself: a stone, by its kind.
        world.items.insert((Window::Inventory, 12), item(27001, 1));
        inventory.update(&mut ui, &world);
        let main = PointerButton::Main;
        for (id, onto) in [(ids::INVENTORY_BAG, 0), (ids::WORN_WEAPON, 94)] {
            inventory.on_event(&press(ids::INVENTORY_BAG, 12, main));
            assert_eq!(
                inventory.on_event(&press(id, 0, main)),
                Some(Command::UseItemOnItem { slot: 12, onto })
            );
        }
        // An item that is worn takes the worn one's place, as ever.
        inventory.on_event(&press(ids::INVENTORY_BAG, 0, main));
        assert_eq!(
            inventory.on_event(&press(ids::WORN_WEAPON, 0, main)),
            Some(Command::MoveItem {
                from: (Window::Inventory, 0),
                to: (Window::Inventory, 94),
                count: 1,
            })
        );
        assert!(!inventory.holding());
    }

    #[test]
    fn a_book_that_forgets_asks_before_it_is_used() {
        let (mut ui, mut inventory) = (ui(), inventory());
        let mut world = world();
        world.items.insert((Window::Inventory, 12), item(70, 1));
        world.quickslots.insert(
            3,
            QuickSlot {
                kind: QuickSlotKind::Item,
                position: 12,
            },
        );
        inventory.update(&mut ui, &world);
        let secondary = PointerButton::Secondary;
        let used = |slot| {
            Some(Command::UseItem {
                window: Window::Inventory,
                slot,
            })
        };
        // A right click asks; Forget uses it.
        assert_eq!(
            inventory.on_event(&press(ids::INVENTORY_BAG, 12, secondary)),
            None
        );
        inventory.update(&mut ui, &world);
        assert!(ui.is_visible(ids::FORGET) && inventory.busy());
        assert_eq!(inventory.answer_forget(true), used(12));
        inventory.update(&mut ui, &world);
        assert!(!ui.is_visible(ids::FORGET));
        // From its quickslot too; Cancel and Escape use nothing.
        assert_eq!(inventory.use_quick(3), None);
        assert_eq!(inventory.answer_forget(false), None);
        assert_eq!(inventory.use_quick(3), None);
        inventory.update(&mut ui, &world);
        assert!(inventory.cancel(&mut ui));
        assert!(!ui.is_visible(ids::FORGET));
        assert_eq!(inventory.answer_forget(true), None);
        // The book gone meanwhile: the question goes too.
        inventory.on_event(&press(ids::INVENTORY_BAG, 12, secondary));
        world.items.remove(&(Window::Inventory, 12));
        inventory.update(&mut ui, &world);
        assert!(!ui.is_visible(ids::FORGET));
        assert_eq!(inventory.answer_forget(true), None);
        // Other items are used at once.
        assert_eq!(
            inventory.on_event(&press(ids::INVENTORY_BAG, 7, secondary)),
            used(7)
        );
    }

    #[test]
    fn escape_puts_back_then_closes() {
        let (mut ui, mut inventory) = (ui(), inventory());
        inventory.update(&mut ui, &world());
        assert!(!inventory.cancel(&mut ui), "nothing to do");
        inventory.toggle(&mut ui);
        assert!(ui.is_visible(ids::INVENTORY));
        inventory.on_event(&press(ids::INVENTORY_BAG, 0, PointerButton::Main));
        assert!(inventory.cancel(&mut ui));
        assert!(ui.is_visible(ids::INVENTORY), "first the carried item");
        assert!(inventory.cancel(&mut ui));
        assert!(!ui.is_visible(ids::INVENTORY));
        assert!(inventory.clicked(&mut ui, ids::TASKBAR_INVENTORY));
        assert!(ui.is_visible(ids::INVENTORY));
    }

    /// The bar's four pages, as the original's: the buttons go round, Shift
    /// and 1 to 4 choose a page, Alt shows the next; the keys, the slots
    /// and what is put on them are the page's shown.
    #[test]
    fn the_quickslot_bar_has_four_pages() {
        let (mut ui, mut inventory) = (ui(), inventory());
        let mut world = world();
        world.quickslots.insert(
            10,
            QuickSlot {
                kind: QuickSlotKind::Item,
                position: 0,
            },
        );
        world.quickslots.insert(
            31,
            QuickSlot {
                kind: QuickSlotKind::Item,
                position: 50,
            },
        );
        inventory.update(&mut ui, &world);
        let shown = |ui: &Ui, cell| ui.slot(ids::TASKBAR_QUICK, cell).map(|s| s.count);
        // Page 1: quickslot 2 holds the 5 potions, its number shows 1.
        assert_eq!(shown(&ui, 2), Some(5));
        assert_eq!(ui.look(ids::TASKBAR_PAGE), Some("key_1"));
        // The page after: quickslot 10 (key 3, the sword) shows; key 3 uses it.
        assert!(inventory.clicked(&mut ui, ids::TASKBAR_PAGE_DOWN));
        inventory.update(&mut ui, &world);
        assert_eq!(ui.look(ids::TASKBAR_PAGE), Some("key_2"));
        assert_eq!(shown(&ui, 2), Some(1));
        assert_eq!(
            inventory.use_key(2),
            Some(Command::UseItem {
                window: Window::Inventory,
                slot: 0
            })
        );
        // A potion put on its F2 goes to quickslot 13.
        let main = PointerButton::Main;
        inventory.on_event(&press(ids::INVENTORY_BAG, 7, main));
        assert_eq!(
            inventory.on_event(&press(ids::TASKBAR_QUICK, 5, main)),
            Some(Command::SetQuickSlot {
                index: 13,
                slot: QuickSlot {
                    kind: QuickSlotKind::Item,
                    position: 7
                }
            })
        );
        // Before the first page is the last: quickslot 31 is its F4.
        assert!(inventory.clicked(&mut ui, ids::TASKBAR_PAGE_UP));
        assert!(inventory.clicked(&mut ui, ids::TASKBAR_PAGE_UP));
        inventory.update(&mut ui, &world);
        assert_eq!(ui.look(ids::TASKBAR_PAGE), Some("key_4"));
        assert_eq!(shown(&ui, 7), Some(1));
        assert_eq!(shown(&ui, 2), None);
        assert_eq!(
            inventory.use_key(7),
            Some(Command::UseItem {
                window: Window::Inventory,
                slot: 50
            })
        );
        // ... and after the last, the first.
        assert!(inventory.clicked(&mut ui, ids::TASKBAR_PAGE_DOWN));
        assert_eq!(inventory.shown_quick_page(), 0);
        // Shift and 3: the third page; Alt held shows the fourth.
        inventory.set_quick_page(2);
        inventory.set_alt(true);
        inventory.update(&mut ui, &world);
        assert_eq!(ui.look(ids::TASKBAR_PAGE), Some("key_4"));
        assert_eq!(shown(&ui, 7), Some(1));
        inventory.set_alt(false);
        inventory.update(&mut ui, &world);
        assert_eq!(ui.look(ids::TASKBAR_PAGE), Some("key_3"));
        assert_eq!(shown(&ui, 7), None);
        // No fifth page, no ninth key.
        inventory.set_quick_page(4);
        assert_eq!(inventory.shown_quick_page(), 2);
        assert_eq!(inventory.use_key(8), None);
        // Leaving the game: the first page again.
        inventory.reset(&mut ui);
        assert_eq!(inventory.shown_quick_page(), 0);
    }

    #[test]
    fn tooltips_name_the_item() {
        let inventory = {
            let (mut ui, mut inventory) = (ui(), inventory());
            inventory.update(&mut ui, &world());
            inventory
        };
        let names = |id, cell| -> Vec<String> {
            inventory
                .tooltip(id, cell)
                .unwrap_or_default()
                .into_iter()
                .map(|(text, _)| text)
                .collect()
        };
        assert_eq!(
            names(ids::INVENTORY_BAG, 0),
            ["Sword+0 é", "From level 5", "Attack 13\u{2013}15"]
        );
        assert_eq!(names(ids::INVENTORY_BAG, 7), ["Red Potion (S)", "5 pieces"]);
        assert_eq!(names(ids::WORN_HEAD, 0), ["Helmet"]);
        assert!(names(ids::INVENTORY_BAG, 30).is_empty());
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(2_000_000_000), "2,000,000,000");
    }

    #[test]
    fn a_poles_tooltip_says_its_points_and_bait() {
        let pole = ItemRecord {
            vnum: 27400,
            locale_name: RawStr::from("Fishing Pole+1"),
            kind: ROD,
            size: 3,
            values: [10, 5, 10, 100, 27400, 0],
            ..ItemRecord::default()
        };
        let worm = ItemRecord {
            vnum: 27801,
            locale_name: RawStr::from("Worm"),
            kind: 3,
            subtype: 6,
            size: 1,
            ..ItemRecord::default()
        };
        let mut inventory = Inventory::new();
        inventory.set_items(Items::new(vec![pole, worm], &[]));
        let mut world = World::default();
        let baited = Item {
            sockets: [3, 0, 27801],
            ..item(27400, 1)
        };
        let full = Item {
            sockets: [10, 0, 0],
            ..item(27400, 1)
        };
        world.items.insert((Window::Inventory, 0), baited);
        world.items.insert((Window::Inventory, 1), full);
        let mut ui = ui();
        inventory.update(&mut ui, &world);
        let lines = |cell| -> Vec<String> {
            inventory
                .tooltip(ids::INVENTORY_BAG, cell)
                .unwrap_or_default()
                .into_iter()
                .map(|(text, _)| text)
                .collect()
        };
        assert_eq!(lines(0), ["Fishing Pole+1", "Points: 3 / 10", "Bait: Worm"]);
        assert_eq!(
            lines(1),
            [
                "Fishing Pole+1",
                "Points: 10 / 10",
                "No bait on the hook",
                "Full: the Fisherman can better it."
            ]
        );
    }
}
