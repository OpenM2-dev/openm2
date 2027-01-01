//! A shop of our own in `openm2 play` (`docs/specs/ui.md`, "A shop of our
//! own"; `docs/specs/protocol/openm2/stalls.md`): the question for its name,
//! and the window we put its goods into before it opens. Once it is open it
//! stands in the world in our place, and shows like any shop (`shop.rs`).
//!
//! - An item that opens a shop, used, asks for its name, then shows the
//!   window beside the bag. An item of the bag put onto it, or a right click
//!   on one in the bag, asks for its price (`amount.rs`); a click on one of
//!   the goods takes it out again.
//! - Open asks the server; the window goes once the shop is there. What
//!   stands in the way comes as a line of the server's, and the window
//!   stays for another try.
//! - The X, Cancel or Escape closes it, and so does a trade, a shop or a
//!   storeroom that opens, our death, or the item gone from its slot.
//! - What an item was last sold for is offered as its price the next time,
//!   by the piece.

use std::collections::{BTreeMap, BTreeSet};
use std::hash::{DefaultHasher, Hash, Hasher};

use m2_assets::folder::InterfaceSound;
use m2_assets::items::Items;
use m2_core::{
    BAG_SLOTS, ChatKind, Command, Item, SHOP_PLACES, SHOP_WIDTH, StallOffer, Window, World,
};
use m2_ui::{Colour, SlotItem, Ui};

use crate::ground::item_name;
use crate::interface::{chat_colour, ids, printable};
use crate::inventory::{DETAIL_COLOUR, grouped, item_lines};
use crate::item_sounds;

/// The most a price may be: more than any purse holds, and short enough for
/// the field.
pub(crate) const MOST_PRICE: u32 = 2_000_000_000;

/// An item of the bag on its way into our shop: what lies in its slot, and
/// its place in the shop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Ware {
    /// Its slot in the bag.
    pub slot: u16,
    /// What lay there when it was put in.
    pub vnum: u32,
    /// All of them are sold together.
    pub count: u8,
    /// What else the item was: its stones and bonuses ([`made_of`]).
    pub made: u64,
    /// Its place in the shop.
    pub place: u8,
}

impl Ware {
    /// Whether `item` is still what was put in.
    fn is(&self, item: &Item) -> bool {
        (item.vnum, item.count, made_of(item)) == (self.vnum, self.count, self.made)
    }
}

/// A number for an item's stones and bonuses: another one when they change,
/// and with them what it is worth.
fn made_of(item: &Item) -> u64 {
    let mut hasher = DefaultHasher::new();
    (item.sockets, &item.bonuses).hash(&mut hasher);
    hasher.finish()
}

/// The shop we are setting up.
#[derive(Debug)]
struct SetUp {
    /// The slot of the item that opens it, and what lay there.
    slot: u16,
    vnum: u32,
    /// Its name, once we gave it one.
    name: Option<String>,
    /// Its goods and their prices, by place.
    goods: BTreeMap<u8, (Ware, u32)>,
}

/// The windows' state between frames.
pub(crate) struct StallWindow {
    items: Items,
    set_up: Option<SetUp>,
    /// What one piece of an item was last sold for, by item.
    prices: BTreeMap<u32, u32>,
    /// The bag as last seen.
    bag: BTreeMap<u16, Item>,
    /// What was heard, not taken yet.
    sounds: Vec<InterfaceSound>,
}

impl StallWindow {
    pub fn new() -> Self {
        Self {
            items: Items::default(),
            set_up: None,
            prices: BTreeMap::new(),
            bag: BTreeMap::new(),
            sounds: Vec::new(),
        }
    }

    /// The asset folder's items (names, sizes, icons).
    pub fn set_items(&mut self, items: Items) {
        self.items = items;
    }

    /// What putting goods in sounded like since the last call.
    pub fn take_sounds(&mut self) -> Vec<InterfaceSound> {
        std::mem::take(&mut self.sounds)
    }

