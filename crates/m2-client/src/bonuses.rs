//! The bonuses one copy of an item has, in `openm2 play`
//! (`docs/specs/ui.md`, "Bonuses of one copy";
//! `docs/specs/protocol/openm2/bonuses.md`): in words for its tooltip, and
//! the window of a change the server offered: one added, or all of them
//! changed. The window shows the item and the bonuses it has, the chance and
//! what a failure costs. The server has the last word: the item changes when
//! its answer does.
//!
//! - An item of the bag put onto another asks the server (`inventory.rs`);
//!   one that adds or changes bonuses gets an offer.
//! - The button does it. The server answers with the next offer, so the
//!   window stays open and shows what came of it; the button waits a moment
//!   then, so that a second click doesn't change what nobody has read.
//! - The X, Cancel, Escape, either item's place changing, or an upgrade,
//!   shop, teacher or stable opening close it.

use m2_assets::items::Items;
use m2_core::{BonusOffer, BonusWork, Command, Item, Millis, Window, World};
use m2_ui::{Colour, SlotItem, Ui};

use crate::ground::item_name;
use crate::interface::ids;
use crate::item_values::rolled_line;

/// How long the button waits after a change, in milliseconds.
const READING: u64 = 400;

/// What the bonuses of this copy of `item` add, a line each, for its
/// tooltip.
pub(crate) fn rolled_lines(item: &Item) -> Vec<(String, Colour)> {
    item.bonuses
        .iter()
        .filter_map(|(kind, value)| rolled_line(*kind, *value))
        .collect()
}

/// The bonuses window's state between frames.
pub(crate) struct BonusWindow {
    items: Items,
    /// The offer shown, to tell when another opens.
    open: Option<BonusOffer>,
    /// The last frame's time, and when the button may be pressed.
    now: Millis,
    ready: Millis,
}

/// The window's text: the item put on and how many are left, the gear, its
/// bonuses, what became of the last change or what this one costs, the
/// chance or why there is none, and the button.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Lines {
    pub title: String,
    pub name: String,
    pub bonuses: [String; 5],
    pub last: String,
    pub next: String,
    /// The button that does it; none when it can do no more.
    pub button: Option<&'static str>,
}

impl BonusWindow {
    pub fn new() -> Self {
        Self {
            items: Items::default(),
            open: None,
            now: Millis(0),
            ready: Millis(0),
        }
    }

    /// The asset folder's items (names, icons, sizes).
    pub fn set_items(&mut self, items: Items) {
        self.items = items;
    }

    /// Forgets the game (on leaving it).
    pub fn reset(&mut self, ui: &mut Ui) {
        self.open = None;
        ui.set_visible(ids::BONUSES, false);
    }

    /// True while an offer is shown.
    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// The button: the command, while an offer is shown that can still do
    /// something, and not just after the change before.
    pub fn accept(&self) -> Option<Command> {
        let offer = self.open?;
        (offer.chance > 0 && self.now >= self.ready).then_some(Command::ChangeBonuses { offer })
    }

    /// The icon and size of item `vnum` for a slot.
    fn slot_item(&self, vnum: u32) -> SlotItem {
        let info = self.items.get(vnum);
        SlotItem {
            icon: info
                .and_then(|info| info.icon.as_deref())
                .map(|path| String::from_utf8_lossy(path).into_owned())
                .unwrap_or_default(),
            name: item_name(Some(&self.items), vnum),
            count: 1,
            height: info.map_or(1, |info| u16::from(info.record.size.clamp(1, 3))),
            dimmed: false,
            pending: false,
            cooldown: None,
        }
    }

    /// The window's text for `offer`.
    pub(crate) fn lines(&self, world: &World, offer: &BonusOffer) -> Lines {
        let at = |slot, vnum| {
            let item = world.items.get(&(Window::Inventory, slot));
            item.filter(|item| item.vnum == vnum)
        };
        let used = item_name(Some(&self.items), offer.used);
        let left = at(offer.slot, offer.used).map_or(0, |item| item.count);
        let mut rows: Vec<String> = at(offer.onto, offer.vnum)
            .map(rolled_lines)
            .unwrap_or_default()
            .into_iter()
            .map(|(line, _)| line)
            .collect();
        let has = rows.len();
        let changes = offer.work == BonusWork::Change;
        if let Some(added) = rows
            .last_mut()
            .filter(|_| offer.last == Some(true) && !changes)
        {
            added.push_str(" (new)");
        }
        if rows.is_empty() {
            rows.push("No bonuses of its own".to_owned());
        }
        let mut rows = rows.into_iter();
        let last = match (offer.last, changes) {
            (None, true) => "The ones it has now are lost.".to_owned(),
            (None, false) if offer.chance >= 100 => "It always works.".to_owned(),
            (None, false) => format!("If it fails, only the {used} is lost."),
            (Some(true), true) => "Its bonuses are new ones.".to_owned(),
            (Some(true), false) => "It worked: one more bonus.".to_owned(),
            (Some(false), _) => "It failed: no bonus was added.".to_owned(),
        };
        let next = match (offer.chance, changes) {
            (0, _) if left == 0 => "That was the last one here.".to_owned(),
            (0, _) => "It can do no more for this item.".to_owned(),
            (_, true) if offer.last.is_some() => "Change again, and these are lost.".to_owned(),
            (_, true) => match has {
                1 => "Its bonus becomes another one.".to_owned(),
                _ => format!("All {has} become others."),
            },
            (chance, false) => format!("Chance: {chance}%"),
        };
        Lines {
            title: if left > 1 {
                format!("{used} ({left})")
            } else {
                used
            },
            name: item_name(Some(&self.items), offer.vnum),
            bonuses: std::array::from_fn(|_| rows.next().unwrap_or_default()),
            last,
            next,
            button: (offer.chance > 0).then_some(if changes { "Change" } else { "Add" }),
        }
    }

