//! Our account's storeroom (`docs/specs/protocol/openm2/storerooms.md`): a
//! keeper opens it, its items arrive as [`Window::Storeroom`]'s, and it
//! closes when we or the server close it, or its keeper leaves.

use m2_protocol::profile::openm2 as msg;
use m2_protocol::profile::openm2::ClientMessage;

use super::{Effect, Event, Session, Stage};
use crate::world::{STOREROOM_PAGES, Storeroom, Window};

impl Session {
    /// Why an item can't go from or to these windows: the storeroom takes
    /// and gives only while it is open.
    pub(super) fn storeroom_shut(&self, windows: [Window; 2]) -> bool {
        windows.contains(&Window::Storeroom) && self.world.storeroom.is_none()
    }

    /// A keeper opened our storeroom, in place of any shop (which the server
    /// forgot), teacher, stable or offer open; the items in it follow.
    pub(super) fn on_storeroom_opened(
        &mut self,
        opened: &msg::StoreroomOpened,
        out: &mut Vec<Effect>,
    ) {
        if self.world.shop.take().is_some() {
            out.push(Effect::Event(Event::ShopClosed));
        }
        self.close_any_offer(out);
        if self.world.teacher.is_some() {
            self.close_teacher(out);
        }
        if self.world.stable.is_some() {
            self.close_stable(out);
        }
        self.empty_storeroom();
        let vid = opened.vid;
        let pages = opened.pages.clamp(1, STOREROOM_PAGES);
        let takes = opened.takes.min(pages);
        self.world.storeroom = Some(Storeroom { vid, pages, takes });
        out.push(Effect::Event(Event::StoreroomOpened { vid }));
    }

    /// Our storeroom is closed. When we closed it, it is forgotten already,
    /// unless an answer to a Talk from before came in between: that one opened
    /// it, and this closes it as the server has it.
    pub(super) fn on_storeroom_closed(&mut self, out: &mut Vec<Effect>) {
        if self.world.storeroom.is_some() {
            self.empty_storeroom();
            out.push(Effect::Event(Event::StoreroomClosed));
        }
    }

    /// Tells the server we closed the storeroom, and forgets it at once.
    pub(super) fn close_storeroom(&mut self, out: &mut Vec<Effect>) {
        self.empty_storeroom();
        if self.stage == Stage::InGame {
            self.send(ClientMessage::CloseStoreroom(msg::CloseStoreroom), out);
        }
        out.push(Effect::Event(Event::StoreroomClosed));
    }

    /// Forgets the storeroom and what lies in it.
    fn empty_storeroom(&mut self) {
        self.world.storeroom = None;
        let items = &mut self.world.items;
        items.retain(|(window, _), _| *window != Window::Storeroom);
    }
}
