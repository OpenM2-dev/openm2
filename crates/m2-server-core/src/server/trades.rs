//! Trades between two players (`docs/specs/server/trades.md`): asking for
//! one, what each side puts in, and both sides changing hands at once.
//!
//! What a side puts in stays in its bag, marked ([`Bag::hold`]) so that
//! nothing else touches it, until both have accepted the trade as it is.

use std::collections::BTreeMap;
use std::sync::Arc;

use m2_content::{Content, Item};
use m2_protocol::profile::openm2::{
    self as msg, AnswerTrade, ClientMessage, OfferItem, ServerMessage, TradeAsked, TradeEnded,
    TradeNotice,
};

use super::bonuses::shown_bonuses;
use super::emotes::refusals;
use super::grid::within;
use super::items::{BAG, Bag, Held, INVENTORY, item_set, size_of};
use super::sockets::shown_sockets;
use super::{Event, Player, Server, Stage};
use crate::time::{ConnId, Millis};

/// A side's places: [`COLUMNS`] across and three down.
const PLACES: u8 = 12;
const COLUMNS: u8 = 4;
const SIDE: [u8; 2] = [COLUMNS, PLACES];

/// TradeNotice's notices (`trades.md`).
mod notice {
    /// Our request went out.
    pub const SENT: u8 = 1;
    /// Nobody we see is that player.
    pub const NOT_FOUND: u8 = 2;
    /// They are too far away.
    pub const TOO_FAR: u8 = 3;
    /// They can't now: they trade already, or lie dead.
    pub const BUSY: u8 = 4;
    /// Too many requests: ours in a short time, or waiting for them.
    pub const TOO_MANY: u8 = 5;
    /// They declined.
    pub const DECLINED: u8 = 6;
    /// Our request ended unanswered.
    pub const UNANSWERED: u8 = 7;
    /// Their request to us ended, or there was none to answer.
    pub const ENDED: u8 = 8;
    /// The item can't be traded.
    pub const NOT_THIS: u8 = 9;
    /// Our bag has no room for what they put in.
    pub const NO_ROOM: u8 = 10;
    /// Their bag has none for ours.
    pub const NO_ROOM_THERE: u8 = 11;
    /// We can't carry that much gold.
    pub const TOO_RICH: u8 = 12;
    /// They can't.
    pub const TOO_RICH_THERE: u8 = 13;
    /// We no longer have what we put in.
    pub const GONE: u8 = 14;
    /// They no longer have theirs.
    pub const GONE_THERE: u8 = 15;
    /// They take no requests to trade.
    pub const REFUSED: u8 = 16;
}

/// TradeEnded's reasons.
mod end {
    /// Both sides changed hands.
    pub const DONE: u8 = 0;
    /// We closed it.
    pub const CLOSED: u8 = 1;
    /// They closed it, or left the game.
    pub const CLOSED_THERE: u8 = 2;
    /// We were too far apart.
    pub const APART: u8 = 3;
    /// One of us died.
    pub const DIED: u8 = 4;
}

/// A trade's number while it is open.
pub(super) type TradeId = u32;

/// A request to trade waiting for its answer, under (the asked character,
/// the asker) in [`Server::trade_asks`]. Both are in the game while it
/// waits.
#[derive(Debug, Clone, Copy)]
pub(super) struct TradeAsk {
    asked: ConnId,
    asker: ConnId,
    /// When it ends unanswered.
    expires: Millis,
}

/// An open trade.
#[derive(Debug, Clone)]
pub(super) struct Trade {
    sides: [Side; 2],
    /// Which state of it this is: one more each time what a side puts in
    /// changes. Accepting names the state it is for.
    turn: u32,
}

/// What one player puts into a trade.
#[derive(Debug, Clone)]
struct Side {
    conn: ConnId,
    gold: u32,
    /// By place.
    items: BTreeMap<u8, Offered>,
    accepted: bool,
}

/// An item in a trade: where it lies in its owner's bag, and as many of it
/// as were put in.
#[derive(Debug, Clone, Copy)]
struct Offered {
    slot: u16,
    held: Held,
}

/// Why both accepted and a trade was still not done: what the side it is
/// about hears, and what the other does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Refusal {
    ours: u8,
    theirs: u8,
}

