//! Players' own shops, stalls here (`docs/specs/server/stalls.md`): setting
//! one up with an item, opening it where its owner stands, looking at it,
//! buying from it and closing it.
//!
//! What it sells stays in its owner's bag, marked ([`Bag::hold`]), and its
//! owner does nothing else while it is open. A purchase changes both bags
//! and purses at once, and saves both players in one write (`bonds.rs`), so
//! an item sold is never stored with both, nor with neither.

use std::collections::BTreeMap;
use std::sync::Arc;

use m2_content::{Content, Item, shop};
use m2_protocol::profile::openm2::{
    self as msg, BuyFromStall, ClientMessage, EntityStall, OpenStall, ServerMessage, ShopRefused,
    StallClosed, StallOffer, StallOpened, StallSetUp, StallSold,
};

use super::bonuses::shown_bonuses;
use super::grid::within;
use super::items::{BAG, Bag, Held, item_set, size_of};
use super::shops::{BAG_FULL, NOT_ENOUGH_GOLD, OpenShop};
use super::sockets::shown_sockets;
use super::trades::covered;
use super::walk::remaining;
use super::{Event, Player, Server, Stage};
use crate::time::{ConnId, Millis};

/// The most characters on a stall's sign.
const MAX_SIGN: usize = 25;
/// A stall's places: as an NPC's shop's.
const GRID: [u8; 2] = [shop::WIDTH, shop::PLACES];
/// ShopRefused's reasons of a stall alone (`stalls.md`): what we asked for
/// is sold already, and its owner can carry no more gold.
const SOLD: u8 = 3;
const TOO_RICH: u8 = 4;

/// A stall's number while the server runs.
pub(super) type StallId = u32;

/// An open stall.
#[derive(Debug, Clone)]
pub(super) struct Stall {
    owner: ConnId,
    /// What stands there in its owner's place: a monster's number.
    look: u16,
    /// What its sign says.
    name: String,
    /// What it still sells, by place.
    goods: BTreeMap<u8, Good>,
}

/// An item in a stall: the whole of what lies in a slot of its owner's bag,
/// for one price.
#[derive(Debug, Clone, Copy)]
struct Good {
    slot: u16,
    held: Held,
    price: u32,
}

/// What `offers` make of `bag`, in a stall opened with the item at `opener`,
/// or the line that says why they can't be sold. `None` when no client asks
/// for that: an item twice, two in one place, no price.
fn goods_of(
    content: &Content,
    bag: &Bag,
    opener: u16,
    offers: &[StallOffer],
) -> Option<Result<BTreeMap<u8, Good>, &'static str>> {
    let mut goods = BTreeMap::new();
    let (mut taken, mut slots) = (Vec::new(), Vec::new());
    for offer in offers {
        let covers = covered(GRID, offer.place, size_of(content, offer.vnum))?;
        let twice = slots.contains(&offer.slot) || covers.iter().any(|c| taken.contains(c));
        if twice || offer.slot >= BAG || offer.price == 0 {
            return None;
        }
        if offer.slot == opener {
            return Some(Err("What opens your shop cannot be sold in it."));
        }
        // As the player saw it: else it would sell what it didn't mean to.
        let held = bag
            .get(offer.slot)
            .filter(|held| (held.vnum, held.count) == (offer.vnum, offer.count));
        let Some(held) = held else {
            return Some(Err("Your bag has changed: put your goods in again."));
        };
        let item = content.item(held.vnum);
        if !item.is_some_and(Item::may_be_sold_by_players) {
            return Some(Err("You cannot sell this item in your own shop."));
        }
        taken.extend(covers);
        slots.push(offer.slot);
        let (slot, price) = (offer.slot, offer.price);
        goods.insert(offer.place, Good { slot, held, price });
    }
    (!goods.is_empty()).then_some(Ok(goods))
}

/// A sign's text as it is shown: without the spaces around it; `None` for
/// one that is empty, too long or has control characters.
fn sign(name: &str) -> Option<String> {
    let name = name.trim();
    let fits = (1..=MAX_SIGN).contains(&name.chars().count());
    (fits && !name.chars().any(char::is_control)).then(|| name.to_owned())
}

