//! A trade with another player in `openm2 play` (`docs/specs/ui.md`,
//! "Trading"; `docs/specs/protocol/openm2/trades.md`): the question of one
//! who asks for it, and the window with what each side gives. The server has
//! the last word: the window shows the trade as it last told it.
//!
//! - An item of the bag, or part of a stack, put onto our side goes in; a
//!   right click on it in the bag puts it at the first free place. A click on
//!   one of ours takes it back.
//! - A click on our gold there asks how much to give (`amount.rs`).
//! - Accept accepts what the window shows; whatever either side changes
//!   after that takes it back. Once both accepted, both sides change hands.
//! - The X and Escape close the trade.
//! - An item let go over a player in the world asks that player to trade,
//!   and goes in as the trade opens.

use m2_assets::folder::InterfaceSound;
use m2_assets::items::Items;
use m2_core::{
    BAG_SLOTS, Command, Event, GOLD_POINT, Item, TRADE_COLUMNS, TRADE_PLACES, Trade, TradeEnd,
    TradeItem, TradeNotice, TradeSide, Window, World,
};
use m2_ui::{Colour, SlotItem, Ui};

use crate::ground::item_name;
use crate::interface::{ids, printable};
use crate::inventory::{Carried, grouped, item_lines};
use crate::item_sounds;

/// What was let go over a player in the world: it goes in once the trade
/// with that player opens.
#[derive(Debug, Clone, PartialEq, Eq)]
struct First {
    /// The player, and its name, which the notices about our request say.
    vid: u32,
    name: String,
    what: Carried,
    /// The item as it lay in its slot then: `None` for gold.
    item: Option<Item>,
}

impl First {
    /// Whether we still have it: that very item, not another like it that
    /// lies there by now.
    fn is_there(&self, world: &World) -> bool {
        match self.what {
            Carried::Item { slot, vnum, count } => {
                let now = world.items.get(&(Window::Inventory, slot));
                now.zip(self.item.as_ref()).is_some_and(|(now, then)| {
                    now.vnum == vnum
                        && now.count >= count
                        && now.sockets == then.sockets
                        && now.bonuses == then.bonuses
                })
            }
            Carried::Gold(gold) => {
                let has = world.points.get(&GOLD_POINT).copied().unwrap_or(0);
                gold <= has
            }
        }
    }
}

/// The trade window's state between frames.
pub(crate) struct TradingWindow {
    items: Items,
    /// The trade as last shown.
    trade: Option<Trade>,
    /// Who the question is about, while it is shown.
    question: Option<String>,
    first: Option<First>,
    /// What was heard, not taken yet.
    sounds: Vec<InterfaceSound>,
}

/// What one update of the window asks for.
#[derive(Debug, Default)]
pub(crate) struct Opened {
    /// A trade opened: the inventory opens beside it.
    pub opened: bool,
    /// What goes in at once.
    pub command: Option<Command>,
}

impl TradingWindow {
    pub fn new() -> Self {
        Self {
            items: Items::default(),
            trade: None,
            question: None,
            first: None,
            sounds: Vec::new(),
        }
    }

    /// The asset folder's items (names, sizes, icons).
    pub fn set_items(&mut self, items: Items) {
        self.items = items;
    }

    /// What putting items in sounded like since the last call.
    pub fn take_sounds(&mut self) -> Vec<InterfaceSound> {
        std::mem::take(&mut self.sounds)
    }

    /// Forgets the game (on leaving it).
    pub fn reset(&mut self, ui: &mut Ui) {
        self.trade = None;
        self.question = None;
        self.first = None;
        ui.set_visible(ids::TRADING, false);
        ui.set_visible(ids::TRADING_QUESTION, false);
    }

    /// True while a trade is shown.
    pub fn is_open(&self) -> bool {
        self.trade.is_some()
    }

    /// Escape on the question: No. What to send, if it was shown.
    pub fn cancel_question(&mut self, ui: &mut Ui) -> Option<Command> {
        self.answer(ui, false)
    }

