# Guilds

Players that belong together for as long as they want: founding a guild, inviting, its ranks, its board, its mark, and leaving. The server's rules and their numbers: [`server/guilds.md`](../../server/guilds.md). The windows: [`ui.md`](../../ui.md), "The guild".

## A guild
- It has a number (`guild`), by which EntityInfo and EntityUpdate say whose a player is ([`entities.md`](entities.md)), a name, a mark or none, 15 ranks, its members and a board. It is stored: it stays when everyone leaves the game and when the server starts again.
- A **member** (`GuildMember`) has a number in the guild (`member`) while the server runs. Numbers run on, so one that left passes its own on only after all 65,535 were given; the client has heard of its leaving long before. The list comes in the numbers' order.

| Field | Meaning |
|---|---|
| `name`, `class`, `level` | its character's |
| `rank` | 1 the leader's, to 15 the lowest |
| `online` | whether it is in the game |

- A **rank** (`GuildRank`) has a `name` and `rights`, a bit each: 1 invite players, 2 remove members, 4 post announcements and choose the mark. The leader's has them all.
- A **mark** is 768 bytes: 16 × 12 pixels, row by row from the top, each red, green, blue and alpha. An empty one is none, and so is one of another length.

## Seeing others'
**GuildShown** (`guild`, `name`, `mark`) comes before the first EntityInfo or EntityUpdate that names that guild, once while we are in the game, and again when its mark changes. So a name over a head is there as soon as the player is.

## Founding
- **GuildOffer** (`vid`, `level`, `gold`): the NPC we talked to lets us found a guild, from that level on and for that gold. The server has forgotten any shop open, so the client closes it.
- **FoundGuild** (`vid`, `name`): founds it there, with a name of 2 to 12 letters and digits. Guild comes, or GuildNotice says why not.

## Inviting
- **InviteToGuild** (`vid`): a player we see. The player gets **GuildAsked** (`name`, `guild`: who asks, and into which).
- **AnswerGuild** (`name`, `accept`): the answer, by the asker's name.
- The client keeps the invitations that wait for our answer, oldest first, eight at most (`World::guild_asks`); answering one, notice 10 about it, or coming into a guild takes it away.

**GuildNotice** (`name`, `notice`) says what became of what we asked; `name` is the player it is about, or empty:

| Notice | Meaning |
|---|---|
| 1 | our invitation went out |
| 2 | nobody we see is that player |
| 3 | they are in a guild; without a name, we are |
| 4 | our rank may not do that |
| 5 | the guild is full |
| 6 | they are of another empire |
| 7 | too many: ours in a short time (`name` is empty), or waiting for them |
| 8 | they declined |
| 9 | our invitation ended unanswered: it expired, they left the game or joined another, or it came too late to be accepted |
| 10 | their invitation to us ended, or there was none to answer |
| 11 | they take no invitations ([`emotes.md`](emotes.md), "Refusing requests") |
| 12 | no guild or rank may have that name |
| 13 | another guild has it |
| 14 | our level is too low |
| 15 | we have not enough gold |
| 16 | not now: in a moment (what we traded is still being stored) |
| 17 | a leader can't leave its guild |

## In a guild
- **Guild** (`guild`, `you`, `most`, `ranks`, `members`): the whole guild, as we join it and as we enter the game in one. `you` is our own number, `most` how many members it may have. Its name came in GuildShown before. **GuildBoard** follows.
- **GuildMemberChanged** (`member`): a member that joined, or anything of one that changed. **GuildMemberLeft** (`member`, `removed`): one is in it no more.
- **GuildRankChanged** (`rank`, `now`): a rank has another name or other rights.
- **GuildBoard** (`posts`): all messages on the board, the newest first: the number, who wrote it, the text, and whether it is an announcement.
- **GuildEnded** (`reason`): we are in no guild any more: 0 its leader disbanded it, 1 we left it, 2 we were removed.
- Its chat is kind 4 ([`chat.md`](chat.md), "Sending").

## Orders
| Message | Who may | What |
|---|---|---|
| LeaveGuild | all but the leader | we leave it |
| DisbandGuild | the leader | it ends for all |
| RemoveFromGuild (`member`) | the right to remove | a member goes, in the game or not |
| SetMemberRank (`member`, `rank`) | the leader | a member has another rank; 1 hands the guild on, and we have rank 15 |
| SetGuildRank (`rank`, `name`, `rights`) | the leader | what a rank is called, 1 to 12 letters, digits and single spaces, and may do |
| PostToGuild (`text`, `announcement`) | all; an announcement with the right to | a message of 1 to 50 characters on the board |
| RemoveGuildPost (`post`) | who wrote it, and the leader | it goes off the board |
| SetGuildMark (`mark`) | the right to announce | the guild has that mark, or none |

Who may not gets notice 4. In no guild, about nobody in it, or with values out of range, these are ignored.

## What the client keeps
- `m2_core::World::guild`: our guild with our number, its ranks, its members by number and its board; `None` in none. `World::guilds`: the name and the mark of each guild we were shown, by number. The phase going to the character list or loading forgets them and the invitations.
- Events: `GuildOffered`, `GuildJoined` (not as we enter the game in one we were in already), `GuildMember` (joined, left, removed, in the game, out of it, leads it now, another rank), `GuildEnded`, `GuildAsked`, `GuildNotice`. A new rank's name or rights, the board and a mark are in the world without an event.
- The commands (`FoundGuild`, `InviteToGuild`, `AnswerGuild`, `LeaveGuild`, `DisbandGuild`, `RemoveFromGuild`, `SetMemberRank`, `SetGuildRank`, `PostToGuild`, `RemoveGuildPost`, `SetGuildMark`) send nothing where the message could only be ignored: outside the game, in no guild, about ourselves or someone we don't see, or with a text or a mark of a wrong length. A name the message has no room for is refused at once as the server would refuse it, with notice 12. What takes a right goes out all the same, and the server answers.

## Out of turn
Each of these messages outside the game closes the connection.
