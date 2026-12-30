//! Spirit stones in `openm2 play` (`docs/specs/ui.md`, "Spirit stones";
//! `docs/specs/protocol/openm2/sockets.md`): what the sockets of an item
//! hold, in words for its tooltip, and the window of a change the server
//! offered: a stone put in, the stones taken out, or the broken ones cleared
//! away. The window shows the item with its three sockets, the chance and
//! what a failure does. The server has the last word: the item changes when
//! its answer does.
//!
//! - An item of the bag put onto another asks the server (`inventory.rs`);
//!   a stone, or one of the two items that work on sockets, gets an offer.
//! - The button does it and closes the window; the X, Cancel, Escape, either
//!   item's place changing, or an upgrade, shop, teacher or stable opening
//!   close it.

use m2_assets::folder::InterfaceSound;
use m2_assets::items::Items;
use m2_content::{FREE_SOCKET, stone_fits, takes_stones};
use m2_core::{Command, SocketOffer, SocketWork, Window, World};
use m2_ui::{Colour, SlotItem, Ui};

use crate::ground::item_name;
use crate::interface::{TOOLTIP_DETAIL, ids, text};
use crate::item_values::{NOTHING, bonus_lines};

/// The kind of spirit stones (the client's numbering).
const SPIRIT_STONE: u8 = 10;

/// What a socket holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Socket {
    /// There is none.
    None,
    Free,
    /// This stone, whole or broken.
    Stone(u32),
}

impl Socket {
    /// What the server's number says (`Item::sockets`).
    fn of(number: u32) -> Self {
        match number {
            0 => Socket::None,
            FREE_SOCKET => Socket::Free,
            stone => Socket::Stone(stone),
        }
    }
}

/// An item's name, its number without one.
fn name(items: &Items, vnum: u32) -> String {
    items.get(vnum).map_or_else(
        || format!("item {vnum}"),
        |info| text(info.record.locale_name.as_bytes()),
    )
}

/// Whether item `vnum` is a stone that broke: one that goes into nothing.
fn broken(items: &Items, vnum: u32) -> bool {
    items.get(vnum).is_some_and(|info| {
        info.record.kind == SPIRIT_STONE
            && stone_fits(info.record.kind, info.record.wear_flags).is_none()
    })
}

/// What stone `vnum` adds in an item, in words, a bonus after another; what
/// it doesn't add is grey.
fn adds(items: &Items, vnum: u32) -> (String, Colour) {
    let lines = bonus_lines(items, vnum);
    let words: Vec<&str> = lines.iter().map(|(line, _)| line.as_str()).collect();
    let colour = lines
        .iter()
        .map(|(_, colour)| *colour)
        .find(|colour| *colour != NOTHING)
        .unwrap_or(NOTHING);
    if words.is_empty() {
        return ("No effect".to_owned(), NOTHING);
    }
    (words.join(", "), colour)
}

/// What the sockets of item `vnum` hold, for its tooltip: a line for each
/// stone and how many are free. None for an item whose sockets hold no
/// stones, such as a fishing pole.
pub(crate) fn socket_lines(items: &Items, vnum: u32, sockets: [u32; 3]) -> Vec<(String, Colour)> {
    let holds = items.get(vnum).is_some_and(|info| {
        let record = &info.record;
        takes_stones(record.kind, record.subtype, record.wear_flags)
    });
    if !holds {
        return Vec::new();
    }
    let mut lines = Vec::new();
    let mut free = 0;
    for socket in sockets.map(Socket::of) {
        match socket {
            Socket::None => {}
            Socket::Free => free += 1,
            Socket::Stone(stone) if broken(items, stone) => {
                lines.push((name(items, stone), NOTHING));
            }
            Socket::Stone(stone) => {
                let (adds, colour) = adds(items, stone);
                lines.push((format!("{}: {adds}", name(items, stone)), colour));
            }
        }
    }
    match free {
        0 => {}
        1 => lines.push(("1 free socket".to_owned(), TOOLTIP_DETAIL)),
        n => lines.push((format!("{n} free sockets"), TOOLTIP_DETAIL)),
    }
    lines
}