    fn answer(&mut self, ui: &mut Ui, accept: bool) -> Option<Command> {
        let name = self.question.take()?;
        ui.set_visible(ids::TRADING_QUESTION, false);
        Some(Command::AnswerTrade { name, accept })
    }

    /// A click on one of the windows' buttons, with the command to send;
    /// `None` if it was not one of theirs.
    pub fn clicked(&mut self, ui: &mut Ui, id: &str) -> Option<Option<Command>> {
        Some(match id {
            ids::TRADING_ACCEPT => self
                .trade
                .as_ref()
                .filter(|trade| !trade.ours.accepted)
                .map(|trade| Command::AcceptTrade { turn: trade.turn }),
            ids::TRADING_CLOSE => self.trade.as_ref().map(|_| Command::CloseTrade),
            ids::TRADING_QUESTION_YES | ids::TRADING_QUESTION_NO => {
                self.answer(ui, id == ids::TRADING_QUESTION_YES)
            }
            _ => return None,
        })
    }

    /// The gold on our side, while a trade is open.
    pub fn our_gold(&self) -> Option<u32> {
        self.trade.as_ref().map(|trade| trade.ours.gold)
    }

    /// What the pointer carried is put at `cell` of our side, or at the
    /// first place with room when that has none; what stands in the way goes
    /// into the chat.
    pub fn put(&mut self, ui: &mut Ui, what: Carried, cell: Option<usize>) -> Option<Command> {
        let trade = self.trade.as_ref()?;
        let (slot, vnum, count) = match what {
            Carried::Gold(gold) => return Some(Command::OfferGold { gold }),
            Carried::Item { slot, vnum, count } => (slot, vnum, count),
        };
        if slot >= BAG_SLOTS {
            notice(ui, "Take it off before trading it.");
            return None;
        }
        if trade.holds(slot) {
            notice(ui, "That is in your trade.");
            return None;
        }
        let height = self.height(vnum);
        let fits = |place: &u8| self.fits(&trade.ours, *place, height);
        let place = cell
            .and_then(|cell| u8::try_from(cell).ok())
            .filter(|place| fits(place))
            .or_else(|| (0..TRADE_PLACES).find(|place| fits(place)));
        let Some(place) = place else {
            notice(ui, "There is no more room in the trade.");
            return None;
        };
        self.sounds.push(item_sounds::put_down(&self.items, vnum));
        Some(Command::OfferItem {
            slot,
            count: Some(count),
            place,
        })
    }

    /// The item of ours that covers `cell` is taken back.
    pub fn take_back(&mut self, cell: usize) -> Option<Command> {
        let cell = u8::try_from(cell).ok()?;
        let trade = self.trade.as_ref()?;
        let (place, vnum) = self.covering(&trade.ours, cell)?;
        self.sounds.push(item_sounds::put_down(&self.items, vnum));
        Some(Command::TakeBackItem { place })
    }

    /// A right click on the item in `slot` of the bag while we trade: it
    /// goes in, or comes back.
    pub fn toggle(&mut self, ui: &mut Ui, slot: u16, vnum: u32, count: u8) -> Option<Command> {
        let ours = &self.trade.as_ref()?.ours;
        let place = ours.items.iter().find(|(_, item)| item.slot == slot);
        match place.map(|(place, _)| usize::from(*place)) {
            Some(cell) => self.take_back(cell),
            None => self.put(ui, Carried::Item { slot, vnum, count }, None),
        }
    }

    /// `what` was let go over player `vid` in the world: into the trade with
    /// it, if there is one, else we ask it to trade.
    pub fn drop_on(
        &mut self,
        ui: &mut Ui,
        world: &World,
        vid: u32,
        what: Carried,
    ) -> Option<Command> {
        if self.trade.as_ref().is_some_and(|trade| trade.vid == vid) {
            return self.put(ui, what, None);
        }
        if self.trade.is_some() {
            return None;
        }
        if matches!(what, Carried::Item { slot, .. } if slot >= BAG_SLOTS) {
            notice(ui, "Take it off before trading it.");
            return None;
        }
        let item = match what {
            Carried::Item { slot, .. } => world.items.get(&(Window::Inventory, slot)).cloned(),
            Carried::Gold(_) => None,
        };
        let info = world.entities.get(&vid).and_then(|e| e.info.as_ref());
        let name = info.map(|info| info.name.clone());
        self.first = Some(First {
            vid,
            name: name.unwrap_or_default(),
            what,
            item,
        });
        Some(Command::AskToTrade { vid })
    }