const NO_ROOM: Refusal = Refusal {
    ours: notice::NO_ROOM,
    theirs: notice::NO_ROOM_THERE,
};
const TOO_RICH: Refusal = Refusal {
    ours: notice::TOO_RICH,
    theirs: notice::TOO_RICH_THERE,
};
const GONE: Refusal = Refusal {
    ours: notice::GONE,
    theirs: notice::GONE_THERE,
};

impl Side {
    fn new(conn: ConnId) -> Self {
        Self {
            conn,
            gold: 0,
            items: BTreeMap::new(),
            accepted: false,
        }
    }

    /// Whether an item of `size` may lie at `place`: all its places on this
    /// side, and free.
    fn fits(&self, content: &Content, place: u8, size: u16) -> bool {
        let Some(covers) = covered(SIDE, place, size) else {
            return false;
        };
        let taken: Vec<u8> = self
            .items
            .iter()
            .filter_map(|(place, item)| covered(SIDE, *place, size_of(content, item.held.vnum)))
            .flatten()
            .collect();
        covers.iter().all(|place| !taken.contains(place))
    }

    /// Whether `player` still has all of it, each item where and as it was
    /// put in.
    fn is_there(&self, player: &Player) -> bool {
        player.character.gold >= self.gold
            && self
                .items
                .values()
                .all(|item| left_of(&player.bag, *item).is_some())
    }
}

/// The places an item of `size` covers from `place` down, if a grid of so
/// many `columns` and `places` has them all.
pub(super) fn covered([columns, places]: [u8; 2], place: u8, size: u16) -> Option<Vec<u8>> {
    let size = u8::try_from(size).ok()?;
    (0..size)
        .map(|k| {
            let down = k.checked_mul(columns)?.checked_add(place)?;
            (down < places).then_some(down)
        })
        .collect()
}

/// What stays in `bag` where `item` lies once it is given; `None` when the
/// bag no longer holds it so.
fn left_of(bag: &Bag, item: Offered) -> Option<Option<Held>> {
    let held = bag.get(item.slot)?;
    let (goes, stays) = held.parts(item.held.count)?;
    (goes == item.held).then_some(stays)
}

impl Server {
    // Who trades.

    /// The trade the player on `conn` is in, and which side of it is its.
    fn trade_of(&self, conn: ConnId) -> Option<(TradeId, usize)> {
        let id = *self.trading.get(&conn)?;
        let trade = self.trades.get(&id)?;
        let side = trade.sides.iter().position(|side| side.conn == conn)?;
        Some((id, side))
    }

    /// Whether the player on `conn` is in a trade.
    pub(super) fn is_trading(&self, conn: ConnId) -> bool {
        self.trading.contains_key(&conn)
    }

    /// The number and the name of the character on `conn`, in the game.
    fn trader(&self, conn: ConnId) -> Option<(u32, String)> {
        if self.stage(conn) != Some(Stage::Game) {
            return None;
        }
        let character = &self.player(conn)?.character;
        Some((character.id, character.name.clone()))
    }

    /// Whether the player on `conn` may trade: alive, in no trade, with no
    /// stall of its own open.
    fn may_trade(&self, conn: ConnId) -> bool {
        let busy = self.is_trading(conn) || self.keeps_stall(conn);
        !busy && self.player(conn).is_some_and(Player::alive)
    }

    /// Whether two players are near enough to trade
    /// ([`crate::Config::trade_reach`]).
    fn near_enough(&self, now: Millis, [a, b]: [ConnId; 2]) -> bool {
        let at = |conn| self.player(conn).map(|player| player.position(now));
        at(a)
            .zip(at(b))
            .is_some_and(|(a, b)| within(a, b, self.config.trade_reach))
    }

