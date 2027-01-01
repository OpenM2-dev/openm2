# Duels

Two players fighting each other, because both want to: asking, agreeing, revenge and the end. The server's rules: [`server/duels.md`](../../server/duels.md). The buttons and what shows: [`ui.md`](../../ui.md), "Duels".

- **AskToDuel** (`vid`): a player we see. It asks for a duel, agrees to the one they asked us for, or takes revenge for the one they won, whichever there is to do. A refusal is a line in the chat.
- **Duel** (`vid`, `name`, `stage`, `why`) goes to both each time theirs changes, each about the other, in sight or not:

| Stage | Meaning | AskToDuel does |
|---|---|---|
| 0 | there is none any more | asks for one |
| 1 | we asked for it | nothing |
| 2 | they asked us | agrees: 3 |
| 3 | we fight: each may hit the other | nothing |
| 4 | they won | takes revenge: 3 |
| 5 | we won | nothing: the revenge is theirs |

| Why (with stage 0) | Meaning |
|---|---|
| 1 | neither did anything about it for ten minutes |
| 2 | they left the game |
| 3 | we are in one party now |

While two fight, Hit and the skills take the other's vid as they take a monster's, and **Damage** about either goes to both ([`combat.md`](combat.md)).

## What the client keeps
- `m2_core::World::duels`, by the other's vid: its name and the stage (`DuelStage`), until stage 0, or until the phase goes to the character list or loading. A player's vid stays the same while it is in the game, so a duel outlasts its walking out of sight.
- `World::can_fight`: whether our character can fight an entity: a living monster or stone, or a living player in stage 3 that keeps no shop.
- A duel they ask for is a line of their whisper conversation too (`WhisperKind::Challenge`), so its envelope shows.
- Events: `Duel` (`vid`, `name`, `stage`), `DuelOver` (`vid`, `name`, `why`). Commands: `AskToDuel`, which is ignored in stages 1, 3 and 5.
