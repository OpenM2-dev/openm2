# Storerooms: the server's rules

How `openm2-server` keeps an account's storeroom (`m2-server-core`, `server/storerooms.rs`). The messages: [`../protocol/openm2/storerooms.md`](../protocol/openm2/storerooms.md). Who keeps them and how many pages they have: [`content.md`](content.md), "Storerooms".

One storeroom an account, for all its characters, up to three pages of 5 × 9, opened at an NPC, and items that may not go in: those are the rules players of these client files know. Three pages for everyone unless the world says fewer, no password, splitting and topping up stacks between it and the bag, and one write for it and the bag are openm2's own.

- **No password:** the client's scripts ask for one of six characters at each visit, `000000` until it is changed. openm2's accounts have no passwords, and nobody but who signed in to an account reaches its characters; a second secret there would only be one more to keep and to lose.

## Opening it
- **At a keeper**, an NPC of `storeroom.toml`, seen and within 5 m (`Config::talk_reach`), alive and not trading (`Finish or close your trade first.`). A shop open is forgotten.
- **Its pages** are the content's (`[storeroom]`' `pages`). When the operator gave more once and something still lies there, those pages show too: it comes out, and nothing goes in. The client is told how many take items.
- **It stays open** until the player closes it, dies, casts a line, opens another NPC's shop, stable or teacher, or trades; and when it next moves an item, only with the keeper there and within 12 m (`Config::shop_reach`). While it is open no warp takes the player and it doesn't get on its mount (`Close the storeroom first.`).

## What goes in and comes out
- From the bag, never straight off the body (`Take it off first.`), and into the bag, never straight onto the body, not even onto a stack of the same item worn there.
- Not an item whose anti flag 131,072 says it may not be stored (`You cannot keep that in the storeroom.`).
- As within the bag ([`world.md`](world.md), "Items"): a `count` of 0, or no less than there are, moves all of it, a smaller one parts the stack; a stack whose sockets hold something moves as a whole; a stackable item onto the same item tops it up to its stack.
- The log says what went in and what came out, and whose it is.

## Kept
- **Loaded with the account's characters**, and written with the one that plays, in the same write ([`storage.md`](storage.md), "Requests"). So an item is never stored in the bag and the storeroom both, nor in neither, whatever fails: the account's characters load only once its saves have landed, and all of a save lands or none of it.
- **Written once it changed:** every save of the player writes it from then on, so one that failed is made up for by the next. Closing it saves at once when something went in or came out.
- **An item with no place** there any more (its size changed) goes to the first free one, on any of the three pages.

`tests/storerooms.rs` plays random sessions of two accounts with two characters each, who put in, take out, trade and change characters while saves land late, out of order or not at all, and finds every item in storage once after each step.
