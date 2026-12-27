//! Build mode's second window (`docs/specs/ui.md`, "Build mode"): what an
//! NPC's shop sells, what a monster leaves, or what new characters start
//! with, beside the Build window, whose Items list adds to it. No GPU, no
//! window.
//!
//! Each change is sent whole, and the server answers each with how it is
//! now: until every answer is there, the window shows what was asked.

use std::collections::BTreeMap;

use m2_core::{
    Build, Command, EconomyOf, Loot, LootDrop, MAX_LOOT_DROPS, MAX_OFFERS, MAX_START_ITEMS,
    ShopOffer, StartItem, StartKit, Told,
};
use m2_ui::{Colour, PointerButton, SlotItem, Ui};

use crate::build_items::ItemList;
use crate::interface::{TOOLTIP_TITLE, ids};
use crate::inventory::grouped;
use crate::screens::class_name;

/// The grid's cells, as `build.ron` has it.
const CELLS: usize = 25;
/// A certain chance, in parts per million: what a new drop has.
const CERTAIN: u32 = 1_000_000;
/// Every class and gender, as a starting item's races.
const EVERYONE: u8 = u8::MAX;
/// The male and the female ones.
const MEN: u8 = 0b1010_0101;
const WOMEN: u8 = !MEN;
const DETAIL: Colour = [220, 220, 220, 255];

/// What the window shows and changes.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Draft {
    Shop(Vec<ShopOffer>),
    Loot(Loot),
    Start(StartKit),
}

impl Draft {
    fn len(&self) -> usize {
        match self {
            Draft::Shop(offers) => offers.len(),
            Draft::Loot(loot) => loot.drops.len(),
            Draft::Start(start) => start.items.len(),
        }
    }

    /// The most it holds.
    fn most(&self) -> usize {
        match self {
            Draft::Shop(_) => MAX_OFFERS,
            Draft::Loot(_) => MAX_LOOT_DROPS,
            Draft::Start(_) => MAX_START_ITEMS,
        }
    }

    /// The number and count of its entry `at`.
    fn item(&self, at: usize) -> Option<(u32, u8)> {
        match self {
            Draft::Shop(offers) => offers.get(at).map(|offer| (offer.vnum, offer.count)),
            Draft::Loot(loot) => loot.drops.get(at).map(|drop| (drop.vnum, drop.count)),
            Draft::Start(start) => start.items.get(at).map(|item| (item.vnum, item.count)),
        }
    }

    fn push(&mut self, vnum: u32, count: u8) {
        match self {
            // The server knows the item's price, and who may use it.
            Draft::Shop(offers) => offers.push(ShopOffer {
                vnum,
                count,
                price: None,
            }),
            Draft::Loot(loot) => loot.drops.push(LootDrop {
                vnum,
                count,
                chance: CERTAIN,
            }),
            Draft::Start(start) => start.items.push(StartItem {
                vnum,
                count,
                races: 0,
                worn: false,
            }),
        }
    }

    fn remove(&mut self, at: usize) {
        if at >= self.len() {
            return;
        }
        match self {
            Draft::Shop(offers) => {
                offers.remove(at);
            }
            Draft::Loot(loot) => {
                loot.drops.remove(at);
            }
            Draft::Start(start) => {
                start.items.remove(at);
            }
        }
    }
}

/// The window's state between frames.
#[derive(Debug, Default)]
pub(crate) struct ListWindow {
    /// What it is about, while it is open, and its name.
    of: Option<EconomyOf>,
    name: String,
    draft: Option<Draft>,
    /// True while the list is a builder's, not the content's.
    own: bool,
    /// How often the server had told of it by the last frame.
    told: u64,
    /// How often it will have told of each thing we asked about or changed
    /// once it has answered all of that; kept when the window goes to
    /// another, whose answers don't count here.
    due: BTreeMap<EconomyOf, u64>,
    /// True from Default until the server says what that is: nothing is
    /// changed meanwhile, or the list it took away would come back.
    resetting: bool,
    picked: Option<usize>,
    page: usize,
    wheeled: f32,
    /// What is wrong with a field.
    status: String,
}

impl ListWindow {
    /// What it is about, while it is open.
    pub fn of(&self) -> Option<EconomyOf> {
        self.of
    }

    /// Opens it on `of`, called `name`: what to ask the server.
    pub fn open(&mut self, ui: &mut Ui, of: EconomyOf, name: String, build: &Build) -> Command {
        *self = Self {
            of: Some(of),
            name,
            told: build.told(of),
            due: std::mem::take(&mut self.due),
            ..Self::default()
        };
        self.expect_answer(of);
        // What we asked before shows until the answer comes.
        self.adopt(ui, build);
        ui.set_visible(ids::BUILD_LIST, true);
        ui.raise(ids::BUILD_LIST);
        Command::AskEconomy(of)
    }