    /// Whether `message` would do something to an item the player on `conn`
    /// has put into a trade: nothing may, until the trade is over or the
    /// item is taken back.
    pub(super) fn touches_trade(&self, conn: ConnId, message: &ClientMessage) -> bool {
        if !self.is_trading(conn) {
            return false;
        }
        let slots: [Option<u16>; 2] = match message {
            ClientMessage::UseItem(m) if m.window == INVENTORY => [Some(m.slot), None],
            ClientMessage::MoveItem(m) => [
                (m.from_window == INVENTORY).then_some(m.from_slot),
                (m.to_window == INVENTORY).then_some(m.to_slot),
            ],
            ClientMessage::DropItem(m) => [Some(m.slot), None],
            ClientMessage::ShopSell(m) => [Some(m.slot), None],
            ClientMessage::GiveItem(m) => [Some(m.slot), None],
            ClientMessage::UseItemOnItem(m) => [Some(m.slot), Some(m.onto)],
            ClientMessage::ChangeSockets(m) => [Some(m.slot), Some(m.onto)],
            ClientMessage::ChangeBonuses(m) => [Some(m.slot), Some(m.onto)],
            ClientMessage::Upgrade(m) => [Some(m.slot), m.scroll],
            ClientMessage::UseItemOnSkill(m) => [Some(m.slot), None],
            _ => [None, None],
        };
        self.player(conn).is_some_and(|player| {
            slots
                .into_iter()
                .flatten()
                .any(|slot| player.bag.holds(slot))
        })
    }

    // Asking and answering.

    /// AskToTrade: a player we see, near enough and free to. One that waits
    /// for our answer is accepted by it; one asked already is not asked
    /// twice.
    pub(super) fn ask_to_trade(&mut self, now: Millis, conn: ConnId, vid: u32) {
        if self.stage(conn) != Some(Stage::Game) {
            self.close(now, conn, "a request to trade outside the game");
            return;
        }
        if !self.may_trade(conn) {
            self.event(Event::Ignored {
                conn,
                message: "AskToTrade",
            });
            return;
        }
        let other = self
            .player_seen(conn, vid)
            .and_then(|other| Some((other, self.trader(other)?)));
        let me = self.trader(conn);
        if let (Some((_, (them, name))), Some((me, _))) = (&other, &me)
            && self.trade_asks.contains_key(&(*them, *me))
        {
            let name = name.clone();
            self.trade_notice(conn, &name, notice::SENT);
            return;
        }
        let (burst, window) = (self.config.trade_ask_burst, self.config.trade_ask_window);
        let Some(state) = self.conns.get_mut(&conn) else {
            return;
        };
        state.trade_asked_at.retain(|at| now.since(*at) < window);
        if state.trade_asked_at.len() >= burst {
            self.trade_notice(conn, "", notice::TOO_MANY);
            return;
        }
        state.trade_asked_at.push(now);
        let (Some((other, (them, name))), Some((me, my_name))) = (other, me) else {
            self.trade_notice(conn, "", notice::NOT_FOUND);
            return;
        };
        let refusal = if !self.may_trade(other) {
            Some(notice::BUSY)
        } else if !self.near_enough(now, [conn, other]) {
            Some(notice::TOO_FAR)
        } else {
            None
        };
        if let Some(refusal) = refusal {
            self.trade_notice(conn, &name, refusal);
            return;
        }
        if self.trade_asks.remove(&(me, them)).is_some() {
            // They asked us first: asking them back accepts.
            self.open_trade(now, [conn, other]);
            return;
        }
        if self.refuses(other, refusals::TRADES) {
            self.trade_notice(conn, &name, notice::REFUSED);
            return;
        }
        let waiting = self.trade_asks.keys().filter(|(asked, _)| *asked == them);
        if waiting.count() >= self.config.max_trade_asks {
            self.trade_notice(conn, &name, notice::TOO_MANY);
            return;
        }
        let ask = TradeAsk {
            asked: other,
            asker: conn,
            expires: now.plus(self.config.trade_ask_time),
        };
        self.trade_asks.insert((them, me), ask);
        self.send(
            other,
            ServerMessage::TradeAsked(TradeAsked { name: my_name }),
        );
        self.trade_notice(conn, &name, notice::SENT);
    }