/// The sockets window's state between frames.
pub(crate) struct SocketWindow {
    items: Items,
    /// The offer shown, to tell when another opens.
    open: Option<SocketOffer>,
}

/// The window's text: the item, its sockets (a stone's name and what it
/// adds), the chance, what it risks or leaves, and the button.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Lines {
    pub name: String,
    pub sockets: [(String, String); 3],
    pub chance: String,
    pub fail: String,
    pub button: &'static str,
}

impl SocketWindow {
    pub fn new() -> Self {
        Self {
            items: Items::default(),
            open: None,
        }
    }

    /// The asset folder's items (names, icons, sizes, bonuses).
    pub fn set_items(&mut self, items: Items) {
        self.items = items;
    }

    /// Forgets the game (on leaving it).
    pub fn reset(&mut self, ui: &mut Ui) {
        self.open = None;
        ui.set_visible(ids::SOCKETS, false);
    }

    /// True while an offer is shown.
    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// The button: the command and its sound, while an offer is shown.
    pub fn accept(&self) -> Option<(Command, Option<InterfaceSound>)> {
        let offer = self.open?;
        let sound = (offer.work == SocketWork::PutIn).then_some(InterfaceSound::Stone);
        Some((Command::ChangeSockets { offer }, sound))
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

    /// The sockets the window shows for `offer`: as they will be, but for
    /// stones taken out, which are shown as they are, to see what comes out.
    fn sockets(world: &World, offer: &SocketOffer) -> [Socket; 3] {
        let there = world
            .items
            .get(&(Window::Inventory, offer.onto))
            .filter(|_| offer.work == SocketWork::TakeOut);
        there
            .map_or(offer.sockets, |item| item.sockets)
            .map(Socket::of)
    }

    /// The window's text for `offer`.
    pub(crate) fn lines(&self, world: &World, offer: &SocketOffer) -> Lines {
        let sockets = Self::sockets(world, offer).map(|socket| match socket {
            Socket::None => (String::new(), String::new()),
            Socket::Free => ("Free socket".to_owned(), String::new()),
            Socket::Stone(stone) => (name(&self.items, stone), adds(&self.items, stone).0),
        });
        let (chance, fail, button) = match offer.work {
            SocketWork::PutIn => (
                format!("Chance: {}%", offer.chance),
                "If it fails, the stone breaks and blocks the socket.",
                "Put in",
            ),
            SocketWork::TakeOut => (
                "The stones go into your bag.".to_owned(),
                "Each leaves a broken one behind.",
                "Take out",
            ),
            SocketWork::Clear => (
                "The broken stones go.".to_owned(),
                "Their sockets are free again.",
                "Clear",
            ),
        };
        Lines {
            name: name(&self.items, offer.vnum),
            sockets,
            chance,
            fail: fail.to_owned(),
            button,
        }
    }

    /// Writes the offer open into the window, titled by the item put on.
    pub fn update(&mut self, ui: &mut Ui, world: &World) {
        let opened = world.sockets.is_some() && world.sockets != self.open;
        self.open = world.sockets;
        ui.set_visible(ids::SOCKETS, self.open.is_some());
        let Some(offer) = &self.open else {
            return;
        };
        if opened {
            ui.raise(ids::SOCKETS);
            // Pressed on the offer before, it is no click on this one.
            ui.unpress(ids::SOCKETS_OK);
        }
        let lines = self.lines(world, offer);
        ui.set_text(ids::SOCKETS_TITLE, &name(&self.items, offer.used));
        ui.set_text(ids::SOCKETS_NAME, &lines.name);
        ui.clear_slots(ids::SOCKETS_ICON);
        ui.set_slot(ids::SOCKETS_ICON, 0, Some(self.slot_item(offer.vnum)));
        for (id, socket) in ids::SOCKETS_SLOT.iter().zip(Self::sockets(world, offer)) {
            let shown = match socket {
                Socket::Stone(stone) => Some(self.slot_item(stone)),
                Socket::None | Socket::Free => None,
            };
            ui.set_slot(id, 0, shown);
            ui.set_visible(id, socket != Socket::None);
        }
        for ((stone, adds), (stone_id, adds_id)) in lines
            .sockets
            .iter()
            .zip(ids::SOCKETS_STONE.iter().zip(ids::SOCKETS_ADDS))
        {
            ui.set_text(stone_id, stone);
            ui.set_text(adds_id, adds);
        }
        ui.set_text(ids::SOCKETS_CHANCE, &lines.chance);
        ui.set_text(ids::SOCKETS_FAIL, &lines.fail);
        ui.set_text(ids::SOCKETS_OK, lines.button);
    }
}

#[cfg(test)]
mod tests {
    use m2_assets::items::ItemInfo;
    use m2_core::Item;
    use m2_formats::{ItemRecord, RawStr, proto::TypeValue};

