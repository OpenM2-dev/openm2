# Guilds: the server's rules

How `openm2-server` keeps guilds (`m2-server-core`, `server/guilds.rs`): founding one, its ranks and what they may do, its board, its mark and its chat. The messages and their numbers: [`../protocol/openm2/guilds.md`](../protocol/openm2/guilds.md). The windows: [`../ui.md`](../ui.md), "The guild". The numbers below are `Config`'s defaults, but for those an operator sets in `guild.toml` ([`content.md`](content.md), "Guilds").

Founding one at an NPC for gold, from a level on, a name of up to 12 letters, 15 ranks with three rights, a board of 12 messages, the mark beside the name and who may do what are the rules players of these client files know. That a guild is left, disbanded and handed on in its window, and that an invitation ends after half a minute, are openm2's own.

Not built: a guild's own level and skills, its gold, its land, and wars.

## Founding
- **Registrars** are NPCs, named in `guild.toml`. Talking to one offers a guild to a player in none (GuildOffer: what it takes), and tells one in a guild so. Without that file nobody founds any; the guilds stored stay.
- **FoundGuild** is taken near a registrar (`Config::shop_reach`), from a living player. Checked, in this order: it is in no guild; its level (`level`, 40); the name; that no other guild has it, whatever its case; its gold (`gold`, 200,000). Not while it trades (`Finish or close your trade first.`).
- **The name** is 2 to 12 ASCII letters and digits, as a character's.
- The gold goes and the founder leads the guild. Both are stored together ("Storage"): no crash leaves a guild unpaid, or paid for and not there. Until then, usually a moment, the founder's trades and its purchases at players' shops come to nothing (`Not now: try again in a moment.`).
- An offer takes the place of an NPC's shop or the storeroom open. One in a guild is only told so, and what is open stays.

## Members
- At most `members` (32) of them, all of the leader's empire; a character is in one guild at most. Two characters of one account may be in different ones.
- **Inviting** takes the right, and a player the inviter sees, of its empire, in no guild, who doesn't refuse invitations ([`emotes.md`](emotes.md), "Refusing requests"), while there is room. It counts towards 5 in 10 s (`guild_ask_burst`, `guild_ask_window`), and at most 5 wait for one player (`max_guild_asks`).
- An invitation waits 30 s (`guild_ask_time`). It ends sooner when either leaves the game, the inviter leaves the guild, or the guest joins one. Accepting is checked again from the start, the inviter's right too.
- A new member has the lowest rank, 15.
- **Leaving:** any member but the leader, who first hands the guild on or disbands it. **Removing** takes the right, in the game or not; nobody removes the leader, nor itself.
- **Disbanding** is the leader's: the guild ends for all of them, and its name is free again.
- **An account that is deleted** ([`storage.md`](storage.md)) takes its characters out of their guilds. As the server starts again, a guild without its leader is led by the member of the highest rank, the oldest character among equals, and one with nobody left ends.

## Ranks
- Rank 1 is the leader's, one member's alone, with every right. 2 to 15 are `Member` with none, until the leader names them (1 to 12 letters and digits, with single spaces between words) and gives them rights:

| Right | What it allows |
|---|---|
| invite | inviting players |
| remove | removing members, whatever their rank, but the leader |
| announce | announcements on the board, and the guild's mark |

- Only the leader gives ranks. Giving rank 1 hands the guild on: who led it has the lowest rank then.

## The board, the chat and the mark
- **The board** holds the last 12 messages of 1 to 50 characters, without line breaks. Any member writes; an announcement takes the right. Who wrote one takes it off again, and the leader any.
- **The chat** (kind 4) goes to every member in the game, wherever it is. It counts towards the same rate as any chat.
- **The mark** is 16 × 12 pixels with opacity. Everyone who knows the guild gets a new one at once.

Everything a member asks of its guild, chat apart, counts towards 30 in 10 s (`guild_order_burst`, `guild_order_window`).

## Who is told
- **Members in the game** get every change: who joins, leaves, comes into the game, goes out of it, gains a level or gets a rank; each rank; the board.
- **Everyone who sees a member** gets the guild's name and mark once, before the first EntityInfo or EntityUpdate that names it, and the mark again when it changes.

## Storage
- The server holds every guild from its start on, its members in the game or not, and writes each change out after the step that made it ([`storage.md`](storage.md), "Guilds").
- **One write at a time**, with everything that changed since the last: storage has all guilds as they were at one moment, and never a character in two. A write that fails is tried again after `Config::save_again`, with what changed meanwhile, and once more as the server stops.
- **Who founded one** is stored in the same write as its guild, with the gold gone, and in no other until that one is stored ([`storage.md`](storage.md), "Saved together").

`tests/guilds.rs` plays random sessions of several players, with writes that are late or fail and servers that start again: after each step all members are told the same, each guild has one leader, nobody is in two, and storage holds each guild it ever had paid for and nothing paid for that it never had; in the end it holds what the server does.