    /// A request that came to nothing: what was let go over that player
    /// stays in the bag. A notice about another player's changes nothing;
    /// one that names nobody is about the last request we made.
    pub fn on_event(&mut self, event: &Event) {
        if let Event::TradeNotice { name, notice } = event
            && !matches!(notice, TradeNotice::Sent | TradeNotice::Ended)
        {
            self.first
                .take_if(|first| name.is_empty() || first.name == *name);
        }
    }

    /// Cells an item takes on a side, from the top.
    fn height(&self, vnum: u32) -> u8 {
        let info = self.items.get(vnum);
        info.map_or(1, |info| info.record.size.clamp(1, 3))
    }

    /// The item of `side` that covers `cell`: its place and its number.
    fn covering(&self, side: &TradeSide, cell: u8) -> Option<(u8, u32)> {
        side.items.iter().find_map(|(place, item)| {
            let mut covers = (0..self.height(item.vnum)).map(|row| place + row * TRADE_COLUMNS);
            covers
                .any(|covered| covered == cell)
                .then_some((*place, item.vnum))
        })
    }

    /// Whether an item `height` cells tall has room at `place` of `side`.
    fn fits(&self, side: &TradeSide, place: u8, height: u8) -> bool {
        (0..height).all(|row| {
            let cell = place.saturating_add(row * TRADE_COLUMNS);
            cell < TRADE_PLACES && self.covering(side, cell).is_none()
        })
    }

    fn slot_item(&self, item: &TradeItem) -> SlotItem {
        let icon = self
            .items
            .get(item.vnum)
            .and_then(|info| info.icon.as_deref())
            .map(|path| String::from_utf8_lossy(path).into_owned())
            .unwrap_or_default();
        SlotItem {
            icon,
            name: item_name(Some(&self.items), item.vnum),
            count: u32::from(item.count),
            height: u16::from(self.height(item.vnum)),
            dimmed: false,
            pending: false,
            cooldown: None,
        }
    }

    /// The lines over an item of either side.
    fn tooltip(&self, ui: &Ui) -> Option<Vec<(String, Colour)>> {
        let trade = self.trade.as_ref()?;
        let (id, cell) = ui.hovered_slot()?;
        let side = match id {
            ids::TRADING_OURS => &trade.ours,
            ids::TRADING_THEIRS => &trade.theirs,
            _ => return None,
        };
        let (place, _) = self.covering(side, u8::try_from(cell).ok()?)?;
        let item = side.items.get(&place)?;
        let item = Item {
            vnum: item.vnum,
            count: item.count,
            flags: 0,
            anti_flags: 0,
            sockets: item.sockets,
            bonuses: item.bonuses.clone(),
        };
        Some(item_lines(&self.items, &item))
    }

