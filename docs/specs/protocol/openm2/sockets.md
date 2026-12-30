# Spirit stones and sockets (openm2 protocol)

openm2's own. Weapons and body armour have sockets, up to three. A spirit stone put into one adds its bonuses to whoever wears the item, or breaks and blocks the socket. One item takes the stones out again, another clears the broken ones away. The server's rules are in [`../../server/world.md`](../../server/world.md), "Spirit stones"; the layouts in [`messages.md`](messages.md).

## Messages
| Dir | Id | Message | What |
|---|---|---|---|
| c2s | 40 | UseItemOnItem `{slot, onto}` | the item at `slot` of the bag put onto the one at `onto` ([`upgrades.md`](upgrades.md) has the upgrade scrolls') |
| c2s | 52 | ChangeSockets `{slot, used, onto, vnum}` | do what an offer showed, if `used` is still at `slot` and `vnum` at `onto` |
| s2c | 69 | SocketOffer `{work, slot, used, onto, vnum, sockets, chance}` | what the item `used` would do to the sockets of `vnum` |

- `work`: 0 the stone goes into a free socket, 1 the stones come out, 2 the broken stones go. A client ignores an offer of a work it doesn't know.
- `sockets` are the item's when it works, as ItemSet says them: 0 no socket, 1 a free one, else the number of the stone in it, whole or broken.
- `chance` is in percent: a stone that doesn't go in breaks. The other two always work.

## The flow
- **Sockets** come with the item: ItemSet's `sockets` say for a weapon (not arrows) and a body armour which sockets it has and what they hold. Those of other items mean something else (a fishing pole's points and bait, [`fishing.md`](fishing.md)) or are 0.
- **Asking:** a spirit stone, or one of the two items that work on sockets, put onto another item is UseItemOnItem. The server answers SocketOffer, or an info line (Chat kind 1) that says why not; nothing is done yet. An older client, which doesn't know the offer, so never breaks a stone by dropping it onto a sword.
- **Doing it:** ChangeSockets with the offer's places and items. The server keeps nothing between the offer and it, and checks it all again. It answers an ItemSet for each place that changed (the item, what was used up, the stones taken out) and an info line that says how it went. A refusal is an info line alone; a ChangeSockets whose items are no longer at their places is ignored.

## Client rules
- UseItemOnItem goes out for an item of the bag put onto another of the bag, and for one that isn't worn put onto a worn item: the server answers `Take the item off first.`
- One offer is open at a time, a SocketOffer or an UpgradeOffer: the newer closes the other.
- ChangeSockets sends what the open offer showed and closes it. The click names the offer it was made on (`Command::ChangeSockets`): when another is open by the time it is handled, nothing is sent. So it is with Upgrade. The offer closes too with the X, Cancel, Escape, either item's place changing, or a shop, teacher or stable opening.
