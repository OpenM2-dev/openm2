# Build mode (openm2 protocol)

openm2's own. A world's game masters, on a server that lets them build it (a player's own save: [`../../server/session.md`](../../server/session.md), "Build mode"), place groups of monsters, groups of packs and NPCs while the world runs, then move, turn and change them, or take them out. They also lay items on the ground, and say what an NPC's shop sells, what a monster leaves and what new characters start with (the world's **economy**). The server's rules are in `session.md`, "Build mode"; the layouts in [`messages.md`](messages.md).

## Messages
| Dir | Id | Message | What |
|---|---|---|---|
| c2s | 45 | Place `{placement}` | place something new (`id` 0), or change something placed: its point, way, count, area or respawn |
| c2s | 46 | Unplace `{id}` | take something placed out of the world |
| c2s | 47 | LayItem `{vnum, count, x, y}` | lay an item on the ground, for anyone to take |
| c2s | 48 | AskEconomy `{kind, number}` | ask what an NPC's shop sells (`kind` 0, `number` the NPC's), what a monster or stone leaves (1, its number) or what new characters start with (2, 0) |
| c2s | 49 | SetShop `{npc, offers}` | what every NPC of a number sells from now on, all of it; none: what the server's content says |
| c2s | 50 | SetLoot `{monster, loot}` | what every monster of a number leaves from now on; none: what the content says |
| c2s | 51 | SetStart `{start}` | what characters made from now on start with; none: what the content says |
| s2c | 59 | CanBuild `{most}` | our character may build this world, at most `most` placements; sent as it enters |
| s2c | 60 | Placed `{placement}` | a placement as it is now, new or changed |
| s2c | 61 | Unplaced `{id}` | a placement is out of the world |
| s2c | 62 | Placeables `{kind, entries}` | what we may place, of one kind: as many of these as the content needs |
| s2c | 63 | ShopStock `{npc, own, goods}` | what an NPC's shop sells now, in its places |
| s2c | 64 | MonsterLoot `{monster, own, loot}` | what a monster leaves now |
| s2c | 65 | CharacterStart `{own, start}` | what new characters start with now |
| s2c | 66 | Wearables `{entries}` | what the items that are worn need of their wearer: as many of these as the content needs |

`placement` is a `Placement {id, kind, number, x, y, rotation, count, radius, respawn}`:
- `id`: its number in the world, from 1; 0 in Place for a new one.
- `kind`: 0 a group of one monster or stone, 1 a group of packs, 2 an NPC. `number` is the monster's, stone's or NPC's number, or the pack's, as the server's content numbers them (the asset folder's tables name them).
- `x`, `y`: its centre, centimetres east and south, as positions are.
- `rotation`: the way they face in degrees (0 south, 90 east); none: each a random way. An NPC always has one.
- `count`: how many monsters or packs (1 for an NPC); `radius`: the area they stand and stroll in, in centimetres (0 for an NPC); `respawn`: seconds from the removal of a group's last monster to its return (0 for an NPC).

`Placeables`' `kind` is the palette's list: 0 monsters, 1 packs, 2 NPCs, 3 stones (a stone is placed as `kind` 0). Each of its `entries` (at most 400 a message) is a `Placeable {number, look, count}`: what Place names, the monster the client shows for it (its own number, a pack's leader), and how many monsters it puts in the world (a pack's, at most 255). The asset folder's tables give their names; the server's content alone knows which monsters are NPCs or stones, and which packs there are.

`Wearables`' `entries` (at most 400 a message) are a `Wearable {vnum, races, level}` for each item of the server's content that is worn somewhere: who may wear it (bit `n` of `races` for class and gender `n`) and from which level (0 for any; 255 stands for more too). The server refuses by the same, so a client can say before an item is given what the server would after. An item that is not there is not worn.

In the economy's messages:
- An offer is a `ShopOffer {vnum, count, price}` (at most 40, a shop's places): `price` is gold for the whole stack; none asks for the item's own (its buy price, else what it sells back for, times the count).
- A `Loot {gold_least, gold_most, gold_chance, drops}`: `gold_most` 0 is no gold; a `LootDrop {vnum, count, chance}` (at most 100) is one item by its own chance. Chances are parts per million, 1 to 1,000,000.
- A `Start {level, gold, items}`: a `StartItem {vnum, count, races, worn}` (at most 90) goes to the classes and genders whose bit `races` has (bit `n` for number `n`), worn if `worn`. `races` 0 leaves both to the server: those that may use the item, wearing it if it is worn somewhere.
- `own` is true while it is what a builder said, false while it is the content's.

## The flow
- **Entering:** a character that may build gets CanBuild after its own EntitySpawn and items, then Placeables (monsters, packs, NPCs, stones, each kind by number; a kind without any is left out), then Wearables (by number; none without an item that is worn), then one Placed for each placement of the world, by number. A character that may not gets neither: the client offers no Build mode.
- **Placing and changing:** Place. The server answers with Placed to every player in the game who may build, and what it put in the world comes as EntitySpawn (with EntityInfo for an NPC) to the players near, as any monster or NPC does. A change takes the old monsters out (EntityRemove) and puts the new ones in, even when only their way changed. A Place the server refuses gets an info line (Chat kind 1) that says why, and changes nothing.
- **Taking out:** Unplace. Its monsters leave with EntityRemove, dead or alive, and never come back; the builders get Unplaced.
- **Laying an item:** LayItem. The item comes as one dropped there does (ItemOnGround), and leaves the same ways. One the server refuses gets an info line.
- **The economy:** the client asks for what it shows (AskEconomy), and sends each change whole (SetShop, SetLoot, SetStart). Each of these four messages is answered once, with ShopStock, MonsterLoot or CharacterStart as it is now: when the server refused a change, after an info line that says why. A change goes to every other player in the game who may build too. Players who have such an NPC's shop open get ShopOpened again, with its goods as they are now.
- **Out of turn:** any of the client's messages here before entering, or from a character that may not build, or with a kind that is none, closes the connection.

## Client rules
- The client sends these messages only after CanBuild, and forgets the placements and what it may place with the world (a new map, the character list). It keeps at most 20,000 placeables and 131,072 wearables.
- Something placed is shown by its placement, not by its monsters: they stroll, die and come back, and a group of packs is several groups.
