//! NPCs and their shops in `openm2 play` (`docs/specs/ui.md`, "The shop";
//! `docs/specs/protocol/openm2/shops.md`): walking up to an NPC to talk to
//! it, the shop window, and the question before buying or selling. The
//! server has the last word: what we bought or sold changes the bag and our
//! gold when its answer comes.
//!
//! - A click on an NPC walks up to it and talks to it; its shop opens if it
//!   has one, with the inventory beside it.
//! - A click on a place of the shop asks before buying it. When it costs
//!   more than our gold or the bag has no room for it, the chat says so
//!   instead. With Shift it asks how many times to buy it first
//!   (`amount.rs`).
//! - An item of the bag put on the shop, or part of a stack, asks before
//!   selling it.
//! - The X, Escape or walking away closes the shop.
//! - A player's shop (`docs/specs/protocol/openm2/stalls.md`) shows in the
//!   same window, under what its sign says: it sells each good once, whole,
//!   and buys nothing. Our own sells us nothing either; its button closes
//!   the shop itself, after a question.

use std::collections::{BTreeMap, BTreeSet};

use m2_assets::folder::InterfaceSound;
use m2_assets::items::Items;
use m2_content::MAX_STACK;
use m2_core::{
    BAG_SLOTS, ChatKind, Command, EntityKind, GOLD_POINT, Item, Millis, Point, SHOP_PLACES,
    ShopGood, ShopRefusal, Stall, Window, World,
};
use m2_ui::{Colour, Length, SlotItem, Ui};

use crate::ground::STAND;
use crate::interface::{chat_colour, ids, text};
use crate::inventory::{PAGE_CELLS, grouped, item_lines};
use crate::item_values::value_lines;
use crate::stall::price_line;
use crate::walls::{self, Walls};

/// We talk to an NPC once our character is this close to it, in
/// centimetres (openm2's choice; the server allows 5 m).
pub(crate) const TALK_REACH: f64 = 250.0;

/// The shop closes once our character is farther than this from its NPC,
/// in centimetres (openm2's choice; the server forgets it past 12 m).
pub(crate) const SHOP_REACH: f64 = 1_000.0;

/// The most purchases one question makes: each is a message of its own, and
/// the session sends that many at once (openm2's choice).
const MOST_TIMES: u32 = 50;

/// Columns of a page of the bag; a tall item takes the cells below its slot.
const BAG_COLUMNS: u16 = 5;

/// Colour of an item's name in its tooltip, and of the other lines.
/// The window's size (`shop.ron`), and how much taller the button of our own
/// makes it.
const WIDTH: f32 = 176.0;
/// See [`WIDTH`].
const HEIGHT: f32 = 312.0;
/// See [`WIDTH`].
const END_HEIGHT: f32 = 32.0;

const NAME_COLOUR: Colour = [255, 225, 150, 255];
const DETAIL_COLOUR: Colour = [220, 220, 220, 255];

/// Our way to an NPC we were asked to talk to: walk up to it, then talk,
/// or ask it about upgrading an item dropped onto it.
#[derive(Debug, Default)]
pub(crate) struct Talker {
    /// The NPC.
    npc: Option<u32>,
    /// Where our walk to it ends, and where it stood then.
    aimed: Option<(Point, Point)>,
    /// The bag slot of the item dropped onto the NPC: asked about instead
    /// of talking (`upgrade.rs`).
    upgrade: Option<u16>,
}

impl Talker {
    /// Goes to the NPC `vid` to talk to it.
    pub fn go_to(&mut self, vid: u32) {
        self.npc = Some(vid);
        self.aimed = None;
        self.upgrade = None;
    }

    /// Goes to the NPC `vid` to ask it about upgrading the item at bag
    /// slot `slot`, dropped onto it.
    pub fn go_to_upgrade(&mut self, vid: u32, slot: u16) {
        self.go_to(vid);
        self.upgrade = Some(slot);
    }

    /// Gives up: the player asked for something else.
    pub fn stop(&mut self) {
        self.npc = None;
        self.aimed = None;
        self.upgrade = None;
    }

    /// The server refused our walk up to the NPC and put us at `at`: as
    /// near as we get, so the next frame gives the talk up.
    pub fn refused(&mut self, at: Point) {
        if let Some((end, _)) = &mut self.aimed {
            *end = at;
        }
    }

    /// The NPC we go to.
    pub fn npc(&self) -> Option<u32> {
        self.npc
    }

    /// One frame: walks up to the NPC around `walls`, and once in reach
    /// stops and talks to it. Gives up when the NPC is gone, our
    /// character is dead, or the walls keep us from it.
    pub fn frame(&mut self, world: &World, now: Millis, walls: Option<&Walls>) -> Vec<Command> {
        let Some(vid) = self.npc else {
            return Vec::new();
        };
        let (Some(npc), Some(me)) = (world.entities.get(&vid), world.my_entity()) else {
            self.stop();
            return Vec::new();
        };
        if me.dead {
            self.stop();
            return Vec::new();
        }
        let here = me.track.point(now);
        let there = npc.track.point(now);
        let walking = me.track.is_walking(now);
        let distance = here.distance(there);
        if distance <= TALK_REACH {
            let upgrade = self.upgrade;
            self.stop();
            let mut out = Vec::new();
            if walking {
                out.push(Command::Stop);
            }
            out.push(match upgrade {
                Some(slot) => Command::GiveItem { vid, slot },
                None => Command::Talk { vid },
            });
            return out;
        }
        if let Some((end, aimed)) = self.aimed
            && aimed == there
        {
            if walking {
                return Vec::new();
            }
            if end.distance(here) < walls::NOWHERE {
                // As near as the walls let us, and not in reach.
                self.stop();
                return Vec::new();
            }
        }
        let path = walls::path_short_of(walls, here, there, STAND);
        let Some(&end) = path.last().filter(|_| walls::goes_somewhere(&path, here)) else {
            self.stop();
            return Vec::new();
        };
        self.aimed = Some((end, there));
        vec![Command::MoveTo { path }]
    }
}