    /// Closes it. True if it was open.
    pub fn close(&mut self, ui: &mut Ui) -> bool {
        let open = self.of.is_some();
        *self = Self {
            due: std::mem::take(&mut self.due),
            ..Self::default()
        };
        if ui
            .focused()
            .is_some_and(|id| id.starts_with(ids::BUILD_LIST))
        {
            ui.blur();
        }
        ui.set_visible(ids::BUILD_LIST, false);
        open
    }

    /// The server will tell of `of` once more than it owes us already.
    fn expect_answer(&mut self, of: EconomyOf) {
        let due = self.due.entry(of).or_default();
        *due = (*due).max(self.told) + 1;
    }

    /// Whether what it is about has been told.
    pub fn is_told(&self) -> bool {
        self.draft.is_some()
    }

    /// The word for what it holds: the button that adds to it.
    pub fn word(&self) -> &'static str {
        match self.of {
            Some(EconomyOf::Shop(_)) => "Shop",
            Some(EconomyOf::Loot(_)) => "Drops",
            Some(EconomyOf::Start) | None => "Starter",
        }
    }

    /// Adds `count` of item `vnum` at its end: what to send.
    pub fn add(&mut self, ui: &Ui, vnum: u32, count: u8) -> Option<Command> {
        let mut draft = self.typed(ui)?;
        if draft.len() >= draft.most() {
            self.status = format!("It holds {} at most.", draft.most());
            return None;
        }
        draft.push(vnum, count);
        self.picked = None;
        self.page = (draft.len() - 1) / CELLS;
        self.send(draft)
    }

    /// The draft with what the fields for the whole list say (a monster's
    /// gold, the level and gold of the start); `None`, with what is wrong
    /// said, when they make no sense or the server has not told yet.
    fn typed(&mut self, ui: &Ui) -> Option<Draft> {
        if self.resetting {
            self.status = "Wait for the server's answer.".to_owned();
            return None;
        }
        let mut draft = self.draft.clone()?;
        let field = |id: &str| ui.text(id).unwrap_or("").trim().to_owned();
        let whole = |id: &str| field(id).parse::<u32>().ok();
        let wrong = match &mut draft {
            Draft::Shop(_) => None,
            Draft::Loot(loot) => {
                match (
                    whole(ids::BUILD_LIST_GOLD_LEAST),
                    whole(ids::BUILD_LIST_GOLD_MOST),
                    ppm(&field(ids::BUILD_LIST_GOLD_CHANCE)),
                ) {
                    (Some(least), Some(most), Some(chance)) if least <= most => {
                        loot.gold = [least, most];
                        loot.gold_chance = chance;
                        None
                    }
                    (Some(_), Some(_), Some(_)) => Some("Gold: the least is above the most."),
                    (_, _, None) => Some("Gold %: above 0, up to 100."),
                    _ => Some("Gold: whole numbers, 0 0 for none."),
                }
            }
            Draft::Start(start) => {
                let level = field(ids::BUILD_LIST_LEVEL).parse::<u8>().ok();
                match (
                    level.filter(|level| *level > 0),
                    whole(ids::BUILD_LIST_GOLD),
                ) {
                    (Some(level), Some(gold)) => {
                        start.level = level;
                        start.gold = gold;
                        None
                    }
                    (None, _) => Some("Level: a number from 1."),
                    (_, None) => Some("Gold: a whole number."),
                }
            }
        };
        if let Some(wrong) = wrong {
            self.status = wrong.to_owned();
            return None;
        }
        self.status.clear();
        Some(draft)
    }

    /// Shows `draft` and says what to send for it.
    fn send(&mut self, draft: Draft) -> Option<Command> {
        let of = self.of?;
        let command = match (of, draft.clone()) {
            (EconomyOf::Shop(npc), Draft::Shop(offers)) => Command::SetShop {
                npc,
                offers: Some(offers),
            },
            (EconomyOf::Loot(monster), Draft::Loot(loot)) => Command::SetLoot {
                monster,
                loot: Some(loot),
            },
            (EconomyOf::Start, Draft::Start(start)) => Command::SetStart { start: Some(start) },
            _ => return None,
        };
        self.draft = Some(draft);
        self.expect_answer(of);
        Some(command)
    }

    /// Apply, or Enter in a field: the fields, for the whole list and the
    /// entry picked.
    fn apply(&mut self, ui: &Ui) -> Option<Command> {
        let mut draft = self.typed(ui)?;
        if let Some(at) = self.picked {
            let field = |id: &str| ui.text(id).unwrap_or("").trim().to_owned();
            let count = field(ids::BUILD_LIST_COUNT).parse::<u8>().ok();
            let Some(count) = count.filter(|count| *count > 0) else {
                self.status = "Count: a number from 1.".to_owned();
                return None;
            };
            let value = field(ids::BUILD_LIST_VALUE);
            match &mut draft {
                Draft::Shop(offers) => {
                    let price = value.parse::<u32>().ok();
                    if price.is_none() && !value.is_empty() {
                        self.status = "Price: whole gold, or none.".to_owned();
                        return None;
                    }
                    if let Some(offer) = offers.get_mut(at) {
                        *offer = ShopOffer {
                            count,
                            price,
                            ..*offer
                        };
                    }
                }
                Draft::Loot(loot) => {
                    let Some(chance) = ppm(&value) else {
                        self.status = "Chance %: above 0, up to 100.".to_owned();
                        return None;
                    };
                    if let Some(drop) = loot.drops.get_mut(at) {
                        *drop = LootDrop {
                            count,
                            chance,
                            ..*drop
                        };
                    }
                }
                Draft::Start(start) => {
                    if let Some(item) = start.items.get_mut(at) {
                        item.count = count;
                    }
                }
            }
        }
        self.send(draft)
    }

    /// Remove: the entry picked leaves the list.
    fn remove(&mut self, ui: &Ui) -> Option<Command> {
        let Some(at) = self.picked else {
            self.status = "Pick something in the list.".to_owned();
            return None;
        };
        let mut draft = self.typed(ui)?;
        draft.remove(at);
        self.picked = None;
        self.send(draft)
    }

    /// A press on cell `cell` of its grid picks what it shows.
    pub fn pressed(&mut self, ui: &mut Ui, cell: usize, button: PointerButton) {
        let at = self.page * CELLS + cell;
        if button != PointerButton::Main || self.draft.as_ref().is_none_or(|d| at >= d.len()) {
            return;
        }
        self.picked = Some(at);
        self.status.clear();
        self.show_picked(ui);
    }

    /// A click in the window, or Enter in one of its fields (`id` its
    /// Apply): what to send; `None` if it was not ours.
    pub fn clicked(&mut self, ui: &mut Ui, id: &str) -> Option<Option<Command>> {
        let of = self.of?;
        Some(match id {
            ids::BUILD_LIST_APPLY => self.apply(ui),
            ids::BUILD_LIST_REMOVE => self.remove(ui),
            ids::BUILD_LIST_DEFAULT => {
                self.picked = None;
                self.resetting = true;
                self.expect_answer(of);
                self.status.clear();
                Some(match of {
                    EconomyOf::Shop(npc) => Command::SetShop { npc, offers: None },
                    EconomyOf::Loot(monster) => Command::SetLoot {
                        monster,
                        loot: None,
                    },
                    EconomyOf::Start => Command::SetStart { start: None },
                })
            }
            ids::BUILD_LIST_PREV => {
                self.page = self.page.saturating_sub(1);
                None
            }
            ids::BUILD_LIST_NEXT => {
                self.page += 1;
                None
            }
            _ => return None,
        })
    }

    /// The wheel over the window turns its pages, a line a page. True if
    /// the pointer is over it.
    pub fn wheel(&mut self, ui: &Ui, lines: f32) -> bool {
        if self.of.is_none() || !ui.is_hovered(ids::BUILD_LIST) {
            return false;
        }
        self.wheeled -= lines;
        let pages = self.wheeled.trunc();
        self.wheeled -= pages;
        // `update` keeps it among the pages there are.
        self.page = self.page.saturating_add_signed(pages as isize);
        true
    }

    /// Takes what the server told, with the fields' values.
    fn adopt(&mut self, ui: &mut Ui, build: &Build) {
        let shop = |told: &Told<Vec<m2_core::ShopGood>>| {
            let offers = told.what.iter().map(|good| ShopOffer {
                vnum: good.vnum,
                count: good.count,
                price: Some(good.price),
            });
            (told.own, Draft::Shop(offers.collect()))
        };
        let told = match self.of {
            Some(EconomyOf::Shop(npc)) => build.shops.get(&npc).map(shop),
            Some(EconomyOf::Loot(monster)) => build
                .loots
                .get(&monster)
                .map(|told| (told.own, Draft::Loot(told.what.clone()))),
            Some(EconomyOf::Start) => build
                .start
                .as_ref()
                .map(|told| (told.own, Draft::Start(told.what.clone()))),
            None => None,
        };
        let Some((own, draft)) = told else {
            return;
        };
        match &draft {
            Draft::Shop(_) => {}
            Draft::Loot(loot) => {
                let [least, most] = loot.gold;
                ui.set_text(ids::BUILD_LIST_GOLD_LEAST, &least.to_string());
                ui.set_text(ids::BUILD_LIST_GOLD_MOST, &most.to_string());
                ui.set_text(ids::BUILD_LIST_GOLD_CHANCE, &percent(loot.gold_chance));
            }
            Draft::Start(start) => {
                ui.set_text(ids::BUILD_LIST_LEVEL, &start.level.to_string());
                ui.set_text(ids::BUILD_LIST_GOLD, &start.gold.to_string());
            }
        }
        self.own = own;
        self.picked = self.picked.filter(|at| *at < draft.len());
        self.draft = Some(draft);
        self.show_picked(ui);
    }

    /// Writes the entry picked into its fields.
    fn show_picked(&self, ui: &mut Ui) {
        let Some((at, draft)) = self.picked.zip(self.draft.as_ref()) else {
            return;
        };
        let value = match draft {
            Draft::Shop(offers) => offers
                .get(at)
                .and_then(|offer| offer.price)
                .map(|price| price.to_string()),
            Draft::Loot(loot) => loot.drops.get(at).map(|drop| percent(drop.chance)),
            Draft::Start(_) => None,
        };
        let count = draft.item(at).map_or(1, |(_, count)| count);
        ui.set_text(ids::BUILD_LIST_COUNT, &count.to_string());
        ui.set_text(ids::BUILD_LIST_VALUE, &value.unwrap_or_default());
    }

    /// Writes the window from what the server told and what we asked.
    pub fn update(&mut self, ui: &mut Ui, build: &Build, items: &ItemList) {
        let Some(of) = self.of else {
            return;
        };
        let told = build.told(of);
        if told != self.told {
            if told < self.told {
                // The world was entered again: the count starts over.
                self.due.clear();
            }
            self.told = told;
            if self.due.get(&of).is_none_or(|due| told >= *due) {
                if std::mem::take(&mut self.resetting) {
                    self.status.clear();
                }
                self.adopt(ui, build);
            }
        }
        let title = match of {
            EconomyOf::Shop(_) => format!("{}: shop", self.name),
            EconomyOf::Loot(_) => format!("{}: drops", self.name),
            EconomyOf::Start => "New characters".to_owned(),
        };
        ui.set_text(ids::BUILD_LIST_TITLE, &title);
        let len = self.draft.as_ref().map_or(0, Draft::len);
        let pages = len.div_ceil(CELLS).max(1);
        self.page = self.page.min(pages - 1);
        let first = self.page * CELLS;
        for cell in 0..CELLS {
            let item = self
                .draft
                .as_ref()
                .and_then(|draft| draft.item(first + cell))
                .map(|(vnum, count)| SlotItem {
                    name: items.name(vnum),
                    count: u32::from(count),
                    ..SlotItem::new(items.icon(vnum).unwrap_or_default())
                });
            ui.set_slot(ids::BUILD_LIST_GRID, cell, item);
        }
        let chosen = self
            .picked
            .and_then(|at| at.checked_sub(first))
            .filter(|cell| *cell < CELLS);
        ui.set_chosen_slot(ids::BUILD_LIST_GRID, chosen);
        let pointed = ui
            .hovered_slot()
            .filter(|(id, _)| *id == ids::BUILD_LIST_GRID)
            .and_then(|(_, cell)| self.lines(first + cell, items));
        if let Some(lines) = pointed {
            ui.set_tooltip(lines);
        }
        let picked = self
            .picked
            .and_then(|at| self.draft.as_ref()?.item(at))
            .map(|(vnum, _)| items.name(vnum))
            .unwrap_or_default();
        ui.set_text(ids::BUILD_LIST_PICKED, &picked);
        ui.set_visible(ids::BUILD_LIST_PREV, self.page > 0);
        ui.set_visible(ids::BUILD_LIST_NEXT, self.page + 1 < pages);
        let page = if pages > 1 {
            format!("{} / {pages}", self.page + 1)
        } else {
            String::new()
        };
        ui.set_text(ids::BUILD_LIST_PAGE, &page);
        // Only the fields of what it is about, and of an entry once picked.
        ui.set_visible(ids::BUILD_LIST_ENTRY, self.picked.is_some());
        let value = of != EconomyOf::Start;
        ui.set_visible(ids::BUILD_LIST_VALUE_NAME, value);
        ui.set_visible(ids::BUILD_LIST_VALUE_FIELD, value);
        let name = match of {
            EconomyOf::Loot(_) => "Chance %",
            _ => "Price",
        };
        ui.set_text(ids::BUILD_LIST_VALUE_NAME, name);
        let loot = matches!(of, EconomyOf::Loot(_));
        ui.set_visible(ids::BUILD_LIST_LOOT, loot);
        ui.set_visible(ids::BUILD_LIST_START, of == EconomyOf::Start);
        ui.set_visible(ids::BUILD_LIST_DEFAULT, self.own);
        let status = if !self.status.is_empty() {
            self.status.clone()
        } else if self.draft.is_none() {
            String::new()
        } else if len == 0 {
            "Click an item to add it.".to_owned()
        } else {
            match of {
                EconomyOf::Shop(_) => format!("Every {} sells these.", self.name),
                EconomyOf::Loot(_) => format!("Every {} can drop these.", self.name),
                EconomyOf::Start => "Characters made from now on.".to_owned(),
            }
        };
        ui.set_text(ids::BUILD_LIST_STATUS, &status);
    }

    /// The lines over entry `at`: its name, and what the list says of it.
    fn lines(&self, at: usize, items: &ItemList) -> Option<Vec<(String, Colour)>> {
        let draft = self.draft.as_ref()?;
        let (vnum, count) = draft.item(at)?;
        let mut lines = vec![(items.name(vnum), TOOLTIP_TITLE)];
        if count > 1 {
            lines.push((format!("{count} pieces"), DETAIL));
        }
        lines.extend(items.values(vnum));
        match draft {
            Draft::Shop(offers) => {
                if let Some(price) = offers.get(at)?.price {
                    lines.push((format!("Price: {} gold", grouped(price)), DETAIL));
                }
            }
            Draft::Loot(loot) => {
                let chance = percent(loot.drops.get(at)?.chance);
                lines.push((format!("Chance: {chance} %"), DETAIL));
            }
            Draft::Start(start) => {
                let item = start.items.get(at)?;
                // 0 until the server says who may use it.
                if item.races != 0 {
                    lines.push((format!("For {}", classes(item.races)), DETAIL));
                }
                if item.worn {
                    lines.push(("Worn from the start".to_owned(), DETAIL));
                }
            }
        }
        Some(lines)
    }
}