    /// AnswerTrade: the player that asked us must be waiting for it, else we
    /// get `ENDED` (our question is out of date). Declining tells it;
    /// accepting is checked again from scratch, and opens the trade.
    pub(super) fn answer_trade(&mut self, now: Millis, conn: ConnId, answer: AnswerTrade) {
        if self.stage(conn) != Some(Stage::Game) {
            self.close(now, conn, "an answer to trade outside the game");
            return;
        }
        let Some((me, my_name)) = self.trader(conn) else {
            return;
        };
        let asker = self
            .in_game(&answer.name)
            .and_then(|other| Some((other, self.trader(other)?)))
            .filter(|(_, (them, _))| self.trade_asks.remove(&(me, *them)).is_some());
        let Some((asker, (_, name))) = asker else {
            self.trade_notice(conn, &answer.name, notice::ENDED);
            return;
        };
        if !answer.accept {
            self.trade_notice(asker, &my_name, notice::DECLINED);
        } else if !self.may_trade(conn) || !self.may_trade(asker) {
            let ours = if self.may_trade(asker) {
                notice::ENDED
            } else {
                notice::BUSY
            };
            self.trade_notice(conn, &name, ours);
            self.trade_notice(asker, &my_name, notice::UNANSWERED);
        } else if !self.near_enough(now, [conn, asker]) {
            self.trade_notice(conn, &name, notice::TOO_FAR);
            self.trade_notice(asker, &my_name, notice::TOO_FAR);
        } else {
            self.open_trade(now, [asker, conn]);
        }
    }

    /// The two players trade from now on: a shop either has open is
    /// forgotten, its storeroom closed, and who else asked either hears that
    /// it ended.
    fn open_trade(&mut self, now: Millis, players: [ConnId; 2]) {
        self.last_trade = self.last_trade.wrapping_add(1);
        let id = self.last_trade;
        for conn in players {
            self.trading.insert(conn, id);
            if let Some(player) = self.player_mut(conn) {
                player.shop = None;
            }
            self.close_storeroom(now, conn);
        }
        let trade = Trade {
            sides: players.map(Side::new),
            turn: 1,
        };
        self.trades.insert(id, trade);
        self.end_trade_asks(None, |ask| {
            players.contains(&ask.asked) || players.contains(&ask.asker)
        });
        self.tell_trade(id);
    }

    /// Ends the requests `which` picks: each side in the game hears of it by
    /// the other's name, but the one `leaving`.
    fn end_trade_asks(&mut self, leaving: Option<ConnId>, which: impl Fn(&TradeAsk) -> bool) {
        let ended: Vec<TradeAsk> = self
            .trade_asks
            .extract_if(.., |_, ask| which(ask))
            .map(|(_, ask)| ask)
            .collect();
        for ask in ended {
            let (Some((_, asked)), Some((_, asker))) =
                (self.trader(ask.asked), self.trader(ask.asker))
            else {
                continue;
            };
            if leaving != Some(ask.asker) {
                self.trade_notice(ask.asker, &asked, notice::UNANSWERED);
            }
            if leaving != Some(ask.asked) {
                self.trade_notice(ask.asked, &asker, notice::ENDED);
            }
        }
    }

    fn trade_notice(&mut self, conn: ConnId, name: &str, notice: u8) {
        let name = name.to_owned();
        self.send(
            conn,
            ServerMessage::TradeNotice(TradeNotice { name, notice }),
        );
    }

    // What the sides put in.

    /// The trade of the player on `conn` and its side, for `message`: it is
    /// in the game (else its connection closes) and alive, and the trade is
    /// still one that may go on. Otherwise the message is ignored.
    fn my_trade(
        &mut self,
        now: Millis,
        conn: ConnId,
        message: &'static str,
    ) -> Option<(TradeId, usize)> {
        if !self.may_handle_items(now, conn) {
            return None;
        }
        let mine = self
            .trade_of(conn)
            .filter(|(id, _)| self.trade_goes_on(now, *id));
        if mine.is_none() {
            self.event(Event::Ignored { conn, message });
        }
        mine
    }

    /// OfferItem: some of an item of the bag, never one that is worn, put at
    /// a place of our side where all its places are free. An item is in the
    /// trade once. One that may not be given gets a notice; anything else
    /// that can't be is ignored.
    pub(super) fn offer_item(&mut self, now: Millis, conn: ConnId, offer: OfferItem) {
        let Some((id, side)) = self.my_trade(now, conn, "OfferItem") else {
            return;
        };
        let (slot, place) = (offer.slot, offer.place);
        let content = Arc::clone(&self.content);
        let Some(player) = self.player(conn).filter(|p| !p.bag.holds(slot)) else {
            return;
        };
        let Some(held) = player.bag.get(slot).filter(|_| slot < BAG) else {
            return;
        };
        if !content.item(held.vnum).is_some_and(Item::may_be_traded) {
            let name = self.other_trader(id, side).unwrap_or_default();
            self.trade_notice(conn, &name, notice::NOT_THIS);
            return;
        }
        let Some((goes, _)) = held.parts(offer.count) else {
            return;
        };
        let mine = self
            .trades
            .get_mut(&id)
            .and_then(|trade| trade.sides.get_mut(side))
            .filter(|mine| mine.fits(&content, place, size_of(&content, held.vnum)));
        let Some(mine) = mine else {
            return;
        };
        mine.items.insert(place, Offered { slot, held: goes });
        if let Some(player) = self.player_mut(conn) {
            player.bag.hold(slot);
        }
        self.trade_changed(id);
    }