    /// Forgets the shop being set up (on leaving the game too).
    pub fn reset(&mut self, ui: &mut Ui) {
        self.set_up = None;
        ui.set_visible(ids::STALL_NAME, false);
        ui.set_visible(ids::STALL, false);
    }

    /// Whether goods are being put in: the window is shown.
    pub fn is_open(&self) -> bool {
        self.set_up.as_ref().is_some_and(|set| set.name.is_some())
    }

    /// Escape, the X or Cancel: gives the shop up. False if none was being
    /// set up.
    pub fn cancel(&mut self, ui: &mut Ui) -> bool {
        let was = self.set_up.is_some();
        self.reset(ui);
        was
    }

    /// The slots of the bag whose items are in it.
    pub fn slots(&self) -> BTreeSet<u16> {
        let goods = self.set_up.iter().flat_map(|set| set.goods.values());
        goods.map(|(ware, _)| ware.slot).collect()
    }

    /// The server lets us open a shop with the item in `slot`: the question
    /// for its name, in place of one being set up.
    pub fn begin(&mut self, ui: &mut Ui, slot: u16) {
        let Some(vnum) = self.bag.get(&slot).map(|item| item.vnum) else {
            return;
        };
        self.reset(ui);
        self.set_up = Some(SetUp {
            slot,
            vnum,
            name: None,
            goods: BTreeMap::new(),
        });
        ui.set_text(ids::STALL_NAME_VALUE, "");
        ui.put_home(ids::STALL_NAME);
        ui.set_visible(ids::STALL_NAME, true);
        ui.raise(ids::STALL_NAME);
        ui.focus(ids::STALL_NAME_VALUE);
    }

    /// OK on the question for the name: the window for its goods, beside the
    /// bag. False when nothing was asked, or the name is empty: the question
    /// stays.
    pub fn named(&mut self, ui: &mut Ui) -> bool {
        let typed = ui.text(ids::STALL_NAME_VALUE).unwrap_or_default();
        let name = typed.trim().to_owned();
        let Some(set) = self.set_up.as_mut().filter(|set| set.name.is_none()) else {
            return false;
        };
        if name.is_empty() {
            return false;
        }
        ui.set_text(ids::STALL_SIGN, &printable(&name));
        set.name = Some(name);
        ui.blur();
        ui.set_visible(ids::STALL_NAME, false);
        ui.put_home(ids::STALL);
        ui.set_visible(ids::STALL, true);
        ui.raise(ids::STALL);
        true
    }

    /// `count` of the item in `slot` of the bag is put at `cell` of the shop,
    /// or at the first place with room when that has none: what to ask the
    /// price of, and the price to offer. What stands in the way goes into
    /// the chat.
    pub fn put(
        &mut self,
        ui: &mut Ui,
        (slot, count): (u16, u8),
        cell: Option<usize>,
    ) -> Option<(Ware, u32)> {
        let set = self.set_up.as_ref().filter(|set| set.name.is_some())?;
        if slot >= BAG_SLOTS {
            notice(ui, "Take it off before selling it.");
            return None;
        }
        let item = self.bag.get(&slot)?;
        if slot == set.slot {
            notice(ui, "What opens your shop cannot be sold in it.");
            return None;
        }
        if count < item.count {
            notice(ui, "A whole stack is sold at once: split it in your bag.");
            return None;
        }
        let height = self.height(item.vnum);
        let fits = |place: &u8| self.fits(set, slot, *place, height);
        let place = cell
            .and_then(|cell| u8::try_from(cell).ok())
            .filter(|place| fits(place))
            .or_else(|| (0..SHOP_PLACES).find(|place| fits(place)));
        let Some(place) = place else {
            notice(ui, "There is no more room in your shop.");
            return None;
        };
        let ware = Ware {
            slot,
            vnum: item.vnum,
            count: item.count,
            made: made_of(item),
            place,
        };
        // As it is in there, else as it was last sold.
        let before = set.goods.values().find(|(old, _)| old.slot == slot);
        let price = before.map(|(_, price)| *price).unwrap_or_else(|| {
            let piece = self.prices.get(&item.vnum).copied().unwrap_or(0);
            piece.saturating_mul(u32::from(item.count)).min(MOST_PRICE)
        });
        Some((ware, price))
    }

