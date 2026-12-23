# Build mode (openm2 protocol)

openm2's own. A world's game masters, on a server that lets them build it (a player's own save: [`../../server/session.md`](../../server/session.md), "Build mode"), place groups of monsters, groups of packs and NPCs while the world runs, then move, turn and change them, or take them out. The server's rules are in `session.md`, "Build mode"; the layouts in [`messages.md`](messages.md).

## Messages
| Dir | Id | Message | What |
|---|---|---|---|
| c2s | 45 | Place `{placement}` | place something new (`id` 0), or change something placed: its point, way, count, area or respawn |
| c2s | 46 | Unplace `{id}` | take something placed out of the world |
| s2c | 59 | CanBuild `{most}` | our character may build this world, at most `most` placements; sent as it enters |
| s2c | 60 | Placed `{placement}` | a placement as it is now, new or changed |
| s2c | 61 | Unplaced `{id}` | a placement is out of the world |
| s2c | 62 | Placeables `{kind, entries}` | what we may place, of one kind: as many of these as the content needs |

`placement` is a `Placement {id, kind, number, x, y, rotation, count, radius, respawn}`:
- `id`: its number in the world, from 1; 0 in Place for a new one.
- `kind`: 0 a group of one monster or stone, 1 a group of packs, 2 an NPC. `number` is the monster's, stone's or NPC's number, or the pack's, as the server's content numbers them (the asset folder's tables name them).
- `x`, `y`: its centre, centimetres east and south, as positions are.
- `rotation`: the way they face in degrees (0 south, 90 east); none: each a random way. An NPC always has one.
- `count`: how many monsters or packs (1 for an NPC); `radius`: the area they stand and stroll in, in centimetres (0 for an NPC); `respawn`: seconds from the removal of a group's last monster to its return (0 for an NPC).

`Placeables`' `kind` is the palette's list: 0 monsters, 1 packs, 2 NPCs, 3 stones (a stone is placed as `kind` 0). Each of its `entries` (at most 400 a message) is a `Placeable {number, look, count}`: what Place names, the monster the client shows for it (its own number, a pack's leader), and how many monsters it puts in the world (a pack's, at most 255). The asset folder's tables give their names; the server's content alone knows which monsters are NPCs or stones, and which packs there are.

## The flow
- **Entering:** a character that may build gets CanBuild after its own EntitySpawn and items, then Placeables (monsters, packs, NPCs, stones, each kind by number; a kind without any is left out), then one Placed for each placement of the world, by number. A character that may not gets neither: the client offers no Build mode.
- **Placing and changing:** Place. The server answers with Placed to every player in the game who may build, and what it put in the world comes as EntitySpawn (with EntityInfo for an NPC) to the players near, as any monster or NPC does. A change takes the old monsters out (EntityRemove) and puts the new ones in, even when only their way changed. A Place the server refuses gets an info line (Chat kind 1) that says why, and changes nothing.
- **Taking out:** Unplace. Its monsters leave with EntityRemove, dead or alive, and never come back; the builders get Unplaced.
- **Out of turn:** Place or Unplace before entering, or from a character that may not build, or with a kind that is none, closes the connection.

## Client rules
- The client sends Place and Unplace only after CanBuild, and forgets the placements and what it may place with the world (a new map, the character list). It keeps at most 20,000 placeables.
- Something placed is shown by its placement, not by its monsters: they stroll, die and come back, and a group of packs is several groups.
