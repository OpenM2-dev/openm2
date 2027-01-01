# Combat

Choosing a target, attacking it, the damage both ways, dying and coming back.

## Choosing a target
- When the player picks an entity, the client sends **SetTarget** with its `vid`, in the game only.
- The server answers at once with **TargetHealth**: `percent`, the entity's health over its maximum, 0 to 100, rounded down. A player's own health counts too; what cannot be fought shows 100.
- SetTarget 0 looks at nothing. A vid the player does not see, or an item on the ground, is ignored, and the old target stays.
- After each hit an entity takes, every player looking at it gets TargetHealth again.
- A player stops looking at what goes out of its view.

## Attacking
The client leads its own attacks, as it leads its walks: it plays the motion and says when it hits.
1. **Motion:** CharacterMove `kind` 3 (combo) with the step in `argument`, from 1, or `kind` 2 (a single attack) with 0, where the character stands, facing the target. A walk in progress is first stopped with `kind` 0 at the point reached, as the server would otherwise walk the character on to the walk's end.
2. **Hit:** when the motion's hit lands, **Hit** with the `vid` hit and `skill` 0. A motion can hit more than once, and more than one entity.

What the server does with them:
- CharacterMove `kind` 2 and 3: passed on to the players around ([`movement.md`](movement.md)).
- Hit: it checks the hit (the player in the game, alive and not lying on the ground, a living monster or stone it sees, or a player it duels with ([`duels.md`](duels.md)), within 5 m, not too soon after its last hit on it) and ignores one that breaks a rule, without an answer ([`server/world.md`](../../server/world.md), "Hits").
- A hit that counts: **Damage** to the attacker and TargetHealth to everyone looking at the target. The target fights back or dies.

**openm2:** `openm2 play` swings with `kind` 3 and the step (1 to 4) with a weapon, `kind` 2 bare-handed, and sends Hit when the motion's hit data touches a monster ([`render.md`](../../render.md), "Our fighting"); `openm2 bot` hits 200 ms after each step, without motion data.

### Players that shoot
With a bow in hand the attack is a shot, on foot and riding:
1. **Motion:** CharacterMove `kind` 2 with 0, facing the target, up to 24 m from it.
2. **Shot:** when the arrow leaves the bow in that motion, Hit with the `vid` it flies at and `skill` 0. There is no other message for it, nor one for when it arrives: its damage comes at once.

The server checks it ([`server/world.md`](../../server/world.md), "Shots"), uses up an arrow (ItemSet for the worn arrows, and for the bag's place when the next stack goes on), and answers as to any hit. The players that see the shooter get **Projectile** with the shooter, the target and where it is, for each shot that leaves: they fly what the shooter's motion shoots there. The shooter gets none: its client flew it already.

Skills that shoot do the same with their own number ([`skills.md`](skills.md), "Using a skill").

### Swings step forward
A swing on foot carries its character forward, as far as its motion's `Accumulation` goes ([`formats/script.md`](../../formats/script.md), "Motion data"), so a chain keeps up with what its swings push.
- **The client** leads this step as it leads its walks. It sends nothing for it: the next swing's CharacterMove says where the last one took the character. A chain's last swing, or a walk begun in the middle of one, sends CharacterMove `kind` 0 at the point reached.
- **The server** takes the point as any move's ([`server/world.md`](../../server/world.md), "Moves"): at most 2 m from where it has the character, with no wall between.
- **The players around** see the step from the swing's motion; the next EntityMove puts the character where it really went.

## Hits that push and throw down
A hit may push what it hits away and throw it down. The server decides both and tells the players that see it, the one hit too:

**EntityPushed** {`vid`, `x`, `y`, `slide`, `fall`, `lies`} (s2c 67):
- **The push:** the entity slides from where it is to (`x`, `y`) in `slide` milliseconds. It is fast at first and slows down evenly until it stops: after a part *t* of the time it has gone 2*t* − *t*² of the way. It doesn't turn, and doesn't walk. `slide` 0: it isn't moved, and stands or lies at the point.
- **The fall:** `fall` 1, hit from the front, it falls on its back; 2, hit from behind, on its face; 0, it stays up. It may get up `lies` milliseconds from now.
- A monster's next EntityMove comes once it may get up. An attack whose point is where the push ends doesn't stop the slide; any other move does.
- For a blow that kills, EntityPushed comes before Damage and EntityDied: the dead lies as it fell, where the push ends.
- A player that comes to see an entity while it slides or lies gets the rest of it, after its EntitySpawn.
- **Our own character** thrown down stops where the message says, and the client sends CharacterMove `kind` 0 there: a walk that was still on its way to the server, which would get it up, ends too. The server minds no such stop from one that lies. A walk gets it up in its client at once; if the server refuses it, EntityPushed follows MoveRefused with what is left of the fall, for those that see it too. Until it may get up it doesn't attack, hit or use skills, on either side. Walking gets it up at once.

What pushes, how far, and who falls: [`server/world.md`](../../server/world.md), "Hits that push and throw down".

## Damage
- **Damage** carries the entity hit (`vid`), `flags` and `amount`, the health taken. It goes to the attacker and, when a player is hit, to that player; in a duel to both.
- `flags` may be combined: 1 normal, 2 poison, 4 dodged, 8 blocked, 16 piercing, 32 critical, 64 a heal (`amount` the health given), 128 burning. openm2's server sends 1, 2 (a poisoned monster's loss), 4 (a shot dodged, with 0), 8 (a melee bite blocked, with 0), 16 (a hit or a bite that pierces), 32 (a critical one, doubled), 64 (a skill's heal, to the healer and the healed) and 128 (a burning monster's loss).
- How much a hit takes is the server's rule ([`server/world.md`](../../server/world.md), "Damage").