    /// TakeBackItem: the item at a place of our side is out of the trade.
    pub(super) fn take_back_item(&mut self, now: Millis, conn: ConnId, place: u8) {
        let Some((id, side)) = self.my_trade(now, conn, "TakeBackItem") else {
            return;
        };
        let taken = self
            .trades
            .get_mut(&id)
            .and_then(|trade| trade.sides.get_mut(side))
            .and_then(|mine| mine.items.remove(&place));
        let Some(taken) = taken else {
            return;
        };
        if let Some(player) = self.player_mut(conn) {
            player.bag.release(taken.slot);
        }
        self.trade_changed(id);
    }

    /// OfferGold: how much gold is on our side, up to all we have.
    pub(super) fn offer_gold(&mut self, now: Millis, conn: ConnId, gold: u32) {
        let Some((id, side)) = self.my_trade(now, conn, "OfferGold") else {
            return;
        };
        let has = self.player(conn).map_or(0, |p| p.character.gold);
        let mine = self
            .trades
            .get_mut(&id)
            .and_then(|trade| trade.sides.get_mut(side))
            .filter(|mine| gold <= has && mine.gold != gold);
        if let Some(mine) = mine {
            mine.gold = gold;
            self.trade_changed(id);
        }
    }

    /// What a side puts in changed: nobody has accepted the trade as it is
    /// now.
    fn trade_changed(&mut self, id: TradeId) {
        if let Some(trade) = self.trades.get_mut(&id) {
            trade.turn = trade.turn.wrapping_add(1);
            for side in &mut trade.sides {
                side.accepted = false;
            }
        }
        self.tell_trade(id);
    }

    /// Trade to both players: the whole of it, each from its own side.
    fn tell_trade(&mut self, id: TradeId) {
        let Some(trade) = self.trades.get(&id).cloned() else {
            return;
        };
        let [first, second] = &trade.sides;
        for (us, them) in [(first, second), (second, first)] {
            let Some(other) = self.player(them.conn) else {
                continue;
            };
            let told = msg::Trade {
                vid: other.vid,
                name: other.character.name.clone(),
                turn: trade.turn,
                ours: self.told_side(us, true),
                theirs: self.told_side(them, false),
            };
            self.send(us.conn, ServerMessage::Trade(told));
        }
    }

    /// `side` as the wire carries it; where its items lie only to who holds
    /// them.
    fn told_side(&self, side: &Side, ours: bool) -> msg::TradeSide {
        let items = side
            .items
            .iter()
            .map(|(place, item)| msg::TradeItem {
                place: *place,
                slot: if ours { item.slot } else { 0 },
                vnum: item.held.vnum,
                count: item.held.count,
                sockets: shown_sockets(&self.content, item.held),
                bonuses: shown_bonuses(item.held),
            })
            .collect();
        msg::TradeSide {
            gold: side.gold,
            accepted: side.accepted,
            items,
        }
    }

    /// The name of the player on the other side than `side`.
    fn other_trader(&self, id: TradeId, side: usize) -> Option<String> {
        let other = self.trades.get(&id)?.sides.get(1 - side.min(1))?;
        Some(self.trader(other.conn)?.1)
    }

    // Accepting, and the end.

    /// AcceptTrade: we accept the trade in the state it names, and nothing
    /// when that isn't its state any more: what we saw has changed since.
    /// Once both accepted, both sides change hands.
    pub(super) fn accept_trade(&mut self, now: Millis, conn: ConnId, turn: u32) {
        let Some((id, side)) = self.my_trade(now, conn, "AcceptTrade") else {
            return;
        };
        let Some(trade) = self.trades.get_mut(&id).filter(|t| t.turn == turn) else {
            return;
        };
        let Some(mine) = trade.sides.get_mut(side).filter(|mine| !mine.accepted) else {
            return;
        };
        mine.accepted = true;
        if trade.sides.iter().all(|side| side.accepted) {
            self.do_trade(now, id);
        } else {
            self.tell_trade(id);
        }
    }

