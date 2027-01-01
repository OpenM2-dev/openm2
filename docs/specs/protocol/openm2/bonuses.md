# Bonuses of one copy (openm2 protocol)

openm2's own. A piece of gear may have bonuses of its own, up to five, which another piece of the same item has not. Some items add one, or change them all. The server's rules are in [`../../server/world.md`](../../server/world.md), "Bonuses of one copy"; the layouts in [`messages.md`](messages.md).

## Messages
| Dir | Id | Message | What |
|---|---|---|---|
| c2s | 40 | UseItemOnItem `{slot, onto}` | the item at `slot` of the bag put onto the one at `onto` ([`upgrades.md`](upgrades.md), [`sockets.md`](sockets.md)) |
| c2s | 86 | ChangeBonuses `{slot, used, onto, vnum}` | do what an offer showed, if `used` is still at `slot` and `vnum` at `onto` |
| s2c | 104 | BonusOffer `{work, slot, used, onto, vnum, chance, last}` | what the item `used` would do to the bonuses of `vnum` |

- `work`: 0 it adds one, 1 it adds the last one, 2 it changes them all. A client ignores an offer of a work it doesn't know.
- `chance` is in percent. One that fails is used up, and the gear stays as it was. 0 says that it can do no more; such an offer only answers a ChangeBonuses.
- `last` is what the ChangeBonuses before did: 0 there was none, 1 it worked, 2 it failed.

## The flow
- **The bonuses** come with the item: ItemSet's `bonuses`, a trade's ([`trades.md`](trades.md)) and a shop's of a player's own ([`stalls.md`](stalls.md)), in the order it got them. Each is a number and what it adds, as in [`../../server/content.md`](../../server/content.md), "Bonuses". The list holds seven; openm2's server gives five at most.
- **Asking:** one of these items put onto another item is UseItemOnItem. The server answers BonusOffer, or an info line (Chat kind 1) that says why not; nothing is done yet. So an older client, which doesn't know the offer, never loses an item's bonuses by dropping something onto it.
- **Doing it:** ChangeBonuses with the offer's places and items. The server keeps nothing between the offer and it, and checks it all again. It answers an ItemSet for each place that changed, an info line that says how it went, and the next BonusOffer: the same again with `last` set, and with `chance` 0 when none of the item is left at its place, or when it can do no more for that gear. A refusal is an info line alone; a ChangeBonuses whose items are no longer at their places is ignored.

## Client rules
- One offer is open at a time: a BonusOffer, a SocketOffer or an UpgradeOffer; the newer closes the other.
- ChangeBonuses sends what the open offer showed and closes it until the answer comes. The click names the offer it was made on (`Command::ChangeBonuses`): when another is open by the time it is handled, nothing is sent; nor is it for one with no chance. The offer closes too with the X, Cancel, Escape, either item's place changing, or a shop, teacher or stable opening.
