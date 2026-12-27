//! Build mode in `openm2 play` (`docs/specs/ui.md`, "Build mode";
//! `docs/specs/protocol/openm2/build.md`): B opens it while the server
//! lets us build its world. Its lists show what we may place (monsters,
//! stones, packs, NPCs, as the server's content has them) as pictures,
//! twenty a page, named from the asset folder under the pointer, and what
//! is placed, nearest first, ten rows a page; a name or number typed in its
//! field shows only what has it. The wheel turns the pages. The pictures
//! are drawn by `play` as the lists come to show them (`pictures.rs`).
//!
//! - **Place** starts placing what is picked: each click on the ground
//!   places one there, with the count, area, respawn and facing of the
//!   fields, its model following the pointer (`play` draws it). Stop, a
//!   right click, Escape or closing the window ends it.
//! - **Move** puts what is placed and picked where the next click on the
//!   ground is. **Apply** sends the fields for it; **Delete** takes it out.
//! - An **item** goes where the Items list says: into the bag, onto the
//!   ground at each click there, or into the list of the second window
//!   (`build_list.rs`): what new characters start with, or the shop or
//!   drops of the NPC or monster picked when its button was clicked. What
//!   it needs of its wearer, as the server told it, shows under the
//!   pointer, and **Wearable** shows only what our character may wear now.
//! - The server has the last word: what it refuses comes as a line in the
//!   chat, and the lists follow what it says is placed.

use m2_assets::items::{Items, Monsters};
use m2_core::{
    Build, ChatKind, Command, EconomyOf, PaletteTab, PlaceKind, Placeable, Placement, Point,
    Wearable, World,
};
use m2_ui::{Colour, ImageId, Length, PointerButton, Rect, SlotItem, Sprite, Ui};

use crate::build_button;
use crate::build_items::{ItemKind, ItemList};
use crate::build_list::{ListWindow, classes};
use crate::interface::{TOOLTIP_DETAIL, TOOLTIP_TITLE, ids, text};
use crate::pictures::Shelf;

/// The grid of what we may place, as `build.ron` has it: cells a page.
const COLUMNS: usize = 5;
const LINES: usize = 4;
const CELLS: usize = COLUMNS * LINES;
/// Rows a page of what is placed.
const ROWS: usize = 10;
/// Pixels of a cell left around its picture, for the frame of the one
/// picked.
const EDGE: f32 = 4.0;
/// The taskbar's size, as `inventory.ron` has it, and what its button for
/// this window takes: its side and the gap beside it.
const TASKBAR: (f32, f32) = (699.0, 48.0);
pub(crate) const BUTTON: f32 = 32.0;
const BUTTON_GAP: f32 = 4.0;
/// The button's picture ([`crate::build_button`]): its number among the
/// interface's images and its name in `inventory.ron`.
pub(crate) const BUTTON_PICTURE: ImageId = ImageId(u32::MAX - 4);
const BUTTON_NAME: &str = "@build";
/// The buttons that say which items are shown.
const KINDS: [(&str, ItemKind); 4] = [
    (ids::BUILD_KIND_ALL, ItemKind::All),
    (ids::BUILD_KIND_WEAPONS, ItemKind::Weapons),
    (ids::BUILD_KIND_ARMOUR, ItemKind::Armour),
    (ids::BUILD_KIND_OTHER, ItemKind::Other),
];
/// The point number of our level.
const LEVEL: u8 = 1;
/// What our character lacks to wear an item, under the pointer.
const LACKING: Colour = [240, 110, 90, 255];
/// The fields' values when the window first opens.
const COUNT: u8 = 5;
const RADIUS_M: u16 = 8;
const RESPAWN_S: u32 = 60;

/// The list shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    /// What we may place, of one kind.
    List(PaletteTab),
    /// The items we may take.
    Items,
    /// What is placed.
    Placed,
}

/// A list to open the window on (`play --screenshot --build`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub(crate) enum BuildList {
    /// The monsters we may place.
    Monsters,
    /// The stones.
    Stones,
    /// The packs.
    Packs,
    /// The NPCs.
    Npcs,
    /// The items we may take.
    Items,
    /// What is placed.
    Placed,
}

impl BuildList {
    fn tab(self) -> Tab {
        match self {
            Self::Monsters => Tab::List(PaletteTab::Monsters),
            Self::Stones => Tab::List(PaletteTab::Stones),
            Self::Packs => Tab::List(PaletteTab::Packs),
            Self::Npcs => Tab::List(PaletteTab::Npcs),
            Self::Items => Tab::Items,
            Self::Placed => Tab::Placed,
        }
    }
}

/// A shop, a loot or the start to open the second window on (`play
/// --screenshot --economy`).
pub(crate) fn economy_of(text: &str) -> Result<EconomyOf, String> {
    let number = |number: &str| number.parse::<u32>().map_err(|error| error.to_string());
    match text.split_once(':') {
        Some(("shop", npc)) => Ok(EconomyOf::Shop(number(npc)?)),
        Some(("drops", monster)) => Ok(EconomyOf::Loot(number(monster)?)),
        None if text == "start" => Ok(EconomyOf::Start),
        _ => Err("shop:NPC, drops:MONSTER or start".to_owned()),
    }
}

/// Our character, as what it may wear goes by.
#[derive(Debug, Clone, Copy)]
struct Wearer {
    /// Its class and gender.
    class: u16,
    level: u32,
}

impl Wearer {
    fn of(world: &World) -> Self {
        Self {
            class: world.me.as_ref().map_or(u16::MAX, |me| me.class),
            level: world.points.get(&LEVEL).copied().unwrap_or(0),
        }
    }

    fn high_enough(self, item: &Wearable) -> bool {
        self.level >= u32::from(item.level)
    }

    /// Whether it may wear `item` now.
    fn may_wear(self, item: &Wearable) -> bool {
        item.suits(self.class) && self.high_enough(item)
    }

    /// What `item` needs, a line each, those it lacks in red.
    fn needs(self, item: &Wearable) -> Vec<(String, Colour)> {
        let colour = |enough: bool| if enough { TOOLTIP_DETAIL } else { LACKING };
        let mut lines = Vec::new();
        if item.level > 0 {
            let line = format!("From level {}", item.level);
            lines.push((line, colour(self.high_enough(item))));
        }
        if item.races != u8::MAX {
            let line = format!("For {}", classes(item.races));
            lines.push((line, colour(item.suits(self.class))));
        }
        lines
    }
}

/// Something a list shows.
struct Entry {
    picked: Picked,
    /// Its line: its name, with its number or where it is.
    label: String,
    /// The monster its picture shows; an item has an icon instead.
    look: Option<u32>,
    icon: String,
    /// How many it is (a pack's).
    count: u8,
}

/// What is picked in a list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Picked {
    /// Something we may place: its list and number.
    Placeable(PaletteTab, u32),
    /// An item to take, by the number of its first upgrade.
    Item(u32),
    /// Something placed, by its number.
    Placement(u32),
}

/// What a click on the ground does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Aim {
    /// Places one of this.
    Place(Placeable),
    /// Moves this placement there.
    Move(u32),
    /// Lays this many of this item there.
    Lay(u32, u8),
}

/// What follows the pointer over the ground while a click there places,
/// moves or lays something: `play` draws its model there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BuildAim {
    /// A monster, and the way it faces in degrees.
    Monster(u32, u16),
    /// An item.
    Item(u32),
}

/// Where an item clicked goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum To {
    /// Into our bag.
    Bag,
    /// Onto the ground, at each click there.
    Ground,
    /// Into the second window's list.
    List,
}

/// The Build window's state between frames.
pub(crate) struct BuildWindow {
    monsters: Monsters,
    items: ItemList,
    /// Which items the list shows, and where one clicked goes.
    kind: ItemKind,
    to: To,
    /// True while the items' list shows only what our character may wear.
    wearable: bool,
    list: ListWindow,
    tab: Tab,
    page: usize,
    /// What the page shows, by its cells or rows.
    rows: [Option<Picked>; CELLS],
    /// The monsters the page shows pictures of.
    looks: Vec<u32>,
    pictures: Shelf,
    /// What the wheel turned that made no page yet, in lines.
    wheeled: f32,
    picked: Option<Picked>,
    aim: Option<Aim>,
    /// What the server let us build, as last shown; `None` while it lets
    /// us build nothing.
    build: Option<Build>,
    /// Where our character stood, as last shown.
    here: Point,
    /// The line under the fields.
    status: String,
    /// True once the fields got their first values.
    filled: bool,
}

