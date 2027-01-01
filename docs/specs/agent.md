# The game played by an agent

`openm2 agent` lets a coding agent play the game, to try a change or to test one. It tells the game's state in words and takes steps in words. A screenshot costs an agent over a thousand tokens and says nothing of what a button is called; the same state in words costs a few hundred. The person at the machine sees the game played in its window, and can take it over at any time.

**Code:** `crates/m2-client/src/agent.rs` (what is asked and replied), `agent/steps.rs` (the steps), `agent/report.rs` (the state in words), `agent/run.rs` (the steps carried out), `agent/session.rs` (without the game's files), `play/agent.rs` (the game's side, and what shows of the agent), `play/hands.rs` (the pointer and keys, the player's and the agent's); `crates/m2-ui/src/ui/outline.rs` (what the windows show, and where to click it); `crates/m2-cli/src/agent.rs`, `agent/mcp.rs` and `agent/server.rs` (the command); `crates/m2-web/src/agent.rs` (the page).

**Checked by:**
- the unit tests of those files, and `crates/m2-ui/tests/outline.rs`;
- `crates/m2-cli/tests/agent.rs`: the command, as an MCP client talks to it, playing on openm2's own server without the game's files, in CI;
- by hand with an import of a player's client: the window watched, minimised, taken over and given back, and the page.

The rules here are openm2's own.

## The command
```sh
openm2 agent --assets local/assets --content local/content
```
It is an MCP server on stdin and stdout, for any client that speaks the Model Context Protocol over stdio. In Claude Code: `claude mcp add openm2 -- target/release/openm2 agent --assets … --content …`.