    /// Writes the trade into its window, the tooltip under the pointer, and
    /// the question of who has waited longest.
    pub fn update(&mut self, ui: &mut Ui, world: &World) -> Opened {
        self.update_question(ui, world);
        let opened = self.trade.is_none() && world.trade.is_some();
        let turn = |trade: &Option<Trade>| trade.as_ref().map(|trade| trade.turn);
        if turn(&self.trade) != turn(&world.trade) {
            // Held down over what the window showed before: no click on what
            // it shows now.
            ui.unpress(ids::TRADING_ACCEPT);
        }
        self.trade.clone_from(&world.trade);
        ui.set_visible(ids::TRADING, self.trade.is_some());
        let Some(trade) = self.trade.clone() else {
            return Opened::default();
        };
        if opened {
            ui.put_home(ids::TRADING);
            ui.raise(ids::TRADING);
        }
        let name = printable(&trade.name);
        ui.set_text(ids::TRADING_TITLE, &format!("Trade with {name}"));
        ui.set_text(ids::TRADING_THEIR_NAME, &name);
        for (side, grid, gold, light) in [
            (
                &trade.ours,
                ids::TRADING_OURS,
                ids::TRADING_OUR_GOLD,
                ids::TRADING_OUR_LIGHT,
            ),
            (
                &trade.theirs,
                ids::TRADING_THEIRS,
                ids::TRADING_THEIR_GOLD,
                ids::TRADING_THEIR_LIGHT,
            ),
        ] {
            ui.clear_slots(grid);
            for (place, item) in &side.items {
                ui.set_slot(grid, usize::from(*place), Some(self.slot_item(item)));
            }
            ui.set_text(gold, &grouped(side.gold));
            let look = if side.accepted {
                "trade_light_on"
            } else {
                "trade_light_off"
            };
            ui.set_look(light, look);
        }
        let state = if trade.theirs.accepted {
            "Accepted"
        } else {
            ""
        };
        ui.set_text(ids::TRADING_THEIR_STATE, state);
        ui.set_latched(ids::TRADING_ACCEPT, trade.ours.accepted);
        if let Some(lines) = self.tooltip(ui) {
            ui.set_tooltip(lines);
        }
        // What was let go over the player goes in, if it is still there.
        let first = self.first.take_if(|_| opened);
        let command = first
            .filter(|first| first.vid == trade.vid)
            .filter(|first| first.is_there(world))
            .and_then(|first| self.put(ui, first.what, None));
        Opened { opened, command }
    }

    fn update_question(&mut self, ui: &mut Ui, world: &World) {
        // One that ended takes its question away.
        if let Some(name) = &self.question
            && !world.trade_asks.contains(name)
        {
            self.question = None;
            ui.set_visible(ids::TRADING_QUESTION, false);
            // What is held down was for that one, not for the next.
            ui.unpress(ids::TRADING_QUESTION_YES);
            ui.unpress(ids::TRADING_QUESTION_NO);
        }
        if self.question.is_none()
            && let Some(name) = world.trade_asks.first()
        {
            let text = format!("{} asks to trade with you.", printable(name));
            ui.set_text(ids::TRADING_QUESTION_TEXT, &text);
            ui.put_home(ids::TRADING_QUESTION);
            ui.set_visible(ids::TRADING_QUESTION, true);
            ui.raise(ids::TRADING_QUESTION);
            self.question = Some(name.clone());
        }
    }
}

/// A line of the client's own in the chat.
fn notice(ui: &mut Ui, line: &str) {
    let colour = crate::interface::chat_colour(m2_core::ChatKind::Info);
    ui.push_line(ids::CHAT_LOG, line, colour);
}

/// The chat line for what became of a request to trade or of our trade, with
/// names as `show` writes them; none for what a window shows by itself.
pub(crate) fn trade_line(event: &Event, show: impl Fn(&str) -> String) -> Option<String> {
    Some(match event {
        Event::TradeOpened { name } => format!("You trade with {}.", show(name)),
        Event::TradeEnded { name, end } => {
            let name = show(name);
            match end {
                TradeEnd::Done => format!("Your trade with {name} is done."),
                TradeEnd::Closed => format!("You closed the trade with {name}."),
                TradeEnd::ClosedThere => format!("{name} closed the trade."),
                TradeEnd::Apart => format!("Your trade is over: {name} is too far away."),
                TradeEnd::Died => format!("Your trade with {name} is over: one of you died."),
                TradeEnd::Other(why) => format!("Your trade with {name} is over ({why})."),
            }
        }
        Event::TradeChanged { taken_back: true } => {
            "They changed the trade: accept it again if you agree.".to_owned()
        }
        Event::TradeNotice { name, notice } => notice_line(&show(name), *notice),
        _ => return None,
    })
}