    /// The price of `ware` was given: it is in the shop, for that, and no
    /// longer where it was in there.
    pub fn price(&mut self, ware: Ware, price: u32) {
        let there = self.is_there(ware);
        let height = self.height(ware.vnum);
        let fits = self
            .set_up
            .as_ref()
            .is_some_and(|set| self.fits(set, ware.slot, ware.place, height));
        let Some(set) = self.set_up.as_mut().filter(|_| there && fits) else {
            return;
        };
        set.goods.retain(|_, (old, _)| old.slot != ware.slot);
        set.goods.insert(ware.place, (ware, price));
        self.prices
            .insert(ware.vnum, price / u32::from(ware.count.max(1)));
        self.sounds
            .push(item_sounds::put_down(&self.items, ware.vnum));
    }

    /// Whether `ware` lies in the bag as it did when it was put in.
    pub fn is_there(&self, ware: Ware) -> bool {
        let item = self.bag.get(&ware.slot);
        self.is_open() && item.is_some_and(|item| ware.is(item))
    }

    /// A click on `cell` of the shop: the item that covers it is taken out.
    /// False when none does.
    pub fn take_out(&mut self, cell: usize) -> bool {
        let Some(place) = self.covering(cell) else {
            return false;
        };
        let taken = self
            .set_up
            .as_mut()
            .and_then(|set| set.goods.remove(&place));
        if let Some((ware, _)) = taken {
            self.sounds
                .push(item_sounds::put_down(&self.items, ware.vnum));
        }
        taken.is_some()
    }

    /// A right click on the item in `slot` of the bag: taken out when it is
    /// in the shop, true then.
    pub fn take_out_slot(&mut self, slot: u16) -> bool {
        let goods = self.set_up.iter().flat_map(|set| &set.goods);
        let place = goods
            .into_iter()
            .find(|(_, (ware, _))| ware.slot == slot)
            .map(|(place, _)| usize::from(*place));
        place.is_some_and(|cell| self.take_out(cell))
    }

    /// Open: what to ask the server, once something is in it.
    pub fn open(&self, ui: &mut Ui) -> Option<Command> {
        let set = self.set_up.as_ref()?;
        let name = set.name.clone()?;
        if set.goods.is_empty() {
            notice(ui, "Put something into your shop first.");
            return None;
        }
        let goods = set.goods.values().map(|(ware, price)| StallOffer {
            place: ware.place,
            slot: ware.slot,
            vnum: ware.vnum,
            count: ware.count,
            price: *price,
        });
        Some(Command::OpenStall {
            slot: set.slot,
            name,
            goods: goods.collect(),
        })
    }

    /// Cells an item takes in the shop, from the top.
    fn height(&self, vnum: u32) -> u8 {
        let info = self.items.get(vnum);
        info.map_or(1, |info| info.record.size.clamp(1, 3))
    }

    /// The place of the item that covers `cell` of the shop.
    fn covering(&self, cell: usize) -> Option<u8> {
        let set = self.set_up.as_ref()?;
        let places = set.goods.iter();
        places
            .map(|(place, (ware, _))| (*place, ware))
            .find_map(|(place, ware)| {
                let covers = (0..self.height(ware.vnum)).any(|row| {
                    usize::from(place) + usize::from(row) * usize::from(SHOP_WIDTH) == cell
                });
                covers.then_some(place)
            })
    }

    /// Whether an item `height` cells tall has room at `place`, what lies in
    /// `slot` of the bag not counting: it moves.
    fn fits(&self, set: &SetUp, slot: u16, place: u8, height: u8) -> bool {
        let cells = |place: u8, height: u8| {
            (0..height).map(move |row| u16::from(place) + u16::from(row) * u16::from(SHOP_WIDTH))
        };
        let others = set.goods.values().filter(|(ware, _)| ware.slot != slot);
        let taken: BTreeSet<u16> = others
            .flat_map(|(ware, _)| cells(ware.place, self.height(ware.vnum)))
            .collect();
        cells(place, height).all(|cell| cell < u16::from(SHOP_PLACES) && !taken.contains(&cell))
    }