/// Who some races are: `Warrior, Sura (male)`, `everyone`, `men`.
pub(crate) fn classes(races: u8) -> String {
    match races {
        0 => return "nobody".to_owned(),
        EVERYONE => return "everyone".to_owned(),
        MEN => return "men".to_owned(),
        WOMEN => return "women".to_owned(),
        _ => {}
    }
    let has = |race: u8| races & (1 << race) != 0;
    let named: Vec<&str> = (0..4)
        .flat_map(|class| match (has(class), has(class + 4)) {
            // Both: the class without its gender.
            (true, true) => vec![
                class_name(class)
                    .split_once(" (")
                    .map_or(class_name(class), |(name, _)| name),
            ],
            (true, false) => vec![class_name(class)],
            (false, true) => vec![class_name(class + 4)],
            (false, false) => Vec::new(),
        })
        .collect();
    named.join(", ")
}

/// Parts per million as a percent, without zeros at its end: `12.5`.
fn percent(ppm: u32) -> String {
    let (whole, rest) = (ppm / 10_000, ppm % 10_000);
    if rest == 0 {
        return whole.to_string();
    }
    let rest = format!("{rest:04}");
    format!("{whole}.{}", rest.trim_end_matches('0'))
}

/// A percent as typed, above 0 and at most 100 with at most four decimals
/// (`12.5` or `12,5`), in parts per million.
fn ppm(text: &str) -> Option<u32> {
    let (whole, rest) = text.split_once(['.', ',']).unwrap_or((text, ""));
    let digits = |part: &str| part.bytes().all(|b| b.is_ascii_digit());
    if whole.is_empty() || rest.len() > 4 || !digits(whole) || !digits(rest) {
        return None;
    }
    let whole = whole.parse::<u32>().ok().filter(|whole| *whole <= 100)?;
    let rest = format!("{rest:0<4}").parse::<u32>().ok()?;
    let ppm = whole * 10_000 + rest;
    (1..=CERTAIN).contains(&ppm).then_some(ppm)
}