    /// Both accepted: each gives what it put in and gets what the other did,
    /// all of it at once, and both are saved together. When it can't be,
    /// nothing moves, both hear why, and nobody has accepted any more.
    fn do_trade(&mut self, now: Millis, id: TradeId) {
        let Some(trade) = self.trades.get(&id).cloned() else {
            return;
        };
        let [first, second] = &trade.sides;
        if self.guild_binds([first.conn, second.conn]) {
            for side in &trade.sides {
                self.info(side.conn, "Not now: try again in a moment.");
            }
            self.keep_what_is_there(id);
            return;
        }
        let after = [(first, second), (second, first)].map(|(us, them)| self.after_trade(us, them));
        let [Ok(first_after), Ok(second_after)] = after else {
            for ((us, them), refusal) in [(first, second), (second, first)].into_iter().zip(after) {
                if let Err(refusal) = refusal {
                    self.refuse_trade([us.conn, them.conn], refusal);
                }
            }
            self.keep_what_is_there(id);
            return;
        };
        for (conn, (bag, gold)) in [(first.conn, first_after), (second.conn, second_after)] {
            let Some(player) = self.player_mut(conn) else {
                continue;
            };
            let before = std::mem::replace(&mut player.bag, bag);
            player.character.gold = gold;
            let changes = player.bag.changes(&before);
            for (slot, held) in changes {
                self.send(conn, item_set(&self.content, slot, held));
            }
            self.send_points(conn);
        }
        self.end_trade(id, [end::DONE; 2], None);
        self.save_together(now, [first.conn, second.conn]);
        if let (Some((a, _)), Some((b, _))) = (self.trader(first.conn), self.trader(second.conn)) {
            let gave = |side: &Side| {
                let items = side.items.values();
                items.map(|i| (i.held.vnum, i.held.count)).collect()
            };
            self.event(Event::Traded {
                characters: [a, b],
                items: [gave(first), gave(second)],
                gold: [first.gold, second.gold],
            });
        }
    }

    /// The bag and the gold of the player on `us`' side once the trade is
    /// done, or why it can't be. What it gives leaves room for what it gets,
    /// and the tallest items are put away first.
    fn after_trade(&self, us: &Side, them: &Side) -> Result<(Bag, u32), Refusal> {
        let player = self.player(us.conn).ok_or(GONE)?;
        let other = self.player(them.conn).ok_or(GONE)?;
        if !us.is_there(player) {
            return Err(GONE);
        }
        if !them.is_there(other) {
            // The other side's refusal says so to both.
            return Ok((player.bag.clone(), player.character.gold));
        }
        let mut bag = player.bag.clone();
        for item in us.items.values() {
            let left = left_of(&bag, *item).ok_or(GONE)?;
            bag.release(item.slot);
            bag.set(item.slot, left);
        }
        let mut coming: Vec<Held> = them.items.values().map(|item| item.held).collect();
        coming.sort_by_key(|held| std::cmp::Reverse(size_of(&self.content, held.vnum)));
        for held in coming {
            bag.give_held(&self.content, held).ok_or(NO_ROOM)?;
        }
        let gold = (player.character.gold - us.gold)
            .checked_add(them.gold)
            .filter(|gold| them.gold == 0 || *gold <= self.config.max_gold)
            .ok_or(TOO_RICH)?;
        Ok((bag, gold))
    }

    /// Tells `us`, who the refusal is about, and `them`, each by the other's
    /// name.
    fn refuse_trade(&mut self, [us, them]: [ConnId; 2], refusal: Refusal) {
        let name = |conn| {
            let trader = self.trader(conn);
            trader.map(|(_, name)| name).unwrap_or_default()
        };
        let (ours, theirs) = (name(us), name(them));
        self.trade_notice(us, &theirs, refusal.ours);
        self.trade_notice(them, &ours, refusal.theirs);
    }