impl BuildWindow {
    pub fn new() -> Self {
        Self {
            monsters: Monsters::default(),
            items: ItemList::default(),
            kind: ItemKind::All,
            to: To::Bag,
            wearable: false,
            list: ListWindow::default(),
            tab: Tab::List(PaletteTab::Monsters),
            page: 0,
            rows: [None; CELLS],
            looks: Vec::new(),
            pictures: Shelf::default(),
            wheeled: 0.0,
            picked: None,
            aim: None,
            build: None,
            here: Point::default(),
            status: String::new(),
            filled: false,
        }
    }

    /// The asset folder's monster names.
    pub fn set_monsters(&mut self, monsters: Monsters) {
        self.monsters = monsters;
    }

    /// The asset folder's items.
    pub fn set_items(&mut self, items: &Items) {
        self.items = ItemList::new(items);
    }

    /// Forgets the game (on leaving it); the pictures stay.
    pub fn reset(&mut self, ui: &mut Ui) {
        let monsters = std::mem::take(&mut self.monsters);
        let items = std::mem::take(&mut self.items);
        let pictures = std::mem::take(&mut self.pictures);
        *self = Self::new();
        self.monsters = monsters;
        self.items = items;
        self.pictures = pictures;
        ui.set_visible(ids::BUILD, false);
        self.list.close(ui);
        self.show_button(ui);
    }

    /// The taskbar's button, a hammer, while the server lets us build: the
    /// taskbar is wider by it, else as it always is. Lit under the pointer,
    /// where its name and key show, and dark while pressed, as the others.
    fn show_button(&self, ui: &mut Ui) {
        let shown = self.build.is_some();
        ui.set_visible(ids::TASKBAR_BUILD, shown);
        let (width, height) = TASKBAR;
        let more = if shown { BUTTON + BUTTON_GAP } else { 0.0 };
        ui.set_size(ids::TASKBAR, (Length::Px(width + more), Length::Px(height)));
        if !shown {
            return;
        }
        let pointed = ui.is_hovered(ids::TASKBAR_BUILD);
        let look = match (pointed, ui.is_pressed(ids::TASKBAR_BUILD)) {
            (_, true) => 2.0,
            (true, false) => 1.0,
            (false, false) => 0.0,
        };
        let part = 1.0 / build_button::COUNT as f32;
        let sprite = Sprite {
            image: BUTTON_PICTURE,
            uv: Rect::new(0.0, look * part, 1.0, part),
            size: (BUTTON, BUTTON),
        };
        ui.set_sprite(BUTTON_NAME, sprite);
        if pointed {
            ui.set_tooltip(vec![("Build (B)".to_owned(), TOOLTIP_TITLE)]);
        }
    }

    /// Opens the window on `list`, while the server lets us build.
    pub fn open(&mut self, ui: &mut Ui, list: BuildList) {
        if !ui.is_visible(ids::BUILD) && self.toggle(ui) {
            self.show(list.tab());
        }
    }

    /// Opens the second window on `of` too, then picks its first entry once
    /// it is told: what to ask the server (`play --screenshot --economy`).
    pub fn open_economy(&mut self, ui: &mut Ui, of: EconomyOf) -> Option<Command> {
        self.open(ui, BuildList::Items);
        if self.list.of().is_some() {
            self.list.pressed(ui, 0, PointerButton::Main);
            return None;
        }
        self.edit(ui, of)
    }

    /// Whether the window is open, and with `economy` the second one too,
    /// what it is about told (`play --screenshot --build`, `--economy`).
    pub fn is_ready(&self, ui: &Ui, economy: bool) -> bool {
        ui.is_visible(ids::BUILD) && (!economy || self.list.is_told())
    }

    fn show(&mut self, tab: Tab) {
        self.tab = tab;
        self.page = 0;
        // On the items, a click on the ground walks until one is clicked
        // to be laid there; on the other lists nothing is laid.
        if tab == Tab::Items || matches!(self.aim, Some(Aim::Lay(..))) {
            self.aim = None;
        }
        if self.aim.is_none() {
            self.status.clear();
        }
    }

    /// The pictures the page shows that were not drawn yet, and their size
    /// in pixels (as placed by the interface's last layout).
    pub fn looks(&mut self, ui: &Ui) -> Option<((u32, u32), Vec<u32>)> {
        if !ui.is_visible(ids::BUILD) || self.looks.is_empty() {
            return None;
        }
        let grid = ui.rect(ids::BUILD_GRID)?;
        let edge = (EDGE * ui.scale()).round();
        let side = |length: f32, cells: usize| (length / cells as f32).floor() - edge;
        let (width, height) = (side(grid.w, COLUMNS), side(grid.h, LINES));
        if width < 1.0 || height < 1.0 {
            return None;
        }
        let size = (width as u32, height as u32);
        self.pictures.resize(size);
        let pictures = &self.pictures;
        let missing: Vec<u32> = self
            .looks
            .iter()
            .copied()
            .filter(|look| pictures.lacks(*look))
            .collect();
        (!missing.is_empty()).then_some((size, missing))
    }

    /// A picture of monster `look` was drawn: the number and the name it
    /// has among the interface's images.
    pub fn pictured(&mut self, look: u32) -> (ImageId, String) {
        self.pictures.put(look)
    }

    /// Monster `look` cannot be drawn.
    pub fn not_pictured(&mut self, look: u32) {
        self.pictures.nothing(look);
    }

    /// The wheel over the window turns the list's pages, a line a page (up
    /// goes back). True if the pointer is over it.
    pub fn wheel(&mut self, ui: &Ui, lines: f32) -> bool {
        if self.list.wheel(ui, lines) {
            return true;
        }
        if !ui.is_hovered(ids::BUILD) {
            return false;
        }
        self.wheeled -= lines;
        let pages = self.wheeled.trunc();
        self.wheeled -= pages;
        // `update` keeps it among the pages there are.
        self.page = self.page.saturating_add_signed(pages as isize);
        true
    }

    /// A press on a cell of the second window's grid.
    pub fn list_pressed(&mut self, ui: &mut Ui, cell: usize, button: PointerButton) {
        self.list.pressed(ui, cell, button);
    }

    /// A press on a cell of the grid picks what it shows, to be placed at
    /// once: the next click on the ground places it. An item goes where
    /// the list says: what to send.
    pub fn pressed(&mut self, ui: &mut Ui, cell: usize, button: PointerButton) -> Option<Command> {
        if button != PointerButton::Main {
            return None;
        }
        let picked = self.rows.get(cell).copied().flatten()?;
        self.pick(ui, Some(picked));
        if let Picked::Item(first) = picked {
            return self.give(ui, first);
        }
        self.place();
        None
    }

    /// The item whose first upgrade is `first`, as many and as upgraded as
    /// the fields say, goes where the list says. Into the bag as the game
    /// masters' command puts it: the server's answer is a chat line.
    fn give(&mut self, ui: &Ui, first: u32) -> Option<Command> {
        let count = ui.text(ids::BUILD_GIVE_COUNT).unwrap_or("").trim();
        let Some(count) = count.parse::<u8>().ok().filter(|count| *count > 0) else {
            self.status = "Count: a number from 1.".to_owned();
            return None;
        };
        self.status.clear();
        let vnum = self.items.get(first)?.vnum(upgrade(ui));
        match self.to {
            To::Bag => Some(Command::Chat {
                kind: ChatKind::Talk,
                text: format!("/item {vnum} {count}"),
            }),
            To::Ground => {
                self.aim = Some(Aim::Lay(vnum, count));
                "Click the ground to lay it.".clone_into(&mut self.status);
                None
            }
            To::List => self.list.add(ui, vnum, count),
        }
    }

    /// What the shop or drops button opens for what is picked, and its
    /// name: an NPC's shop, a monster's or stone's drops.
    fn economy_picked(&self) -> Option<(EconomyOf, String)> {
        let (kind, number) = match self.picked? {
            Picked::Placeable(..) => {
                let placeable = self.picked_placeable()?;
                (placeable.tab.place_kind(), placeable.number)
            }
            Picked::Placement(_) => {
                let placement = self.picked_placement()?;
                (placement.kind, placement.number)
            }
            Picked::Item(_) => return None,
        };
        let of = match kind {
            PlaceKind::Npc => EconomyOf::Shop(number),
            PlaceKind::Monster => EconomyOf::Loot(number),
            // Each of a pack's monsters has its own.
            PlaceKind::Pack => return None,
        };
        Some((of, self.name(number)))
    }

    /// Opens the second window on `of`, with the items to add to it: what
    /// to ask the server.
    fn edit(&mut self, ui: &mut Ui, of: EconomyOf) -> Option<Command> {
        let name = match of {
            EconomyOf::Shop(number) | EconomyOf::Loot(number) => self.name(number),
            EconomyOf::Start => String::new(),
        };
        let asked = self.list.open(ui, of, name, self.build.as_ref()?);
        self.show(Tab::Items);
        self.to = To::List;
        self.status.clear();
        Some(asked)
    }