#[cfg(test)]
mod tests {
    use m2_core::ShopGood;
    use m2_ui::{Fonts, Layout, Skins};

    use super::*;
    use crate::build_items::tests::items;
    use crate::interface::{BUILD, SKIN};

    fn ui() -> Ui {
        let mut ui = Ui::new(Skins::parse(SKIN).unwrap(), Fonts::empty());
        ui.add(&Layout::parse(BUILD).unwrap()).unwrap();
        ui.layout(1280.0, 800.0);
        ui
    }

    fn list() -> ItemList {
        ItemList::new(&items())
    }

    fn good(vnum: u32, count: u8, price: u32) -> ShopGood {
        ShopGood { vnum, price, count }
    }

    fn offer(vnum: u32, count: u8, price: Option<u32>) -> ShopOffer {
        ShopOffer { vnum, count, price }
    }

    /// The server tells what NPC 9001's shop sells.
    fn tell_shop(build: &mut Build, own: bool, what: Vec<ShopGood>) {
        build.shops.insert(9001, Told { own, what });
        *build.economy_told.entry(EconomyOf::Shop(9001)).or_default() += 1;
    }

    fn set(offers: Vec<ShopOffer>) -> Option<Command> {
        Some(Command::SetShop {
            npc: 9001,
            offers: Some(offers),
        })
    }