/// True when the open shop's NPC is gone or farther than [`SHOP_REACH`]
/// from our character: the shop closes.
pub(crate) fn walked_away(world: &World, now: Millis) -> bool {
    world
        .shop
        .as_ref()
        .is_some_and(|shop| walked_away_from(world, now, shop.vid))
}

/// True when the NPC `vid` is gone or farther than [`SHOP_REACH`] from our
/// character: the shop or teacher we are looking at closes.
pub(crate) fn walked_away_from(world: &World, now: Millis, vid: u32) -> bool {
    let Some(me) = world.my_entity() else {
        return false;
    };
    world
        .entities
        .get(&vid)
        .is_none_or(|npc| me.track.point(now).distance(npc.track.point(now)) > SHOP_REACH)
}

/// The nearest NPC to `here` we did not talk to yet: for `play --shop`.
pub(crate) fn nearest_npc(
    world: &World,
    here: Point,
    now: Millis,
    tried: &BTreeSet<u32>,
) -> Option<u32> {
    world
        .entities
        .values()
        .filter(|entity| entity.kind == EntityKind::Npc && !tried.contains(&entity.vid))
        .map(|entity| (here.distance(entity.track.point(now)), entity.vid))
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, vid)| vid)
}

/// What the question asks about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Trade {
    /// Buying what lies in a place of the shop, as it was when asked, so
    /// many times.
    /// A player's shop is told by its number: another one may have the same
    /// in that place, with other stones in it.
    Buy {
        position: u8,
        good: ShopGood,
        times: u32,
        stall: Option<u32>,
    },
    /// Selling so many of the item in a slot of the bag, as it was when
    /// asked.
    Sell { slot: u16, vnum: u32, count: u8 },
    /// Closing our own shop.
    Close,
}

/// The shop window's state between frames.
pub(crate) struct ShopWindow {
    items: Items,
    /// The NPC whose shop is shown, to tell when one opens.
    open: Option<u32>,
    goods: BTreeMap<u8, ShopGood>,
    /// What a player's shop has besides.
    stall: Option<Stall>,
    /// It is our own.
    own: bool,
    /// The question's trade.
    asking: Option<Trade>,
    /// The world's bag and gold as last seen.
    bag: BTreeMap<(Window, u16), Item>,
    gold: u32,
    /// What was heard, not taken yet.
    sounds: Vec<InterfaceSound>,
}

impl ShopWindow {
    pub fn new() -> Self {
        Self {
            items: Items::default(),
            open: None,
            goods: BTreeMap::new(),
            stall: None,
            own: false,
            asking: None,
            bag: BTreeMap::new(),
            gold: 0,
            sounds: Vec::new(),
        }
    }

    /// What trading sounded like since the last call.
    pub fn take_sounds(&mut self) -> Vec<InterfaceSound> {
        std::mem::take(&mut self.sounds)
    }

    /// The asset folder's items (names, sizes, icons, prices).
    pub fn set_items(&mut self, items: Items) {
        self.items = items;
    }

    /// Forgets the game (on leaving it).
    pub fn reset(&mut self, ui: &mut Ui) {
        self.open = None;
        self.goods.clear();
        self.stall = None;
        self.own = false;
        self.asking = None;
        ui.set_visible(ids::SHOP, false);
        ui.set_visible(ids::TRADE, false);
    }

    /// True while a shop is shown.
    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// Whether it is a shop of our own.
    pub fn is_own(&self) -> bool {
        self.own
    }

    /// Escape on the question: closes it. False if there was none.
    pub fn cancel_question(&mut self, ui: &mut Ui) -> bool {
        let asked = self.asking.take().is_some();
        ui.set_visible(ids::TRADE, false);
        asked
    }

    /// What lies in place `cell` of the shop.
    pub fn good_at(&self, cell: usize) -> Option<(u8, ShopGood)> {
        let position = u8::try_from(cell).ok()?;
        Some((position, *self.goods.get(&position)?))
    }

    /// How many times `good` can be bought from its place at once: as our
    /// gold pays for and the bag takes, at most [`MOST_TIMES`], and once from
    /// a player. None when it is no longer there.
    pub fn most_times(&self, position: u8, good: ShopGood) -> u32 {
        if self.goods.get(&position) != Some(&good) {
            return 0;
        }
        if self.stall.is_some() {
            return 1;
        }
        let paid = self.gold.checked_div(good.price).unwrap_or(MOST_TIMES);
        let taken = self.room(good.vnum) / u32::from(good.count.max(1));
        paid.min(taken).min(MOST_TIMES)
    }

    /// A click on place `cell` of the shop: the question, or what stands in
    /// the way, in the chat.
    pub fn ask_buy(&mut self, ui: &mut Ui, cell: usize) {
        if let Some((position, good)) = self.good_at(cell) {
            self.ask_buy_times(ui, position, good, 1);
        }
    }