fn notice_line(name: &str, notice: TradeNotice) -> String {
    match notice {
        TradeNotice::Sent => format!("You asked {name} to trade: waiting for an answer."),
        TradeNotice::NotFound => "That player is not here.".to_owned(),
        TradeNotice::TooFar => format!("{name} is too far away to trade."),
        TradeNotice::Busy => format!("{name} cannot trade now."),
        TradeNotice::TooMany => "Too many requests to trade: wait a little.".to_owned(),
        TradeNotice::Declined => format!("{name} does not want to trade."),
        TradeNotice::Unanswered => format!("{name} did not answer."),
        TradeNotice::Ended => format!("The request of {name} has ended."),
        TradeNotice::NotThis => "This item cannot be traded.".to_owned(),
        TradeNotice::NoRoom => format!("Your bag has no room for what {name} gives."),
        TradeNotice::NoRoomThere => format!("The bag of {name} has no room for what you give."),
        TradeNotice::TooRich => "You cannot carry that much gold.".to_owned(),
        TradeNotice::TooRichThere => format!("{name} cannot carry that much gold."),
        TradeNotice::Gone => "You no longer have all you put into the trade.".to_owned(),
        TradeNotice::GoneThere => {
            format!("{name} no longer has all that was put into the trade.")
        }
        TradeNotice::Refused => format!("{name} takes no requests to trade."),
        TradeNotice::Other(notice) => format!("Trade, {name}: {notice}."),
    }
}

#[cfg(test)]
mod tests {
    use m2_core::{Empire, Entity, EntityInfo, EntityKind, Millis, MoveKind, Point, Track};
    use m2_formats::ItemRecord;
    use m2_ui::{Fonts, Layout, Skins, UiEvent};

    use super::*;
    use crate::interface::{GAME, INVENTORY, SKIN, TRADING};

    const BLADE: u32 = 19;
    const POTION: u32 = 27_001;

    fn ui() -> Ui {
        let mut ui = Ui::new(Skins::parse(SKIN).unwrap(), Fonts::empty());
        for layout in [GAME, INVENTORY, TRADING] {
            ui.add(&Layout::parse(layout).unwrap()).unwrap();
        }
        ui.layout(1280.0, 800.0);
        ui
    }

    fn window() -> TradingWindow {
        let record = |vnum, name: &str, size| ItemRecord {
            vnum,
            locale_name: name.into(),
            size,
            ..ItemRecord::default()
        };
        let mut window = TradingWindow::new();
        let records = vec![
            record(BLADE, "Long Blade", 3),
            record(POTION, "Red Drop", 1),
        ];
        window.set_items(Items::new(records, &[]));
        window
    }

    fn item(slot: u16, vnum: u32, count: u8) -> TradeItem {
        TradeItem {
            slot,
            vnum,
            count,
            sockets: [0; 3],
            bonuses: Vec::new(),
        }
    }

    fn trade(turn: u32, ours: TradeSide, theirs: TradeSide) -> Trade {
        Trade {
            vid: 9,
            name: "Bob".to_owned(),
            turn,
            ours,
            theirs,
        }
    }

    fn side(gold: u32, accepted: bool, items: &[(u8, TradeItem)]) -> TradeSide {
        TradeSide {
            gold,
            accepted,
            items: items.iter().cloned().collect(),
        }
    }

    /// A world where we trade so, with a blade and potions in the bag.
    fn world(trade: Option<Trade>) -> World {
        let mut world = World {
            trade,
            ..World::default()
        };
        for (slot, vnum, count) in [(0, BLADE, 1), (1, POTION, 20)] {
            let item = Item {
                vnum,
                count,
                flags: 0,
                anti_flags: 0,
                sockets: [0; 3],
                bonuses: Vec::new(),
            };
            world.items.insert((Window::Inventory, slot), item);
        }
        world.points.insert(GOLD_POINT, 500);
        world.entities.insert(9, player(9, "Bob"));
        world
    }

    fn player(vid: u32, name: &str) -> Entity {
        Entity {
            vid,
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
            info: Some(EntityInfo {
                name: name.to_owned(),
                empire: Empire::Shinsoo,
                level: 20,
                guild: 0,
            }),
            mount: 0,
            skills: Vec::new(),
            line: None,
            fall: None,
            attacked: None,
            emote: None,
            stall: None,
        }
    }

