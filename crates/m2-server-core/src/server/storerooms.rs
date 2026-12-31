//! Storerooms (`docs/specs/server/storerooms.md`): what an account keeps
//! with the keepers, for all its characters. Opening it at a keeper, moving
//! items between it and the bag, and closing it.
//!
//! It is loaded with the account's characters and written with the one that
//! plays, in one write ([`crate::store::Save`]), so an item that went in or
//! came out is never stored in both places, nor in neither.

use std::collections::BTreeMap;
use std::sync::Arc;

use m2_content::{Content, Item, MAX_STOREROOM_PAGES};
use m2_protocol::profile::openm2::{MoveItem, ServerMessage, StoreroomClosed, StoreroomOpened};

use super::grid::within;
use super::items::{BAG, Held, INVENTORY, PAGE, cells_in, covered, item_set_in, size_of};
use super::{Event, Player, Server, Stage};
use crate::store::StoredItem;
use crate::time::{ConnId, Millis};

/// The window of a storeroom's places (`storerooms.md`): the client's
/// number for it.
pub(super) const STOREROOM: u8 = 3;
/// The places of the largest storeroom.
const PLACES: u16 = PAGE * MAX_STOREROOM_PAGES as u16;

/// An account's storeroom, with the character that plays.
#[derive(Debug, Clone, Default)]
pub(super) struct Storeroom {
    /// By place: pages of 5 × 9, numbered as the bag's.
    items: BTreeMap<u16, Held>,
    /// The keeper it is open at.
    open: Option<OpenAt>,
    /// It changed since it was loaded: every save writes it from then on, so
    /// one that fails is made up for by the next.
    changed: bool,
    /// It changed since it was last opened: closing it saves.
    unsaved: bool,
}

/// The keeper an open storeroom is open at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct OpenAt {
    /// The NPC's vid.
    vid: u32,
    /// The NPC's number.
    vnum: u32,
}

/// A place an item moves from or to: one of the bag's or the storeroom's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Spot {
    Bag(u16),
    Storeroom(u16),
}

impl Spot {
    /// The place MoveItem names; `None` for a window that is neither.
    fn of(window: u8, slot: u16) -> Option<Self> {
        match window {
            INVENTORY => Some(Spot::Bag(slot)),
            STOREROOM => Some(Spot::Storeroom(slot)),
            _ => None,
        }
    }

    /// What `player` holds there.
    fn get(self, player: &Player) -> Option<Held> {
        match self {
            Spot::Bag(slot) => player.bag.get(slot),
            Spot::Storeroom(slot) => player.storeroom.items.get(&slot).copied(),
        }
    }

    /// Puts `held` there, or empties it.
    fn set(self, player: &mut Player, held: Option<Held>) {
        match (self, held) {
            (Spot::Bag(slot), held) => player.bag.set(slot, held),
            (Spot::Storeroom(slot), Some(held)) => {
                player.storeroom.items.insert(slot, held);
            }
            (Spot::Storeroom(slot), None) => {
                player.storeroom.items.remove(&slot);
            }
        }
    }

    /// The ItemSet that says what is there now.
    fn told(self, content: &Content, held: Option<Held>) -> ServerMessage {
        match self {
            Spot::Bag(slot) => item_set_in(content, INVENTORY, slot, held),
            Spot::Storeroom(slot) => item_set_in(content, STOREROOM, slot, held),
        }
    }
}

impl Storeroom {
    /// The storeroom of these stored items. One that cannot lie where it was
    /// stored (items' sizes changed since) goes to the first free place; the
    /// items with no place at all are returned.
    pub fn from_stored(content: &Content, stored: &[StoredItem]) -> (Self, Vec<StoredItem>) {
        let mut room = Self::default();
        let (mut homeless, mut lost) = (Vec::new(), Vec::new());
        for item in stored {
            if item.vnum == 0 || item.count == 0 {
                lost.push(*item);
            } else if room.fits(content, item.slot, size_of(content, item.vnum), None) {
                room.items.insert(item.slot, held_of(item));
            } else {
                homeless.push(*item);
            }
        }
        for item in homeless {
            let size = size_of(content, item.vnum);
            match (0..PLACES).find(|slot| room.fits(content, *slot, size, None)) {
                Some(slot) => {
                    room.items.insert(slot, held_of(&item));
                }
                None => lost.push(item),
            }
        }
        (room, lost)
    }