    /// Closes the second window: items go into the bag again.
    fn close_list(&mut self, ui: &mut Ui) -> bool {
        if self.to == To::List {
            self.to = To::Bag;
        }
        self.list.close(ui)
    }

    /// Where items clicked go from now on.
    fn send_items_to(&mut self, to: To) {
        self.to = to;
        self.aim = None;
        self.status.clear();
    }

    /// Placing what is picked begins.
    fn place(&mut self) {
        self.status = if let Some(placeable) = self.picked_placeable() {
            self.aim = Some(Aim::Place(placeable));
            "Click the ground to place."
        } else {
            "Pick something to place."
        }
        .to_owned();
    }

    /// B: opens or closes the window, while the server lets us build. True
    /// if it did either.
    pub fn toggle(&mut self, ui: &mut Ui) -> bool {
        if self.build.is_none() {
            return false;
        }
        let open = !ui.is_visible(ids::BUILD);
        ui.set_visible(ids::BUILD, open);
        if open {
            ui.raise(ids::BUILD);
            if !self.filled {
                ui.set_text(ids::BUILD_COUNT, &COUNT.to_string());
                ui.set_text(ids::BUILD_RADIUS, &RADIUS_M.to_string());
                ui.set_text(ids::BUILD_RESPAWN, &RESPAWN_S.to_string());
                ui.set_text(ids::BUILD_GIVE_COUNT, "1");
                ui.set_text(ids::BUILD_UPGRADE, "0");
                self.filled = true;
            }
        } else {
            self.close(ui);
        }
        true
    }

    fn close(&mut self, ui: &mut Ui) {
        self.aim = None;
        self.status.clear();
        self.close_list(ui);
        if ui.focused().is_some_and(|id| id.starts_with("build.")) {
            ui.blur();
        }
        ui.set_visible(ids::BUILD, false);
    }

    /// Escape: placing, moving or laying stops, else the second window
    /// closes, else this one. True if it did any.
    pub fn cancel(&mut self, ui: &mut Ui) -> bool {
        if self.aim.take().is_some() {
            self.status.clear();
            return true;
        }
        if self.close_list(ui) {
            return true;
        }
        let open = ui.is_visible(ids::BUILD);
        if open {
            self.close(ui);
        }
        open
    }

    /// A right click over the world: placing or moving stops. True if it
    /// did.
    pub fn secondary(&mut self) -> bool {
        let stopped = self.aim.take().is_some();
        if stopped {
            self.status.clear();
        }
        stopped
    }

    /// What follows the pointer over the ground while a click there places
    /// or moves something.
    pub fn aim(&self, ui: &Ui) -> Option<BuildAim> {
        let angle = |rotation: Option<u16>| rotation.unwrap_or(0);
        match self.aim? {
            Aim::Place(placeable) => {
                let facing = ui
                    .text(ids::BUILD_FACING)
                    .and_then(|text| text.trim().parse::<u16>().ok())
                    .filter(|degrees| *degrees < 360);
                Some(BuildAim::Monster(placeable.look, angle(facing)))
            }
            Aim::Move(id) => {
                let placement = self.placement(id)?;
                Some(BuildAim::Monster(
                    self.look_of(placement),
                    angle(placement.rotation),
                ))
            }
            Aim::Lay(vnum, _) => Some(BuildAim::Item(vnum)),
        }
    }

    /// A click on the ground at `at` while placing or moving: what to send.
    /// Placing and laying go on; moving ends.
    pub fn clicked_ground(&mut self, ui: &Ui, at: Point) -> Option<Command> {
        match self.aim? {
            Aim::Place(placeable) => {
                let placement = match self.fields(ui) {
                    Ok((count, radius, respawn, rotation)) => Placement {
                        id: 0,
                        kind: placeable.tab.place_kind(),
                        number: placeable.number,
                        at,
                        rotation,
                        count,
                        radius,
                        respawn,
                    },
                    Err(why) => {
                        self.status = why;
                        return None;
                    }
                };
                Some(Command::Place { placement })
            }
            Aim::Move(id) => {
                self.aim = None;
                self.status.clear();
                let placement = self.placement(id)?;
                Some(Command::Place {
                    placement: Placement { at, ..*placement },
                })
            }
            Aim::Lay(vnum, count) => Some(Command::LayItem { vnum, count, at }),
        }
    }

    /// A click in the window: what to send; `None` if the click was not
    /// ours.
    pub fn clicked(&mut self, ui: &mut Ui, id: &str) -> Option<Vec<Command>> {
        if let Some(row) = ids::BUILD_ROWS.iter().position(|r| *r == id) {
            self.pick(ui, self.rows.get(row).copied().flatten());
            return Some(Vec::new());
        }
        let tab = match id {
            ids::BUILD_TAB_MONSTERS => Some(Tab::List(PaletteTab::Monsters)),
            ids::BUILD_TAB_STONES => Some(Tab::List(PaletteTab::Stones)),
            ids::BUILD_TAB_PACKS => Some(Tab::List(PaletteTab::Packs)),
            ids::BUILD_TAB_NPCS => Some(Tab::List(PaletteTab::Npcs)),
            ids::BUILD_TAB_ITEMS => Some(Tab::Items),
            ids::BUILD_TAB_PLACED => Some(Tab::Placed),
            _ => None,
        };
        if let Some(tab) = tab {
            self.show(tab);
            return Some(Vec::new());
        }
        if let Some((_, kind)) = KINDS.iter().find(|(button, _)| *button == id) {
            self.kind = *kind;
            self.page = 0;
            return Some(Vec::new());
        }
        if id == ids::BUILD_WEARABLE {
            self.wearable = !self.wearable;
            self.page = 0;
            return Some(Vec::new());
        }
        if let Some(command) = self.list.clicked(ui, id) {
            return Some(command.into_iter().collect());
        }
        let commands = match id {
            ids::BUILD_LIST_CLOSE => {
                self.close_list(ui);
                Vec::new()
            }
            ids::BUILD_ECONOMY => match self.economy_picked() {
                Some((of, _)) => self.edit(ui, of).into_iter().collect(),
                None => Vec::new(),
            },
            ids::BUILD_TO_BAG => {
                self.send_items_to(To::Bag);
                Vec::new()
            }
            ids::BUILD_TO_GROUND => {
                self.send_items_to(To::Ground);
                Vec::new()
            }
            ids::BUILD_TO_START if self.list.of() != Some(EconomyOf::Start) => {
                self.edit(ui, EconomyOf::Start).into_iter().collect()
            }
            ids::BUILD_TO_START | ids::BUILD_TO_LIST => {
                self.send_items_to(To::List);
                Vec::new()
            }
            ids::BUILD_CLOSE => {
                self.close(ui);
                Vec::new()
            }
            ids::TASKBAR_BUILD => {
                self.toggle(ui);
                Vec::new()
            }
            ids::BUILD_PREV => {
                self.page = self.page.saturating_sub(1);
                Vec::new()
            }
            ids::BUILD_NEXT => {
                self.page += 1;
                Vec::new()
            }
            ids::BUILD_PLACE => {
                if matches!(self.aim, Some(Aim::Place(_))) {
                    self.aim = None;
                    self.status.clear();
                } else {
                    self.place();
                }
                Vec::new()
            }
            ids::BUILD_MOVE => {
                match self.picked_placement().map(|placement| placement.id) {
                    Some(id) => {
                        self.aim = Some(Aim::Move(id));
                        self.status = format!("Click the ground for #{id}.");
                    }
                    None => self.status = "Pick something placed.".to_owned(),
                }
                Vec::new()
            }
            ids::BUILD_APPLY => match self.picked_placement().copied() {
                Some(placement) => match self.fields(ui) {
                    Ok((count, radius, respawn, rotation)) => vec![Command::Place {
                        placement: Placement {
                            rotation,
                            count,
                            radius,
                            respawn,
                            ..placement
                        },
                    }],
                    Err(why) => {
                        self.status = why;
                        Vec::new()
                    }
                },
                None => {
                    self.status = "Pick something placed.".to_owned();
                    Vec::new()
                }
            },
            ids::BUILD_DELETE => match self.picked_placement().map(|placement| placement.id) {
                Some(id) => {
                    if self.aim == Some(Aim::Move(id)) {
                        self.aim = None;
                    }
                    self.picked = None;
                    self.status.clear();
                    vec![Command::Unplace { id }]
                }
                None => {
                    self.status = "Pick something placed.".to_owned();
                    Vec::new()
                }
            },
            _ => return None,
        };
        Some(commands)
    }