    fn slot_item(&self, ware: &Ware) -> SlotItem {
        let icon = self
            .items
            .get(ware.vnum)
            .and_then(|info| info.icon.as_deref())
            .map(|path| String::from_utf8_lossy(path).into_owned())
            .unwrap_or_default();
        SlotItem {
            icon,
            name: item_name(Some(&self.items), ware.vnum),
            count: u32::from(ware.count),
            height: u16::from(self.height(ware.vnum)),
            dimmed: false,
            pending: false,
            cooldown: None,
        }
    }

    /// The lines over one of the goods: the item's, and its price.
    fn tooltip(&self, cell: usize) -> Option<Vec<(String, Colour)>> {
        let place = self.covering(cell)?;
        let (ware, price) = self.set_up.as_ref()?.goods.get(&place)?;
        let mut lines = item_lines(&self.items, self.bag.get(&ware.slot)?);
        lines.push(price_line(*price));
        Some(lines)
    }

    /// Follows the world: the shop being set up goes when it can't open any
    /// more, and an item that changed in the bag is out of it. Then writes
    /// its goods into the window.
    pub fn update(&mut self, ui: &mut Ui, world: &World) {
        let bag = world.items.iter();
        self.bag = bag
            .filter(|((window, slot), _)| *window == Window::Inventory && *slot < BAG_SLOTS)
            .map(|((_, slot), item)| (*slot, item.clone()))
            .collect();
        let Some(set) = &mut self.set_up else {
            return;
        };
        let opener = self.bag.get(&set.slot);
        let busy = world.trade.is_some() || world.shop.is_some() || world.storeroom.is_some();
        let over = busy
            || world.keeps_stall()
            || world.my_entity().is_none_or(|me| me.dead)
            || opener.is_none_or(|item| item.vnum != set.vnum);
        if over {
            self.reset(ui);
            return;
        }
        let bag = &self.bag;
        set.goods.retain(|_, (ware, _)| {
            let item = bag.get(&ware.slot);
            item.is_some_and(|item| ware.is(item))
        });
        ui.clear_slots(ids::STALL_GOODS);
        let goods = self.set_up.iter().flat_map(|set| &set.goods);
        for (place, (ware, _)) in goods {
            let shown = self.slot_item(ware);
            ui.set_slot(ids::STALL_GOODS, usize::from(*place), Some(shown));
        }
    }

    /// The lines over the good the pointer is on. After the bag wrote its
    /// own, which clears them elsewhere.
    pub fn show_tooltip(&self, ui: &mut Ui) {
        if let Some(lines) = ui
            .hovered_slot()
            .filter(|(id, _)| *id == ids::STALL_GOODS)
            .and_then(|(_, cell)| self.tooltip(cell))
        {
            ui.set_tooltip(lines);
        }
    }
}

/// What a good costs, in its tooltip.
pub(crate) fn price_line(price: u32) -> (String, Colour) {
    (format!("Price: {} gold", grouped(price)), DETAIL_COLOUR)
}

/// A line of the client's own in the chat.
fn notice(ui: &mut Ui, line: &str) {
    ui.push_line(ids::CHAT_LOG, line, chat_colour(ChatKind::Info));
}

#[cfg(test)]
mod tests {
    use m2_core::{
        Empire, Entity, EntityKind, Me, Millis, MoveKind, Point, Shop, StallSign, Storeroom, Track,
        Trade, TradeSide,
    };
    use m2_formats::ItemRecord;
    use m2_ui::{Fonts, Layout, Skins};

    use super::*;
    use crate::interface::{GAME, INVENTORY, SKIN, STALL};

    const ME: u32 = 1;
    const BUNDLE: u32 = 50_200;
    const BLADE: u32 = 19;
    const POTION: u32 = 27_001;