    /// The items as a save writes them, once they changed since they were
    /// loaded.
    pub fn to_save(&self) -> Option<Vec<StoredItem>> {
        self.changed.then(|| {
            self.items
                .iter()
                .map(|(slot, held)| StoredItem {
                    slot: *slot,
                    vnum: held.vnum,
                    count: held.count,
                    sockets: held.sockets,
                })
                .collect()
        })
    }

    /// Whether it is open at a keeper.
    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// Its pages: `rules`, or as many more as hold something, from when the
    /// operator gave more, so that nothing is out of reach.
    fn pages(&self, rules: u8) -> u8 {
        let last = self.items.keys().next_back();
        let used = last.map_or(0, |slot| u8::try_from(slot / PAGE + 1).unwrap_or(u8::MAX));
        rules.max(used)
    }

    /// Whether an item of `size` fits at `slot`: all its places on one page
    /// and free, the item at `except` not counting.
    fn fits(&self, content: &Content, slot: u16, size: u16, except: Option<u16>) -> bool {
        let taken = covered(content, PLACES, self.items.iter(), except);
        cells_in(PLACES, slot, size)
            .is_some_and(|mut covers| covers.all(|place| !taken.contains(&place)))
    }
}

fn held_of(item: &StoredItem) -> Held {
    Held {
        vnum: item.vnum,
        count: item.count,
        sockets: item.sockets,
    }
}

impl Server {
    /// The keeper `vid` (an NPC numbered `vnum`) opens the account's
    /// storeroom, in place of any shop open: StoreroomOpened, then an
    /// ItemSet for each item in it.
    pub(super) fn open_storeroom(&mut self, conn: ConnId, vid: u32, vnum: u32) {
        let rules = self.content.storerooms().pages();
        let Some(player) = self.player_mut(conn) else {
            return;
        };
        player.shop = None;
        player.storeroom.open = Some(OpenAt { vid, vnum });
        let pages = player.storeroom.pages(rules);
        let items: Vec<(u16, Held)> = player
            .storeroom
            .items
            .iter()
            .map(|(slot, held)| (*slot, *held))
            .collect();
        let takes = rules;
        let opened = StoreroomOpened { vid, pages, takes };
        self.send(conn, ServerMessage::StoreroomOpened(opened));
        for (slot, held) in items {
            let told = Spot::Storeroom(slot).told(&self.content, Some(held));
            self.send(conn, told);
        }
    }

    /// CloseStoreroom, answered as any close is: an answer to a Talk that was
    /// under way opens it for the client once more, and this closes it again.
    /// Outside the game it closes the connection, as every game message does.
    pub(super) fn storeroom_closed(&mut self, now: Millis, conn: ConnId) {
        if self.stage(conn) != Some(Stage::Game) {
            self.close(now, conn, "a game message outside the game");
            return;
        }
        self.close_storeroom(now, conn);
    }

    /// Closes the storeroom of the player on `conn`, if it is open, and tells
    /// it; saves it if anything went in or came out.
    pub(super) fn close_storeroom(&mut self, now: Millis, conn: ConnId) {
        let Some(player) = self.player_mut(conn) else {
            return;
        };
        if player.storeroom.open.take().is_none() {
            return;
        }
        let unsaved = std::mem::take(&mut player.storeroom.unsaved);
        self.send(conn, ServerMessage::StoreroomClosed(StoreroomClosed));
        if unsaved {
            self.save(now, conn);
        }
    }

    /// Whether the player on `conn` has its storeroom open with the keeper
    /// still there and within [`crate::Config::shop_reach`]; an open one
    /// without closes.
    fn storeroom_near(&mut self, now: Millis, conn: ConnId) -> bool {
        let Some(player) = self.player(conn) else {
            return false;
        };
        let Some(open) = player.storeroom.open else {
            return false;
        };
        let from = player.position(now);
        let near = self.mobs.get(&open.vid).is_some_and(|mob| {
            mob.vnum() == open.vnum && within(from, mob.position(now), self.config.shop_reach)
        });
        if !near {
            self.close_storeroom(now, conn);
        }
        near
    }