    use super::*;

    const BLADE: u32 = 2601;
    const POLE: u32 = 2602;
    const KEEN: u32 = 2611;
    const OLD_WAR: u32 = 2612;
    const PIECE: u32 = 2619;

    fn items() -> Items {
        let stone = |kind, value| {
            let mut applies = [TypeValue::default(); 3];
            applies[0] = TypeValue { kind, value };
            applies
        };
        let record = |vnum, name: &str, kind, wear_flags, applies| ItemInfo {
            record: ItemRecord {
                vnum,
                locale_name: RawStr::from(name),
                kind,
                wear_flags,
                applies,
                size: 1,
                ..ItemRecord::default()
            },
            icon: None,
            model: None,
            glow: 0,
        };
        let none = [TypeValue::default(); 3];
        Items::from_infos(
            vec![
                record(BLADE, "Pale Blade+3", 1, 16, none),
                record(POLE, "Birch Pole", 13, 16, none),
                record(KEEN, "Keen Stone+1", 10, 16, stone(15, 2)),
                record(OLD_WAR, "War Stone+0", 10, 16, stone(59, 5)),
                record(PIECE, "Stone Shards", 10, 0, none),
            ],
            None,
        )
    }

    fn texts(vnum: u32, sockets: [u32; 3]) -> Vec<String> {
        socket_lines(&items(), vnum, sockets)
            .into_iter()
            .map(|(line, _)| line)
            .collect()
    }

    #[test]
    fn a_tooltip_says_what_the_sockets_hold() {
        assert_eq!(texts(BLADE, [0; 3]), [""; 0], "no sockets");
        assert_eq!(texts(BLADE, [1, 0, 0]), ["1 free socket"]);
        assert_eq!(texts(BLADE, [1, 1, 1]), ["3 free sockets"]);
        assert_eq!(texts(BLADE, [2, 0, 0]), ["item 2: No effect"]);
        assert_eq!(
            texts(BLADE, [KEEN, PIECE, 1]),
            [
                "Keen Stone+1: Critical hits 2%",
                "Stone Shards",
                "1 free socket"
            ]
        );
        assert_eq!(
            texts(BLADE, [OLD_WAR, 0, 0]),
            ["War Stone+0: Against warriors +5% (player fights only)"]
        );
        let lines = socket_lines(&items(), BLADE, [KEEN, PIECE, OLD_WAR]);
        assert_ne!(lines[0].1, NOTHING);
        assert_eq!((lines[1].1, lines[2].1), (NOTHING, NOTHING));
        // One the assets don't have goes by its number.
        assert_eq!(texts(BLADE, [77, 0, 0]), ["item 77: No effect"]);
        // A pole's points and bait are no stones.
        assert_eq!(texts(POLE, [1, 0, KEEN]), [""; 0]);
    }

