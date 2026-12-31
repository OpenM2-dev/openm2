# Parties

Players together: inviting, asking to join, the members as they come and go, roles, and leaving. The server's rules, who is near whom and how a kill is shared: [`server/parties.md`](../../server/parties.md). The windows: [`ui.md`](../../ui.md), "The party".

## A party
- It has two to eight members, one of them its leader, all of one empire. It lives while the server runs and a member is in the game; nothing of it is stored.
- A **member** (`PartyMember`) has a number in the party (`member`), given as it joins and to nobody else while it is in: a character that comes back into the game keeps it. The members' order is their numbers'.

| Field | Meaning |
|---|---|
| `name` | its character's name |
| `vid` | the character, for who sees it; 0 out of the game |
| `level`, `health` | its level; its health in percent, 0 for the dead |
| `role` | what it is in the party (below) |
| `bonus` | what the role gives it now, in the role's own unit; 0 without one, and away from the leader |
| `experience` | the percent of experience more its party's kills give now; 0 away from the leader |

| Role | Name | `bonus` |
|---|---|---|
| 0 | none | |
| 1 | leader | |
| 2 | attacker | attack |
| 3 | tank | most health |
| 4 | buffer | seconds its skills last longer |
| 5 | skill master | most mana |
| 6 | berserker | attack speed, percent |
| 7 | defender | defence |

## Asking and answering
- **InviteToParty** (`vid`): a player we see, into the party we lead, or into one made with us when we are in none. **AskToJoinParty** (`vid`): to be let into the party of a player we see, whoever in it: its leader is asked.
- The server answers both with **PartyNotice** (`name`, `notice`), and the one asked gets **PartyAsked** (`name`, `join`: true when it asks to join ours, false when it invites us).
- **AnswerParty** (`name`, `accept`): the answer, by the asker's name. Declining tells the asker (notice 11). Accepting is checked again from the start.
- Asking back a player who asked us accepts what it asked. A request waits half a minute (`Config::party_ask_time`) and ends when either leaves the game or joins a party.
- The client keeps the requests waiting for our answer, oldest first, eight at most (`World::party_asks`); answering one, notice 13 about it, or its coming true takes it away.

| Notice | Meaning |
|---|---|
| 1 | our invitation went out |
| 2 | our request to join went out, to the leader named |
| 3 | nobody we see is that player (`name` is empty) |
| 4 | they are in a party already |
| 5 | they are in none |
| 6 | only the leader invites |
| 7 | the party is full |
| 8 | the levels of guest and leader are too far apart |
| 9 | they are of another empire |
| 10 | too many requests: ours in a short time (`name` is empty), or waiting for them |
| 11 | they declined |
| 12 | our request ended unanswered: it expired, they left or joined another, or it came too late to be accepted |
| 13 | their request to us ended, or there was none to answer |
| 14 | the party's leader, named, is out of the game |
| 15 | the member named can't have that role: it is not open, or another has it |
| 16 | they take no invitations, or no requests to join ([`emotes.md`](emotes.md), "Refusing requests") |

## In a party
- **Party** (`you`, `share`, `members`): the whole party, as we join it and as we enter the game in one. `you` is our own number, `share` how experience is shared: 0 by level, 1 evenly.
- **PartyMemberChanged** (`member`): a member that joined, or anything but the health of one we know. **PartyMemberHealth** (`member`, `health`): its health alone.
- **PartyMemberLeft** (`member`): it left, or was sent away. **PartyEnded** (`reason`): we are in no party any more: 0 it ended, 1 we left it, 2 the leader sent us away.
- **PartyShare** (`share`) when the leader changed it. **PartyRoles** (`roles`), to the leader alone: the roles it may give now, one entry a place (two for a role two members may have). It comes as that changes, and as the leader enters the game.
- A player in a party shows as one to everyone: flag 4 of `state` ([`entities.md`](entities.md), "State and parts"), so a client knows whether to offer an invitation or a request to join.
- Its chat is kind 3 ([`chat.md`](chat.md), "Sending").

## Leaving, and the leader's orders
- **LeaveParty**: we leave. The party ends with its leader, and when one member would be left alone.
- **RemoveFromParty** (`member`): the leader sends a member away, in the game or not.
- **SetPartyRole** (`member`, `role`): the leader gives a role, or 0 to take it back. **SetPartyShare** (`share`).
- From anyone else, about nobody in the party, about the leader itself, or with an unknown role or share, these are ignored.

## What the client keeps
- `m2_core::World::party`: our number, how experience is shared, the members by number, and the roles we may give; `None` in no party. The phase going to the character list or loading forgets it and the requests.
- Events: `PartyJoined` (with its members' names), `PartyMember` (joined, left, in the game, out of it, another role), `PartyEnded`, `PartyShare`, `PartyAsked`, `PartyNotice`. PartyMemberChanged of a number it does not know is a member that joined. PartyMemberHealth and PartyMemberLeft of one, and any of these without a party, are ignored (an `Ignored` event).
- The commands (`InviteToParty`, `AskToJoinParty`, `AnswerParty`, `LeaveParty`, `RemoveFromParty`, `SetPartyRole`, `SetPartyShare`) send nothing where the message could only be ignored: outside the game, about ourselves, without a party, or as another than its leader.

## Out of turn
Each of these messages outside the game closes the connection.