    /// Writes the offer open into the window, titled by the item put on.
    pub fn update(&mut self, ui: &mut Ui, world: &World, now: Millis) {
        let opened = world.bonuses.is_some() && world.bonuses != self.open;
        self.open = world.bonuses;
        self.now = now;
        ui.set_visible(ids::BONUSES, self.open.is_some());
        let Some(offer) = &self.open else {
            return;
        };
        let lines = self.lines(world, offer);
        if opened {
            ui.raise(ids::BONUSES);
            // Pressed on the offer before, it is no click on this one.
            ui.unpress(ids::BONUSES_OK);
        }
        ui.set_text(ids::BONUSES_TITLE, &lines.title);
        ui.set_text(ids::BONUSES_NAME, &lines.name);
        ui.clear_slots(ids::BONUSES_ICON);
        ui.set_slot(ids::BONUSES_ICON, 0, Some(self.slot_item(offer.vnum)));
        for (id, line) in ids::BONUSES_LINE.iter().zip(&lines.bonuses) {
            ui.set_text(id, line);
        }
        ui.set_text(ids::BONUSES_LAST, &lines.last);
        ui.set_text(ids::BONUSES_NEXT, &lines.next);
        ui.set_visible(ids::BONUSES_OK, lines.button.is_some());
        ui.set_text(ids::BONUSES_OK, lines.button.unwrap_or_default());
        let answered = offer.last.is_some();
        ui.set_text(
            ids::BONUSES_CANCEL,
            if answered { "Close" } else { "Cancel" },
        );
        if opened && answered {
            self.ready = now.plus(READING);
        }
    }
}

#[cfg(test)]
mod tests {
    use m2_assets::items::ItemInfo;
    use m2_formats::{ItemRecord, RawStr};

    use super::*;

    const BLADE: u32 = 2601;
    const PAINT: u32 = 2611;

    fn items() -> Items {
        let record = |vnum, name: &str| ItemInfo {
            record: ItemRecord {
                vnum,
                locale_name: RawStr::from(name),
                size: 2,
                ..ItemRecord::default()
            },
            icon: None,
            model: None,
            glow: 0,
        };
        Items::from_infos(
            vec![record(BLADE, "Pale Blade+3"), record(PAINT, "Bright Paint")],
            None,
        )
    }

    fn window() -> BonusWindow {
        let mut window = BonusWindow::new();
        window.set_items(items());
        window
    }

    fn item(vnum: u32, count: u8, bonuses: &[(u8, u16)]) -> Item {
        Item {
            vnum,
            count,
            flags: 0,
            anti_flags: 0,
            sockets: [0; 3],
            bonuses: bonuses.to_vec(),
        }
    }

    /// A blade with `bonuses` in slot 3, `left` paints in slot 8, and an
    /// offer of `work`.
    fn world(work: BonusWork, left: u8, bonuses: &[(u8, u16)]) -> (World, BonusOffer) {
        let offer = BonusOffer {
            work,
            slot: 8,
            used: PAINT,
            onto: 3,
            vnum: BLADE,
            chance: 50,
            last: None,
        };
        let mut world = World {
            bonuses: Some(offer),
            ..World::default()
        };
        let blade = item(BLADE, 1, bonuses);
        world.items.insert((Window::Inventory, 3), blade);
        if left > 0 {
            let paint = item(PAINT, left, &[]);
            world.items.insert((Window::Inventory, 8), paint);
        }
        (world, offer)
    }

    #[test]
    fn a_tooltip_says_what_this_copy_adds() {
        let blade = item(BLADE, 1, &[(15, 7), (1, 500), (17, 9)]);
        let lines: Vec<String> = rolled_lines(&blade).into_iter().map(|(l, _)| l).collect();
        assert_eq!(
            lines,
            [
                "Critical hits 7%",
                "Most health +500",
                "Against half-humans +9%"
            ]
        );
        // A number this build has no words for says nothing.
        assert!(rolled_lines(&item(BLADE, 1, &[(200, 1)])).is_empty());
    }

