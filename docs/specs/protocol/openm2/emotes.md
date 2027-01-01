# Emotes

What a character does to be seen: clapping, dancing, a kiss with another player. And which requests of other players the server refuses for us. The server's rules: [`server/emotes.md`](../../server/emotes.md). The windows: [`ui.md`](../../ui.md), "Emotes".

## Numbers
As the client's scripts number them (`m2_core::Emote`):

| Alone | | | | With another player | |
|---|---|---|---|---|---|
| 1 | clap | 10 | joy | 51 | kiss |
| 2 | congratulate | 11 | cheer 1 | 52 | French kiss |
| 3 | forgive | 12 | cheer 2 | 53 | slap |
| 4 | anger | 13 | dance 1 | | |
| 5 | flirt | 14 | dance 2 | | |
| 6 | sadness | 15 | dance 3 | | |
| 7 | shyness | 16 | dance 4 | | |
| 8 | cheer on | 17 | dance 5 | | |
| 9 | tease | 18 | dance 6 | | |

A quickslot may hold one (kind 3, [`inventory.md`](inventory.md), "Quickslots").

## Doing one
- **Emote** (`emote`, `vid`): one alone with `vid` 0. One for two names a player we see, who is asked first.
- **EntityEmote** (`vid`, `emote`, `other`, `x`, `y`, `walk`): a player does one, to it and to those who see it.
  - **Alone** (`other` 0), it stands at `x`, `y` and starts now.
  - **With another**, `vid` is the one that asked. It walks to `x`, `y` in `walk` milliseconds, in a straight line, and both face each other; then both start. The other stands where it is.
- It plays once. It ends when who does it moves or does something else; one for two ends for both then, also when that one is out of our view afterwards. It goes on for the one we still see when the other only leaves our view. A stop (EntityMove kind 0) where it stands ends nothing.
- Who comes to see a player that does one already isn't told.
- The server has the one asked standing. A client that still draws the end of its last walk lets it get there first, and both begin then.
- As the one that asked, the client sends a stop at `x`, `y` at once: a walk of its own that was still on its way to the server ends there too. The server goes on with the walk it told, as with any stop where a walk ends ([`movement.md`](movement.md)).

## Asking and answering
- The one asked gets **EmoteAsked** (`name`, `emote`), and the asker **EmoteNotice** (`name`, `notice`).
- **AnswerEmote** (`name`, `emote`, `accept`): the answer, by the asker's name and for that emote. Declining tells the asker (notice 6). Accepting is checked again from the start.
- Asking back for the same emote accepts; the client sends an AnswerEmote for it, and both requests may cross on the way. Asking for another takes the first request's place, and an answer to the first does nothing then: the question about the other is on its way. A request waits half a minute (`Config::emote_ask_time`) and ends when either leaves the game.
- The client keeps the requests waiting for our answer, oldest first, eight at most (`World::emote_asks`); answering one, notice 8 or 11 about it, or doing that emote with who asked takes it away.

| Notice | Meaning |
|---|---|
| 1 | our request went out |
| 2 | nobody we see is that player (`name` is empty) |
| 3 | they are too far away |
| 4 | they can't now: they ride, lie on the ground, are stunned or dead, or use a skill |
| 5 | too many requests: ours in a short time (`name` is empty), or waiting for them |
| 6 | they declined |
| 7 | our request ended unanswered: it expired, or they left |
| 8 | their request to us ended, or there was none to answer |
| 9 | they take no such requests |
| 10 | not while we ride |
| 11 | something is in the way between us |

## Refusing requests
**SetRefusals** (`refusals`): what the server refuses for us from now on, a bit each. A new game refuses nothing, so the client sends it as it enters.

| Bit | What | Who asked hears |
|---|---|---|
| 1 | requests to trade | TradeNotice 16 ([`trades.md`](trades.md)) |
| 2 | invitations to a party | PartyNotice 16 ([`parties.md`](parties.md)) |
| 4 | requests to join our party | PartyNotice 16 |
| 8 | friend requests | FriendNotice 10 ([`friends.md`](friends.md)) |
| 16 | whispers | WhisperRefused 3 ([`chat.md`](chat.md)) |
| 32 | requests for an emote together | EmoteNotice 9 |
| 64 | invitations to a guild | GuildNotice 11 ([`guilds.md`](guilds.md)) |

Nothing reaches us of what is refused. Refusing whispers, we send none either (WhisperRefused 4): nobody could answer.

## What the client keeps
- `m2_core::Entity::emote`, what the entity was last told to do, and `World::emoting(vid, now)`, what it does now.
- Events: `Emote`, `EmoteAsked`, `EmoteNotice`. Commands: `Emote` (which stops our walk for one alone), `AnswerEmote` (which stops it when we accept), `SetRefusals`. They send nothing where the message could only be ignored.

## Out of turn
Each of these messages outside the game closes the connection.
