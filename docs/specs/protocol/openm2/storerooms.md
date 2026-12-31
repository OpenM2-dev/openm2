# Storerooms

What an account keeps with an NPC, for all its characters: opening it, what lies in it, putting items in and taking them out, and closing it. The server's rules: [`server/storerooms.md`](../../server/storerooms.md). The window: [`ui.md`](../../ui.md), "The storeroom".

## Opening and closing
- **Talk** to a keeper (as to a shop's NPC, [`shops.md`](shops.md)) answers **StoreroomOpened** {`vid`, `pages`, `takes`}, then an **ItemSet** of window 3 for each item in it. That is all that lies there: what the client knew of it before is gone. Talking again answers the same again. The first `takes` pages take items; any after them only give back what lies there.
- **CloseStoreroom** closes it, answered with StoreroomClosed if it was open. The client forgets it at once; when the answer to a Talk from before comes in between, that opens it for the client again, and StoreroomClosed closes it. Outside the game it closes the connection.
- **StoreroomClosed**: it is closed: we closed it, died, our line went out, another NPC's window or a trade opened, or we were too far from the keeper when we moved an item. With none open the client ignores it. What the client knew of what lies in it is gone.

## Its slots
Window 3 keeps the value the client's game files use for it ([`inventory.md`](inventory.md), "Slots"). Its slots are numbered from 0, 45 a page: 5 columns × 9 rows, slot = page × 45 + row × 5 + column. An item covers the slots below its own as in the bag, and never crosses into the next page.

## Moving items
- **MoveItem** ([`inventory.md`](inventory.md), "Moving an item") with `from_window` or `to_window` 3, or both, while it is open: some of a stack or all of it,
  - onto slots that are free, its own not counting when all of it goes and it stays in the storeroom;
  - onto a stack of the same item, which tops that one up, and the rest stays.
- **The answer** is an ItemSet for the old slot and one for the new, each of its window.
- **A line** says why an item of the bag stays out: `Take it off first.` for one that is worn, `You cannot keep that in the storeroom.` for one that may not go in. Anything else that can't be done is ignored: another item in the way, a slot past the pages that take items, straight onto the body (a stack worn there too), or no storeroom open.

## In the client
- `m2_core::World::storeroom`: the keeper, the pages and how many take items, from StoreroomOpened until `Command::CloseStoreroom`, StoreroomClosed, its NPC leaving (the server is told), or Phase 1 or 2. What lies in it is in `World::items`, in `Window::Storeroom`, and goes with it; an ItemSet of window 3 with none open is dropped.
- As it opens the client forgets a shop open, as the server did, and closes a teacher, a stable and an offer.
- `Command::MoveItem` from or to it is not sent while none is open.