    /// Picks a row's entry: something placed writes its values into the
    /// fields; something placeable keeps them, and becomes what Place
    /// places.
    fn pick(&mut self, ui: &mut Ui, picked: Option<Picked>) {
        self.picked = picked;
        match picked {
            Some(Picked::Placement(id)) => {
                if let Some(placement) = self.placement(id).copied() {
                    ui.set_text(ids::BUILD_COUNT, &placement.count.to_string());
                    ui.set_text(ids::BUILD_RADIUS, &(placement.radius / 100).to_string());
                    ui.set_text(ids::BUILD_RESPAWN, &placement.respawn.to_string());
                    let facing = placement
                        .rotation
                        .map(|r| r.to_string())
                        .unwrap_or_default();
                    ui.set_text(ids::BUILD_FACING, &facing);
                }
            }
            Some(Picked::Placeable(..) | Picked::Item(_)) | None => {}
        }
    }

    fn picked_placeable(&self) -> Option<Placeable> {
        let Some(Picked::Placeable(tab, number)) = self.picked else {
            return None;
        };
        self.build
            .as_ref()?
            .placeables
            .iter()
            .find(|placeable| placeable.tab == tab && placeable.number == number)
            .copied()
    }

    fn picked_placement(&self) -> Option<&Placement> {
        let Some(Picked::Placement(id)) = self.picked else {
            return None;
        };
        self.placement(id)
    }

    fn placement(&self, id: u32) -> Option<&Placement> {
        self.build.as_ref()?.placements.get(&id)
    }

    /// The monster shown for a placement: a pack's leader, else its own
    /// number.
    fn look_of(&self, placement: &Placement) -> u32 {
        if placement.kind != PlaceKind::Pack {
            return placement.number;
        }
        self.build
            .as_ref()
            .and_then(|build| {
                build
                    .placeables
                    .iter()
                    .find(|p| p.tab == PaletteTab::Packs && p.number == placement.number)
            })
            .map_or(placement.number, |pack| pack.look)
    }

    /// A monster's name in the asset folder, else its number.
    fn name(&self, look: u32) -> String {
        self.monsters.get(look).map_or_else(
            || format!("monster {look}"),
            |info| text(info.name.as_bytes()),
        )
    }

    /// The fields: count, radius in centimetres, respawn in seconds and
    /// the way they face; else what is wrong with them.
    fn fields(&self, ui: &Ui) -> Result<(u8, u16, u32, Option<u16>), String> {
        let field = |id: &str| ui.text(id).unwrap_or("").trim().to_owned();
        let count = field(ids::BUILD_COUNT)
            .parse::<u8>()
            .ok()
            .filter(|count| *count > 0)
            .ok_or("Count: a number from 1.")?;
        let radius = field(ids::BUILD_RADIUS)
            .parse::<u16>()
            .ok()
            .and_then(|metres| metres.checked_mul(100))
            .ok_or("Area: whole metres, up to 655.")?;
        let respawn = field(ids::BUILD_RESPAWN)
            .parse::<u32>()
            .map_err(|_| "Back: whole seconds.")?;
        let facing = field(ids::BUILD_FACING);
        let rotation = if facing.is_empty() {
            None
        } else {
            Some(
                facing
                    .parse::<u16>()
                    .ok()
                    .filter(|degrees| *degrees < 360)
                    .ok_or("Facing: degrees, 0 to 359, or none.")?,
            )
        };
        Ok((count, radius, respawn, rotation))
    }

    /// Writes the lists, the page, the buttons and the line under the
    /// fields from `world` (where our character stands at `here`).
    pub fn update(&mut self, ui: &mut Ui, world: &World, here: Point) {
        self.build.clone_from(&world.build);
        self.here = here;
        self.show_button(ui);
        let Some(build) = &self.build else {
            if ui.is_visible(ids::BUILD) {
                self.close(ui);
            }
            self.aim = None;
            return;
        };
        if let Some(Picked::Placement(id)) = self.picked
            && !build.placements.contains_key(&id)
        {
            self.picked = None;
        }
        if let Some(Aim::Move(id)) = self.aim
            && !build.placements.contains_key(&id)
        {
            self.aim = None;
            self.status.clear();
        }
        if !ui.is_visible(ids::BUILD) {
            return;
        }
        self.list.update(ui, build, &self.items);
        let query = ui
            .text(ids::BUILD_SEARCH)
            .unwrap_or("")
            .trim()
            .to_lowercase();
        let giving = self.tab == Tab::Items;
        let upgrade = upgrade(ui);
        let mut items = if giving {
            self.items.find(self.kind, &query)
        } else {
            Vec::new()
        };
        let wearer = Wearer::of(world);
        if self.wearable {
            items.retain(|item| {
                build
                    .wearable(item.vnum(upgrade))
                    .is_some_and(|item| wearer.may_wear(item))
            });
        }
        let entries = self.entries(build, &query);
        // Pictures of what we may place, rows of what is placed.
        let pictured = self.tab != Tab::Placed;
        let most = if pictured { CELLS } else { ROWS };
        let pages = (entries.len() + items.len()).div_ceil(most).max(1);
        self.page = self.page.min(pages - 1);
        let before = self.page * most;
        // Only the page's items are written out: there are thousands.
        let items = items.into_iter().skip(before).take(most).map(|item| Entry {
            picked: Picked::Item(item.first),
            label: format!("{} ({})", item.name(upgrade), item.vnum(upgrade)),
            look: None,
            icon: item.icon.clone(),
            count: 1,
        });
        let shown: Vec<Entry> = entries
            .into_iter()
            .skip(before)
            .take(most)
            .chain(items)
            .collect();
        for (place, slot) in self.rows.iter_mut().enumerate() {
            *slot = shown.get(place).map(|entry| entry.picked);
        }
        for (row, button) in ids::BUILD_ROWS.iter().enumerate() {
            let entry = shown.get(row).filter(|_| !pictured);
            ui.set_visible(button, entry.is_some());
            if let Some(entry) = entry {
                ui.set_text(button, &entry.label);
                ui.set_latched(button, self.picked == Some(entry.picked));
            }
        }
        let grid: &[Entry] = if pictured { &shown } else { &[] };
        ui.set_visible(ids::BUILD_GRID, !grid.is_empty());
        self.pictures.turn();
        self.looks.clear();
        self.looks
            .extend(grid.iter().filter_map(|entry| entry.look));
        for cell in 0..CELLS {
            let item = grid.get(cell).map(|entry| {
                // None until its picture is drawn.
                let icon = match entry.look {
                    Some(look) => self.pictures.icon(look),
                    None => Some(entry.icon.clone()),
                };
                SlotItem {
                    name: entry.label.clone(),
                    count: u32::from(entry.count),
                    pending: icon.is_none(),
                    ..SlotItem::new(icon.unwrap_or_default())
                }
            });
            ui.set_slot(ids::BUILD_GRID, cell, item);
        }
        let chosen = grid
            .iter()
            .position(|entry| self.picked == Some(entry.picked));
        ui.set_chosen_slot(ids::BUILD_GRID, chosen);
        let pointed = ui
            .hovered_slot()
            .filter(|(id, _)| *id == ids::BUILD_GRID)
            .and_then(|(_, cell)| grid.get(cell));
        if let Some(entry) = pointed {
            let mut lines = vec![(entry.label.clone(), TOOLTIP_TITLE)];
            if let Picked::Item(first) = entry.picked
                && let Some(item) = self.items.get(first)
            {
                let vnum = item.vnum(upgrade);
                lines.extend(self.items.values(vnum));
                if let Some(needs) = build.wearable(vnum) {
                    lines.extend(wearer.needs(needs));
                }
            }
            ui.set_tooltip(lines);
        }
        let picked = match self.picked {
            Some(Picked::Item(first)) if giving => self
                .items
                .get(first)
                .map(|item| format!("{} ({})", item.name(upgrade), item.vnum(upgrade))),
            Some(Picked::Placeable(..)) if !giving => self
                .picked_placeable()
                .map(|placeable| label(&self.name(placeable.look), &placeable)),
            _ => None,
        }
        .unwrap_or_default();
        ui.set_text(ids::BUILD_PICKED, &picked);
        ui.set_visible(ids::BUILD_PICKED, pictured);
        for (id, tab) in [
            (ids::BUILD_TAB_MONSTERS, Tab::List(PaletteTab::Monsters)),
            (ids::BUILD_TAB_STONES, Tab::List(PaletteTab::Stones)),
            (ids::BUILD_TAB_PACKS, Tab::List(PaletteTab::Packs)),
            (ids::BUILD_TAB_NPCS, Tab::List(PaletteTab::Npcs)),
            (ids::BUILD_TAB_ITEMS, Tab::Items),
            (ids::BUILD_TAB_PLACED, Tab::Placed),
        ] {
            ui.set_latched(id, self.tab == tab);
        }
        for (id, kind) in KINDS {
            ui.set_latched(id, self.kind == kind);
        }
        ui.set_latched(ids::BUILD_WEARABLE, self.wearable);
        // The shop of the NPC picked, or the drops of the monster.
        let economy = self.economy_picked().filter(|_| !giving);
        ui.set_visible(ids::BUILD_ECONOMY, economy.is_some());
        if let Some((of, _)) = economy {
            let shop = matches!(of, EconomyOf::Shop(_));
            ui.set_text(ids::BUILD_ECONOMY, if shop { "Shop" } else { "Drops" });
        }
        let to_start = self.list.of() == Some(EconomyOf::Start);
        let other = self.list.of().is_some() && !to_start;
        let to_list = self.to == To::List;
        ui.set_latched(ids::BUILD_TO_BAG, self.to == To::Bag);
        ui.set_latched(ids::BUILD_TO_GROUND, self.to == To::Ground);
        ui.set_latched(ids::BUILD_TO_START, to_list && to_start);
        ui.set_latched(ids::BUILD_TO_LIST, to_list && other);
        ui.set_visible(ids::BUILD_TO_LIST, other);
        ui.set_text(ids::BUILD_TO_LIST, self.list.word());
        ui.set_visible(ids::BUILD_GIVING, giving);
        ui.set_visible(ids::BUILD_PLACING, !giving);
        ui.set_visible(ids::BUILD_EMPTY, shown.is_empty());
        ui.set_visible(ids::BUILD_PREV, self.page > 0);
        ui.set_visible(ids::BUILD_NEXT, self.page + 1 < pages);
        let page = if pages > 1 {
            format!("{} / {pages}", self.page + 1)
        } else {
            String::new()
        };
        ui.set_text(ids::BUILD_PAGE, &page);
        let placing = matches!(self.aim, Some(Aim::Place(_)));
        ui.set_text(ids::BUILD_PLACE, if placing { "Stop" } else { "Place" });
        let status = if !self.status.is_empty() {
            self.status.clone()
        } else if giving {
            match self.to {
                To::Bag => "A click puts it in your bag.",
                To::Ground => "Click an item, then the ground.",
                To::List => "A click adds it to the list.",
            }
            .to_owned()
        } else {
            format!("{} of {} placed", build.placements.len(), build.most)
        };
        ui.set_text(ids::BUILD_STATUS, &status);
    }

