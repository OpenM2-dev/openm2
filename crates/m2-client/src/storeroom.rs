//! Our account's storeroom in `openm2 play` (`docs/specs/ui.md`, "The
//! storeroom"; `docs/specs/protocol/openm2/storerooms.md`): the window that
//! opens at a keeper, beside the bag. What lies in it, its page tabs, and
//! moving items between it and the bag are the inventory's (`inventory.rs`):
//! both are places of the same kind.
//!
//! - A click on a keeper walks up to it and talks to it, as to a shop's NPC
//!   (`shop.rs`); the storeroom opens in place of any shop, teacher or
//!   stable, on its first page.
//! - The X, Close, Escape or walking away closes it, and so does the server.

use m2_core::World;
use m2_ui::Ui;

use crate::interface::ids;

/// The storeroom window's state between frames.
#[derive(Debug, Default)]
pub(crate) struct StoreroomWindow {
    /// The keeper it is open at, to tell when it opens.
    open: Option<u32>,
}

impl StoreroomWindow {
    /// Forgets the game (on leaving it).
    pub fn reset(&mut self, ui: &mut Ui) {
        self.open = None;
        ui.set_visible(ids::STOREROOM, false);
    }

    /// True while it is shown.
    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// Shows the window while `world`'s storeroom is open. True when it just
    /// opened: the inventory opens with it.
    pub fn update(&mut self, ui: &mut Ui, world: &World) -> bool {
        let now = world.storeroom.map(|room| room.vid);
        let opened = now.is_some() && now != self.open;
        self.open = now;
        ui.set_visible(ids::STOREROOM, now.is_some());
        if opened {
            ui.raise(ids::STOREROOM);
        }
        opened
    }
}