/// Whether the owner of an open stall may not do what `message` asks: it
/// handles no item, and neither fights nor goes anywhere. (Its moves are
/// refused where they are checked.)
fn is_forbidden(message: &ClientMessage) -> bool {
    match message {
        ClientMessage::UseItem(_)
        | ClientMessage::MoveItem(_)
        | ClientMessage::PickUp(_)
        | ClientMessage::DropItem(_)
        | ClientMessage::DropGold(_)
        | ClientMessage::GiveItem(_)
        | ClientMessage::UseItemOnItem(_)
        | ClientMessage::UseItemOnSkill(_)
        | ClientMessage::ChangeSockets(_)
        | ClientMessage::ChangeBonuses(_)
        | ClientMessage::Upgrade(_)
        | ClientMessage::ShopBuy(_)
        | ClientMessage::ShopSell(_)
        | ClientMessage::BuyFromStall(_)
        | ClientMessage::OpenStall(_)
        | ClientMessage::Hit(_)
        | ClientMessage::UseSkill(_)
        | ClientMessage::Cast(_)
        | ClientMessage::RideMount(_)
        | ClientMessage::TrainMount(_)
        | ClientMessage::LearnSkillGroup(_)
        | ClientMessage::AskToTrade(_)
        | ClientMessage::AskToDuel(_)
        | ClientMessage::FoundGuild(_)
        | ClientMessage::Emote(_) => true,
        ClientMessage::Hello(_)
        | ClientMessage::TicketLogin(_)
        | ClientMessage::StartSignIn(_)
        | ClientMessage::ProviderLogin(_)
        | ClientMessage::KeyLogin(_)
        | ClientMessage::CreateCharacter(_)
        | ClientMessage::SelectCharacter(_)
        | ClientMessage::EnterGame(_)
        | ClientMessage::LeaveGame(_)
        | ClientMessage::CharacterMove(_)
        | ClientMessage::SendChat(_)
        | ClientMessage::SendWhisper(_)
        | ClientMessage::AskFriend(_)
        | ClientMessage::AnswerFriend(_)
        | ClientMessage::RemoveFriend(_)
        | ClientMessage::InviteToParty(_)
        | ClientMessage::AskToJoinParty(_)
        | ClientMessage::AnswerParty(_)
        | ClientMessage::LeaveParty(_)
        | ClientMessage::RemoveFromParty(_)
        | ClientMessage::SetPartyRole(_)
        | ClientMessage::InviteToGuild(_)
        | ClientMessage::AnswerGuild(_)
        | ClientMessage::LeaveGuild(_)
        | ClientMessage::DisbandGuild(_)
        | ClientMessage::RemoveFromGuild(_)
        | ClientMessage::SetMemberRank(_)
        | ClientMessage::SetGuildRank(_)
        | ClientMessage::PostToGuild(_)
        | ClientMessage::RemoveGuildPost(_)
        | ClientMessage::SetGuildMark(_)
        | ClientMessage::SetPartyShare(_)
        | ClientMessage::AnswerTrade(_)
        | ClientMessage::OfferItem(_)
        | ClientMessage::TakeBackItem(_)
        | ClientMessage::OfferGold(_)
        | ClientMessage::AcceptTrade(_)
        | ClientMessage::CloseTrade(_)
        | ClientMessage::AnswerEmote(_)
        | ClientMessage::SetRefusals(_)
        | ClientMessage::CloseStoreroom(_)
        | ClientMessage::Pong(_)
        | ClientMessage::SetTarget(_)
        | ClientMessage::SetQuickSlot(_)
        | ClientMessage::ClearQuickSlot(_)
        | ClientMessage::SwapQuickSlots(_)
        | ClientMessage::Talk(_)
        | ClientMessage::ShopClose(_)
        | ClientMessage::CloseStall(_)
        | ClientMessage::RaiseSkill(_)
        | ClientMessage::RaiseStatus(_)
        | ClientMessage::Restart(_)
        | ClientMessage::ReelIn(_)
        | ClientMessage::Place(_)
        | ClientMessage::Unplace(_)
        | ClientMessage::LayItem(_)
        | ClientMessage::AskEconomy(_)
        | ClientMessage::SetShop(_)
        | ClientMessage::SetLoot(_)
        | ClientMessage::SetStart(_) => false,
    }
}