    fn carried(slot: u16, vnum: u32, count: u8) -> Carried {
        Carried::Item { slot, vnum, count }
    }

    fn offer(slot: u16, count: u8, place: u8) -> Option<Command> {
        Some(Command::OfferItem {
            slot,
            count: Some(count),
            place,
        })
    }

    /// The pointer over the middle of a node.
    fn point_at(ui: &mut Ui, id: &str) {
        ui.layout(1280.0, 800.0);
        let rect = ui.rect(id).unwrap();
        ui.pointer_moved(rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);
    }

    #[test]
    fn the_window_shows_both_sides_and_who_accepted() {
        let (mut ui, mut window) = (ui(), window());
        assert!(!window.update(&mut ui, &world(None)).opened);
        assert!(!ui.is_visible(ids::TRADING));
        let ours = side(1_500, false, &[(1, item(0, BLADE, 1))]);
        let theirs = side(0, true, &[(4, item(0, POTION, 7))]);
        let world = world(Some(trade(3, ours, theirs)));
        assert!(window.update(&mut ui, &world).opened);
        assert!(!window.update(&mut ui, &world).opened);
        assert!(ui.is_visible(ids::TRADING) && window.is_open());
        assert_eq!(ui.text(ids::TRADING_TITLE), Some("Trade with Bob"));
        assert_eq!(ui.text(ids::TRADING_OUR_GOLD), Some("1,500"));
        assert_eq!(ui.text(ids::TRADING_THEIR_STATE), Some("Accepted"));
        let shown = |id, cell| ui.slot(id, cell).map(|s| (s.name.clone(), s.count));
        assert_eq!(
            shown(ids::TRADING_OURS, 1),
            Some(("Long Blade".to_owned(), 1))
        );
        assert_eq!(
            shown(ids::TRADING_THEIRS, 4),
            Some(("Red Drop".to_owned(), 7))
        );
        // The trade is over: the window goes.
        window.update(&mut ui, &World::default());
        assert!(!ui.is_visible(ids::TRADING) && !window.is_open());
    }

    #[test]
    fn items_go_where_they_are_put_or_where_there_is_room() {
        let (mut ui, mut window) = (ui(), window());
        let blade = carried(0, BLADE, 1);
        assert_eq!(window.put(&mut ui, blade, Some(0)), None, "no trade");
        let none = || side(0, false, &[]);
        window.update(&mut ui, &world(Some(trade(1, none(), none()))));
        // A blade has no room from the second row on: the first place it has.
        assert_eq!(window.put(&mut ui, blade, Some(2)), offer(0, 1, 2));
        assert_eq!(window.put(&mut ui, blade, Some(5)), offer(0, 1, 0));
        let ours = side(0, false, &[(0, item(0, BLADE, 1))]);
        window.update(&mut ui, &world(Some(trade(2, ours, none()))));
        let potions = carried(1, POTION, 5);
        // Every cell the blade covers is taken.
        for cell in [0, 4, 8] {
            assert_eq!(window.put(&mut ui, potions, Some(cell)), offer(1, 5, 1));
            assert_eq!(
                window.take_back(cell),
                Some(Command::TakeBackItem { place: 0 })
            );
        }
        assert_eq!(window.take_back(1), None);
        // Once in, it isn't put in again; what is worn never is.
        assert_eq!(window.put(&mut ui, blade, Some(1)), None);
        assert_eq!(window.put(&mut ui, carried(94, BLADE, 1), Some(1)), None);
        let lines = ui.lines(ids::CHAT_LOG);
        assert_eq!(
            lines,
            ["That is in your trade.", "Take it off before trading it."]
        );
        // A right click in the bag puts in, or takes back.
        assert_eq!(window.toggle(&mut ui, 1, POTION, 20), offer(1, 20, 1));
        assert_eq!(
            window.toggle(&mut ui, 0, BLADE, 1),
            Some(Command::TakeBackItem { place: 0 })
        );
        // Full.
        let full: Vec<_> = (0..12).map(|n| (n, item(10, POTION, 1))).collect();
        window.update(
            &mut ui,
            &world(Some(trade(3, side(0, false, &full), none()))),
        );
        assert_eq!(window.put(&mut ui, potions, None), None);
        assert_eq!(
            ui.lines(ids::CHAT_LOG).last(),
            Some(&"There is no more room in the trade.")
        );
    }

