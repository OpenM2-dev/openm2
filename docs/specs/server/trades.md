# Trades: the server's rules

How `openm2-server` lets two players trade (`m2-server-core`, `server/trades.rs`). The messages and their numbers: [`../protocol/openm2/trades.md`](../protocol/openm2/trades.md). The numbers below are `Config`'s defaults.

The twelve places of a side, the 10 m, that only what lies in the bag is traded, and that a change takes back what was accepted are the rules players of these client files know. The question before a trade opens, naming the state one accepts, changing one's gold or taking an item back, and what happens when a bag is full are openm2's own.

## Who may trade
- Two players in the game, of any empire, both alive, in no other trade, within 10 m of each other (`trade_reach`). The one asked must be one the asker sees.
- **Requests** count towards 5 in 10 s (`trade_ask_burst`, `trade_ask_window`); past it, notice 5. At most 5 wait for one player (`max_trade_asks`), each for 30 s (`trade_ask_time`). Asking again while one waits is no other request.
- As a trade opens, the shop either has open is forgotten, its storeroom closes, and every other request of the two ends. While it is open, talking to an NPC gets the line `Finish or close your trade first.`

## What goes in
- An item of the bag, never one that is worn, at a place of its owner's side where all the places it covers are free. An item whose anti flag says it may not be given (`anti_flags` 8192) gets notice 9.
- **It stays in the bag, held:** nothing else touches it. Using, moving, dropping, selling or upgrading it, or putting something onto it, gets the line `That is in your trade.`; what comes into the bag goes onto no stack that is held, and what is paid in items is taken from others.
- **Gold** up to all its owner has. It isn't held: when some of it is spent meanwhile, the trade is not done (below).
- Every change makes another state of the trade, which nobody has accepted.

## Doing it
Once both accepted the same state, the server checks it all again, for both, before anything moves:
- Each still has what it put in. When not, both hear (notices 14 and 15), and what is gone is out of the trade.
- Each bag has room for what comes, counting the places of what goes: a full bag swaps one for one. Stackable items go onto stacks first, and the tallest are put away first.
- Neither purse would hold more than `max_gold`.
- Neither just founded a guild that isn't stored yet ([`guilds.md`](guilds.md), "Founding"): both hear `Not now: try again in a moment.`

When all of that is so, both bags and purses change at once, and both characters are saved together, both or neither, until that is stored ([`storage.md`](storage.md), "Saved together"): what one gave the other is never stored twice. When not, nothing moves and the trade stays open, accepted by nobody.

The log says who traded and what each gave.

## The end
A trade ends when it is done, when either closes it, leaves the game or dies, and, looked at every tick and at each of their messages, when they are more than 10 m apart. What was in it is its owner's to use again.

`tests/trades.rs` plays random trades of three players, with their bags moved about and players coming and going, whose saves land late, out of order or not at all, and finds every item and all the gold there after each step, in the bags and in storage.
