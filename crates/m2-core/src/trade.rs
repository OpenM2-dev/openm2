//! The trade our character is in, as the server tells it
//! (`docs/specs/protocol/openm2/trades.md`).

use std::collections::BTreeMap;

use m2_protocol::profile::openm2 as msg;

/// The places on each side of a trade: [`TRADE_COLUMNS`] across and three
/// down.
pub const TRADE_PLACES: u8 = 12;
/// How many places a row of a side has; a tall item covers the places
/// below its own.
pub const TRADE_COLUMNS: u8 = 4;
/// Requests to trade kept waiting for our answer in
/// [`crate::World::trade_asks`]; past it, the oldest goes.
pub const TRADE_ASKS: usize = 8;

/// An item put into a trade.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TradeItem {
    /// For one of ours, its slot in our bag.
    pub slot: u16,
    /// Item number.
    pub vnum: u32,
    /// How many of it.
    pub count: u8,
    /// Its sockets, as [`crate::Item`]'s.
    pub sockets: [u32; 3],
    /// The bonuses that are set: (bonus number, value).
    pub bonuses: Vec<(u8, u16)>,
}

/// What one player puts into a trade.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TradeSide {
    /// The gold.
    pub gold: u32,
    /// Whether the player accepted the trade as it is.
    pub accepted: bool,
    /// The items, by place (below [`TRADE_PLACES`]).
    pub items: BTreeMap<u8, TradeItem>,
}

impl TradeSide {
    fn from_message(side: msg::TradeSide) -> Self {
        let items = side
            .items
            .into_iter()
            .filter(|item| item.place < TRADE_PLACES && item.vnum != 0)
            .map(|item| {
                let set = item.bonuses.iter().filter(|bonus| bonus.kind != 0);
                let bonuses = set.map(|bonus| (bonus.kind, bonus.value)).collect();
                let kept = TradeItem {
                    slot: item.slot,
                    vnum: item.vnum,
                    count: item.count,
                    sockets: item.sockets,
                    bonuses,
                };
                (item.place, kept)
            });
        Self {
            gold: side.gold,
            accepted: side.accepted,
            items: items.collect(),
        }
    }

    /// Whether the player puts nothing in.
    pub fn is_empty(&self) -> bool {
        self.gold == 0 && self.items.is_empty()
    }
}

/// The trade we are in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trade {
    /// The other player.
    pub vid: u32,
    /// Its name.
    pub name: String,
    /// Which state of the trade this is: another one each time an item or
    /// the gold of either side changes. Accepting names it.
    pub turn: u32,
    /// What we put in.
    pub ours: TradeSide,
    /// What they put in.
    pub theirs: TradeSide,
}

impl Trade {
    pub(crate) fn from_message(trade: msg::Trade) -> Self {
        Self {
            vid: trade.vid,
            name: trade.name,
            turn: trade.turn,
            ours: TradeSide::from_message(trade.ours),
            theirs: TradeSide::from_message(trade.theirs),
        }
    }

    /// Whether the item in `slot` of our bag is in it.
    pub fn holds(&self, slot: u16) -> bool {
        self.ours.items.values().any(|item| item.slot == slot)
    }
}

/// What became of a request to trade, ours or one to us, or why something of
/// our trade was not done (TradeNotice).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TradeNotice {
    /// 1: our request went out.
    Sent,
    /// 2: nobody we see is that player.
    NotFound,
    /// 3: they are too far away.
    TooFar,
    /// 4: they can't now: they trade already, or lie dead.
    Busy,
    /// 5: too many requests, ours in a short time or waiting for them.
    TooMany,
    /// 6: they declined.
    Declined,
    /// 7: our request ended unanswered.
    Unanswered,
    /// 8: their request to us ended, or there was none to answer.
    Ended,
    /// 9: the item can't be traded.
    NotThis,
    /// 10: our bag has no room for what they put in.
    NoRoom,
    /// 11: their bag has none for ours.
    NoRoomThere,
    /// 12: we can't carry that much gold.
    TooRich,
    /// 13: they can't.
    TooRichThere,
    /// 14: we no longer have what we put in.
    Gone,
    /// 15: they no longer have theirs.
    GoneThere,
    /// 16: they take no requests to trade.
    Refused,
    /// Any other value.
    Other(u8),
}

impl TradeNotice {
    /// Reads the wire value.
    pub fn from_wire(value: u8) -> Self {
        match value {
            1 => TradeNotice::Sent,
            2 => TradeNotice::NotFound,
            3 => TradeNotice::TooFar,
            4 => TradeNotice::Busy,
            5 => TradeNotice::TooMany,
            6 => TradeNotice::Declined,
            7 => TradeNotice::Unanswered,
            8 => TradeNotice::Ended,
            9 => TradeNotice::NotThis,
            10 => TradeNotice::NoRoom,
            11 => TradeNotice::NoRoomThere,
            12 => TradeNotice::TooRich,
            13 => TradeNotice::TooRichThere,
            14 => TradeNotice::Gone,
            15 => TradeNotice::GoneThere,
            16 => TradeNotice::Refused,
            other => TradeNotice::Other(other),
        }
    }
}

/// Why a trade is over (TradeEnded).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TradeEnd {
    /// 0: both sides changed hands.
    Done,
    /// 1: we closed it.
    Closed,
    /// 2: they closed it, or left the game.
    ClosedThere,
    /// 3: we were too far apart.
    Apart,
    /// 4: one of us died.
    Died,
    /// Any other value.
    Other(u8),
}

impl TradeEnd {
    /// Reads the wire value.
    pub fn from_wire(value: u8) -> Self {
        match value {
            0 => TradeEnd::Done,
            1 => TradeEnd::Closed,
            2 => TradeEnd::ClosedThere,
            3 => TradeEnd::Apart,
            4 => TradeEnd::Died,
            other => TradeEnd::Other(other),
        }
    }
}