    /// The question before buying `good` from its place `times` times, or
    /// what stands in the way, in the chat.
    pub fn ask_buy_times(&mut self, ui: &mut Ui, position: u8, good: ShopGood, times: u32) {
        if self.own {
            return;
        }
        if u64::from(good.price) * u64::from(times) > u64::from(self.gold) {
            notice(ui, "You do not have enough gold.");
        } else if self.room(good.vnum) < times.saturating_mul(u32::from(good.count)) {
            notice(ui, "There is no room in your bag.");
        } else {
            self.sounds.push(InterfaceSound::PickUp);
            self.asking = Some(Trade::Buy {
                position,
                good,
                times,
                stall: self.number(),
            });
        }
    }

    /// `count` of an item of the bag put on the shop: the question.
    pub fn ask_sell(&mut self, ui: &mut Ui, slot: u16, count: u8) {
        let Some(item) = self.bag.get(&(Window::Inventory, slot)) else {
            return;
        };
        if self.stall.is_some() {
            notice(ui, "Players' shops buy nothing.");
            return;
        }
        if slot >= BAG_SLOTS {
            notice(ui, "Take it off before selling it.");
            return;
        }
        self.asking = Some(Trade::Sell {
            slot,
            vnum: item.vnum,
            count: count.min(item.count),
        });
    }

    /// The button of our own shop: the question whether to close it.
    pub fn ask_close(&mut self) {
        if self.own {
            self.asking = Some(Trade::Close);
        }
    }

    /// The question's answer (`yes`: buy, sell or close), if what it asked about
    /// is still there: a purchase as often as it was asked for, or a sale.
    pub fn answer(&mut self, ui: &mut Ui, yes: bool) -> Vec<Command> {
        let Some(asked) = self.asking.take() else {
            return Vec::new();
        };
        ui.set_visible(ids::TRADE, false);
        if !yes || !self.still_there(asked) {
            return Vec::new();
        }
        match asked {
            Trade::Buy {
                position,
                times,
                stall,
                ..
            } => (0..times)
                .map(|_| Command::Buy { position, stall })
                .collect(),
            Trade::Close => vec![Command::CloseStall],
            Trade::Sell { slot, count, .. } => {
                self.sounds.push(InterfaceSound::Gold);
                let there = self
                    .bag
                    .get(&(Window::Inventory, slot))
                    .map_or(0, |item| item.count);
                vec![Command::Sell {
                    slot,
                    count: Some(count.min(there)),
                }]
            }
        }
    }

    /// The server refused a purchase: the chat says why.
    pub fn refused(ui: &mut Ui, refusal: ShopRefusal) {
        notice(
            ui,
            match refusal {
                ShopRefusal::NotEnoughGold => "You do not have enough gold.",
                ShopRefusal::BagFull => "There is no room in your bag.",
                ShopRefusal::Sold => "That is sold already.",
                ShopRefusal::OwnerTooRich => {
                    "The owner of this shop cannot carry that much more gold."
                }
                ShopRefusal::Other(_) => "The shop will not sell it.",
            },
        );
    }

    /// The number of the player's shop shown; none for an NPC's.
    fn number(&self) -> Option<u32> {
        self.stall.as_ref().map(|stall| stall.number)
    }

    fn still_there(&self, asked: Trade) -> bool {
        match asked {
            Trade::Buy {
                position,
                good,
                stall,
                ..
            } => self.number() == stall && self.goods.get(&position) == Some(&good),
            Trade::Sell { slot, vnum, .. } => self
                .bag
                .get(&(Window::Inventory, slot))
                .is_some_and(|item| item.vnum == vnum),
            Trade::Close => self.own,
        }
    }

    /// Cells an item takes in the bag, from the top.
    fn height(&self, vnum: u32) -> u16 {
        self.items
            .get(vnum)
            .map_or(1, |info| u16::from(info.record.size.clamp(1, 3)))
    }

    /// How many of item `vnum` the bag takes: onto its stacks of it, then in
    /// the free places (the server places what we buy).
    fn room(&self, vnum: u32) -> u32 {
        let places = self.places(self.height(vnum));
        let stacks = self
            .items
            .get(vnum)
            .is_some_and(|info| m2_content::stacks(info.record.kind, info.record.flags));
        if !stacks {
            return places;
        }
        let onto: u32 = self
            .bag
            .iter()
            .filter(|((window, slot), item)| {
                // What we buy has empty sockets, and stacks only onto such.
                *window == Window::Inventory
                    && *slot < BAG_SLOTS
                    && item.vnum == vnum
                    && item.sockets == [0; 3]
            })
            .map(|(_, item)| u32::from(MAX_STACK.saturating_sub(item.count)))
            .sum();
        onto + places * u32::from(MAX_STACK)
    }

    /// How many items `height` cells tall find a place in the bag, each in
    /// the first slot with that many free cells from it down on one page.
    fn places(&self, height: u16) -> u32 {
        let mut taken = [false; BAG_SLOTS as usize];
        for ((window, slot), item) in &self.bag {
            if *window != Window::Inventory || *slot >= BAG_SLOTS {
                continue;
            }
            for below in 0..self.height(item.vnum) {
                if let Some(cell) = taken.get_mut(usize::from(slot + below * BAG_COLUMNS)) {
                    *cell = true;
                }
            }
        }
        let mut places = 0;
        for slot in 0..BAG_SLOTS {
            let row = slot % PAGE_CELLS / BAG_COLUMNS;
            let cells = || (0..height).map(|below| usize::from(slot + below * BAG_COLUMNS));
            if row + height > PAGE_CELLS / BAG_COLUMNS
                || cells().any(|cell| taken.get(cell) != Some(&false))
            {
                continue;
            }
            for cell in cells() {
                if let Some(cell) = taken.get_mut(cell) {
                    *cell = true;
                }
            }
            places += 1;
        }
        places
    }

