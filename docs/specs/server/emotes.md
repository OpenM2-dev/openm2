# Emotes: the server's rules

How `openm2-server` lets players do emotes, alone and together, and keeps from them the requests they refuse (`m2-server-core`, `server/emotes.rs`). The messages and their numbers: [`../protocol/openm2/emotes.md`](../protocol/openm2/emotes.md). The numbers below are `Config`'s defaults.

Which emotes there are, the 5 m, the metre between two players, that one for two needs both to agree, and none on a mount are the rules players of these client files know. That everyone may do them without wearing an item for it, any two players together, a question for each, and what happens at a wall are openm2's own.

## Who may
- A player in the game, alive, on its feet (neither lying nor stunned), not on a mount, and using no attack skill. On a mount it hears why not (notice 10); otherwise the message is ignored, as is a number that is no emote.
- Doing one stops its walk where the server has it, and reels a fishing line in.
- **Alone:** at most one a second (`emote_wait`); sooner ones are ignored.

## Two together
- **Asking:** a player the asker sees, that may do one, within 5 m (`emote_reach`). Requests count towards 5 in 10 s (`emote_ask_burst`, `emote_ask_window`); past it, notice 5. At most 5 wait for one player (`max_emote_asks`), each for 30 s (`emote_ask_time`). Asking again for the same while it waits is no other request.
- **Agreeing** checks all of that again. When one of them can't any more, both hear it.
- **Where:** the one that asked walks to a metre from the other, on its own side of it, at its own speed; standing nearer, it backs off, and at the very same place it goes back from where it faces. When a wall is on the way there or between the two, neither moves and both hear notice 11.
- **Who is told:** both, and the players that see both. Who sees only the one that walks gets its walk (EntityMove): nobody hears of a player it doesn't see.
- What either does during the walk is its own again: the server keeps nothing of an emote.

## Requests refused
- SetRefusals holds until the player leaves the game, and isn't stored: its client keeps it and says it again ([`../client.md`](../client.md), "The player's settings").
- What is refused is checked last, before a request would go out: asking back a player who asked us first is an answer, and always goes through. A request that waits already waits on.
