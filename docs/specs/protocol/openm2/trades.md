# Trades

Two players giving each other items and gold: asking, what each side puts in, accepting, and the end. The server's rules: [`server/trades.md`](../../server/trades.md). The windows: [`ui.md`](../../ui.md), "Trading".

## Asking and answering
- **AskToTrade** (`vid`): a player we see. The server answers with **TradeNotice** (`name`, `notice`), and the one asked gets **TradeAsked** (`name`).
- **AnswerTrade** (`name`, `accept`): the answer, by the asker's name. Declining tells the asker (notice 6). Accepting is checked again from the start, and opens the trade.
- Asking back a player who asked us accepts. A request waits half a minute (`Config::trade_ask_time`) and ends when either leaves the game or trades with another.
- The client keeps the requests waiting for our answer, oldest first, eight at most (`World::trade_asks`); answering one, notice 8 about it, or the trade opening takes it away.

| Notice | Meaning |
|---|---|
| 1 | our request went out |
| 2 | nobody we see is that player (`name` is empty) |
| 3 | they are too far away |
| 4 | they can't trade now: they do already, or lie dead |
| 5 | too many requests: ours in a short time (`name` is empty), or waiting for them |
| 6 | they declined |
| 7 | our request ended unanswered: it expired, they left or trade with another |
| 8 | their request to us ended, or there was none to answer |
| 9 | the item we offered can't be traded |
| 10 | both accepted, but our bag has no room for what they give |
| 11 | their bag has none for what we give |
| 12 | we can't carry that much gold |
| 13 | they can't |
| 14 | we no longer have all we put in |
| 15 | they no longer have all of theirs |
| 16 | they take no requests to trade ([`emotes.md`](emotes.md), "Refusing requests") |

After notices 10 to 15 the trade stays open, and nobody has accepted it.

## The trade
**Trade** (`vid`, `name`, `turn`, `ours`, `theirs`) is all of it, each side from the receiver's view. It comes as the trade opens, and again after anything changes: it is small, and a client that has the last one has the trade.

- A **side** (`TradeSide`) has its `gold`, whether its player `accepted`, and its `items`, by place.
- An **item** (`TradeItem`): its `place`, 0 to 11, four across and three down (a tall item covers the places below it); its number, count, sockets and bonuses as in ItemSet; and for ours the `slot` of our bag it lies in, 0 for theirs. It stays in that slot until the trade is done.
- **`turn`** says which state of the trade this is. It is another each time an item or the gold of either side changes, and that takes back what both had accepted.

What we do to our side:
- **OfferItem** (`slot`, `count`, `place`): some of an item of the bag, all of it when its sockets hold something. An item is in the trade once.
- **TakeBackItem** (`place`), and **OfferGold** (`gold`), which is all the gold of our side, 0 for none.
- **AcceptTrade** (`turn`): we accept the trade in the state that Trade said. The server does nothing when it has changed since, so nobody accepts what they did not see.
- **CloseTrade**.

Anything that can't be is ignored.

## The end
Once both accepted, what each gave changes hands: PointsChanged and an ItemSet for each slot that changed, then **TradeEnded** (`reason`).

| Reason | Meaning |
|---|---|
| 0 | done |
| 1 | we closed it |
| 2 | they closed it, or left the game |
| 3 | we were more than 10 m apart |
| 4 | one of us died |

## What the client keeps
- `m2_core::World::trade`, from Trade until TradeEnded, or until the phase goes to the character list or loading, which forgets the requests too. As a trade opens the client forgets the shop open, as the server did, and closes a teacher, a stable or an offer.
- Events: `TradeAsked`, `TradeNotice`, `TradeOpened`, `TradeChanged` (`taken_back`: we had accepted, and a change of theirs took it back), `TradeEnded`.
- The commands (`AskToTrade`, `AnswerTrade`, `OfferItem`, `TakeBackItem`, `OfferGold`, `AcceptTrade`, `CloseTrade`) send nothing where the message could only be ignored.

## Out of turn
Each of these messages outside the game closes the connection.