    fn icons(ui: &Ui) -> Vec<String> {
        (0..CELLS)
            .filter_map(|cell| ui.slot(ids::BUILD_LIST_GRID, cell))
            .map(|item| format!("{} x{}", item.icon, item.count))
            .collect()
    }

    fn status(ui: &Ui) -> &str {
        ui.text(ids::BUILD_LIST_STATUS).unwrap_or("")
    }

    #[test]
    fn a_shop_is_asked_for_changed_and_given_back() {
        let (mut ui, items) = (ui(), list());
        let mut build = Build::default();
        let mut window = ListWindow::default();
        let of = EconomyOf::Shop(9001);
        let asked = window.open(&mut ui, of, "Trader".to_owned(), &build);
        assert_eq!(asked, Command::AskEconomy(of));
        window.update(&mut ui, &build, &items);
        assert!(ui.is_visible(ids::BUILD_LIST));
        assert_eq!(window.add(&ui, 10, 1), None, "not before it is told");
        tell_shop(&mut build, false, vec![good(10, 1, 100)]);
        window.update(&mut ui, &build, &items);
        assert_eq!(ui.text(ids::BUILD_LIST_TITLE), Some("Trader: shop"));
        assert_eq!(icons(&ui), ["icon/item/10.tga x1"]);
        assert_eq!(status(&ui), "Every Trader sells these.");
        assert!(!ui.is_visible(ids::BUILD_LIST_DEFAULT), "the content's");

        // Two clicks before the server answers: both are kept.
        let first = vec![offer(10, 1, Some(100)), offer(27_001, 5, None)];
        assert_eq!(window.add(&ui, 27_001, 5), set(first.clone()));
        let mut both = first;
        both.push(offer(17, 1, None));
        assert_eq!(window.add(&ui, 17, 1), set(both));
        tell_shop(
            &mut build,
            true,
            vec![good(10, 1, 100), good(27_001, 5, 35)],
        );
        window.update(&mut ui, &build, &items);
        assert_eq!(icons(&ui).len(), 3, "one answer is still to come");
        let all = vec![good(10, 1, 100), good(27_001, 5, 35), good(17, 1, 900)];
        tell_shop(&mut build, true, all.clone());
        window.update(&mut ui, &build, &items);
        assert_eq!(icons(&ui).len(), 3);
        assert!(ui.is_visible(ids::BUILD_LIST_DEFAULT), "now a builder's");

        // The entry picked, in the fields; Apply sends it changed.
        assert!(!ui.is_visible(ids::BUILD_LIST_ENTRY));
        window.pressed(&mut ui, 1, PointerButton::Main);
        window.update(&mut ui, &build, &items);
        assert!(ui.is_visible(ids::BUILD_LIST_ENTRY));
        assert_eq!(ui.text(ids::BUILD_LIST_PICKED), Some("Red Potion"));
        assert_eq!(ui.text(ids::BUILD_LIST_COUNT), Some("5"));
        assert_eq!(ui.text(ids::BUILD_LIST_VALUE), Some("35"));
        ui.set_text(ids::BUILD_LIST_VALUE, "50");
        let changed = vec![
            offer(10, 1, Some(100)),
            offer(27_001, 5, Some(50)),
            offer(17, 1, Some(900)),
        ];
        let apply = ids::BUILD_LIST_APPLY;
        assert_eq!(window.clicked(&mut ui, apply), Some(set(changed)));
        // The server refused it: how it is comes back.
        tell_shop(&mut build, true, all);
        window.update(&mut ui, &build, &items);
        assert_eq!(ui.text(ids::BUILD_LIST_VALUE), Some("35"));
        ui.set_text(ids::BUILD_LIST_VALUE, "much");
        assert_eq!(window.clicked(&mut ui, apply), Some(None));
        window.update(&mut ui, &build, &items);
        assert_eq!(status(&ui), "Price: whole gold, or none.");
        let left = vec![offer(10, 1, Some(100)), offer(17, 1, Some(900))];
        let remove = ids::BUILD_LIST_REMOVE;
        assert_eq!(window.clicked(&mut ui, remove), Some(set(left)));
        assert_eq!(window.clicked(&mut ui, remove), Some(None));
        window.update(&mut ui, &build, &items);
        assert_eq!(status(&ui), "Pick something in the list.");
        assert_eq!(
            window.clicked(&mut ui, ids::BUILD_LIST_DEFAULT),
            Some(Some(Command::SetShop {
                npc: 9001,
                offers: None
            }))
        );
        assert_eq!(window.clicked(&mut ui, ids::BUILD_PLACE), None);
        assert!(window.close(&mut ui) && !window.close(&mut ui));
        assert!(!ui.is_visible(ids::BUILD_LIST));
    }