## Monsters fight back
A monster that is hit fights the player who hit it: it chases it to its reach and bites ([`server/world.md`](../../server/world.md), "Monsters fighting back"). Aggressive monsters also turn on a player who comes near. A bite sends, in this order:
1. Damage and PointsChanged to the player bitten, and TargetHealth to the players looking at it;
2. EntityMove `kind` 2 to the players that see the monster: where it stands (or where a push takes it), facing its victim, `duration` 0. Its `argument` says which of its attacks it makes, from 1 in the order of its attack motions; 0 for any. The client plays that motion there.

A heavy attack throws the player down once it lands, with an EntityPushed of its own.

A monster that stops without biting sends EntityMove `kind` 0 where it stands.

### Monsters that shoot
A monster that shoots (battle type 1 or 2, [`server/world.md`](../../server/world.md), "Monsters fighting back") bites the same way, then sends:

3. **Projectile** {`shooter` its vid, `target` the player's vid, `x`, `y` where the player is} to the players that see the monster.

The client turns it into a `Shot` event; `openm2 play` flies the flying effect of the attack motion's fly events from the shooter at the target ([`render.md`](../../render.md), "Flying effects"). A Projectile from an entity the client doesn't see is ignored.

### Flights
**Flight** {`kind`, `from`, `to`} (s2c 54): something flies from one entity to another, to the players that see `from`. Kind 0 is the experience a kill gave: from the monster killed to a player who gained some of it, right after that player's PointsChanged; one for each player who shares the kill, who did the most damage first. It flies however much experience that was: none (a monster far below the player gives 1 %, rounded down) or at the highest level.

The client turns it into a `Flight` event (`FlightKind::Experience`) when it sees both entities; a kind it doesn't know, or an entity it doesn't see, is ignored. `openm2 play` flies the asset folder's `[flies]` `experience` from the monster's feet at the player ([`render.md`](../../render.md), "Flying effects").

## Dying
- **A monster:** its killing blow sends Damage, TargetHealth 0, then EntityDied to the players that see it, then for each player who shares its experience ([`server/world.md`](../../server/world.md), "Experience and levels") its PointsChanged, and Flight to the players that see the monster. It lies there 5 s, then the players that see it get EntityRemove. What it leaves on the ground comes after ([`ground-items.md`](ground-items.md)).
- **Our character:** EntityDied with our own `vid`, to us and to the players that see us. The client ends its walk there, and while we are dead it ignores our walks, attacks, hits, skills, picking up, dropping and shopping. `openm2 play` shows the restart window ([`ui.md`](../../ui.md), "The in-game interface"). The server ignores the moves and hits of the dead.
- **Restart** comes back to life: with `town` false where we fell, with `town` true at our empire's start. The server takes it only while we are dead (a living player's restart is ignored); outside the game it closes the connection. It then:
  1. brings the character back with 50 health and mana, at most its maxima;
  2. sends us our own EntityRemove, EntitySpawn (`state` 0) and EntityInfo;
  3. sends what comes into and goes out of our view: the players that still see us get our EntityRemove, EntitySpawn and EntityInfo, those near our new place our EntitySpawn and EntityInfo;
  4. sends PointsChanged. Where we fell it may cost experience, never at our empire's start: from level 10 and below the highest level an info line before it says which ([`server/world.md`](../../server/world.md), "Dying").
- The client keeps our character through the EntityRemove (it never removes its own). The spawn with `state` 0 says it lives, and `openm2 play` closes the restart window.
- A character that leaves the game dead enters dead, with the restart window ([`server/world.md`](../../server/world.md), "Dying").

## What the client keeps
- `World::target`: the entity chosen with `Command::Target`, until it leaves.
- `Entity::health`: the last percent TargetHealth gave for an entity.
- `Entity::argument`: an entity's last move's `argument`, the step of another player's combo, which `openm2 play` plays.
- `Entity::dead`: set by EntityDied, cleared by a spawn without `state` 1.
- `Entity::fall`: how it was thrown down and until when it lies (`Entity::lying`), until it moves.
- `Track::pace`: whether it walks, is pushed or steps forward with its swing.
- Events: `Damaged` (vid, amount, flags), `Pushed` (vid, thrown), `Died` (vid), `Shot` (shooter, target, where), `Flight` (kind, from, to).
- `Command::Target { vid }`, `Attack { angle, combo }`, `Hit { vid, skill }` and `Restart { town }` work in the game only (an `Ignored` event otherwise); `Attack` and `Hit` not while we are dead or lie on the ground. `Lunge { to, millis }`, right after `Attack`, is the swing's step forward.

## Not covered yet
- Fights between players that did not agree to them. Skills (Hit with a skill number, CharacterMove with bit 7) are in [`skills.md`](skills.md).