    fn offer(work: SocketWork, sockets: [u32; 3]) -> SocketOffer {
        SocketOffer {
            work,
            slot: 3,
            used: KEEN,
            onto: 7,
            vnum: BLADE,
            sockets,
            chance: 30,
        }
    }

    #[test]
    fn the_window_says_what_the_change_does() {
        let mut window = SocketWindow::new();
        window.set_items(items());
        assert!(window.accept().is_none(), "nothing offered yet");
        let mut world = World::default();
        let row = |name: &str, adds: &str| (name.to_owned(), adds.to_owned());

        let lines = window.lines(&world, &offer(SocketWork::PutIn, [PIECE, KEEN, 1]));
        assert_eq!(
            lines,
            Lines {
                name: "Pale Blade+3".to_owned(),
                sockets: [
                    row("Stone Shards", "No effect"),
                    row("Keen Stone+1", "Critical hits 2%"),
                    row("Free socket", ""),
                ],
                chance: "Chance: 30%".to_owned(),
                fail: "If it fails, the stone breaks and blocks the socket.".to_owned(),
                button: "Put in",
            }
        );

        // Taken out: the stones there now, not what they leave.
        world.items.insert(
            (Window::Inventory, 7),
            Item {
                vnum: BLADE,
                count: 1,
                flags: 0,
                anti_flags: 0,
                sockets: [KEEN, 1, 0],
                bonuses: Vec::new(),
            },
        );
        let lines = window.lines(&world, &offer(SocketWork::TakeOut, [PIECE, 1, 0]));
        assert_eq!(lines.sockets[0], row("Keen Stone+1", "Critical hits 2%"));
        assert_eq!(lines.sockets[2], row("", ""));
        assert_eq!(lines.button, "Take out");
        let lines = window.lines(&world, &offer(SocketWork::Clear, [1, 1, 0]));
        assert_eq!(lines.sockets[0], row("Free socket", ""));
        assert_eq!(lines.button, "Clear");
    }

    #[test]
    fn only_the_sockets_an_item_has_are_shown() {
        let skins = m2_ui::Skins::parse(crate::interface::SKIN).unwrap();
        let mut ui = Ui::new(skins, m2_ui::Fonts::empty());
        let layout = m2_ui::Layout::parse(crate::interface::SOCKETS).unwrap();
        ui.add(&layout).unwrap();
        ui.layout(1280.0, 800.0);
        let mut window = SocketWindow::new();
        window.set_items(items());
        let mut world = World::default();
        window.update(&mut ui, &world);
        assert!(!ui.is_visible(ids::SOCKETS));
        world.sockets = Some(offer(SocketWork::PutIn, [KEEN, 1, 0]));
        window.update(&mut ui, &world);
        assert!(ui.is_visible(ids::SOCKETS) && window.is_open());
        assert_eq!(ui.text(ids::SOCKETS_TITLE), Some("Keen Stone+1"));
        assert_eq!(ui.text(ids::SOCKETS_STONE[1]), Some("Free socket"));
        assert_eq!(ui.text(ids::SOCKETS_OK), Some("Put in"));
        let shown = ids::SOCKETS_SLOT.map(|id| ui.is_visible(id));
        assert_eq!(shown, [true, true, false]);
        world.sockets = None;
        window.update(&mut ui, &world);
        assert!(!ui.is_visible(ids::SOCKETS) && !window.is_open());
    }

    #[test]
    fn a_stone_put_in_is_heard() {
        let mut window = SocketWindow::new();
        for (work, sound) in [
            (SocketWork::PutIn, Some(InterfaceSound::Stone)),
            (SocketWork::TakeOut, None),
            (SocketWork::Clear, None),
        ] {
            let offer = offer(work, [1; 3]);
            window.open = Some(offer);
            assert_eq!(
                window.accept(),
                Some((Command::ChangeSockets { offer }, sound))
            );
        }
    }
}