    #[test]
    fn what_is_told_of_something_else_answers_nothing() {
        let (mut ui, items) = (ui(), list());
        let mut build = Build::default();
        let mut window = ListWindow::default();
        let of = EconomyOf::Shop(9001);
        window.open(&mut ui, of, "Trader".to_owned(), &build);
        tell_shop(&mut build, true, vec![good(10, 1, 100)]);
        window.update(&mut ui, &build, &items);
        let two = vec![offer(10, 1, Some(100)), offer(17, 1, None)];
        assert_eq!(window.add(&ui, 17, 1), set(two));
        // Another builder changes a monster's loot meanwhile.
        *build.economy_told.entry(EconomyOf::Loot(101)).or_default() += 1;
        window.update(&mut ui, &build, &items);
        assert_eq!(icons(&ui).len(), 2, "ours is still to be answered");
        // Away and back: the answer owed from before is not the last.
        window.close(&mut ui);
        window.open(&mut ui, of, "Trader".to_owned(), &build);
        let three = vec![good(10, 1, 100), good(17, 1, 9)];
        tell_shop(&mut build, true, three.clone());
        window.update(&mut ui, &build, &items);
        assert_eq!(icons(&ui).len(), 1, "the one we asked by opening it is");
        tell_shop(&mut build, true, three);
        window.update(&mut ui, &build, &items);
        assert_eq!(icons(&ui).len(), 2);
        // In a world entered again the server's count starts over.
        let mut build = Build::default();
        window.update(&mut ui, &build, &items);
        tell_shop(&mut build, true, vec![good(27_001, 1, 1)]);
        window.update(&mut ui, &build, &items);
        assert_eq!(icons(&ui), ["icon/item/27001.tga x1"]);
    }