impl Server {
    /// Whether the player on `conn` has a stall of its own open.
    pub(super) fn keeps_stall(&self, conn: ConnId) -> bool {
        self.keepers.contains_key(&conn)
    }

    /// Whether `message` is one the player on `conn` may not send while its
    /// stall is open.
    pub(super) fn stall_forbids(&self, conn: ConnId, message: &ClientMessage) -> bool {
        self.keeps_stall(conn) && is_forbidden(message)
    }

    /// Why the player on `conn` can open no stall now, as a line.
    fn why_no_stall(&self, now: Millis, conn: ConnId) -> Option<&'static str> {
        if self.is_trading(conn) {
            return Some("Finish or close your trade first.");
        }
        let casts = self
            .player(conn)
            .and_then(|player| player.cast.as_ref())
            .is_some_and(|cast| cast.runs(now));
        let falls = self.lies(conn, now) || self.stunned(conn, now);
        (casts || falls).then_some("You cannot open your shop now.")
    }

    /// The item at `slot` of the bag was used, one that opens a stall: its
    /// client asks the player for the stall's name and goods, and no other
    /// shop or storeroom is open to it.
    pub(super) fn set_up_stall(&mut self, now: Millis, conn: ConnId, slot: u16) {
        if let Some(why) = self.why_no_stall(now, conn) {
            self.info(conn, why);
            return;
        }
        self.close_storeroom(now, conn);
        if let Some(player) = self.player_mut(conn) {
            player.shop = None;
        }
        self.send(conn, ServerMessage::StallSetUp(StallSetUp { slot }));
    }

    /// OpenStall: the player's stall opens where it stands, everything
    /// checked again from what its bag holds. One of the item that opens it
    /// is used up, unless that lasts. Refusals say why in a line; what no
    /// client of ours sends is ignored.
    pub(super) fn open_stall(&mut self, now: Millis, conn: ConnId, open: &OpenStall) {
        if !self.may_handle_items(now, conn) {
            return;
        }
        if let Some(why) = self.why_no_stall(now, conn) {
            self.info(conn, why);
            return;
        }
        let content = Arc::clone(&self.content);
        let Some(player) = self.player(conn) else {
            return;
        };
        let opener = player.bag.get(open.slot).filter(|_| open.slot < BAG);
        let opens = opener.and_then(|held| content.item(held.vnum));
        let (Some(opener), Some(item)) = (opener, opens.filter(|item| item.stall != 0)) else {
            self.info(conn, "You no longer have what opens your shop.");
            return;
        };
        let goods = goods_of(&content, &player.bag, open.slot, &open.goods);
        let (Some(name), Some(goods)) = (sign(&open.name), goods) else {
            self.event(Event::Ignored {
                conn,
                message: "OpenStall",
            });
            return;
        };
        let goods = match goods {
            Ok(goods) => goods,
            Err(why) => {
                self.info(conn, why);
                return;
            }
        };
        let prices: u64 = goods.values().map(|good| u64::from(good.price)).sum();
        if prices + u64::from(player.character.gold) > u64::from(self.config.max_gold) {
            self.info(conn, "Your prices come to more gold than you can carry.");
            return;
        }
        let character = player.character.id;
        self.stand_for_stall(now, conn);
        let sold = goods.len();
        self.last_stall = self.last_stall.wrapping_add(1);
        let id = self.last_stall;
        if let Some(player) = self.player_mut(conn) {
            for good in goods.values() {
                player.bag.hold(good.slot);
            }
            if !item.stall_lasts {
                let left = opener.count.saturating_sub(1);
                let after = (left > 0).then_some(Held {
                    count: left,
                    ..opener
                });
                player.bag.set(open.slot, after);
                self.send(conn, item_set(&content, open.slot, after));
            }
        }
        let stall = Stall {
            owner: conn,
            look: item.stall,
            name,
            goods,
        };
        self.stalls.insert(id, stall);
        self.keepers.insert(conn, id);
        self.tell_stall(conn);
        self.info(
            conn,
            "Your shop is open. Click it to see what is left in it, or to close it.",
        );
        self.event(Event::StallOpened {
            conn,
            character,
            goods: sold,
        });
    }

    /// The player on `conn` ends what it doesn't do while it keeps a stall:
    /// it stands where it is, on its feet and in sight, and no other shop or
    /// storeroom is open to it.
    fn stand_for_stall(&mut self, now: Millis, conn: ConnId) {
        self.stop_fishing(conn);
        self.close_storeroom(now, conn);
        self.leave_mount(now, conn);
        if self.unhide(conn) {
            self.buffs_changed(now, conn);
        }
        let walks = self
            .player(conn)
            .is_some_and(|player| remaining(player.walk, now) > 0);
        if walks {
            self.stand_still(now, conn);
        }
        if let Some(player) = self.player_mut(conn) {
            player.shop = None;
            player.swing = None;
        }
    }

    /// EntityStall for the player on `conn`, as its stall is now: to it and
    /// the players that see it.
    fn tell_stall(&mut self, conn: ConnId) {
        let Some(told) = self.told_stall(conn) else {
            return;
        };
        self.send(conn, told.clone());
        for watcher in self.watchers_of(conn) {
            self.send(watcher, told.clone());
        }
    }

    /// EntityStall for the player on `conn`: its stall, or that it has none.
    fn told_stall(&self, conn: ConnId) -> Option<ServerMessage> {
        let vid = self.player(conn)?.vid;
        let stall = self.keepers.get(&conn).and_then(|id| self.stalls.get(id));
        let (look, name) = stall.map_or((0, String::new()), |s| (s.look, s.name.clone()));
        Some(ServerMessage::EntityStall(EntityStall { vid, look, name }))
    }

    /// The stall of the player on `keeper` to the one on `to`, who has just
    /// seen it come: nothing without one.
    pub(super) fn show_stall(&mut self, keeper: ConnId, to: ConnId) {
        if self.keeps_stall(keeper)
            && let Some(told) = self.told_stall(keeper)
        {
            self.send(to, told);
        }
    }

    /// Talk to the player on `owner`: we look at its stall, when it has one
    /// and is as near as an NPC would have to be. Our own too.
    pub(super) fn look_at_stall(&mut self, now: Millis, conn: ConnId, owner: ConnId) {
        let id = self.keepers.get(&owner).copied();
        let vid = self.player(owner).map(|player| player.vid);
        let sees = |player: &Player| {
            let there = vid.is_some_and(|vid| player.seen.contains(&vid));
            player.alive() && (conn == owner || there)
        };
        let near = self.near_stall(now, conn, owner, self.config.talk_reach);
        let (Some(id), Some(vid)) = (id, vid) else {
            return;
        };
        if !near || !self.player(conn).is_some_and(sees) {
            return;
        }
        if self.is_trading(conn) {
            self.info(conn, "Finish or close your trade first.");
            return;
        }
        if conn != owner && self.keeps_stall(conn) {
            self.info(conn, "Close your shop first.");
            return;
        }
        self.close_storeroom(now, conn);
        if let Some(player) = self.player_mut(conn) {
            player.shop = Some(OpenShop::Stall(id));
        }
        let goods = self.told_goods(id);
        let opened = StallOpened {
            stall: id,
            vid,
            goods,
        };
        self.send(conn, ServerMessage::StallOpened(opened));
    }

    /// What stall `id` sells, as the wire carries it.
    fn told_goods(&self, id: StallId) -> Vec<msg::StallGood> {
        let goods = self.stalls.get(&id).map(|stall| &stall.goods);
        goods
            .into_iter()
            .flatten()
            .map(|(place, good)| msg::StallGood {
                place: *place,
                vnum: good.held.vnum,
                count: good.held.count,
                price: good.price,
                sockets: shown_sockets(&self.content, good.held),
                bonuses: shown_bonuses(good.held),
            })
            .collect()
    }

    /// Whether the players on `conn` and `owner` are within `reach` of each
    /// other.
    fn near_stall(&self, now: Millis, conn: ConnId, owner: ConnId, reach: i32) -> bool {
        let at = |conn| self.player(conn).map(|player| player.position(now));
        at(conn)
            .zip(at(owner))
            .is_some_and(|(here, there)| within(here, there, reach))
    }

    /// BuyFromStall: the player buys all of what lies at a place of the
    /// stall it looks at. It is ShopRefused, with nothing taken, when that
    /// is sold already, costs more than its gold or finds no room in its
    /// bag, or when the owner can carry no more gold. A stall it doesn't look
    /// at, or one too far away by now, is told closed; its own sells it
    /// nothing.
    pub(super) fn buy_from_stall(&mut self, now: Millis, conn: ConnId, buy: BuyFromStall) {
        if !self.may_handle_items(now, conn) {
            return;
        }
        let id = buy.stall;
        let looks = self.player(conn).and_then(|player| player.shop) == Some(OpenShop::Stall(id));
        let Some(stall) = self.stalls.get(&id).filter(|_| looks) else {
            // Its client may take it for open: an answer to a Talk from
            // before it was closed came after that.
            let closed = StallClosed { stall: id };
            self.send(conn, ServerMessage::StallClosed(closed));
            return;
        };
        if stall.owner == conn {
            self.event(Event::Ignored {
                conn,
                message: "BuyFromStall",
            });
            return;
        }
        let owner = stall.owner;
        let good = stall.goods.get(&buy.place).copied();
        if !self.near_stall(now, conn, owner, self.config.shop_reach) {
            if let Some(player) = self.player_mut(conn) {
                player.shop = None;
            }
            let closed = StallClosed { stall: id };
            self.send(conn, ServerMessage::StallClosed(closed));
            return;
        }
        if self.guild_binds([conn, owner]) {
            self.info(conn, "Not now: try again in a moment.");
            return;
        }
        let bought = good.ok_or(SOLD).and_then(|good| {
            let after = self.after_sale(conn, owner, good)?;
            Ok((good, after))
        });
        let (good, (bag, gold)) = match bought {
            Ok(bought) => bought,
            Err(reason) => {
                self.send(conn, ServerMessage::ShopRefused(ShopRefused { reason }));
                if reason == TOO_RICH {
                    self.info(owner, "You can carry no more gold: nobody can buy that.");
                }
                return;
            }
        };
        // The buyer's side, then the owner's.
        if let Some(player) = self.player_mut(conn) {
            let before = std::mem::replace(&mut player.bag, bag);
            player.character.gold = player.character.gold.saturating_sub(good.price);
            let changes = player.bag.changes(&before);
            for (slot, held) in changes {
                self.send(conn, item_set(&self.content, slot, held));
            }
            self.send_points(conn);
        }
        if let Some(player) = self.player_mut(owner) {
            player.bag.release(good.slot);
            player.bag.set(good.slot, None);
            player.character.gold = gold;
            self.send(owner, item_set(&self.content, good.slot, None));
            self.send_points(owner);
        }
        if let Some(stall) = self.stalls.get_mut(&id) {
            stall.goods.remove(&buy.place);
        }
        let sold = StallSold {
            stall: id,
            place: buy.place,
        };
        for looker in self.lookers(id) {
            self.send(looker, ServerMessage::StallSold(sold.clone()));
        }
        self.say_sold(conn, owner, good);
        self.save_together(now, [owner, conn]);
        let number = |conn| self.player(conn).map(|player| player.character.id);
        if let (Some(from), Some(to)) = (number(owner), number(conn)) {
            self.event(Event::StallSold {
                characters: [from, to],
                item: good.held.vnum,
                count: good.held.count,
                gold: good.price,
            });
        }
    }

    /// The buyer's bag and the owner's gold once `good` is sold, or why it
    /// can't be ([`ShopRefused`]'s reason).
    fn after_sale(&self, buyer: ConnId, owner: ConnId, good: Good) -> Result<(Bag, u32), u8> {
        let (Some(player), Some(seller)) = (self.player(buyer), self.player(owner)) else {
            return Err(SOLD);
        };
        if seller.bag.get(good.slot) != Some(good.held) {
            return Err(SOLD);
        }
        if player.character.gold < good.price {
            return Err(NOT_ENOUGH_GOLD);
        }
        let mut bag = player.bag.clone();
        if bag.give_held(&self.content, good.held).is_none() {
            return Err(BAG_FULL);
        }
        let gold = seller.character.gold.checked_add(good.price);
        let gold = gold.filter(|gold| *gold <= self.config.max_gold);
        Ok((bag, gold.ok_or(TOO_RICH)?))
    }

    /// Tells the owner of a stall what it sold, to whom and for how much.
    fn say_sold(&mut self, buyer: ConnId, owner: ConnId, good: Good) {
        let Some(name) = self.player(buyer).map(|p| p.character.name.clone()) else {
            return;
        };
        let item = self.item_name(good.held.vnum);
        let what = match good.held.count {
            1 => item,
            count => format!("{count} {item}"),
        };
        let line = format!("{name} bought {what} for {} gold.", good.price);
        self.info(owner, &line);
        let left = self.keepers.get(&owner).and_then(|id| self.stalls.get(id));
        if left.is_some_and(|stall| stall.goods.is_empty()) {
            self.info(owner, "Your shop has sold everything.");
        }
    }

    /// The players that look at stall `id`, in connection order.
    fn lookers(&self, id: StallId) -> Vec<ConnId> {
        self.conns
            .iter()
            .filter(|(_, state)| {
                let shop = state.player.as_ref().and_then(|player| player.shop);
                state.stage == Stage::Game && shop == Some(OpenShop::Stall(id))
            })
            .map(|(conn, _)| *conn)
            .collect()
    }

    /// CloseStall: the player closes its own. Outside the game it closes the
    /// connection, as every game message does.
    pub(super) fn stall_closed(&mut self, now: Millis, conn: ConnId) {
        if self.stage(conn) != Some(Stage::Game) {
            self.close(now, conn, "a game message outside the game");
            return;
        }
        self.close_stall(conn);
    }

    /// Closes the stall of the player on `conn`, if it has one: what is left
    /// in it is its owner's to use again, who looked at it looks at nothing,
    /// and its owner stands there itself again.
    pub(super) fn close_stall(&mut self, conn: ConnId) {
        if self.end_stall(conn) {
            self.tell_stall(conn);
        }
    }

    /// The player on `conn` leaves the game, and its stall with it: the
    /// players that see it see both go.
    pub(super) fn stall_left_game(&mut self, conn: ConnId) {
        let _ = self.end_stall(conn);
    }

    /// Forgets the stall of the player on `conn`; false when it has none.
    fn end_stall(&mut self, conn: ConnId) -> bool {
        let Some(id) = self.keepers.remove(&conn) else {
            return false;
        };
        for looker in self.lookers(id) {
            if let Some(player) = self.player_mut(looker) {
                player.shop = None;
            }
            let closed = StallClosed { stall: id };
            self.send(looker, ServerMessage::StallClosed(closed));
        }
        let stall = self.stalls.remove(&id);
        if let (Some(player), Some(stall)) = (self.player_mut(conn), stall) {
            for good in stall.goods.values() {
                player.bag.release(good.slot);
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::{GRID, covered, sign};

    #[test]
    fn a_sign_is_shown_without_the_spaces_around_it() {
        assert_eq!(sign("  Blades, cheap "), Some("Blades, cheap".to_owned()));
        assert_eq!(sign(&"é".repeat(25)), Some("é".repeat(25)));
        for wrong in ["", "   ", "two\nlines", &"a".repeat(26)] {
            assert_eq!(sign(wrong), None, "{wrong:?}");
        }
    }

    #[test]
    fn tall_goods_cover_the_places_below_on_the_stall() {
        assert_eq!(covered(GRID, 4, 3), Some(vec![4, 9, 14]));
        assert_eq!(covered(GRID, 34, 2), Some(vec![34, 39]));
        assert_eq!(covered(GRID, 39, 1), Some(vec![39]));
        assert_eq!(covered(GRID, 35, 2), None);
        assert_eq!(covered(GRID, 40, 1), None);
    }
}
