# Players' own shops: the server's rules

How `openm2-server` lets players keep shops of their own (`m2-server-core`, `server/stalls.rs`, where one is a stall). The messages: [`../protocol/openm2/stalls.md`](../protocol/openm2/stalls.md). Which items open one: [`content.md`](content.md), "Item", `stall`.

An item that opens one and is used up, or lasts; a sign of 25 characters; 40 places, five across; gold for a whole stack; what may not be sold; a stall that stands there in its owner's place, who does nothing else meanwhile: those are the rules players of these client files know. That a purchase names the shop, that both players are saved in one write, the lines to the owner, and that armour may stay on are openm2's own.

## Opening it
A living player, in no trade (`Finish or close your trade first.`), not on the ground, stunned or using an attack skill (`You cannot open your shop now.`), opens one where it stands. The server checks again what the client asked for, from the bag as it is:

| The line | Why |
|---|---|
| `You no longer have what opens your shop.` | the item at `slot` opens none, or is gone |
| `What opens your shop cannot be sold in it.` | that slot is among the goods; another stack of the same item may be |
| `Your bag has changed: put your goods in again.` | what lies in a good's slot is not what the player saw |
| `You cannot sell this item in your own shop.` | its anti flag says it may not be given (8192) or sold by players (65,536) |
| `Your prices come to more gold than you can carry.` | all of them and the owner's gold are over `Config::max_gold` |

What the client never asks for is ignored: no goods, one twice, two in one place or off the shop, one that is worn, no price, a name that is empty, over 25 characters or has control characters. Spaces around the name are taken off.

Then one of the item is used up, unless it lasts (`stall_lasts`), and its owner stops: walking, fishing, on foot (its mount goes away), no longer hidden, no shop or storeroom open.

## While it is open
- **Its goods stay in the bag, held**, as what is put into a trade ([`trades.md`](trades.md)): nothing that takes from the bag or adds to its stacks touches them, and saves keep them as ever. So a server that stops, or a connection that is lost, leaves them where they are.
- **Its owner** can talk, whisper, answer, and change its party. All that handles items, fights or goes anywhere gets `Close your shop first.`, and a move puts it back where it stands. An attack skill that stays on rests until the shop is closed, and a burst of its skill that is due does nothing. It can't be asked to trade or for an emote together (they can't now), no warp takes it, and no blow throws it down. Monsters hurt it as ever.
- **Who looks at it** is within 5 m (`Config::talk_reach`), alive, in no trade (`Finish or close your trade first.`) and keeps no shop itself (`Close your shop first.`). It looks at one shop at a time, an NPC's or a player's; a trade, a teacher, a stable, a storeroom or a cast ends that, and no warp takes who looks.

## Buying
Within 12 m (`Config::shop_reach`); farther away the shop closes for the buyer. All of a place's goods at once:
- they are still there as they were put in, else reason 3;
- the buyer has the gold, else reason 1, and room for all of it, onto stacks first, else reason 2;
- its owner can carry the gold, else reason 4 and a line to it: `You can carry no more gold: nobody can buy that.` (It may have come to more since it opened, from its party.)

Nothing is sold while either has founded a guild that isn't stored yet ([`guilds.md`](guilds.md), "Founding"): the buyer hears `Not now: try again in a moment.`

Then both bags and purses change, and both characters are saved in one write, both or neither, until that is stored ([`storage.md`](storage.md), "Saved together"): what one bought is never stored twice, nor lost. Nothing is taken from the price. The owner hears `NAME bought 20 Red Potion (S) for 50 gold.`, and after the last `Your shop has sold everything.`: the shop stays open, empty.

The log says who opened a shop with how many goods, and who sold what to whom for how much.

## The end
It closes when its owner closes it, dies or leaves the game: what is left is its owner's to use again, and who looked at it hears that it is closed.

`tests/stalls.rs` plays random shops of three players, who sell, trade, move their bags about and come and go while saves land late, out of order or not at all, and finds every item and all the gold there after each step, in the bags and in storage.