    /// The icon, size and count of an item for a place.
    fn slot_item(&self, vnum: u32, count: u8) -> SlotItem {
        let icon = self
            .items
            .get(vnum)
            .and_then(|info| info.icon.as_deref())
            .map(|path| String::from_utf8_lossy(path).into_owned())
            .unwrap_or_default();
        SlotItem {
            icon,
            name: self.name(vnum),
            count: u32::from(count),
            height: self.height(vnum),
            dimmed: false,
            pending: false,
            cooldown: None,
        }
    }

    /// An item's name: the item table's.
    fn name(&self, vnum: u32) -> String {
        self.items.get(vnum).map_or_else(
            || format!("Item {vnum}"),
            |info| text(info.record.locale_name.as_bytes()),
        )
    }

    /// `5 Red Potion (S)`, `Sword+0`.
    fn named(&self, vnum: u32, count: u8) -> String {
        let name = self.name(vnum);
        if count > 1 {
            format!("{count} {name}")
        } else {
            name
        }
    }

    /// The question's text and its button.
    fn question(&self, asked: Trade) -> (String, &'static str) {
        match asked {
            Trade::Buy { good, times, .. } => {
                let what = match (times, good.count) {
                    (1, count) => self.named(good.vnum, count),
                    (times, 0 | 1) => format!("{times} {}", self.name(good.vnum)),
                    (times, count) => format!("{times} × {}", self.named(good.vnum, count)),
                };
                let price = good.price.saturating_mul(times);
                (format!("Buy {what} for {} gold?", grouped(price)), "Buy")
            }
            Trade::Sell { vnum, count, .. } => {
                // What the shop pays is the server's; the item table says
                // what one piece sells for.
                let each = self
                    .items
                    .get(vnum)
                    .map_or(0, |info| info.record.sell_price);
                let text = if count > 1 {
                    format!(
                        "Sell {} at {} gold each?",
                        self.named(vnum, count),
                        grouped(each)
                    )
                } else {
                    format!("Sell {} for {} gold?", self.name(vnum), grouped(each))
                };
                (text, "Sell")
            }
            Trade::Close => ("Close your shop?".to_owned(), "Close"),
        }
    }

    /// The lines shown over a place of the shop: name, count, the item's
    /// values, price.
    fn tooltip(&self, cell: usize) -> Option<Vec<(String, Colour)>> {
        let place = u8::try_from(cell).ok()?;
        let good = self.goods.get(&place)?;
        if let Some(item) = self.stall.as_ref().and_then(|s| s.items.get(&place)) {
            let mut lines = item_lines(&self.items, item);
            lines.push(price_line(good.price));
            return Some(lines);
        }
        let mut lines = vec![(self.name(good.vnum), NAME_COLOUR)];
        if good.count > 1 {
            lines.push((format!("{} pieces", good.count), DETAIL_COLOUR));
        }
        lines.extend(value_lines(&self.items, good.vnum));
        lines.push(price_line(good.price));
        Some(lines)
    }

    /// Writes the open shop (titled `title`, its NPC's name, or the sign of a
    /// player's), the question
    /// and the tooltip into the windows. True when a shop opened since the
    /// last call: the inventory opens beside it.
    pub fn update(&mut self, ui: &mut Ui, world: &World, title: Option<String>) -> bool {
        self.bag.clone_from(&world.items);
        self.gold = world.points.get(&GOLD_POINT).copied().unwrap_or(0);
        let shop = world.shop.as_ref();
        let opened = shop.is_some_and(|shop| Some(shop.vid) != self.open);
        self.open = shop.map(|shop| shop.vid);
        match shop {
            Some(shop) => self.goods.clone_from(&shop.goods),
            None => self.goods.clear(),
        }
        self.stall = shop.and_then(|shop| shop.stall.clone());
        let me = world.me.as_ref().map(|me| me.vid);
        self.own = self.stall.is_some() && self.open == me;
        ui.set_visible(ids::SHOP, shop.is_some());
        let height = HEIGHT + if self.own { END_HEIGHT } else { 0.0 };
        let size = (Length::Px(WIDTH), Length::Px(height));
        ui.set_size(ids::SHOP, size);
        ui.set_visible(ids::SHOP_END, self.own);
        if opened {
            ui.raise(ids::SHOP);
            ui.set_text(ids::SHOP_TITLE, title.as_deref().unwrap_or("Shop"));
        }
        ui.clear_slots(ids::SHOP_GOODS);
        for (place, good) in &self.goods {
            if *place < SHOP_PLACES {
                let shown = self.slot_item(good.vnum, good.count);
                ui.set_slot(ids::SHOP_GOODS, usize::from(*place), Some(shown));
            }
        }

        // The question goes with the shop, or with what it asks about.
        if let Some(asked) = self.asking
            && (shop.is_none() || !self.still_there(asked))
        {
            self.asking = None;
        }
        let question = self.asking.map(|asked| self.question(asked));
        if question.is_some() && !ui.is_visible(ids::TRADE) {
            ui.put_home(ids::TRADE);
            ui.raise(ids::TRADE);
        }
        ui.set_visible(ids::TRADE, question.is_some());
        if let Some((text, button)) = question {
            ui.set_text(ids::TRADE_TEXT, &text);
            ui.set_text(ids::TRADE_YES, button);
        }
        if let Some(lines) = ui
            .hovered_slot()
            .filter(|(id, _)| *id == ids::SHOP_GOODS)
            .and_then(|(_, cell)| self.tooltip(cell))
        {
            ui.set_tooltip(lines);
        }
        opened
    }
}