    fn ui() -> Ui {
        let mut ui = Ui::new(Skins::parse(SKIN).unwrap(), Fonts::empty());
        for layout in [GAME, INVENTORY, STALL] {
            ui.add(&Layout::parse(layout).unwrap()).unwrap();
        }
        ui.layout(1280.0, 800.0);
        ui
    }

    fn window() -> StallWindow {
        let record = |vnum, name: &str, size| ItemRecord {
            vnum,
            locale_name: name.into(),
            size,
            ..ItemRecord::default()
        };
        let mut window = StallWindow::new();
        let records = vec![
            record(BLADE, "Long Blade", 3),
            record(POTION, "Red Drop", 1),
            record(BUNDLE, "Market Bundle", 1),
        ];
        window.set_items(Items::new(records, &[]));
        window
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

    /// Alice with a blade in slot 0, 20 potions in slot 1, two of what opens
    /// a shop in slot 5, and a blade in her hand.
    fn world() -> World {
        let mut world = World {
            me: Some(Me {
                vid: ME,
                name: "Alice".to_owned(),
                class: 0,
                empire: Empire::Shinsoo,
                position: (0, 0, 0),
            }),
            ..World::default()
        };
        let me = Entity {
            vid: ME,
            kind: EntityKind::Player,
            race: 0,
            track: Track::still(Point::new(0, 0), Millis(0)),
            angle: 0,
            z: 0,
            action: MoveKind::Wait,
            argument: 0,
            move_speed: 100,
            attack_speed: 100,
            state: 0,
            affects: 0,
            parts: [0; 4],
            dead: false,
            health: None,
            info: None,
            mount: 0,
            skills: Vec::new(),
            line: None,
            fall: None,
            attacked: None,
            emote: None,
            stall: None,
        };
        world.entities.insert(ME, me);
        for (slot, vnum, count) in [
            (0, BLADE, 1),
            (1, POTION, 20),
            (5, BUNDLE, 2),
            (94, BLADE, 1),
        ] {
            let held = item(vnum, count);
            world.items.insert((Window::Inventory, slot), held);
        }
        world
    }

    /// The window for the goods, open for a shop named `Wares`.
    fn set_up() -> (Ui, StallWindow, World) {
        let (mut ui, mut window, world) = (ui(), window(), world());
        window.update(&mut ui, &world);
        window.begin(&mut ui, 5);
        ui.set_text(ids::STALL_NAME_VALUE, " Wares ");
        assert!(window.named(&mut ui));
        (ui, window, world)
    }

    /// Puts all of `slot` in at `cell` for `price`.
    fn put(window: &mut StallWindow, ui: &mut Ui, slot: u16, cell: Option<usize>, price: u32) {
        let count = window.bag[&slot].count;
        let (ware, _) = window.put(ui, (slot, count), cell).unwrap();
        window.price(ware, price);
    }

    fn last_line(ui: &Ui) -> String {
        let lines = ui.lines(ids::CHAT_LOG);
        lines.last().copied().unwrap_or_default().to_owned()
    }

    fn offers(command: Option<Command>) -> Vec<(u8, u16, u32)> {
        let Some(Command::OpenStall { slot, name, goods }) = command else {
            panic!("{command:?}");
        };
        assert_eq!((slot, name.as_str()), (5, "Wares"));
        let goods = goods.into_iter();
        goods.map(|g| (g.place, g.slot, g.price)).collect()
    }

    #[test]
    fn its_name_is_asked_first_then_its_goods() {
        let (mut ui, mut window, world) = (ui(), window(), world());
        window.update(&mut ui, &world);
        // Nothing lies there: nothing is asked.
        window.begin(&mut ui, 9);
        assert!(!ui.is_visible(ids::STALL_NAME));
        window.begin(&mut ui, 5);
        assert!(ui.is_visible(ids::STALL_NAME) && !window.is_open());
        assert_eq!(ui.focused(), Some(ids::STALL_NAME_VALUE));
        // Without a name the question stays.
        for empty in ["", "   "] {
            ui.set_text(ids::STALL_NAME_VALUE, empty);
            assert!(!window.named(&mut ui));
            assert!(ui.is_visible(ids::STALL_NAME));
        }
        ui.set_text(ids::STALL_NAME_VALUE, "  Blades, cheap ");
        assert!(window.named(&mut ui));
        assert!(window.is_open());
        assert!(!ui.is_visible(ids::STALL_NAME) && ui.is_visible(ids::STALL));
        assert_eq!(ui.text(ids::STALL_SIGN), Some("Blades, cheap"));
        assert_eq!(ui.focused(), None);
        assert!(!window.named(&mut ui), "asked once");
        // Another one starts anew.
        put(&mut window, &mut ui, 1, None, 5);
        window.begin(&mut ui, 5);
        assert!(window.slots().is_empty() && !window.is_open());
        assert_eq!(ui.text(ids::STALL_NAME_VALUE), Some(""));
        assert!(window.cancel(&mut ui));
        assert!(!ui.is_visible(ids::STALL_NAME));
        assert!(!window.cancel(&mut ui));
    }

    #[test]
    fn goods_go_in_for_a_price_and_come_out_again() {
        let (mut ui, mut window, world) = set_up();
        assert_eq!(window.open(&mut ui), None);
        assert_eq!(last_line(&ui), "Put something into your shop first.");
        // At the place it was put onto, or the first with room.
        put(&mut window, &mut ui, 0, Some(7), 300);
        put(&mut window, &mut ui, 1, Some(12), 50);
        assert_eq!(offers(window.open(&mut ui)), [(0, 1, 50), (7, 0, 300)]);
        assert_eq!(window.slots(), [0, 1].into());
        window.update(&mut ui, &world);
        assert_eq!(ui.slot(ids::STALL_GOODS, 7).unwrap().name, "Long Blade");
        assert_eq!(ui.slot(ids::STALL_GOODS, 0).unwrap().count, 20);
        // Put in again, it moves, and its price is offered; it may cover
        // where it was.
        let (ware, price) = window.put(&mut ui, (0, 1), Some(12)).unwrap();
        assert_eq!((ware.place, price), (12, 300));
        window.price(ware, 310);
        assert_eq!(offers(window.open(&mut ui)), [(0, 1, 50), (12, 0, 310)]);
        // A tall one has no room in the last rows: the first place it fits.
        let (ware, _) = window.put(&mut ui, (0, 1), Some(35)).unwrap();
        assert_eq!(ware.place, 1);
        // Taken out by any of its places, or by its slot in the bag.
        assert!(!window.take_out(7));
        assert!(window.take_out(22));
        assert_eq!(window.slots(), [1].into());
        assert!(!window.take_out_slot(0));
        assert!(window.take_out_slot(1));
        assert!(window.slots().is_empty());
        // The next time each is offered at what a piece of it went for.
        let (_, price) = window.put(&mut ui, (0, 1), None).unwrap();
        assert_eq!(price, 310);
        let (ware, price) = window.put(&mut ui, (1, 20), None).unwrap();
        assert_eq!(price, 40, "20 pieces at 2 gold, 50 / 20 rounded down");
        window.price(ware, MOST_PRICE);
        let (_, price) = window.put(&mut ui, (1, 20), None).unwrap();
        assert_eq!(price, MOST_PRICE);
    }

    #[test]
    fn what_does_not_go_in() {
        let (mut ui, mut window, _) = set_up();
        for (put, line) in [
            ((94, 1), "Take it off before selling it."),
            ((5, 2), "What opens your shop cannot be sold in it."),
            (
                (1, 7),
                "A whole stack is sold at once: split it in your bag.",
            ),
        ] {
            assert_eq!(window.put(&mut ui, put, Some(0)), None);
            assert_eq!(last_line(&ui), line);
        }
        assert_eq!(window.put(&mut ui, (60, 1), Some(0)), None);
        // Full: 40 places of blades, but the last rows, and potions there.
        let mut full = world();
        for slot in 0..10 {
            let blade = item(BLADE, 1);
            full.items.insert((Window::Inventory, 10 + slot), blade);
            let potion = item(POTION, 3);
            full.items.insert((Window::Inventory, 30 + slot), potion);
        }
        window.update(&mut ui, &full);
        for slot in 0..10u16 {
            put(&mut window, &mut ui, 10 + slot, None, 1);
            put(
                &mut window,
                &mut ui,
                30 + slot,
                Some(usize::from(30 + slot)),
                1,
            );
        }
        assert_eq!(window.put(&mut ui, (1, 20), None), None);
        assert_eq!(last_line(&ui), "There is no more room in your shop.");
    }

    #[test]
    fn it_follows_the_bag() {
        let (mut ui, mut window, mut world) = set_up();
        put(&mut window, &mut ui, 0, None, 300);
        put(&mut window, &mut ui, 1, None, 50);
        let (ware, _) = window.put(&mut ui, (1, 20), Some(9)).unwrap();
        assert!(window.is_there(ware));
        // Some of the stack is gone: it is not what we priced.
        world.items.insert((Window::Inventory, 1), item(POTION, 19));
        window.update(&mut ui, &world);
        assert_eq!(window.slots(), [0].into());
        assert!(!window.is_there(ware));
        window.price(ware, 60);
        assert_eq!(window.slots(), [0].into());
        assert!(ui.slot(ids::STALL_GOODS, 1).is_none());
        // Another stone in the blade: it is worth another price.
        let (ware, _) = window.put(&mut ui, (0, 1), Some(9)).unwrap();
        let blade = world.items.get_mut(&(Window::Inventory, 0)).unwrap();
        blade.sockets = [28_430, 0, 0];
        window.update(&mut ui, &world);
        assert!(window.slots().is_empty() && !window.is_there(ware));
        window.price(ware, 300);
        assert!(window.slots().is_empty());
        // So with a bonus.
        put(&mut window, &mut ui, 0, None, 300);
        let blade = world.items.get_mut(&(Window::Inventory, 0)).unwrap();
        blade.bonuses = vec![(7, 5)];
        window.update(&mut ui, &world);
        assert!(window.slots().is_empty());
        // One of what opens it less changes nothing; all of it does.
        world.items.insert((Window::Inventory, 5), item(BUNDLE, 1));
        window.update(&mut ui, &world);
        assert!(window.is_open());
        world.items.insert((Window::Inventory, 5), item(POTION, 1));
        window.update(&mut ui, &world);
        assert!(!window.is_open() && !ui.is_visible(ids::STALL));
    }

    #[test]
    fn what_opens_or_happens_ends_the_setting_up() {
        let shop = |world: &mut World| {
            world.shop = Some(Shop {
                vid: 9,
                goods: BTreeMap::new(),
                stall: None,
            });
        };
        let storeroom = |world: &mut World| {
            let (vid, pages, takes) = (9, 1, 1);
            world.storeroom = Some(Storeroom { vid, pages, takes });
        };
        let trade = |world: &mut World| {
            world.trade = Some(Trade {
                vid: 9,
                name: "Bob".to_owned(),
                turn: 1,
                ours: TradeSide::default(),
                theirs: TradeSide::default(),
            });
        };
        let death = |world: &mut World| world.entities.get_mut(&ME).unwrap().dead = true;
        // Its own opening: that is what it was for.
        let open = |world: &mut World| {
            world.entities.get_mut(&ME).unwrap().stall = Some(StallSign {
                look: 30_000,
                name: "Wares".to_owned(),
            });
        };
        let ends: [&dyn Fn(&mut World); 5] = [&shop, &storeroom, &trade, &death, &open];
        for (n, end) in ends.into_iter().enumerate() {
            let (mut ui, mut window, mut world) = set_up();
            window.update(&mut ui, &world);
            assert!(window.is_open());
            end(&mut world);
            window.update(&mut ui, &world);
            assert!(!window.is_open() && !ui.is_visible(ids::STALL), "{n}");
        }
    }
}
