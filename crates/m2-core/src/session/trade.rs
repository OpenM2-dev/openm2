//! The session's part in trades (`docs/specs/protocol/openm2/trades.md`):
//! the commands, and what the server says of ours ([`crate::World::trade`]).

use m2_protocol::profile::openm2::{self as msg, ClientMessage};

use super::{Effect, Event, Session, ignored};
use crate::trade::{TRADE_ASKS, TRADE_PLACES, Trade, TradeEnd, TradeNotice};
use crate::world::{BAG_SLOTS, EntityKind, GOLD_POINT, Window};

impl Session {
    /// Asks player `vid` to trade: a player we see, while we trade with
    /// nobody.
    pub(super) fn ask_to_trade(&mut self, vid: u32, out: &mut Vec<Effect>) {
        let own = self.world.me.as_ref().is_some_and(|me| me.vid == vid);
        let player = self.world.entities.get(&vid).is_some_and(|entity| {
            matches!(
                entity.kind,
                EntityKind::Player | EntityKind::TransformedPlayer
            )
        });
        if own || !player {
            out.push(ignored("AskToTrade", "no other player we see has that vid"));
        } else if self.world.trade.is_some() {
            out.push(ignored("AskToTrade", "we trade already"));
        } else if let Some(why) = self.cannot_act() {
            out.push(ignored("AskToTrade", why));
        } else {
            let ask = msg::AskToTrade { vid };
            self.send(ClientMessage::AskToTrade(ask), out);
        }
    }

    /// Answers a player that asked us to trade: it waits no more.
    pub(super) fn answer_trade(&mut self, name: String, accept: bool, out: &mut Vec<Effect>) {
        if self.names_someone_else("AnswerTrade", &name, out) {
            self.forget_trade_ask(&name);
            let answer = msg::AnswerTrade { name, accept };
            self.send_in_game("AnswerTrade", ClientMessage::AnswerTrade(answer), out);
        }
    }

    /// Puts `count` of the item in `slot` of the bag at `place` of our side;
    /// all of it without a count.
    pub(super) fn offer_item(
        &mut self,
        slot: u16,
        count: Option<u8>,
        place: u8,
        out: &mut Vec<Effect>,
    ) {
        let item = self.world.items.get(&(Window::Inventory, slot));
        let why = match (&self.world.trade, item) {
            (None, _) => "we are in no trade",
            _ if slot >= BAG_SLOTS => "only items in the bag are traded",
            _ if place >= TRADE_PLACES => "a side has 12 places",
            (Some(trade), _) if trade.holds(slot) => "it is in the trade already",
            (_, None) => "no item in that slot",
            (_, Some(item)) if count.is_some_and(|count| count == 0 || count > item.count) => {
                "more than the stack, or none"
            }
            (_, Some(item)) => {
                let count = count.unwrap_or(item.count);
                let offer = msg::OfferItem { slot, count, place };
                self.send_in_game("OfferItem", ClientMessage::OfferItem(offer), out);
                return;
            }
        };
        out.push(ignored("OfferItem", why));
    }

    /// Takes the item at `place` of our side back.
    pub(super) fn take_back_item(&mut self, place: u8, out: &mut Vec<Effect>) {
        let trade = self.world.trade.as_ref();
        if trade.is_some_and(|trade| trade.ours.items.contains_key(&place)) {
            let back = msg::TakeBackItem { place };
            self.send_in_game("TakeBackItem", ClientMessage::TakeBackItem(back), out);
        } else {
            out.push(ignored("TakeBackItem", "nothing of ours is at that place"));
        }
    }

    /// Puts this much gold in, in place of what we had in.
    pub(super) fn offer_gold(&mut self, gold: u32, out: &mut Vec<Effect>) {
        let has = self.world.points.get(&GOLD_POINT).copied().unwrap_or(0);
        if self.world.trade.is_none() {
            out.push(ignored("OfferGold", "we are in no trade"));
        } else if gold > has {
            out.push(ignored("OfferGold", "more gold than we have"));
        } else {
            let offer = msg::OfferGold { gold };
            self.send_in_game("OfferGold", ClientMessage::OfferGold(offer), out);
        }
    }

    /// Accepts our trade in state `turn`: the one the player saw, which the
    /// server checks once more.
    pub(super) fn accept_trade(&mut self, turn: u32, out: &mut Vec<Effect>) {
        match &self.world.trade {
            None => out.push(ignored("AcceptTrade", "we are in no trade")),
            Some(trade) if trade.turn != turn => {
                out.push(ignored("AcceptTrade", "the trade has changed since"));
            }
            Some(_) => {
                let accept = msg::AcceptTrade { turn };
                self.send_in_game("AcceptTrade", ClientMessage::AcceptTrade(accept), out);
            }
        }
    }

    /// Closes our trade: the server says when it is over.
    pub(super) fn close_trade(&mut self, out: &mut Vec<Effect>) {
        if self.world.trade.is_some() {
            let close = ClientMessage::CloseTrade(msg::CloseTrade);
            self.send_in_game("CloseTrade", close, out);
        } else {
            out.push(ignored("CloseTrade", "we are in no trade"));
        }
    }

    fn forget_trade_ask(&mut self, name: &str) {
        self.world
            .trade_asks
            .retain(|asker| !asker.eq_ignore_ascii_case(name));
    }

    /// A player asks us to trade: it waits for our answer, the oldest going
    /// past [`TRADE_ASKS`].
    pub(super) fn on_trade_asked(&mut self, asked: msg::TradeAsked, out: &mut Vec<Effect>) {
        self.forget_trade_ask(&asked.name);
        let asks = &mut self.world.trade_asks;
        if asks.len() >= TRADE_ASKS {
            asks.remove(0);
        }
        asks.push(asked.name.clone());
        out.push(Effect::Event(Event::TradeAsked { name: asked.name }));
    }

    /// What became of a request, or why something of our trade was not
    /// done; a request to us that ended is forgotten.
    pub(super) fn on_trade_notice(&mut self, notice: msg::TradeNotice, out: &mut Vec<Effect>) {
        let what = TradeNotice::from_wire(notice.notice);
        if what == TradeNotice::Ended {
            self.forget_trade_ask(&notice.name);
        }
        out.push(Effect::Event(Event::TradeNotice {
            name: notice.name,
            notice: what,
        }));
    }

    /// The trade we are in, whole: it opened, or something of it changed. As
    /// it opens the server has forgotten the shop we had open, and what
    /// other windows at an NPC or an item asked is asked no more.
    pub(super) fn on_trade(&mut self, trade: msg::Trade, out: &mut Vec<Effect>) {
        let trade = Trade::from_message(trade);
        let name = trade.name.clone();
        // Who we trade with asks no more, however it was accepted.
        self.forget_trade_ask(&name);
        let theirs = (trade.theirs.gold, trade.theirs.items.clone());
        let accepted = trade.ours.accepted;
        if let Some(before) = self.world.trade.replace(trade) {
            let changed = theirs != (before.theirs.gold, before.theirs.items);
            let taken_back = before.ours.accepted && !accepted && changed;
            out.push(Effect::Event(Event::TradeChanged { taken_back }));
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
        out.push(Effect::Event(Event::TradeOpened { name }));
    }

    /// Our trade is over.
    pub(super) fn on_trade_ended(&mut self, ended: &msg::TradeEnded, out: &mut Vec<Effect>) {
        match self.world.trade.take() {
            Some(trade) => out.push(Effect::Event(Event::TradeEnded {
                name: trade.name,
                end: TradeEnd::from_wire(ended.reason),
            })),
            None => out.push(ignored("TradeEnded", "we are in no trade")),
        }
    }
}