    #[test]
    fn nothing_changes_between_default_and_its_answer() {
        let (mut ui, items) = (ui(), list());
        let mut build = Build::default();
        let mut window = ListWindow::default();
        let of = EconomyOf::Shop(9001);
        window.open(&mut ui, of, "Trader".to_owned(), &build);
        tell_shop(&mut build, true, vec![good(10, 1, 100)]);
        window.update(&mut ui, &build, &items);
        assert!(!window.is_told() || ui.is_visible(ids::BUILD_LIST_DEFAULT));
        let default = window.clicked(&mut ui, ids::BUILD_LIST_DEFAULT);
        assert_eq!(
            default,
            Some(Some(Command::SetShop {
                npc: 9001,
                offers: None
            }))
        );
        // Added to the list it takes away, it would bring that back.
        assert_eq!(window.add(&ui, 17, 1), None);
        window.update(&mut ui, &build, &items);
        assert_eq!(status(&ui), "Wait for the server's answer.");
        tell_shop(&mut build, false, vec![good(27_001, 1, 5)]);
        window.update(&mut ui, &build, &items);
        assert_eq!(status(&ui), "Every Trader sells these.");
        let both = vec![offer(27_001, 1, Some(5)), offer(17, 1, None)];
        assert_eq!(window.add(&ui, 17, 1), set(both));
    }

    #[test]
    fn a_monsters_gold_and_chances() {
        let (mut ui, items) = (ui(), list());
        let mut build = Build::default();
        let loot = Loot {
            gold: [5, 10],
            gold_chance: CERTAIN,
            drops: vec![LootDrop {
                vnum: 10,
                count: 1,
                chance: 125_000,
            }],
        };
        let told = Told {
            own: false,
            what: loot.clone(),
        };
        build.loots.insert(101, told);
        let mut window = ListWindow::default();
        window.open(&mut ui, EconomyOf::Loot(101), "Wolf".to_owned(), &build);
        window.update(&mut ui, &build, &items);
        assert!(ui.is_visible(ids::BUILD_LIST_LOOT) && !ui.is_visible(ids::BUILD_LIST_START));
        assert_eq!(ui.text(ids::BUILD_LIST_GOLD_MOST), Some("10"));
        assert_eq!(ui.text(ids::BUILD_LIST_GOLD_CHANCE), Some("100"));
        window.pressed(&mut ui, 0, PointerButton::Main);
        assert_eq!(ui.text(ids::BUILD_LIST_VALUE), Some("12.5"));
        // The gold typed goes with whatever is sent next.
        ui.set_text(ids::BUILD_LIST_GOLD_LEAST, "0");
        ui.set_text(ids::BUILD_LIST_GOLD_MOST, "0");
        let mut more = loot;
        more.gold = [0, 0];
        more.drops.push(LootDrop {
            vnum: 27_001,
            count: 3,
            chance: CERTAIN,
        });
        let asked = Some(Command::SetLoot {
            monster: 101,
            loot: Some(more),
        });
        assert_eq!(window.add(&ui, 27_001, 3), asked);
        for (id, typed, why) in [
            (
                ids::BUILD_LIST_GOLD_LEAST,
                "7",
                "Gold: the least is above the most.",
            ),
            (
                ids::BUILD_LIST_GOLD_MOST,
                "x",
                "Gold: whole numbers, 0 0 for none.",
            ),
            (
                ids::BUILD_LIST_GOLD_CHANCE,
                "0",
                "Gold %: above 0, up to 100.",
            ),
        ] {
            ui.set_text(id, typed);
            assert_eq!(window.add(&ui, 10, 1), None);
            window.update(&mut ui, &build, &items);
            assert_eq!(status(&ui), why);
        }
    }