    /// The trade goes on with what both still have: what a side has no more
    /// of is out of it, and nobody has accepted it.
    fn keep_what_is_there(&mut self, id: TradeId) {
        let Some(mut trade) = self.trades.get(&id).cloned() else {
            return;
        };
        let mut changed = false;
        for side in &mut trade.sides {
            side.accepted = false;
            let Some(player) = self.player_mut(side.conn) else {
                continue;
            };
            let bag = &mut player.bag;
            side.items.retain(|_, item| {
                let there = left_of(bag, *item).is_some();
                if !there {
                    bag.release(item.slot);
                    changed = true;
                }
                there
            });
            if side.gold > player.character.gold {
                side.gold = player.character.gold;
                changed = true;
            }
        }
        if changed {
            trade.turn = trade.turn.wrapping_add(1);
        }
        self.trades.insert(id, trade);
        self.tell_trade(id);
    }

    /// CloseTrade: nothing changes hands. Outside the game it closes the
    /// connection, as every game message does.
    pub(super) fn close_trade(&mut self, now: Millis, conn: ConnId) {
        if self.stage(conn) != Some(Stage::Game) {
            self.close(now, conn, "a game message outside the game");
            return;
        }
        let Some((id, side)) = self.trade_of(conn) else {
            return;
        };
        self.end_trade(id, closed_by(side), None);
    }

    /// The trade is over: what was put in is free again, and each side hears
    /// its reason, but the one `leaving`.
    fn end_trade(&mut self, id: TradeId, reasons: [u8; 2], leaving: Option<ConnId>) {
        let Some(trade) = self.trades.remove(&id) else {
            return;
        };
        for (side, reason) in trade.sides.iter().zip(reasons) {
            self.trading.remove(&side.conn);
            if let Some(player) = self.player_mut(side.conn) {
                player.bag.release_all();
            }
            if leaving != Some(side.conn) {
                let ended = TradeEnded { reason };
                self.send(side.conn, ServerMessage::TradeEnded(ended));
            }
        }
    }

    /// The player on `conn` leaves the game: its trade and its requests end.
    pub(super) fn trade_left_game(&mut self, conn: ConnId) {
        self.end_trade_asks(Some(conn), |ask| ask.asked == conn || ask.asker == conn);
        if let Some((id, side)) = self.trade_of(conn) {
            self.end_trade(id, closed_by(side), Some(conn));
        }
    }

    /// The player on `conn` died: its trade is over.
    pub(super) fn trade_died(&mut self, conn: ConnId) {
        if let Some((id, _)) = self.trade_of(conn) {
            self.end_trade(id, [end::DIED; 2], None);
        }
    }

    /// Whether a trade may go on: both near enough. One that may not is
    /// over.
    fn trade_goes_on(&mut self, now: Millis, id: TradeId) -> bool {
        let Some(trade) = self.trades.get(&id) else {
            return false;
        };
        let [first, second] = &trade.sides;
        let players = [first.conn, second.conn];
        let near = self.near_enough(now, players);
        if !near {
            self.end_trade(id, [end::APART; 2], None);
        }
        near
    }

    /// Requests whose time is up end, and so do trades of players that
    /// walked apart.
    pub(super) fn trade_tick(&mut self, now: Millis) {
        self.end_trade_asks(None, |ask| now >= ask.expires);
        let open: Vec<TradeId> = self.trades.keys().copied().collect();
        for id in open {
            self.trade_goes_on(now, id);
        }
    }
}

/// The reasons each side hears when the one on `side` closed the trade.
fn closed_by(side: usize) -> [u8; 2] {
    if side == 0 {
        [end::CLOSED, end::CLOSED_THERE]
    } else {
        [end::CLOSED_THERE, end::CLOSED]
    }
}

#[cfg(test)]
mod tests {
    use super::{SIDE, covered};

    #[test]
    fn tall_items_cover_the_places_below_on_their_side() {
        assert_eq!(covered(SIDE, 1, 3), Some(vec![1, 5, 9]));
        assert_eq!(covered(SIDE, 5, 2), Some(vec![5, 9]));
        assert_eq!(covered(SIDE, 11, 1), Some(vec![11]));
        assert_eq!(covered(SIDE, 5, 3), None);
        assert_eq!(covered(SIDE, 12, 1), None);
        assert_eq!(covered(SIDE, 255, 1), None);
    }
}