    /// What the list shown has: what we may place by number, what is placed
    /// nearest first; only those whose name or number has `query`.
    fn entries(&self, build: &Build, query: &str) -> Vec<Entry> {
        let matches = |name: &str, number: u32| {
            query.is_empty()
                || name.to_lowercase().contains(query)
                || number.to_string().contains(query)
        };
        match self.tab {
            Tab::List(tab) => build
                .placeables
                .iter()
                .filter(|placeable| placeable.tab == tab)
                .filter_map(|placeable| {
                    let name = self.name(placeable.look);
                    if !matches(&name, placeable.number) {
                        return None;
                    }
                    Some(Entry {
                        picked: Picked::Placeable(tab, placeable.number),
                        label: label(&name, placeable),
                        look: Some(placeable.look),
                        icon: String::new(),
                        count: placeable.count,
                    })
                })
                .collect(),
            // Found by the items themselves (`update`).
            Tab::Items => Vec::new(),
            Tab::Placed => {
                let mut placed: Vec<(u64, u32, Entry)> = build
                    .placements
                    .values()
                    .filter_map(|placement| {
                        let look = self.look_of(placement);
                        let name = self.name(look);
                        if !matches(&name, placement.number) {
                            return None;
                        }
                        let distance = distance(self.here, placement.at);
                        let label = match placement.kind {
                            PlaceKind::Npc => {
                                format!("#{} {name}, {} m", placement.id, distance / 100)
                            }
                            _ => format!(
                                "#{} {name} ×{}, {} m",
                                placement.id,
                                placement.count,
                                distance / 100
                            ),
                        };
                        let entry = Entry {
                            picked: Picked::Placement(placement.id),
                            label,
                            look: Some(look),
                            icon: String::new(),
                            count: placement.count,
                        };
                        Some((distance, placement.id, entry))
                    })
                    .collect();
                placed.sort_by_key(|(distance, id, _)| (*distance, *id));
                placed.into_iter().map(|(_, _, entry)| entry).collect()
            }
        }
    }
}

/// The line of something we may place, named `name`: `Wolf (101)`, a pack
/// `Wolf ×3 (pack 7)`.
fn label(name: &str, placeable: &Placeable) -> String {
    match placeable.tab {
        PaletteTab::Packs => format!("{name} ×{} (pack {})", placeable.count, placeable.number),
        _ => format!("{name} ({})", placeable.number),
    }
}

/// The upgrade the items' field says, 0 when it says none.
fn upgrade(ui: &Ui) -> u32 {
    ui.text(ids::BUILD_UPGRADE)
        .and_then(|text| text.trim().parse().ok())
        .unwrap_or(0)
}

/// How far apart two points are, in centimetres.
fn distance(a: Point, b: Point) -> u64 {
    let dx = (i64::from(a.x) - i64::from(b.x)).unsigned_abs();
    let dy = (i64::from(a.y) - i64::from(b.y)).unsigned_abs();
    (dx * dx + dy * dy).isqrt()
}

#[cfg(test)]
mod tests {
    use m2_assets::items::MonsterInfo;
    use m2_formats::RawStr;
    use m2_ui::{Fonts, Layout, Skins};

    use super::*;
    use crate::interface::{BUILD, INVENTORY, SKIN};

    fn ui() -> Ui {
        let mut ui = Ui::new(Skins::parse(SKIN).unwrap(), Fonts::empty());
        ui.add(&Layout::parse(BUILD).unwrap()).unwrap();
        ui.layout(1280.0, 800.0);
        ui
    }

    fn monsters() -> Monsters {
        let named = |vnum: u32, name: &[u8]| {
            (
                vnum,
                MonsterInfo {
                    name: RawStr::from_bytes(name),
                    level: 1,
                },
            )
        };
        Monsters::from_entries([
            named(101, b"Grey Hopper"),
            named(102, b"Hopper Chief"),
            named(8001, b"Standing Stone"),
            named(9001, b"Trader"),
        ])
    }

    fn placeable(tab: PaletteTab, number: u32, look: u32, count: u8) -> Placeable {
        Placeable {
            tab,
            number,
            look,
            count,
        }
    }

    /// A world that lets us build, with what we may place and two
    /// placements, our character at the origin.
    fn world() -> World {
        let mut world = World::default();
        let mut build = Build {
            most: 1_000,
            ..Build::default()
        };
        build.placeables = vec![
            placeable(PaletteTab::Monsters, 101, 101, 1),
            placeable(PaletteTab::Monsters, 102, 102, 1),
            placeable(PaletteTab::Packs, 7, 102, 3),
            placeable(PaletteTab::Npcs, 9001, 9001, 1),
            placeable(PaletteTab::Stones, 8001, 8001, 1),
        ];
        for (id, kind, number, x) in [
            (1, PlaceKind::Monster, 101, 3_000),
            (2, PlaceKind::Pack, 7, 1_000),
        ] {
            build.placements.insert(
                id,
                Placement {
                    id,
                    kind,
                    number,
                    at: Point::new(x, 0),
                    rotation: None,
                    count: 4,
                    radius: 800,
                    respawn: 60,
                },
            );
        }
        world.build = Some(build);
        world
    }

    fn rows(ui: &Ui) -> Vec<String> {
        ids::BUILD_ROWS
            .iter()
            .filter(|row| ui.is_visible(row))
            .map(|row| ui.text(row).unwrap_or("").to_owned())
            .collect()
    }

    /// What the grid's cells pick.
    fn cells(window: &BuildWindow) -> Vec<Picked> {
        window.rows.iter().flatten().copied().collect()
    }

    /// Picks the grid's cell `cell`.
    fn press(window: &mut BuildWindow, ui: &mut Ui, cell: usize) {
        window.pressed(ui, cell, PointerButton::Main);
        window.update(ui, &world(), Point::default());
    }