    #[test]
    fn the_window_says_what_it_does_and_what_came_of_it() {
        let window = window();
        let (mut world, offer) = world(BonusWork::Add, 3, &[(15, 7)]);
        let lines = window.lines(&world, &offer);
        assert_eq!(lines.title, "Bright Paint (3)");
        assert_eq!(lines.name, "Pale Blade+3");
        assert_eq!(lines.bonuses, ["Critical hits 7%", "", "", "", ""]);
        assert_eq!(lines.last, "If it fails, only the Bright Paint is lost.");
        assert_eq!(lines.next, "Chance: 50%");
        assert_eq!(lines.button, Some("Add"));
        let sure = BonusOffer {
            chance: 100,
            ..offer
        };
        assert_eq!(window.lines(&world, &sure).last, "It always works.");

        // Added: the new one is the last.
        let blade = item(BLADE, 1, &[(15, 7), (1, 500)]);
        world.items.insert((Window::Inventory, 3), blade);
        let worked = BonusOffer {
            last: Some(true),
            ..offer
        };
        let lines = window.lines(&world, &worked);
        assert_eq!(lines.bonuses[0], "Critical hits 7%");
        assert_eq!(lines.bonuses[1], "Most health +500 (new)");
        assert_eq!(lines.last, "It worked: one more bonus.");
        let failed = BonusOffer {
            last: Some(false),
            ..offer
        };
        let lines = window.lines(&world, &failed);
        assert_eq!(lines.bonuses[1], "Most health +500");
        assert_eq!(lines.last, "It failed: no bonus was added.");

        // It can do no more: why, and no button.
        let full = BonusOffer {
            chance: 0,
            ..worked
        };
        let lines = window.lines(&world, &full);
        assert_eq!(lines.next, "It can do no more for this item.");
        assert_eq!(lines.button, None);
        world.items.remove(&(Window::Inventory, 8));
        let lines = window.lines(&world, &full);
        assert_eq!(lines.next, "That was the last one here.");
        assert_eq!(lines.title, "Bright Paint");
    }

    #[test]
    fn changing_says_that_what_is_there_goes() {
        let window = window();
        let (world, offer) = world(BonusWork::Change, 1, &[(15, 7), (1, 500)]);
        let sure = BonusOffer {
            chance: 100,
            ..offer
        };
        let lines = window.lines(&world, &sure);
        assert_eq!(lines.last, "The ones it has now are lost.");
        assert_eq!(lines.next, "All 2 become others.");
        assert_eq!(lines.button, Some("Change"));
        let changed = BonusOffer {
            last: Some(true),
            ..sure
        };
        let lines = window.lines(&world, &changed);
        assert_eq!(lines.last, "Its bonuses are new ones.");
        assert_eq!(lines.next, "Change again, and these are lost.");
        assert!(lines.bonuses.iter().all(|line| !line.contains("new")));
    }

    #[test]
    fn the_button_waits_a_moment_after_each_change() {
        let skins = m2_ui::Skins::parse(crate::interface::SKIN).unwrap();
        let mut ui = Ui::new(skins, m2_ui::Fonts::empty());
        let layout = m2_ui::Layout::parse(crate::interface::BONUSES).unwrap();
        ui.add(&layout).unwrap();
        ui.layout(1280.0, 800.0);
        let mut window = window();
        window.update(&mut ui, &World::default(), Millis(100));
        assert!(!ui.is_visible(ids::BONUSES) && !window.is_open());
        assert_eq!(window.accept(), None);

        let (mut world, offer) = world(BonusWork::Change, 9, &[(15, 7)]);
        window.update(&mut ui, &world, Millis(200));
        assert!(ui.is_visible(ids::BONUSES) && ui.is_visible(ids::BONUSES_OK));
        assert_eq!(window.accept(), Some(Command::ChangeBonuses { offer }));
        // Its answer: read first, then the next.
        let next = BonusOffer {
            last: Some(true),
            ..offer
        };
        world.bonuses = Some(next);
        window.update(&mut ui, &world, Millis(1_000));
        assert_eq!(window.accept(), None);
        window.update(&mut ui, &world, Millis(1_399));
        assert_eq!(window.accept(), None);
        window.update(&mut ui, &world, Millis(1_400));
        assert_eq!(
            window.accept(),
            Some(Command::ChangeBonuses { offer: next })
        );
        // None left to do: no button.
        world.bonuses = Some(BonusOffer { chance: 0, ..next });
        window.update(&mut ui, &world, Millis(5_000));
        assert!(!ui.is_visible(ids::BONUSES_OK));
        window.update(&mut ui, &world, Millis(9_000));
        assert_eq!(window.accept(), None);
        window.reset(&mut ui);
        assert!(!ui.is_visible(ids::BONUSES) && !window.is_open());
    }
}
