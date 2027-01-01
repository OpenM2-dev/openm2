# Players' own shops

A player opens a shop of its own where it stands: with an item, a name and goods from its bag, each for a price. Others see what stands there in its place and the sign over it, look at the goods and buy. The code calls such a shop a **stall**, so nobody takes it for an NPC's. The server's rules: [`server/stalls.md`](../../server/stalls.md). The windows: [`ui.md`](../../ui.md), "A shop of our own" and "The shop".

## Opening one
- **UseItem** on an item that opens one (the server's content says which) answers **StallSetUp** {`slot`}: the client asks the player for the name and the goods. As it does, the server has forgotten the shop the player had open, and closed its storeroom. Nothing is used up yet.
- **OpenStall** {`slot`, `name`, `goods`} opens it:
  - `slot` is that item's, `name` what the sign says, 1 to 25 characters;
  - a **good** (`StallOffer`) is the whole of what lies in a `slot` of the bag, its `price` in gold for all of it, and its `place` in the shop: 0 to 39, five across and eight down; a tall item covers the places below it. `vnum` and `count` are what the player saw there: the server sells nothing else.
- **The answer** is **EntityStall** for us, as for everyone that sees us; an ItemSet for the item that opened it, when it was used up; and a line. When it can't open, a line says why and nothing changes; what no player can ask for is ignored ([`server/stalls.md`](../../server/stalls.md), "Opening it").

## What others see
**EntityStall** {`vid`, `look`, `name`}: the player `vid` keeps a shop. `look` is what stands there in its place, a monster's number, and `name` what its sign says. An empty `name` says it has none any more: the player stands there itself. It comes as the shop opens and closes, and after the EntitySpawn of a player that comes into view with one open. A spawn alone says it has none.

## Looking at it
- **Talk** to a player that keeps one ([`shops.md`](shops.md), "Talking"), our own character too, answers **StallOpened** {`stall`, `vid`, `goods`}: what it still sells, in place of any shop open. `stall` is the shop's number, which no other gets while the server runs.
- A **good** (`StallGood`) has its `place`, its number and count, its `price` for all of it, and its sockets and bonuses as in ItemSet.
- **StallSold** {`stall`, `place`}: something was sold, to us or to another: its place is empty.
- **StallClosed** {`stall`}: it is closed, or we are too far away.
- **ShopClose** ([`shops.md`](shops.md)) stops looking at it. Our own stays open then.

## Buying from it
**BuyFromStall** {`stall`, `place`}: all of what lies there, for its price. It names the shop: when that closed and another opened in the meantime, with other prices, it buys nothing from the new one.

- **Done:** the ItemSets and PointsChanged of both players, StallSold to everyone that looks at the shop, and a line to its owner.
- **ShopRefused** says why not, with nothing changed: 1 not enough gold, 2 no room in the bag, 3 it is sold already, 4 its owner can carry no more gold.
- A shop we don't look at (any more), or one too far away, answers StallClosed.

A player's shop buys nothing: ShopSell with one open is ignored.

## Closing it
**CloseStall** closes our own; EntityStall says so to everyone that sees us, and StallClosed to who looks at it. It closes by itself as well when its owner dies or leaves the game.

## In the client
- `m2_core::Entity::stall`: what stands there and its sign, from EntityStall until the next one or a spawn. `World::keeps_stall` says whether our own is open: our character then stops, and `MoveTo`, `Attack`, `UseSkill` and `Cast` do nothing.
- `World::shop` is the shop we look at, a player's as an NPC's; its `stall` has the number and the goods as the items they are, and is none for an NPC's. All that closes an NPC's shop closes it ([`shops.md`](shops.md)), and so does our own opening.
- Events: `StallSetUp`, `StallShown`, `ShopOpened`, `StallSold`, `StallClosed`, `ShopRefused` (`Sold` and `OwnerTooRich` besides).
- `Command::OpenStall` (the spaces around the name are not sent), `CloseStall`, and as for an NPC's shop `Talk`, `Buy` and `CloseShop`. `Buy` names the shop its good was seen in: when another one is open by then, nothing is asked.

## Out of turn
OpenStall, CloseStall and BuyFromStall outside the game close the connection.