    /// Puts the pointer on the middle of the grid's cell `cell`.
    fn point(ui: &mut Ui, cell: usize) {
        ui.layout(1280.0, 800.0);
        let grid = ui.rect(ids::BUILD_GRID).unwrap();
        let (w, h) = (grid.w / COLUMNS as f32, grid.h / LINES as f32);
        let (column, line) = (cell % COLUMNS, cell / COLUMNS);
        ui.pointer_moved(
            grid.x + (column as f32 + 0.5) * w,
            grid.y + (line as f32 + 0.5) * h,
        );
    }

    fn opened(ui: &mut Ui) -> BuildWindow {
        let mut window = BuildWindow::new();
        window.set_monsters(monsters());
        window.update(ui, &world(), Point::default());
        assert!(window.toggle(ui), "B opens it");
        window.update(ui, &world(), Point::default());
        window
    }

    #[test]
    fn b_opens_it_only_while_the_server_lets_us_build() {
        let mut ui = ui();
        let mut window = BuildWindow::new();
        window.update(&mut ui, &World::default(), Point::default());
        assert!(!window.toggle(&mut ui));
        assert!(!ui.is_visible(ids::BUILD));
        let _opened = opened(&mut ui);
        assert!(ui.is_visible(ids::BUILD));
        assert_eq!(ui.text(ids::BUILD_COUNT), Some("5"));
    }

    #[test]
    fn the_taskbar_has_its_button_only_while_the_server_lets_us_build() {
        let mut ui = ui();
        ui.add(&Layout::parse(INVENTORY).unwrap()).unwrap();
        let width = |ui: &mut Ui| {
            ui.layout(1280.0, 800.0);
            ui.rect(ids::TASKBAR).unwrap().w
        };
        assert_eq!(width(&mut ui), TASKBAR.0, "as its layout has it");
        let mut window = BuildWindow::new();
        window.update(&mut ui, &World::default(), Point::default());
        assert!(!ui.is_visible(ids::TASKBAR_BUILD));
        assert_eq!(width(&mut ui), TASKBAR.0);
        window.update(&mut ui, &world(), Point::default());
        assert!(ui.is_visible(ids::TASKBAR_BUILD));
        assert_eq!(width(&mut ui), TASKBAR.0 + BUTTON + BUTTON_GAP);
        // Nothing else of the taskbar is under it.
        let button = ui.rect(ids::TASKBAR_BUILD).unwrap();
        let (before, after) = (ids::TASKBAR_PAGE_UP, ids::TASKBAR_MESSENGER);
        assert!(ui.rect(before).unwrap().right() <= button.x);
        assert!(button.right() <= ui.rect(after).unwrap().x);
        // Its name and key show under the pointer.
        ui.pointer_moved(button.x + 5.0, button.y + 5.0);
        window.update(&mut ui, &world(), Point::default());
        let line = ui.tooltip().first().map(|(line, _)| line.as_str());
        assert_eq!(line, Some("Build (B)"));
        window.reset(&mut ui);
        assert!(!ui.is_visible(ids::TASKBAR_BUILD));
    }

    #[test]
    fn the_lists_show_names_numbers_and_what_is_placed_nearest_first() {
        let mut ui = ui();
        let mut window = opened(&mut ui);
        assert!(rows(&ui).is_empty(), "pictures, not rows");
        let monster = |number| Picked::Placeable(PaletteTab::Monsters, number);
        assert_eq!(cells(&window), [monster(101), monster(102)]);
        assert_eq!(ui.text(ids::BUILD_STATUS), Some("2 of 1000 placed"));
        // The name shows under the pointer, and under the grid once picked.
        point(&mut ui, 1);
        window.update(&mut ui, &world(), Point::default());
        let tooltip = |ui: &Ui| ui.tooltip().first().map(|(line, _)| line.clone());
        assert_eq!(tooltip(&ui).as_deref(), Some("Hopper Chief (102)"));
        press(&mut window, &mut ui, 0);
        assert_eq!(ui.text(ids::BUILD_PICKED), Some("Grey Hopper (101)"));
        window.clicked(&mut ui, ids::BUILD_TAB_PACKS);
        window.update(&mut ui, &world(), Point::default());
        assert_eq!(cells(&window), [Picked::Placeable(PaletteTab::Packs, 7)]);
        press(&mut window, &mut ui, 0);
        assert_eq!(ui.text(ids::BUILD_PICKED), Some("Hopper Chief ×3 (pack 7)"));
        window.clicked(&mut ui, ids::BUILD_TAB_PLACED);
        window.update(&mut ui, &world(), Point::default());
        assert_eq!(
            rows(&ui),
            ["#2 Hopper Chief ×4, 10 m", "#1 Grey Hopper ×4, 30 m"]
        );
        // A name or a number typed shows only what has it.
        ui.set_text(ids::BUILD_SEARCH, "grey");
        window.update(&mut ui, &world(), Point::default());
        assert_eq!(rows(&ui), ["#1 Grey Hopper ×4, 30 m"]);
        window.clicked(&mut ui, ids::BUILD_TAB_NPCS);
        ui.set_text(ids::BUILD_SEARCH, "9001");
        window.update(&mut ui, &world(), Point::default());
        assert_eq!(cells(&window), [Picked::Placeable(PaletteTab::Npcs, 9001)]);
        ui.set_text(ids::BUILD_SEARCH, "nobody");
        window.update(&mut ui, &world(), Point::default());
        assert!(cells(&window).is_empty());
        assert!(!ui.is_visible(ids::BUILD_GRID) && ui.is_visible(ids::BUILD_EMPTY));
    }

    #[test]
    fn the_grid_asks_for_the_pictures_it_shows_once_each() {
        let mut ui = ui();
        let mut window = opened(&mut ui);
        ui.layout(1280.0, 800.0);
        // Cells of 55 × 57, less the edge.
        let asked = window.looks(&ui);
        assert_eq!(asked, Some(((51, 53), vec![101, 102])));
        let slot = ui.slot(ids::BUILD_GRID, 0).unwrap();
        assert!(slot.pending, "not drawn until its picture is");
        assert_eq!(slot.name, "Grey Hopper (101)");
        let (_, name) = window.pictured(101);
        window.not_pictured(102);
        window.update(&mut ui, &world(), Point::default());
        assert_eq!(window.looks(&ui), None, "neither is asked for again");
        let icon = |ui: &Ui, cell| ui.slot(ids::BUILD_GRID, cell).map(|i| i.icon.clone());
        assert_eq!(icon(&ui, 0), Some(name));
        assert_eq!(icon(&ui, 1), Some(String::new()), "it has no picture");
        // The pack's leader is a monster that has its picture already; how
        // many it is stands in its corner.
        window.clicked(&mut ui, ids::BUILD_TAB_PACKS);
        window.update(&mut ui, &world(), Point::default());
        assert_eq!(window.looks(&ui), None);
        assert_eq!(ui.slot(ids::BUILD_GRID, 0).map(|i| i.count), Some(3));
        // What is placed has no pictures.
        window.clicked(&mut ui, ids::BUILD_TAB_PLACED);
        window.update(&mut ui, &world(), Point::default());
        assert_eq!(window.looks(&ui), None);
        // Another scale: pictures of another size.
        window.clicked(&mut ui, ids::BUILD_TAB_MONSTERS);
        window.update(&mut ui, &world(), Point::default());
        ui.set_scale(2.0);
        ui.layout(1280.0, 1000.0);
        let asked = window.looks(&ui);
        assert_eq!(asked, Some(((102, 106), vec![101, 102])));
    }

    #[test]
    fn the_wheel_turns_the_pages() {
        let mut ui = ui();
        let mut world = world();
        if let Some(build) = &mut world.build {
            build.placeables = (0..45)
                .map(|n| placeable(PaletteTab::Monsters, 200 + n, 200 + n, 1))
                .collect();
        }
        let mut window = opened(&mut ui);
        window.update(&mut ui, &world, Point::default());
        assert_eq!(cells(&window).len(), CELLS);
        assert_eq!(ui.text(ids::BUILD_PAGE), Some("1 / 3"));
        let mut turned = |ui: &mut Ui, lines| {
            let taken = window.wheel(ui, lines);
            window.update(ui, &world, Point::default());
            (taken, ui.text(ids::BUILD_PAGE).unwrap_or("").to_owned())
        };
        ui.pointer_moved(1_000.0, 700.0);
        assert_eq!(turned(&mut ui, -1.0), (false, "1 / 3".to_owned()));
        point(&mut ui, 0);
        assert_eq!(turned(&mut ui, -1.0), (true, "2 / 3".to_owned()));
        // A touchpad's small steps add up; the ends hold.
        assert_eq!(turned(&mut ui, -0.5), (true, "2 / 3".to_owned()));
        assert_eq!(turned(&mut ui, -0.5), (true, "3 / 3".to_owned()));
        assert_eq!(turned(&mut ui, -4.0), (true, "3 / 3".to_owned()));
        assert_eq!(turned(&mut ui, 9.0), (true, "1 / 3".to_owned()));
    }