    /// MoveItem from or to the storeroom: some of a stack or all of it, as
    /// in the bag ([`Server::move_item`]), onto free places or onto a stack
    /// of the same item. What is worn comes off first, and an item whose
    /// anti flag says so stays out; a line says either. Anything else that
    /// can't be, and any without the storeroom open, is ignored.
    pub(super) fn move_stored(&mut self, now: Millis, conn: ConnId, moved: MoveItem) {
        if !self.may_handle_items(now, conn) {
            return;
        }
        if !self.storeroom_near(now, conn) {
            self.event(Event::Ignored {
                conn,
                message: "MoveItem",
            });
            return;
        }
        let from = Spot::of(moved.from_window, moved.from_slot);
        let to = Spot::of(moved.to_window, moved.to_slot);
        let (Some(from), Some(to)) = (from.filter(|from| Some(*from) != to), to) else {
            return;
        };
        let content = Arc::clone(&self.content);
        let places = PAGE * u16::from(content.storerooms().pages());
        let Some(player) = self.player_mut(conn) else {
            return;
        };
        let Some(held) = from.get(player) else {
            return;
        };
        let item = content.item(held.vnum);
        if matches!(from, Spot::Bag(slot) if slot >= BAG) {
            self.info(conn, "Take it off first.");
            return;
        }
        if matches!(from, Spot::Bag(_)) && !item.is_none_or(Item::may_be_stored) {
            self.info(conn, "You cannot keep that in the storeroom.");
            return;
        }
        // A storeroom from when the operator gave more pages: what lies on
        // those comes out, and nothing goes in. Nor does anything go straight
        // onto the body, not even onto a stack worn there.
        let past = match to {
            Spot::Bag(slot) => slot >= BAG,
            Spot::Storeroom(slot) => slot >= places,
        };
        if past {
            return;
        }
        let moving = match moved.count {
            0 => held.count,
            count => count.min(held.count),
        };
        let stack = item.filter(|item| item.stackable()).map(Item::stack);
        let onto = to.get(player).filter(|there| there.stacks_with(&held));
        // What is taken from there, what stays, and what lies here then.
        let done = if let (Some(there), Some(stack)) = (onto, stack) {
            let taken = stack.saturating_sub(there.count).min(moving);
            held.parts(taken).map(|(_, stays)| {
                let count = there.count + taken;
                (taken, stays, Held { count, ..there })
            })
        } else {
            held.parts(moving)
                .filter(|(_, stays)| {
                    let own = |slot: u16| stays.is_none().then_some(slot);
                    let size = size_of(&content, held.vnum);
                    match (from, to) {
                        (Spot::Storeroom(from), Spot::Storeroom(to)) => {
                            player.storeroom.fits(&content, to, size, own(from))
                        }
                        (Spot::Bag(_), Spot::Storeroom(to)) => {
                            player.storeroom.fits(&content, to, size, None)
                        }
                        (_, Spot::Bag(to)) => player.bag.fits(&content, to, size, None),
                    }
                })
                .map(|(goes, stays)| (moving, stays, goes))
        };
        let Some((taken, stays, lies)) = done else {
            return;
        };
        from.set(player, stays);
        to.set(player, Some(lies));
        player.storeroom.changed = true;
        player.storeroom.unsaved = true;
        let character = player.character.id;
        self.send(conn, from.told(&content, stays));
        self.send(conn, to.told(&content, Some(lies)));
        let kept = matches!(from, Spot::Bag(_));
        if kept || matches!(to, Spot::Bag(_)) {
            self.event(Event::StoreroomUsed {
                conn,
                character,
                item: held.vnum,
                count: taken,
                kept,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stored(slot: u16, vnum: u32, count: u8) -> StoredItem {
        StoredItem {
            slot,
            vnum,
            count,
            sockets: [0; 3],
        }
    }

    #[test]
    fn stored_items_out_of_place_move_and_none_is_forgotten() {
        let content = Content::default();
        let (room, lost) = Storeroom::from_stored(
            &content,
            &[
                stored(0, 10, 1),
                stored(134, 11, 2),
                // Off the last page, and none at all.
                stored(135, 12, 3),
                stored(4, 13, 0),
            ],
        );
        let places: Vec<(u16, u32)> = room.items.iter().map(|(s, h)| (*s, h.vnum)).collect();
        assert_eq!(places, [(0, 10), (1, 12), (134, 11)]);
        assert_eq!(lost, [stored(4, 13, 0)]);
        // Nothing changed yet: a save leaves what is stored as it is.
        assert_eq!(room.to_save(), None);
    }

    #[test]
    fn pages_past_the_rules_show_while_something_lies_there() {
        let content = Content::default();
        let (room, _) = Storeroom::from_stored(&content, &[stored(95, 10, 1)]);
        assert_eq!((room.pages(1), room.pages(3)), (3, 3));
        let (room, _) = Storeroom::from_stored(&content, &[stored(44, 10, 1)]);
        assert_eq!((room.pages(1), room.pages(2)), (1, 2));
        assert_eq!(Storeroom::default().pages(1), 1);
    }
}