    #[test]
    fn accept_is_for_what_the_window_showed() {
        let (mut ui, mut window) = (ui(), window());
        let none = || side(0, false, &[]);
        let theirs = side(0, false, &[(0, item(0, BLADE, 1))]);
        window.update(&mut ui, &world(Some(trade(4, none(), theirs))));
        assert_eq!(
            window.clicked(&mut ui, ids::TRADING_ACCEPT),
            Some(Some(Command::AcceptTrade { turn: 4 }))
        );
        // Their blade goes while Accept is held down: letting go is nothing.
        point_at(&mut ui, ids::TRADING_ACCEPT);
        ui.press();
        window.update(&mut ui, &world(Some(trade(5, none(), none()))));
        ui.release();
        assert!(ui.take_events().is_empty());
        // Pressed again it is for what is shown now.
        ui.press();
        window.update(&mut ui, &world(Some(trade(5, none(), side(0, true, &[])))));
        ui.release();
        let clicked = UiEvent::Clicked(ids::TRADING_ACCEPT.to_owned());
        assert_eq!(ui.take_events(), [clicked]);
        // Accepted already: nothing more to send.
        window.update(&mut ui, &world(Some(trade(5, side(0, true, &[]), none()))));
        assert_eq!(window.clicked(&mut ui, ids::TRADING_ACCEPT), Some(None));
        assert_eq!(
            window.clicked(&mut ui, ids::TRADING_CLOSE),
            Some(Some(Command::CloseTrade))
        );
    }

    #[test]
    fn who_asks_gets_the_question_and_a_held_answer_is_for_nobody_else() {
        let (mut ui, mut window) = (ui(), window());
        let asking = |names: &[&str]| World {
            trade_asks: names.iter().map(|name| (*name).to_owned()).collect(),
            ..World::default()
        };
        window.update(&mut ui, &asking(&["Bob", "Cid"]));
        assert_eq!(
            ui.text(ids::TRADING_QUESTION_TEXT),
            Some("Bob asks to trade with you.")
        );
        // Bob's ends while Yes is held down.
        point_at(&mut ui, ids::TRADING_QUESTION_YES);
        ui.press();
        window.update(&mut ui, &asking(&["Cid"]));
        ui.release();
        assert!(ui.take_events().is_empty());
        assert_eq!(
            ui.text(ids::TRADING_QUESTION_TEXT),
            Some("Cid asks to trade with you.")
        );
        let answer = |accept| {
            let name = "Cid".to_owned();
            Command::AnswerTrade { name, accept }
        };
        assert_eq!(
            window.clicked(&mut ui, ids::TRADING_QUESTION_YES),
            Some(Some(answer(true)))
        );
        assert!(!ui.is_visible(ids::TRADING_QUESTION));
        window.update(&mut ui, &asking(&["Cid"]));
        assert_eq!(window.cancel_question(&mut ui), Some(answer(false)));
        assert_eq!(window.cancel_question(&mut ui), None);
    }