    #[test]
    fn place_places_at_each_click_until_stopped() {
        let mut ui = ui();
        let mut window = opened(&mut ui);
        assert_eq!(window.clicked(&mut ui, ids::BUILD_PLACE), Some(Vec::new()));
        assert_eq!(window.aim(&ui), None, "nothing picked yet");
        window.pressed(&mut ui, 0, PointerButton::Secondary);
        window.pressed(&mut ui, 19, PointerButton::Main);
        assert_eq!(window.picked, None, "the right button, or nothing there");
        // A click on a picture is enough; Place stops it and starts again.
        press(&mut window, &mut ui, 1);
        assert_eq!(window.aim(&ui), Some(BuildAim::Monster(102, 0)));
        window.clicked(&mut ui, ids::BUILD_PLACE);
        assert_eq!(window.aim(&ui), None);
        window.clicked(&mut ui, ids::BUILD_PLACE);
        assert_eq!(window.aim(&ui), Some(BuildAim::Monster(102, 0)));
        press(&mut window, &mut ui, 0);
        ui.set_text(ids::BUILD_FACING, "90");
        assert_eq!(window.aim(&ui), Some(BuildAim::Monster(101, 90)));
        let at = Point::new(500, 600);
        let placed = Placement {
            id: 0,
            kind: PlaceKind::Monster,
            number: 101,
            at,
            rotation: Some(90),
            count: 5,
            radius: 800,
            respawn: 60,
        };
        for _ in 0..2 {
            assert_eq!(
                window.clicked_ground(&ui, at),
                Some(Command::Place { placement: placed })
            );
        }
        window.update(&mut ui, &world(), Point::default());
        assert_eq!(ui.text(ids::BUILD_PLACE), Some("Stop"));
        // Fields that make no sense say so and send nothing.
        ui.set_text(ids::BUILD_COUNT, "0");
        assert_eq!(window.clicked_ground(&ui, at), None);
        assert_eq!(window.status, "Count: a number from 1.");
        // A right click stops it; Escape then closes the window.
        assert!(window.secondary());
        assert_eq!(window.clicked_ground(&ui, at), None);
        assert!(window.cancel(&mut ui));
        assert!(!ui.is_visible(ids::BUILD));
    }

    #[test]
    fn an_item_clicked_goes_into_the_bag() {
        let mut ui = ui();
        let mut window = opened(&mut ui);
        window.set_items(&crate::build_items::tests::items());
        press(&mut window, &mut ui, 0);
        assert!(window.aim(&ui).is_some());
        window.clicked(&mut ui, ids::BUILD_TAB_ITEMS);
        window.update(&mut ui, &world(), Point::default());
        assert_eq!(window.aim(&ui), None, "nothing is placed meanwhile");
        assert!(ui.is_visible(ids::BUILD_GIVING) && !ui.is_visible(ids::BUILD_PLACING));
        assert_eq!(window.looks(&ui), None, "icons, no pictures to draw");
        let firsts = [10, 12_200, 27_001].map(Picked::Item);
        assert_eq!(cells(&window), firsts);
        let icon = ui.slot(ids::BUILD_GRID, 0).map(|item| item.icon.clone());
        assert_eq!(icon.as_deref(), Some("icon/item/10.tga"));
        // One of it as it is, then five of what the fields say.
        let asked = |line: &str| {
            Some(Command::Chat {
                kind: ChatKind::Talk,
                text: line.to_owned(),
            })
        };
        let main = PointerButton::Main;
        assert_eq!(window.pressed(&mut ui, 0, main), asked("/item 10 1"));
        ui.set_text(ids::BUILD_UPGRADE, "9");
        ui.set_text(ids::BUILD_GIVE_COUNT, "5");
        assert_eq!(window.pressed(&mut ui, 0, main), asked("/item 19 5"));
        assert_eq!(window.pressed(&mut ui, 2, main), asked("/item 27001 5"));
        assert_eq!(window.pressed(&mut ui, 0, PointerButton::Secondary), None);
        assert_eq!(window.aim(&ui), None);
        window.pressed(&mut ui, 0, main);
        window.update(&mut ui, &world(), Point::default());
        assert_eq!(ui.text(ids::BUILD_PICKED), Some("Sword+9 (19)"));
        ui.set_text(ids::BUILD_GIVE_COUNT, "0");
        assert_eq!(window.pressed(&mut ui, 0, main), None);
        assert_eq!(window.status, "Count: a number from 1.");
        // The kinds, then the other lists' fields again.
        window.clicked(&mut ui, ids::BUILD_KIND_ARMOUR);
        window.update(&mut ui, &world(), Point::default());
        assert_eq!(cells(&window), [Picked::Item(12_200)]);
        window.clicked(&mut ui, ids::BUILD_TAB_NPCS);
        window.update(&mut ui, &world(), Point::default());
        assert!(ui.is_visible(ids::BUILD_PLACING) && !ui.is_visible(ids::BUILD_GIVING));
        assert_eq!(ui.text(ids::BUILD_PICKED), Some(""));
    }

    /// A world as [`world`], where our character is a warrior (class 0) of
    /// level 10, the sword is for warriors from level 5 (its +9 from 45)
    /// and the cap for ninjas from level 20; the potion is not worn.
    fn world_of_a_warrior() -> World {
        let mut world = world();
        world.me = Some(m2_core::Me {
            vid: 1,
            name: "Us".to_owned(),
            class: 0,
            empire: m2_core::Empire::Shinsoo,
            position: (0, 0, 0),
        });
        world.points.insert(LEVEL, 10);
        let needs = |vnum, races, level| Wearable { vnum, races, level };
        world.build.as_mut().unwrap().wearables = vec![
            needs(10, 0b0001_0001, 5),
            needs(19, 0b0001_0001, 45),
            needs(12_200, 0b0010_0010, 20),
        ];
        world
    }

    #[test]
    fn what_an_item_needs_of_its_wearer_shows_under_the_pointer() {
        let mut ui = ui();
        let mut window = opened(&mut ui);
        window.set_items(&crate::build_items::tests::items());
        window.clicked(&mut ui, ids::BUILD_TAB_ITEMS);
        let world = world_of_a_warrior();
        window.update(&mut ui, &world, Point::default());
        let mut lines = |ui: &mut Ui, cell: usize| {
            point(ui, cell);
            window.update(ui, &world, Point::default());
            let lines = ui.tooltip().to_vec();
            lines.into_iter().skip(1).collect::<Vec<_>>()
        };
        let enough = |line: &str| (line.to_owned(), TOOLTIP_DETAIL);
        let lacking = |line: &str| (line.to_owned(), LACKING);
        assert_eq!(
            lines(&mut ui, 0),
            [enough("From level 5"), enough("For Warrior")]
        );
        assert_eq!(
            lines(&mut ui, 1),
            [lacking("From level 20"), lacking("For Ninja")]
        );
        // Not worn: what it gives, and no needs.
        let gives = ("Health +300".to_owned(), TOOLTIP_DETAIL);
        assert_eq!(lines(&mut ui, 2), [gives]);
        // The upgrade a click gives has needs of its own.
        ui.set_text(ids::BUILD_UPGRADE, "9");
        assert_eq!(
            lines(&mut ui, 0),
            [lacking("From level 45"), enough("For Warrior")]
        );
    }

    #[test]
    fn wearable_shows_only_what_our_character_may_wear_now() {
        let mut ui = ui();
        let mut window = opened(&mut ui);
        window.set_items(&crate::build_items::tests::items());
        window.clicked(&mut ui, ids::BUILD_TAB_ITEMS);
        let mut world = world_of_a_warrior();
        window.clicked(&mut ui, ids::BUILD_WEARABLE);
        window.update(&mut ui, &world, Point::default());
        assert_eq!(cells(&window), [Picked::Item(10)]);
        // With the upgrade asked for, at our level now.
        ui.set_text(ids::BUILD_UPGRADE, "9");
        window.update(&mut ui, &world, Point::default());
        assert_eq!(cells(&window), []);
        assert!(ui.is_visible(ids::BUILD_EMPTY));
        world.points.insert(LEVEL, 45);
        window.update(&mut ui, &world, Point::default());
        assert_eq!(cells(&window), [Picked::Item(10)]);
        // Of the kind shown, and for who we are.
        window.clicked(&mut ui, ids::BUILD_KIND_ARMOUR);
        window.update(&mut ui, &world, Point::default());
        assert_eq!(cells(&window), [], "the cap is a ninja's");
        world.me.as_mut().unwrap().class = 5;
        window.update(&mut ui, &world, Point::default());
        assert_eq!(cells(&window), [Picked::Item(12_200)]);
        // Again: all of them.
        window.clicked(&mut ui, ids::BUILD_KIND_ALL);
        window.clicked(&mut ui, ids::BUILD_WEARABLE);
        window.update(&mut ui, &world, Point::default());
        assert_eq!(cells(&window).len(), 3);
    }