    #[test]
    fn the_start_and_who_gets_what() {
        let (mut ui, items) = (ui(), list());
        let mut build = Build::default();
        let item = |vnum, races, worn| StartItem {
            vnum,
            count: 1,
            races,
            worn,
        };
        let start = StartKit {
            level: 1,
            gold: 0,
            items: vec![item(10, 0b0111_0111, true), item(27_001, EVERYONE, false)],
        };
        let mut window = ListWindow::default();
        window.open(&mut ui, EconomyOf::Start, String::new(), &build);
        build.start = Some(Told {
            own: true,
            what: start.clone(),
        });
        *build.economy_told.entry(EconomyOf::Start).or_default() += 1;
        window.update(&mut ui, &build, &items);
        assert_eq!(ui.text(ids::BUILD_LIST_TITLE), Some("New characters"));
        assert!(ui.is_visible(ids::BUILD_LIST_START) && !ui.is_visible(ids::BUILD_LIST_LOOT));
        assert!(!ui.is_visible(ids::BUILD_LIST_VALUE_FIELD));
        let lines = |at| -> Vec<String> {
            let lines = window.lines(at, &items).unwrap();
            lines.into_iter().map(|(line, _)| line).collect()
        };
        assert_eq!(
            lines(0),
            ["Sword+0", "For Warrior, Ninja, Sura", "Worn from the start"]
        );
        assert_eq!(lines(1), ["Red Potion", "Health +300", "For everyone"]);
        assert_eq!(classes(0b0001_0010), "Warrior (female), Ninja (female)");
        assert_eq!(
            (classes(MEN), classes(WOMEN)),
            ("men".into(), "women".into())
        );
        assert_eq!(classes(0), "nobody");
        ui.set_text(ids::BUILD_LIST_LEVEL, "5");
        ui.set_text(ids::BUILD_LIST_GOLD, "1000");
        let mut kit = start;
        (kit.level, kit.gold) = (5, 1_000);
        assert_eq!(
            window.clicked(&mut ui, ids::BUILD_LIST_APPLY),
            Some(Some(Command::SetStart { start: Some(kit) }))
        );
        ui.set_text(ids::BUILD_LIST_LEVEL, "0");
        assert_eq!(window.clicked(&mut ui, ids::BUILD_LIST_APPLY), Some(None));
        window.update(&mut ui, &build, &items);
        assert_eq!(status(&ui), "Level: a number from 1.");
    }

    #[test]
    fn a_long_list_has_pages_and_an_end() {
        let (mut ui, items) = (ui(), list());
        let mut build = Build::default();
        tell_shop(&mut build, true, vec![good(10, 1, 1); MAX_OFFERS - 1]);
        let mut window = ListWindow::default();
        window.open(&mut ui, EconomyOf::Shop(9001), "T".to_owned(), &build);
        window.update(&mut ui, &build, &items);
        assert_eq!(ui.text(ids::BUILD_LIST_PAGE), Some("1 / 2"));
        assert!(window.add(&ui, 27_001, 1).is_some());
        window.update(&mut ui, &build, &items);
        assert_eq!(ui.text(ids::BUILD_LIST_PAGE), Some("2 / 2"), "what is new");
        assert_eq!(icons(&ui).len(), MAX_OFFERS - CELLS);
        assert_eq!(window.add(&ui, 27_001, 1), None);
        window.update(&mut ui, &build, &items);
        assert_eq!(status(&ui), "It holds 40 at most.");
        window.clicked(&mut ui, ids::BUILD_LIST_PREV);
        window.update(&mut ui, &build, &items);
        assert_eq!(ui.text(ids::BUILD_LIST_PAGE), Some("1 / 2"));
    }

    #[test]
    fn percents_are_read_and_written_to_the_last_part() {
        for (text, parts) in [
            ("100", 1_000_000),
            ("12.5", 125_000),
            ("0.0001", 1),
            ("7", 70_000),
        ] {
            assert_eq!(ppm(text), Some(parts));
            assert_eq!(percent(parts), text);
        }
        assert_eq!(ppm("12,50"), Some(125_000));
        for wrong in [
            "", "0", "0.0", "100.0001", "101", ".5", "1.00001", "-1", "x",
        ] {
            assert_eq!(ppm(wrong), None, "{wrong}");
        }
    }
}
