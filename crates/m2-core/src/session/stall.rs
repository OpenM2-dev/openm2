//! Players' own shops (`docs/specs/protocol/openm2/stalls.md`): ours, and
//! another player's we look at, which is an open [`crate::Shop`] like an
//! NPC's.

use std::collections::BTreeMap;

use m2_protocol::profile::openm2::{self as msg, ClientMessage};

use super::{Effect, Event, Session, ignored};
use crate::time::Millis;
use crate::world::{
    BAG_SLOTS, Item, MAX_SIGN, SHOP_PLACES, Shop, ShopGood, Stall, StallOffer, StallSign,
};

/// What keeps our character from acting while its shop is open.
pub(super) const KEEPS_STALL: &str = "our own shop is open";

impl Session {
    /// Opens a shop of our own named `name`, without the spaces around it,
    /// with the item in `slot` of the bag. The server checks what it sells; EntityStall says it is open.
    pub(super) fn open_stall(
        &mut self,
        slot: u16,
        name: &str,
        goods: Vec<StallOffer>,
        out: &mut Vec<Effect>,
    ) {
        let name = name.trim();
        let letters = name.chars().count();
        let why = if let Some(why) = self.cannot_act() {
            why
        } else if self.world.trade.is_some() {
            "we are in a trade"
        } else if letters == 0 || letters > MAX_SIGN {
            "its name is empty, or too long"
        } else if goods.is_empty() || goods.len() > usize::from(SHOP_PLACES) {
            "it sells nothing, or too much"
        } else {
            let goods = goods.into_iter().map(|offer| msg::StallOffer {
                place: offer.place,
                slot: offer.slot,
                vnum: offer.vnum,
                count: offer.count,
                price: offer.price,
            });
            let open = msg::OpenStall {
                slot,
                name: name.to_owned(),
                goods: goods.collect(),
            };
            self.send(ClientMessage::OpenStall(open), out);
            return;
        };
        out.push(ignored("OpenStall", why));
    }

    /// Closes our own shop: the server says when it is closed.
    pub(super) fn close_stall(&mut self, out: &mut Vec<Effect>) {
        if self.world.keeps_stall() {
            let close = ClientMessage::CloseStall(msg::CloseStall);
            self.send_in_game("CloseStall", close, out);
        } else {
            out.push(ignored("CloseStall", "we have no shop open"));
        }
    }

    /// We used an item that opens a shop of our own: the caller asks for its
    /// name and goods. The server has forgotten the shop we had open, and
    /// what other windows at an NPC or an item asked is asked no more.
    pub(super) fn on_stall_set_up(&mut self, set_up: &msg::StallSetUp, out: &mut Vec<Effect>) {
        let slot = set_up.slot;
        if slot >= BAG_SLOTS {
            out.push(ignored("StallSetUp", "not a slot of the bag"));
            return;
        }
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
        out.push(Effect::Event(Event::StallSetUp { slot }));
    }

    /// A player opened a shop where it stands, or closed it; ours stops us,
    /// and the server has forgotten the shop we looked at.
    pub(super) fn on_entity_stall(
        &mut self,
        now: Millis,
        stall: msg::EntityStall,
        out: &mut Vec<Effect>,
    ) {
        let vid = stall.vid;
        let Some(entity) = self.world.entities.get_mut(&vid) else {
            out.push(ignored("EntityStall", "no such entity"));
            return;
        };
        let open = !stall.name.is_empty();
        entity.stall = open.then_some(StallSign {
            look: stall.look,
            name: stall.name,
        });
        self.world.end_emote(vid);
        if open && self.is_me(vid) {
            self.stop(now, out);
            if self.world.shop.take().is_some() {
                out.push(Effect::Event(Event::ShopClosed));
            }
        }
        out.push(Effect::Event(Event::StallShown { vid, open }));
    }

    /// We look at a player's shop, in place of any shop, teacher, stable or
    /// offer open.
    pub(super) fn on_stall_opened(&mut self, opened: msg::StallOpened, out: &mut Vec<Effect>) {
        let known = |good: &msg::StallGood| good.place < SHOP_PLACES && good.vnum != 0;
        let mut goods = BTreeMap::new();
        let mut items = BTreeMap::new();
        for good in opened.goods.into_iter().filter(known) {
            let sold = ShopGood {
                vnum: good.vnum,
                price: good.price,
                count: good.count,
            };
            goods.insert(good.place, sold);
            let item = Item {
                vnum: good.vnum,
                count: good.count,
                flags: 0,
                anti_flags: 0,
                sockets: good.sockets,
                bonuses: good
                    .bonuses
                    .iter()
                    .filter(|bonus| bonus.kind != 0)
                    .map(|bonus| (bonus.kind, bonus.value))
                    .collect(),
            };
            items.insert(good.place, item);
        }
        let stall = Stall {
            number: opened.stall,
            items,
        };
        self.open_shop(
            Shop {
                vid: opened.vid,
                goods,
                stall: Some(stall),
            },
            out,
        );
    }

    /// The player's shop we look at, if it is the one numbered `number`.
    fn stall_seen(&mut self, number: u32) -> Option<&mut Shop> {
        let shop = self.world.shop.as_mut()?;
        let its = shop.stall.as_ref().map(|stall| stall.number);
        (its == Some(number)).then_some(shop)
    }

    /// Something was sold from the player's shop we look at.
    pub(super) fn on_stall_sold(&mut self, sold: &msg::StallSold, out: &mut Vec<Effect>) {
        let place = sold.place;
        let Some(shop) = self.stall_seen(sold.stall) else {
            out.push(ignored("StallSold", "we look at no such shop"));
            return;
        };
        shop.goods.remove(&place);
        if let Some(stall) = &mut shop.stall {
            stall.items.remove(&place);
        }
        out.push(Effect::Event(Event::StallSold { place }));
    }

    /// The player's shop we look at is closed. When we closed it, it is
    /// forgotten already.
    pub(super) fn on_stall_closed(&mut self, closed: &msg::StallClosed, out: &mut Vec<Effect>) {
        if let Some(vid) = self.stall_seen(closed.stall).map(|shop| shop.vid) {
            self.world.shop = None;
            out.push(Effect::Event(Event::StallClosed { vid }));
        }
    }
}