    #[test]
    fn an_item_is_laid_at_each_click_on_the_ground() {
        let mut ui = ui();
        let mut window = opened(&mut ui);
        window.set_items(&crate::build_items::tests::items());
        window.clicked(&mut ui, ids::BUILD_TAB_ITEMS);
        window.clicked(&mut ui, ids::BUILD_TO_GROUND);
        window.update(&mut ui, &world(), Point::default());
        assert_eq!(
            ui.text(ids::BUILD_STATUS),
            Some("Click an item, then the ground.")
        );
        ui.set_text(ids::BUILD_GIVE_COUNT, "5");
        assert_eq!(window.pressed(&mut ui, 2, PointerButton::Main), None);
        assert_eq!(window.aim(&ui), Some(BuildAim::Item(27_001)));
        let at = Point::new(500, 600);
        let laid = Command::LayItem {
            vnum: 27_001,
            count: 5,
            at,
        };
        for _ in 0..2 {
            assert_eq!(window.clicked_ground(&ui, at), Some(laid.clone()));
        }
        // Another list, a right click or Escape stops it.
        window.clicked(&mut ui, ids::BUILD_TAB_NPCS);
        assert_eq!(window.aim(&ui), None);
        window.clicked(&mut ui, ids::BUILD_TAB_ITEMS);
        window.pressed(&mut ui, 2, PointerButton::Main);
        assert!(window.secondary());
        window.pressed(&mut ui, 2, PointerButton::Main);
        assert!(window.cancel(&mut ui) && ui.is_visible(ids::BUILD));
        assert_eq!(window.aim(&ui), None);
        window.clicked(&mut ui, ids::BUILD_TO_BAG);
        assert!(window.pressed(&mut ui, 2, PointerButton::Main).is_some());
    }

    #[test]
    fn a_shop_drops_and_the_start_open_beside_the_items() {
        let mut ui = ui();
        let mut window = opened(&mut ui);
        window.set_items(&crate::build_items::tests::items());
        let show = |window: &mut BuildWindow, ui: &mut Ui, world: &World| {
            window.update(ui, world, Point::default());
        };
        assert!(!ui.is_visible(ids::BUILD_ECONOMY), "nothing picked");
        press(&mut window, &mut ui, 0);
        assert!(ui.is_visible(ids::BUILD_ECONOMY));
        assert_eq!(ui.text(ids::BUILD_ECONOMY), Some("Drops"));
        // A pack's monsters have drops of their own; an NPC has a shop.
        window.clicked(&mut ui, ids::BUILD_TAB_PACKS);
        window.update(&mut ui, &world(), Point::default());
        press(&mut window, &mut ui, 0);
        assert!(!ui.is_visible(ids::BUILD_ECONOMY));
        window.clicked(&mut ui, ids::BUILD_TAB_NPCS);
        window.update(&mut ui, &world(), Point::default());
        press(&mut window, &mut ui, 0);
        assert_eq!(ui.text(ids::BUILD_ECONOMY), Some("Shop"));
        assert_eq!(
            window.clicked(&mut ui, ids::BUILD_ECONOMY),
            Some(vec![Command::AskEconomy(EconomyOf::Shop(9001))])
        );
        assert_eq!(window.aim(&ui), None, "nothing is placed meanwhile");
        let mut world = world();
        let build = world.build.as_mut().unwrap();
        let told = m2_core::Told {
            own: false,
            what: Vec::new(),
        };
        build.shops.insert(9001, told);
        build.economy_told.insert(EconomyOf::Shop(9001), 1);
        show(&mut window, &mut ui, &world);
        assert!(ui.is_visible(ids::BUILD_LIST) && ui.is_visible(ids::BUILD_GIVING));
        assert_eq!(ui.text(ids::BUILD_LIST_TITLE), Some("Trader: shop"));
        assert_eq!(ui.text(ids::BUILD_TO_LIST), Some("Shop"));
        assert!(ui.is_visible(ids::BUILD_TO_LIST));
        // An item clicked goes into it.
        ui.set_text(ids::BUILD_UPGRADE, "3");
        let offer = m2_core::ShopOffer {
            vnum: 13,
            count: 1,
            price: None,
        };
        assert_eq!(
            window.pressed(&mut ui, 0, PointerButton::Main),
            Some(Command::SetShop {
                npc: 9001,
                offers: Some(vec![offer])
            })
        );
        // The start takes its place; Escape closes it, then the window.
        assert_eq!(
            window.clicked(&mut ui, ids::BUILD_TO_START),
            Some(vec![Command::AskEconomy(EconomyOf::Start)])
        );
        show(&mut window, &mut ui, &world);
        assert!(!ui.is_visible(ids::BUILD_TO_LIST));
        assert_eq!(window.clicked(&mut ui, ids::BUILD_TO_START), Some(vec![]));
        assert!(window.cancel(&mut ui));
        assert!(!ui.is_visible(ids::BUILD_LIST) && ui.is_visible(ids::BUILD));
        assert!(matches!(
            window.pressed(&mut ui, 0, PointerButton::Main),
            Some(Command::Chat { .. })
        ));
        // Something placed opens its own as well; closing closes both.
        window.clicked(&mut ui, ids::BUILD_TAB_PLACED);
        show(&mut window, &mut ui, &world);
        window.clicked(&mut ui, ids::BUILD_ROWS[1]);
        assert_eq!(
            window.clicked(&mut ui, ids::BUILD_ECONOMY),
            Some(vec![Command::AskEconomy(EconomyOf::Loot(101))])
        );
        window.clicked(&mut ui, ids::BUILD_CLOSE);
        assert!(!ui.is_visible(ids::BUILD_LIST) && !ui.is_visible(ids::BUILD));
    }

    #[test]
    fn what_to_open_is_read_from_the_command_line() {
        assert_eq!(economy_of("shop:9001"), Ok(EconomyOf::Shop(9001)));
        assert_eq!(economy_of("drops:101"), Ok(EconomyOf::Loot(101)));
        assert_eq!(economy_of("start"), Ok(EconomyOf::Start));
        for wrong in ["shop", "shop:x", "start:1", "gold:5", ""] {
            assert!(economy_of(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn something_placed_moves_changes_and_goes() {
        let mut ui = ui();
        let mut window = opened(&mut ui);
        window.clicked(&mut ui, ids::BUILD_TAB_PLACED);
        window.update(&mut ui, &world(), Point::default());
        window.clicked(&mut ui, ids::BUILD_ROWS[1]);
        assert_eq!(ui.text(ids::BUILD_COUNT), Some("4"), "its own values");
        assert_eq!(ui.text(ids::BUILD_RADIUS), Some("8"));
        let one = *world().build.unwrap().placements.get(&1).unwrap();
        window.clicked(&mut ui, ids::BUILD_MOVE);
        assert_eq!(window.aim(&ui), Some(BuildAim::Monster(101, 0)));
        let at = Point::new(-200, 50);
        assert_eq!(
            window.clicked_ground(&ui, at),
            Some(Command::Place {
                placement: Placement { at, ..one }
            })
        );
        assert_eq!(window.aim(&ui), None, "one click moves it");
        ui.set_text(ids::BUILD_COUNT, "9");
        assert_eq!(
            window.clicked(&mut ui, ids::BUILD_APPLY),
            Some(vec![Command::Place {
                placement: Placement { count: 9, ..one }
            }])
        );
        assert_eq!(
            window.clicked(&mut ui, ids::BUILD_DELETE),
            Some(vec![Command::Unplace { id: 1 }])
        );
        assert_eq!(window.clicked(&mut ui, ids::BUILD_DELETE), Some(Vec::new()));
        assert_eq!(window.status, "Pick something placed.");
    }

    #[test]
    fn leaving_the_world_or_losing_build_mode_closes_it() {
        let mut ui = ui();
        let mut window = opened(&mut ui);
        press(&mut window, &mut ui, 0);
        assert!(window.aim(&ui).is_some());
        window.update(&mut ui, &World::default(), Point::default());
        assert!(!ui.is_visible(ids::BUILD));
        assert_eq!(window.aim(&ui), None);
    }
}