/// A line of ours in the chat, in the colour of the server's information.
fn notice(ui: &mut Ui, text: &str) {
    ui.push_line(ids::CHAT_LOG, text, chat_colour(ChatKind::Info));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interface::{GAME, INVENTORY, SHOP, SKIN};
    use m2_core::{Entity, Me, MoveKind, Shop, Track};
    use m2_formats::script::item_list::ItemLine;
    use m2_formats::{ItemRecord, RawStr};
    use m2_ui::{Fonts, Layout, Skins};

    const ME: u32 = 1;
    const SHOPKEEPER: u32 = 2;

    fn ui() -> Ui {
        let mut ui = Ui::new(Skins::parse(SKIN).unwrap(), Fonts::empty());
        for layout in [GAME, INVENTORY, SHOP] {
            ui.add(&Layout::parse(layout).unwrap()).unwrap();
        }
        ui.layout(1280.0, 800.0);
        ui
    }

    fn items() -> Items {
        let record = |vnum, name: &str, size, sell_price| ItemRecord {
            vnum,
            locale_name: RawStr::from(name),
            size,
            sell_price,
            ..ItemRecord::default()
        };
        let line = |vnum, icon: &str| ItemLine {
            vnum,
            kind: RawStr::from("ETC"),
            icon: RawStr::from(icon),
            model: None,
        };
        Items::new(
            vec![
                record(10, "Sword+0", 2, 100),
                record(27001, "Red Potion (S)", 1, 12),
            ],
            &[
                line(10, "icon/item/00010.tga"),
                line(27001, "icon/item/27001.tga"),
            ],
        )
    }

    fn entity(vid: u32, kind: EntityKind, at: Point) -> Entity {
        Entity {
            vid,
            kind,
            race: 3,
            track: Track::still(at, Millis(0)),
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
        }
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

    /// Alice at the origin with 200 gold, potions in slot 3 and a sword
    /// worn; the shopkeeper 2 m east, its shop open: potions for 50 in
    /// place 0, a sword for 1,000 in place 5.
    fn world() -> World {
        let mut world = World {
            me: Some(Me {
                vid: ME,
                name: "Alice".to_owned(),
                class: 3,
                empire: m2_core::Empire::Chunjo,
                position: (0, 0, 0),
            }),
            ..World::default()
        };
        world
            .entities
            .insert(ME, entity(ME, EntityKind::Player, Point::new(0, 0)));
        world.entities.insert(
            SHOPKEEPER,
            entity(SHOPKEEPER, EntityKind::Npc, Point::new(200, 0)),
        );
        world.points.insert(GOLD_POINT, 200);
        world.items.insert((Window::Inventory, 3), item(27001, 5));
        world.items.insert((Window::Inventory, 94), item(10, 1));
        let goods = [
            (
                0,
                ShopGood {
                    vnum: 27001,
                    price: 50,
                    count: 5,
                },
            ),
            (
                5,
                ShopGood {
                    vnum: 10,
                    price: 1_000,
                    count: 1,
                },
            ),
        ];
        world.shop = Some(Shop {
            vid: SHOPKEEPER,
            stall: None,
            goods: goods.into_iter().collect(),
        });
        world
    }

    fn window() -> ShopWindow {
        let mut window = ShopWindow::new();
        window.set_items(items());
        window
    }

    #[test]
    fn we_walk_up_to_an_npc_then_talk_to_it() {
        let mut world = world();
        world.entities.get_mut(&SHOPKEEPER).unwrap().track =
            Track::still(Point::new(1_000, 0), Millis(0));
        let mut talker = Talker::default();
        talker.go_to(SHOPKEEPER);
        let walk = Command::MoveTo {
            path: vec![Point::new(950, 0)],
        };
        assert_eq!(talker.frame(&world, Millis(0), None), vec![walk]);
        // In reach: talk.
        world.entities.get_mut(&ME).unwrap().track = Track::still(Point::new(800, 0), Millis(0));
        assert_eq!(
            talker.frame(&world, Millis(10), None),
            vec![Command::Talk { vid: SHOPKEEPER }]
        );
        assert_eq!(talker.npc(), None);
        // Gone: nothing.
        talker.go_to(77);
        assert!(talker.frame(&world, Millis(20), None).is_empty());
        assert_eq!(talker.npc(), None);
        // An item dropped onto it: in reach, ask about upgrading it; once.
        talker.go_to_upgrade(SHOPKEEPER, 3);
        assert_eq!(
            talker.frame(&world, Millis(30), None),
            vec![Command::GiveItem {
                vid: SHOPKEEPER,
                slot: 3
            }]
        );
        talker.go_to(SHOPKEEPER);
        assert_eq!(
            talker.frame(&world, Millis(40), None),
            vec![Command::Talk { vid: SHOPKEEPER }]
        );
    }

    /// [`world`] with the shop a player's, numbered 7: a sword with a stone in
    /// it for 100 in place 5, and potions in place 0 for 50.
    fn stall_world(vid: u32) -> World {
        let mut world = world();
        let sword = Item {
            sockets: [28_430, 1, 0],
            ..item(10, 1)
        };
        let shop = world.shop.as_mut().unwrap();
        shop.vid = vid;
        shop.goods.get_mut(&5).unwrap().price = 100;
        shop.stall = Some(Stall {
            number: 7,
            items: [(0, item(27001, 5)), (5, sword)].into(),
        });
        world
    }

    #[test]
    fn a_players_shop_sells_each_good_once_and_buys_nothing() {
        let (mut ui, mut window) = (ui(), window());
        let mut world = stall_world(SHOPKEEPER);
        assert!(window.update(&mut ui, &world, Some("Wares".to_owned())));
        assert_eq!(ui.text(ids::SHOP_TITLE), Some("Wares"));
        assert!(!window.is_own() && !ui.is_visible(ids::SHOP_END));
        let good = window.good_at(0).unwrap().1;
        assert_eq!(window.most_times(0, good), 1, "four times for our gold");
        window.ask_buy(&mut ui, 5);
        window.update(&mut ui, &world, None);
        assert_eq!(ui.text(ids::TRADE_TEXT), Some("Buy Sword+0 for 100 gold?"));
        // Sold to somebody else meanwhile: the question goes.
        let mut sold = world.clone();
        sold.shop.as_mut().unwrap().goods.remove(&5);
        window.update(&mut ui, &sold, None);
        assert!(!ui.is_visible(ids::TRADE));
        window.update(&mut ui, &world, None);
        window.ask_buy(&mut ui, 5);
        assert_eq!(
            window.answer(&mut ui, true),
            vec![Command::Buy {
                position: 5,
                stall: Some(7)
            }]
        );
        // Another shop with the same there for as much, but another stone in
        // it: the question was about the first.
        window.ask_buy(&mut ui, 5);
        let mut other = world.clone();
        let stall = other.shop.as_mut().unwrap().stall.as_mut().unwrap();
        stall.number = 8;
        stall.items.get_mut(&5).unwrap().sockets = [1, 1, 0];
        window.update(&mut ui, &other, None);
        assert!(!ui.is_visible(ids::TRADE));
        assert_eq!(window.answer(&mut ui, true), vec![]);
        window.update(&mut ui, &world, None);
        // What the pointer is over is told as the item it is.
        let lines = window.tooltip(5).unwrap();
        let lines: Vec<&str> = lines.iter().map(|(line, _)| line.as_str()).collect();
        assert_eq!(lines.first(), Some(&"Sword+0"));
        assert_eq!(lines.last(), Some(&"Price: 100 gold"));
        window.ask_sell(&mut ui, 3, 5);
        assert_eq!(window.asking, None);
        let last = |ui: &Ui| ui.lines(ids::CHAT_LOG).last().copied().map(str::to_owned);
        assert_eq!(last(&ui).as_deref(), Some("Players' shops buy nothing."));
        window.ask_close();
        assert_eq!(window.asking, None);
        for (refusal, line) in [
            (ShopRefusal::Sold, "That is sold already."),
            (
                ShopRefusal::OwnerTooRich,
                "The owner of this shop cannot carry that much more gold.",
            ),
        ] {
            ShopWindow::refused(&mut ui, refusal);
            assert_eq!(last(&ui).as_deref(), Some(line));
        }
        world.shop = None;
        window.update(&mut ui, &world, None);
        assert!(!ui.is_visible(ids::SHOP));
    }

    #[test]
    fn our_own_shop_is_closed_from_its_window() {
        let (mut ui, mut window) = (ui(), window());
        let mut world = stall_world(ME);
        window.update(&mut ui, &world, None);
        assert!(window.is_own() && ui.is_visible(ids::SHOP_END));
        ui.layout(1280.0, 800.0);
        let (goods, end) = (ids::SHOP_GOODS, ids::SHOP_END);
        let below = |ui: &Ui| ui.rect(end).unwrap().y - ui.rect(goods).unwrap().bottom();
        assert!(below(&ui) >= 0.0, "its button is clear of the goods");
        // It sells us nothing.
        window.ask_buy(&mut ui, 0);
        assert_eq!(window.asking, None);
        window.ask_close();
        window.update(&mut ui, &world, None);
        assert_eq!(ui.text(ids::TRADE_TEXT), Some("Close your shop?"));
        assert_eq!(ui.text(ids::TRADE_YES), Some("Close"));
        assert_eq!(window.answer(&mut ui, false), vec![]);
        window.ask_close();
        assert_eq!(window.answer(&mut ui, true), vec![Command::CloseStall]);
        // An NPC's in its place, or none: so goes the question.
        window.ask_close();
        window.update(&mut ui, &super::tests::world(), None);
        assert!(!ui.is_visible(ids::TRADE));
        window.update(&mut ui, &world, None);
        window.ask_close();
        world.shop = None;
        window.update(&mut ui, &world, None);
        assert!(!ui.is_visible(ids::TRADE) && !window.is_own());
        // An NPC's is as tall as ever.
        window.update(&mut ui, &super::tests::world(), None);
        ui.layout(1280.0, 800.0);
        assert_eq!(ui.rect(ids::SHOP).unwrap().h, HEIGHT);
        assert!(!ui.is_visible(ids::SHOP_END));
    }

    #[test]
    fn the_shop_closes_when_we_walk_away() {
        let mut world = world();
        assert!(!walked_away(&world, Millis(0)));
        world.entities.get_mut(&ME).unwrap().track = Track::still(Point::new(-900, 0), Millis(0));
        assert!(walked_away(&world, Millis(0)), "11 m from the shopkeeper");
        world.entities.remove(&SHOPKEEPER);
        assert!(walked_away(&world, Millis(0)), "the shopkeeper left");
        world.shop = None;
        assert!(!walked_away(&world, Millis(0)), "no shop");
        let tried = BTreeSet::new();
        let world = self::world();
        assert_eq!(
            nearest_npc(&world, Point::new(0, 0), Millis(0), &tried),
            Some(SHOPKEEPER)
        );
        assert_eq!(
            nearest_npc(&world, Point::new(0, 0), Millis(0), &[SHOPKEEPER].into()),
            None
        );
    }

    #[test]
    fn the_window_shows_the_goods_and_their_prices() {
        let (mut ui, mut window) = (ui(), window());
        assert!(window.update(&mut ui, &world(), Some("General Store".to_owned())));
        assert!(!window.update(&mut ui, &world(), None), "opened once");
        assert!(ui.is_visible(ids::SHOP));
        assert_eq!(ui.text(ids::SHOP_TITLE), Some("General Store"));
        assert_eq!(
            ui.slot(ids::SHOP_GOODS, 0),
            Some(&SlotItem {
                icon: "icon/item/27001.tga".to_owned(),
                name: "Red Potion (S)".to_owned(),
                count: 5,
                height: 1,
                dimmed: false,
                pending: false,
                cooldown: None,
            })
        );
        assert_eq!(ui.slot(ids::SHOP_GOODS, 5).map(|s| s.height), Some(2));
        assert_eq!(ui.slot(ids::SHOP_GOODS, 1), None);
        let lines = |cell| -> Vec<String> {
            window
                .tooltip(cell)
                .unwrap_or_default()
                .into_iter()
                .map(|(text, _)| text)
                .collect()
        };
        assert_eq!(lines(0), ["Red Potion (S)", "5 pieces", "Price: 50 gold"]);
        assert_eq!(lines(5), ["Sword+0", "Price: 1,000 gold"]);
        // Closed by the session: the window goes.
        let mut closed = world();
        closed.shop = None;
        window.update(&mut ui, &closed, None);
        assert!(!ui.is_visible(ids::SHOP));
        assert!(!window.is_open());
    }

    #[test]
    fn buying_asks_first_and_says_what_stands_in_the_way() {
        let (mut ui, mut window) = (ui(), window());
        window.update(&mut ui, &world(), None);
        window.ask_buy(&mut ui, 0);
        window.update(&mut ui, &world(), None);
        assert!(ui.is_visible(ids::TRADE));
        assert_eq!(
            ui.text(ids::TRADE_TEXT),
            Some("Buy 5 Red Potion (S) for 50 gold?")
        );
        assert_eq!(ui.text(ids::TRADE_YES), Some("Buy"));
        assert_eq!(
            window.answer(&mut ui, true),
            [Command::Buy {
                position: 0,
                stall: None
            }]
        );
        assert!(!ui.is_visible(ids::TRADE));
        // Cancel and Escape buy nothing.
        window.ask_buy(&mut ui, 0);
        assert_eq!(window.answer(&mut ui, false), []);
        window.ask_buy(&mut ui, 0);
        assert!(window.cancel_question(&mut ui));
        assert_eq!(window.answer(&mut ui, true), []);
        // Too dear, an empty place: no question.
        window.ask_buy(&mut ui, 5);
        window.ask_buy(&mut ui, 7);
        assert_eq!(window.answer(&mut ui, true), []);
        assert_eq!(ui.lines(ids::CHAT_LOG), ["You do not have enough gold."]);
        // A full bag: no room for the potions.
        let mut full = world();
        for slot in 0..BAG_SLOTS {
            full.items.insert((Window::Inventory, slot), item(27001, 1));
        }
        window.update(&mut ui, &full, None);
        window.ask_buy(&mut ui, 0);
        assert_eq!(window.answer(&mut ui, true), []);
        assert_eq!(
            ui.lines(ids::CHAT_LOG).last().copied(),
            Some("There is no room in your bag.")
        );
    }

    #[test]
    fn the_bag_has_room_for_tall_items_on_one_page() {
        let (mut ui, mut window) = (ui(), window());
        // Every cell of both pages full but the last two rows' first
        // column of the second page: room for a sword (2 high), not for
        // something 3 high.
        let mut world = world();
        world.items.clear();
        for slot in 0..BAG_SLOTS {
            if slot != 80 && slot != 85 {
                world
                    .items
                    .insert((Window::Inventory, slot), item(27001, 1));
            }
        }
        window.update(&mut ui, &world, None);
        assert_eq!([1, 2, 3].map(|height| window.places(height)), [2, 1, 0]);
        // A sword in slot 80 takes slot 85 too.
        world.items.insert((Window::Inventory, 80), item(10, 1));
        window.update(&mut ui, &world, None);
        assert_eq!(window.places(1), 0);
        // An empty bag: 90 of one cell; of three cells, three rows a page.
        world.items.clear();
        window.update(&mut ui, &world, None);
        assert_eq!([1, 2, 3].map(|height| window.places(height)), [90, 40, 30]);
    }

    #[test]
    fn a_good_is_bought_several_times_after_asking_once() {
        let (mut ui, mut window) = (ui(), window());
        window.update(&mut ui, &world(), None);
        // 200 gold: four times 50.
        let (position, good) = window.good_at(0).unwrap();
        assert_eq!(window.most_times(position, good), 4);
        window.ask_buy_times(&mut ui, position, good, 3);
        window.update(&mut ui, &world(), None);
        assert_eq!(
            ui.text(ids::TRADE_TEXT),
            Some("Buy 3 × 5 Red Potion (S) for 150 gold?")
        );
        assert_eq!(
            window.answer(&mut ui, true),
            vec![
                Command::Buy {
                    position: 0,
                    stall: None
                };
                3
            ]
        );
        // Our gold went meanwhile.
        window.ask_buy_times(&mut ui, position, good, 5);
        assert_eq!(window.answer(&mut ui, true), []);
        assert_eq!(ui.lines(ids::CHAT_LOG), ["You do not have enough gold."]);
        // One at a time, and with much gold: as the bag takes them, at most
        // 50 at once.
        let single = ShopGood { count: 1, ..good };
        let mut rich = world();
        rich.points.insert(GOLD_POINT, 1_000_000);
        rich.shop.as_mut().unwrap().goods.insert(0, single);
        window.update(&mut ui, &rich, None);
        assert_eq!(window.most_times(0, single), 50);
        assert_eq!(window.most_times(0, good), 0, "no longer what lies there");
        window.ask_buy_times(&mut ui, 0, single, 2);
        window.update(&mut ui, &rich, None);
        assert_eq!(
            ui.text(ids::TRADE_TEXT),
            Some("Buy 2 Red Potion (S) for 100 gold?")
        );
        // The sword is two cells tall: four in each column of nine cells,
        // the potions in one of the cells left over.
        let sword = window.good_at(5).unwrap().1;
        assert_eq!(window.most_times(5, sword), 40);
    }

    #[test]
    fn stacks_make_room_for_what_we_buy() {
        let (mut ui, mut window) = (ui(), window());
        let mut stackable = items().get(27_001).unwrap().record.clone();
        stackable.flags = m2_content::STACKABLE;
        window.set_items(Items::new(vec![stackable], &[]));
        // Every slot full of potions, one stack 7 short of full.
        let mut world = world();
        world.points.insert(GOLD_POINT, 1_000_000);
        for slot in 0..BAG_SLOTS {
            let count = if slot == 40 { 193 } else { MAX_STACK };
            world
                .items
                .insert((Window::Inventory, slot), item(27_001, count));
        }
        window.update(&mut ui, &world, None);
        assert_eq!(window.room(27_001), 7);
        let (position, good) = window.good_at(0).unwrap();
        assert_eq!(window.most_times(position, good), 1, "five at a time");
        window.ask_buy(&mut ui, 0);
        assert_eq!(
            window.answer(&mut ui, true),
            [Command::Buy {
                position: 0,
                stall: None
            }]
        );
        // Not onto a stack whose sockets hold something.
        let short = (Window::Inventory, 40);
        world.items.get_mut(&short).unwrap().sockets = [0, 0, 1];
        window.update(&mut ui, &world, None);
        assert_eq!(window.room(27_001), 0);
        world.items.get_mut(&short).unwrap().sockets = [0; 3];
        // A free slot more takes a stack.
        world.items.remove(&(Window::Inventory, 3));
        window.update(&mut ui, &world, None);
        assert_eq!(window.room(27_001), 207);
        assert_eq!(window.most_times(position, good), 41);
    }

    #[test]
    fn selling_asks_first() {
        let (mut ui, mut window) = (ui(), window());
        window.update(&mut ui, &world(), None);
        window.ask_sell(&mut ui, 3, 5);
        window.update(&mut ui, &world(), None);
        assert_eq!(
            ui.text(ids::TRADE_TEXT),
            Some("Sell 5 Red Potion (S) at 12 gold each?")
        );
        assert_eq!(ui.text(ids::TRADE_YES), Some("Sell"));
        assert_eq!(
            window.answer(&mut ui, true),
            [Command::Sell {
                slot: 3,
                count: Some(5)
            }]
        );
        assert_eq!(window.take_sounds(), [InterfaceSound::Gold]);
        // Part of the stack.
        window.ask_sell(&mut ui, 3, 1);
        window.update(&mut ui, &world(), None);
        assert_eq!(
            ui.text(ids::TRADE_TEXT),
            Some("Sell Red Potion (S) for 12 gold?")
        );
        assert_eq!(
            window.answer(&mut ui, true),
            [Command::Sell {
                slot: 3,
                count: Some(1)
            }]
        );
        // A worn item: take it off first.
        window.ask_sell(&mut ui, 94, 1);
        assert_eq!(window.answer(&mut ui, true), []);
        assert_eq!(ui.lines(ids::CHAT_LOG), ["Take it off before selling it."]);
        // The item went meanwhile: the question goes too.
        window.ask_sell(&mut ui, 3, 5);
        let mut sold = world();
        sold.items.remove(&(Window::Inventory, 3));
        window.update(&mut ui, &sold, None);
        assert!(!ui.is_visible(ids::TRADE));
        assert_eq!(window.answer(&mut ui, true), []);
    }
}