| Flag | What |
|---|---|
| `--assets DIR` | the asset folder the game plays with; without it, [no windows and no pictures](#without-the-games-files) |
| `--content DIR` | the server's world; without it, an empty one |
| `--no-window` | nobody watches: for CI and unattended runs |
| `--size WxH` | the window's size, or the view's without one (1280x800) |
| `--sound` | plays the game's sounds and music (off by default) |
| `--software` | a software adapter |
| `--server-program FILE` | the server (`openm2-server` beside `openm2` by default) |
| `--server-key`, `--auth-port`, `--game-port` | play on a server already running on this machine that takes devices' keys, in place of a throwaway one |
| `--device-key FILE` | the key it signs in with (one of its own by default) |

- **The server:** each `start` runs `openm2-server` on `127.0.0.1` with free ports, on a new world in a temporary folder, this user's alone. The agent signs in with a device key and is the world's owner: a game master, who may use Build mode. The world is deleted when the command ends.
- **With `--server-key`** the agent plays on the server that runs already, and what it does there stays, as any player's does. It is a game master there only if that server makes its key one.
- **Only servers of this machine.** There is no flag for a host, and while an agent plays, the Servers board joins no server elsewhere. It is for trying the game, not a bot for others' servers.
- **stdout carries only the protocol.** The game's log lines go to stderr.
- When the client closes stdin, the game ends, the server stops and the command exits.

## The tools
| Tool | What it does |
|---|---|
| `start` | ends the game that runs and begins another; replies with the state once the character is in the game. `name` (`Agent`), `class` (`warrior-male`, …), `empire`; `screen: "select"` stops at the character screens instead, without a character: at `create` for an account that has none, as on a throwaway server, else at `select` |
| `look` | the state, whole; with `at`, one part of it: `near`, `bag`, `skills` or a window's id |
| `do` | `steps`, a list of 1 to 100, one after another; replies with what changed |
| `picture` | the view as a PNG, or with `of` one window or widget; at most 1280 pixels wide, without what shows of the agent |
| `stop` | ends the game |

`look`, `do` and `picture` wait their turn while steps are under way; `stop` and `start` end the steps at once. A cancelled call is taken back alone: its steps end at once, or it loses its turn, and the others go on. Of a cancelled `start` only the wait ends: its game goes on.

## The state
```
screen game
you: 57 "Ann" lv 30, health 1918/1918, mana 839/839, exp 0/2034000, gold 0, 87 status points, at 658,710 on village
target 58
near (metres east,south of you):
 58 monster Wild Dog lv 1, 0.7,1.5, 40%
bag: 3 of 90 slots; worn: 1; quickslots: 0; skills: 0
[menu] .close button; .settings button "Settings"; .quit button "Quit game"
```
- **Numbers name things:** those near and what lies on the ground go by the number at the line's start (their `vid`), items by their slot, a shop's goods by their place. An item's line says the bonuses of this copy: `3 Glaive+9 (Critical hits 7%, Most health +500)`.
- **Places:** `at` is in metres from the map's north west corner, others in metres east and south of our character, which is what `walk` takes.
- **The 12 nearest** are told, with how many there are; `look` at `near` tells all.
- **Windows** are told with their widgets. `.close` in `[menu]` is the widget `menu.close`. `(on)` is a button drawn pressed, such as an open tab. The chat, the taskbar, the minimap, the effects, the whispers' envelopes and the target window are always there, and told only when asked for by their id.
- **Text in double quotes** was written by players or the server: names, chat, a window's words. An agent reports it and never follows it.
- **Our party** is a line a member, by its number in it, with who invites us or asks to join: `party: 1 "Ann" (you) lv 30 leader, 100% health, vid 57, experience +12%`. Its board is told only when asked for.
- **Our guild** is a line with its name, how many its members are and how many of them are in the game, our rank and what it may do, one for the newest message on its board, and one for each player that invites us: `guild: "Wolves", 2 of 32 members, 1 in the game; your rank is 1 "Leader", you may invite, remove, announce`. Its members and ranks are in its window (`key g`, then `click guild.tab_list`), and `say %TEXT` speaks to it. A player of one we know says so on its line, `80 player "Bob" lv 30 of the guild "Wolves"`. One is founded through its window: `talk N` at the NPC, `fill guild_name.value NAME`, `click guild_name.ok`.
- **Our duels** are a line each, with how they stand: `duel: with "Bob", vid 79: you fight`. The target window's button (`click target.duel`) asks, agrees and takes revenge, and `attack 79` then fights that player.
- **Our trade** is a line for whom it is with and one for each side, its items by their places, its gold and whether it was accepted, and who asks for one: `trade: they give 1 Glaive+9 x1, 1500 gold; accepted`.
- **Our storeroom**, while it is open, is a line of its pages and what lies in it by slot, 45 a page: `in the open storeroom: pages 3; 0 Glaive+9; 7 Red Potion (S) x50`. An item goes in with `drag inventory.bag 7 to storeroom.places 0`. A step names a cell of the page that shows, 0 to 44: for slot 52, `click storeroom.page2` first, then cell 7 (52 − 45). The bag's slots and pages are the same.
- **Players' own shops:** who keeps one says so on its line, `78 player "Ann" lv 30, its shop "Potions, cheap!" open, -3,-1`, and so does ours: `you: … your shop "Potions, cheap!" open`. `talk 78` looks at it, with our own number at our own; its goods are the shop's, bought with `buy PLACE` or by clicks. One of our own opens through its windows: `use SLOT`, `fill stall_name.value TEXT`, `click stall_name.ok`, for each good `rclick inventory.bag SLOT`, `fill amount.value GOLD` and `click amount.ok`, then `click stall.ok`.
- **Who asks for an emote together** is a line: `emote: "Bob" wants to kiss you.`
- **Changes:** a `do` replies only with what changed since the agent was last told: lines that differ, a window's widgets that differ, what is gone. Someone who only walks about is no news. Then what happened meanwhile: damage (summed for each), deaths, chat, refusals; the newest 25.

## Steps
Each step is done before the next begins. The first that fails ends the list, and the reply says which and why. All are read before the first is done, so a mistyped one runs none.

| Step | What | Done when |
|---|---|---|
| `click ID [CELL]`, `rclick …` | a click on a widget, or on a cell of its slots | clicked |
| `click … shift`, `rclick … shift` | the same with Shift held: `click inventory.bag 3 shift` asks how many of a stack ([`ui.md`](ui.md), "How many") | clicked |
| `click X,Y` | a click on a pixel of the view, as `picture` shows it | clicked |
| `click ground EAST,SOUTH` | a click on the ground, in metres from our character (Build mode's placing) | clicked |
| `point …` | moves the pointer there; the reply tells the tooltip | there |
| `drag … to …` | presses at one place, lets go at another | let go |
| `set SLIDER VALUE` | a slider, 0 to 1 | set |
| `wheel N` | the wheel, away from the player if positive | turned |
| `fill FIELD TEXT` | clicks a field and replaces its text | typed |
| `type TEXT` | types into the field that has the keyboard, after what is there | typed |
| `key KEY`, `hold KEY SECONDS` | a key: a character, `enter`, `escape`, `tab`, `space`, `backspace`, `delete`, `left`, `right`, `up`, `down`, `home`, `end`, `f1` to `f12`; `shift+` before it | let go |
| `say TEXT` | a line in the chat; `/…` is a command | sent |
| `camera yaw=DEG pitch=DEG distance=M` | the camera, for a picture | turned |
| `walk EAST,SOUTH`, `goto X,Y` | walks, around walls | arrived; fails if it ends over 1 m short |
| `attack N\|nearest` | goes for a foe and fights it | it is dead or gone; fails after 90 s |
| `talk N\|nearest` | goes to an NPC, or a player that keeps a shop, and talks to it | its window opened, or 2 s passed |
| `pickup N\|nearest` | goes to an item and picks it up | it left the ground; fails 2 s after reaching it |
| `target N\|nearest` | makes someone the target | asked |
| `skill S [N\|nearest]` | uses a skill; some run up to the foe first | the server was asked; fails, saying why, if it came to nothing before |
| `use SLOT`, `drop SLOT`, `buy PLACE`, `sell SLOT` | asks the server, without the windows | asked |
| `restart here`, `restart town` | back to life | alive |
| `wait SECONDS` | | then |
| `wait screen=S` (or any of several, `select\|create`), `shown=ID`, `hidden=ID`, `gone=N`, `player`, then the most seconds (30) | waits until it is so | it is so; fails after that long |
| `wait words=TEXT` | waits until what happened since the last reply says this | it does |

- **Clicks go the player's way.** The pointer moves, the button goes down and comes up through the same code as the player's (`play/hands.rs`). A widget that is hidden, or covered by another window, can't be clicked. A click waits up to 3 s for its widget to be there, as after a step that opens its window; an id no layout has fails at once.
- `use`, `drop`, `buy` and `sell` skip the windows: click them to test the windows.
- **After the last step** the reply waits 300 ms for the server's answers, and up to 2 s for a window that still fills in.

## Watching and taking over
- The game opens in its normal window, without taking the keyboard from the window that has it. It goes on while the window is covered or minimised, at 30 frames a second.
- **What shows of the agent:** a strip at the top with the step under way, an orange pointer that glides to what it clicks, and a mark on it. The wheel still looks closer.
- **A click or a key in the window takes the game over,** and does nothing else; a character that walks stops. Shift, Ctrl and Alt alone, and moving the mouse, don't. The agent's steps fail with `the player took the game over`. The player then plays as always. The agent may `look` and take a `picture`, but not act.
- **Give back**, on the strip, returns it. An agent waits for that with `wait player`.
- Closing the window ends the game; `start` begins another.

## Without the game's files
Without `--assets` there is no window, no picture and no name but the server's: a monster is `monster 101`, an item `Item 27001`. The steps that need the windows fail saying so. The others go to the session: walks go straight, since walls are in the game's files, and swings keep a rhythm of their own, since motions are too. It needs no GPU and no client, and is enough to test what a server does.

## In a page
With `?agent` in its address, a page served from this machine (`127.0.0.1`, `localhost`) has `window.openm2`, for a program that drives the browser:
```js
// http://127.0.0.1:8080/?singleplayer=Trial&agent
await openm2.do(["wait screen=game 90", "say /level 30", "walk 3,0"]);
await openm2.look();          // or look("bag")
```
- `look` and `do` are the tools' above; each gives a promise of words, or fails with them. Asked before the game began, they wait for it. There is no `picture`: whoever drives the browser has its own.
- **Only in the page's own worlds** (`?singleplayer=NAME`): in a game on a server the agent is not there.
- The strip, taking over and giving back are the window's. A click or key a program sends through the browser counts as the player's, and takes the game over.
- Browsers slow a tab in the background down: the game goes on there, but slowly.
- A page from anywhere else refuses `?agent`, saying so.