    #[test]
    fn what_is_let_go_over_a_player_goes_in_as_the_trade_opens() {
        let (mut ui, mut window) = (ui(), window());
        let potions = carried(1, POTION, 5);
        let ask = Some(Command::AskToTrade { vid: 9 });
        let none = || side(0, false, &[]);
        let open = || world(Some(trade(1, none(), none())));
        let closed = || world(None);
        assert_eq!(window.drop_on(&mut ui, &closed(), 9, potions), ask);
        let of = |name: &str, notice| Event::TradeNotice {
            name: name.to_owned(),
            notice,
        };
        window.on_event(&of("Bob", TradeNotice::Sent));
        assert_eq!(window.update(&mut ui, &open()).command, offer(1, 5, 0));
        // Once, and not in a trade with another.
        assert_eq!(window.update(&mut ui, &open()).command, None);
        assert_eq!(window.drop_on(&mut ui, &open(), 8, potions), None);
        // Into the trade with that player, straight.
        assert_eq!(window.drop_on(&mut ui, &open(), 9, potions), offer(1, 5, 0));
        // Not once it said no, nor when it is used up by then.
        let mut opens = |window: &mut TradingWindow, now: &World, what, then: &World| {
            window.update(&mut ui, &closed());
            assert_eq!(window.drop_on(&mut ui, now, 9, what), ask);
            window.update(&mut ui, then).command
        };
        let gold = |gold| Some(Command::OfferGold { gold });
        let all = Carried::Gold(500);
        assert_eq!(opens(&mut window, &closed(), all, &open()), gold(500));
        let more = Carried::Gold(501);
        assert_eq!(opens(&mut window, &closed(), more, &open()), None);
        // Nor another item like it that lies there by then.
        let blade = carried(0, BLADE, 1);
        let mut better = open();
        let there = better.items.get_mut(&(Window::Inventory, 0)).unwrap();
        there.sockets[0] = 1;
        assert_eq!(opens(&mut window, &closed(), blade, &better), None);
        let mut better = open();
        let there = better.items.get_mut(&(Window::Inventory, 0)).unwrap();
        there.bonuses.push((1, 500));
        assert_eq!(opens(&mut window, &closed(), blade, &better), None);
        assert_eq!(
            opens(&mut window, &closed(), blade, &open()),
            offer(0, 1, 0)
        );
    }

    #[test]
    fn only_a_notice_about_that_player_forgets_what_was_let_go() {
        let mut ui = ui();
        let mut after = |name: &str, notice| {
            let mut window = window();
            let ask = window.drop_on(&mut ui, &world(None), 9, Carried::Gold(100));
            assert_eq!(ask, Some(Command::AskToTrade { vid: 9 }));
            window.on_event(&Event::TradeNotice {
                name: name.to_owned(),
                notice,
            });
            let none = || side(0, false, &[]);
            let open = world(Some(trade(1, none(), none())));
            window.update(&mut ui, &open).command
        };
        let goes_in = Some(Command::OfferGold { gold: 100 });
        // Another we asked before says no, or is asked in vain.
        assert_eq!(after("Cid", TradeNotice::Declined), goes_in);
        assert_eq!(after("Cid", TradeNotice::Unanswered), goes_in);
        assert_eq!(after("Bob", TradeNotice::Sent), goes_in);
        assert_eq!(after("Bob", TradeNotice::Declined), None);
        assert_eq!(after("Bob", TradeNotice::TooFar), None);
        // Ours that went to nobody.
        assert_eq!(after("", TradeNotice::NotFound), None);
        assert_eq!(after("", TradeNotice::TooMany), None);
    }

    #[test]
    fn the_chat_says_what_became_of_a_trade() {
        let said = |notice| {
            let name = "Bob".to_owned();
            trade_line(&Event::TradeNotice { name, notice }, ToOwned::to_owned).unwrap()
        };
        // Each says something of its own.
        let lines: std::collections::BTreeSet<String> =
            (1..=16).map(|n| said(TradeNotice::from_wire(n))).collect();
        assert_eq!(lines.len(), 16);
        let over = |end| {
            let name = "Bob".to_owned();
            trade_line(&Event::TradeEnded { name, end }, ToOwned::to_owned).unwrap()
        };
        assert_eq!(over(TradeEnd::Done), "Your trade with Bob is done.");
        assert_eq!(over(TradeEnd::ClosedThere), "Bob closed the trade.");
        let changed = |taken_back| {
            trade_line(&Event::TradeChanged { taken_back }, ToOwned::to_owned).is_some()
        };
        assert!(changed(true) && !changed(false));
    }
}
