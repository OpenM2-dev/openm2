# openm2 — Roadmap

What openm2 does today, what comes next, and what is still unknown. When you finish an item, remove it from **Next**. When you find a new question, add it to **Open questions**. Design changes go in [architecture.md](architecture.md#design-choices), under Design choices.

## What works

**The game client (`openm2 play`)**
- **Screens:** the Servers board (servers by address, trust by key), sign-in with an OpenID Connect provider in the system's browser, character select and create on a ring that turns the one picked to the front, with each class's flourish when it is chosen (`docs/specs/ui.md`, "Play's screens"), and loading screens.
- **The world:**
  - The map around the character: terrain, water, buildings with their floors, the sky, and trees grown from openm2's own recipes.
  - The maps' effects and sound spots, with music.
- **Moving:** click to walk around the map's walls, or run with W/A/S/D. The camera follows and can be turned.
- **Characters and monsters:**
  - Animated, wearing their armour and weapons, with names and levels over them.
  - Mounts that follow their owner and can be ridden.
- **Fighting:**
  - Weapon combos, targets with a ring, damage numbers and misses.
  - Monsters that fight back, flinch, fall and shoot, and slow or stun whom they bite.
  - Hits that push and throw down, both ways, and swings that step forward.
  - Bows and arrows, skills that shoot, call lightning or burst around their user.
  - Death and restart, what a death may cost, and the experience's flight.
- **Items:**
  - The inventory, wearing and using items, dropping and picking up.
  - Quickslots on four pages.
  - A storeroom at its keepers, for all characters of an account.
  - Players' own shops, opened with an item where they stand: a sign, goods from the bag, a price for each.
  - Duels: asking another player, agreeing, the fight, and revenge for who lost.
  - NPC shops, upgrades at smiths and with scrolls, with the shine and glows of upgraded items, spirit stones put into the sockets of weapons and armour, and bonuses of one copy of an item, found with it, added or changed.
  - Potions' and level-ups' effects.
- **Skills:**
  - The character window with stats and status points, and the Skills tab.
  - Skill groups chosen at a teacher, and skill books and soul stones.
  - Skills on quickslots with cooldowns; their motions, effects, states and the affects bar.
- **Social:** chat, whispers with envelopes, a friends list, parties (the members' board, the leader's roles, invitations from the target window and the party's chat), guilds (ranks with rights, a board, a mark over its members' heads and a chat), trading items and gold with another player, and emotes, alone and together. Trades, invitations, friend requests, whispers and emotes together can each be refused.
- **Other features:**
  - Fishing.
  - Warps to other maps.
  - The minimap and the atlas.
  - The game menu with settings (volumes, interface size, names), Change character, Log out and Quit.
  - Paste and copy in text fields.
  - The interface at the display's scale.

**Tools and formats**
- **The client's files:** archives (EterPack, MCOZ/LZO1X/XTEA), proto tables, GR2 models (Oodle1), DDS, TGA, JPEG, WAV/MP3, text scripts, maps, effects and sounds. Every parser has a writer.
- **`openm2 assets import`:** converts the player's own client into an asset folder of open formats (glTF, PNG, TOML), on their machine. `assets check` and `assets current` read such a folder back.
- **`openm2 content import`:** writes the server's content (maps, walk masks, monsters, items, skills and spawn lists) from the operator's own client.
- **Viewers:** `openm2 view model|map|tree|effect|ui`, in a window or into a PNG.
- **Headless:** `openm2 bot`, a headless client for tests and checks. `openm2 status` checks a server.
- **Played by an agent:** `openm2 agent`, an MCP server through which a coding agent plays the game on a throwaway server of this machine: the state in words, steps that click, walk, fight and wait, a picture when asked for. The human watches it in the game's window and can take over. Without the game's files it plays the session alone, as CI does. A page served from this machine has the same with `?agent` ([`specs/agent.md`](specs/agent.md)).
- **In a browser:** `m2-web` draws a model or a map of an asset folder in a page, fetched over HTTP (`just web`), on WebGPU in Chrome: the model, terrain, water, tree, sky and effect shaders as they are, at the screen's own pixels, the map walked over with the desktop map window's controls, its effects playing, its sound spots and the game's music from the player's first click or key (kira on the browser's Web Audio, the music decoded as kira mixes it, `audio.md`, "In a browser"), under a line of the interface's own text (its name and the frames a second) in the font openm2 ships, Noto Sans, since a page sees no system fonts; 8.8 MB of wasm before compression (2.7 MB gzipped), the import's converters, the text's shaping and rasterizing and the sound included (the text alone, 3 MB, the font 0.6 MB of it; the sound 0.3 MB). The page starts as the launcher: the desktop launcher's screens (`m2-launcher-ui`), drawn in a canvas of their own in the release's look, for the import, Singleplayer's worlds and the game, which takes the page while it plays (`docs/specs/update.md`, "The window and the console"). Each release carries the page as `openm2-web.zip`, a static site for any HTTPS host, under a strict content security policy (`docs/server.md`, "The page"). The player's own client is imported in the page (the launcher, or `?import`, `docs/specs/assets.md`, "The import in a page"), a gauge estimating how far it has got: they pick its folder and keys file, a worker runs `openm2 assets import`'s own import (`m2-import`), its heavy work done by helpers, workers of its own, and the asset folder is kept in the browser's own storage, in bundles with an index, the same files byte for byte; a model or a map is then read from it (`imported=1`). A client whose import is 2.4 GB in 28,146 files imports in 174 to 392 s in Chrome on the same laptop as its load varied (95 s natively on one thread), and the map of 20 areas and 969 objects reads from it in 1.4 s. A worker of its own writes the files while the import converts: back to back, the import took 392 s where writing between steps took 567 s. Built with wasm's SIMD, it converts a fifth quicker: back to back, 311 to 315 s where it took 354 to 356 s. Kept in bundles of 16 MiB with an index, not a file per asset file, it imports in 216 and 236 s where it took 330 s back to back, waiting on its writer under a second where it waited 108 s, and is removed in 0.5 s where it took 61 s. Its heavy work done by helpers, one for each processor but one and at most eight, it imports in 46 to 60 s with eight where it took 236 s on the import's one thread (138 s with two, 82 s with four, 48 s with twelve), each helper holding 150 to 170 MB, the same files byte for byte. A map is read without I/O in steps that ask for their files (`m2-scene`, shared with `view map` and `play`): the page fetches each step's files together and gives the browser back its event loop between steps. A map of 36 areas, 1,938 objects and 18 effects reads in about 3.5 to 4 s and uploads in under 1 s from 127.0.0.1, the page pausing at most about 0.1 to 0.15 s (a large picture decoded), and draws the whole of it in view with 256 calls for its models, each model's parts at all their places at once (2,582 calls when each object was drawn by itself), the page's own work under 1 ms a frame. The protocol, session, network (its page driver), formats, content, assets, interface, audio, renderer and scene crates build for wasm32, and so does the game. The game is its own crate, `m2-client` (`architecture.md`), run from `openm2` as before; it reads the asset folder, keeps the player's settings and servers, and uses the clipboard and the clock through small interfaces, which a browser's client can give. It takes an asset folder whose files come late, as a page's storage gives them: what it makes of them is made again at a later frame until none was late, and a map is read over frames, the one before drawn meanwhile (`docs/specs/assets.md`, "Files that come late"); `play --screenshot --late-files`, each file late once, draws the same login, select, game, inventory and atlas pictures, and reads the map again while walking. Built for a browser, the game runs its session, asks a server how to sign in and asks the Servers board's servers how they answer on the page's driver, without waiting, where the desktop does it on threads behind the same calls; a page's server is its WebSocket's address (`wss://`), trusted by the browser; its window's GPU comes without waiting; and the device's key and captures stay the desktop's. The server listens for browsers too, when its operator asks: a WebSocket on a port of its own, on a certificate from an authority (or without TLS on a loopback address), from the pages the operator lists, carrying the same frames (`server.md`, "WebSocket"); or behind proxies that end TLS (Cloudflare, nginx, a cloud's HTTPS ingress), which the operator names: only they connect, and each player's address, for the limits by address, is the one they forward in `X-Forwarded-For` (`server.md`, "Behind a proxy"). A page runs the session over it: `m2-net`'s page driver, on the page's one thread with the browser's TLS (`architecture.md`); a player signs in there at the server's providers in a window of the page's own, which comes back to the page's `/signin.html`, and the server takes that redirect only from that page's connection. `just web`'s `?server=` asks a server how to sign in from Chrome, and a button per provider signs in, lists the account's characters and logs out. The game plays in a page (`just web`'s `?play`; `?play=ADDRESS` puts a server's WebSocket first on the Servers board): `play` itself, in the page's canvas on winit's event loop, its files read from the browser's import in the background as it asks for them (the import's index read at the start in 0.1 s, so that it knows at once which files there are, the game made 0.4 s after; listing a file per asset file took about 6 s), the player's settings and servers kept in the browser's storage, its notes in the page's console, its sound from the first click or key, and its fields' paste and copy on the browser's clipboard (what the player pastes read in the page's paste event, a copy written at the key); it asks the Servers board's servers how they answer over their WebSockets, and a player signs in at a server's provider in a window of the page's own, makes a character and enters the game. With the game the page's module is 12.2 MB before compression (3.6 MB gzipped). `just deny` checks the browser's crates with the desktop's.

**The server (`openm2-server`)**
- **Accounts:** sign-in through OpenID Connect providers, or, where the operator allows it, with the device's own key (no browser, no internet), with no passwords. Accounts and characters live in Postgres, in a save's folder (one file, for a server on the player's own machine), or in memory for tests.
- **The world:** monsters and NPCs from a content folder. Spawns, packs, and stones that call packs. Walk masks hold for players and monsters, and moves are checked.
- **Gameplay:** fights, each class with its own attack, monsters that resist some weapons, rage, harden, call helpers and bring their fallen back, experience and loot shared by damage, levels by quarters, deaths, drops and gold, shops, players' own shops, skills and their effects, teachers, master training, mounts and stables, upgrades, spirit stones in sockets, storerooms, fishing, warps, whispers, friends, parties that share kills, gold and loot, guilds kept in storage, trades, duels, and emotes.
- **Game masters:** named by the operator (by account, or the owner's device key), with `/level`, `/gold`, `/item`, `/heal`, `/speed`, `/gm on|off`, and their choice of empire. Every player has `/account` and `/where`, which says the map, the point and the way one faces as spawn files write them.
- **Operations:** OpenTelemetry, a Docker image and a compose file with Postgres that runs a release's image or builds one, and a step-by-step guide for running it (`docs/server.md`). One world per database or save. A ready line and a stop on stdin's close for a program that runs the server.

**Protocol and security**
- **The protocol:** openm2's own, versioned, generated from `crates/m2-protocol/packets/openm2.toml`, with byte-exact vectors for every message.
- **Transport:** TLS 1.3 with ALPN `openm2/1`. Servers are trusted by their certificate or by a pinned key. Logins use single-use 32-byte tickets.

**Releases and updates**
- **Releases:** merging a raised version (`just release X.Y.Z` opens the pull request) tags `main` once its checks pass, and the tag publishes the server's image to GHCR, and the Windows client with `openm2-launcher` and `openm2-server` to a GitHub Release, with third-party notices. Its Servers board starts with the project's own server, `play.openm2.net`, and its login screen shows openm2's logo, not the client's.
- **`openm2-launcher`:** a window that keeps an install up to date from a channel's signed manifests and bundles. It imports the player's client once (Browse buttons for the folder and the keys file on Windows), imports it again when a version reads clients differently, then starts the game.
- **Local saves:** the launcher asks Singleplayer or Multiplayer; Singleplayer lists named worlds on the player's own machine, and Play runs the release's own `openm2-server` on one (the world imported from the player's client, no internet, no account), signs in with the device's key, the player its game master, and stops the server when the game ends. The login board's This device signs in again after a logout. A page has Singleplayer too (`just web`'s `?singleplayer`): worlds kept in the browser's storage, made, listed and deleted (asked first) in the page, each served by the server's core in a worker of the page on the content the page's import brought, and played in the page's game as its owner and game master; a second tab can't open a world being played, and the page saves everyone when the game ends or the page goes (`update.md`, "Local saves"; `architecture.md`, "Design choices").
- **The release updates itself:** `openm2-setup.exe` installs it for the player alone (or the zip, unzipped anywhere), and its launcher follows the latest GitHub release, a flat channel of the programs only, signed with openm2's own key.
- **`openm2 release`:** makes keys, writes, signs and verifies manifests.
- **The bag and the windows:** Shift and a click takes some of a stack, a click on the gold some of it, to put elsewhere, drop or sell; a shop's good is bought several times at once. The game's windows are dragged where the player wants them. Clicks, typing, items put down, worn and used, gold, upgrades and signing in have the client's sounds (`docs/specs/ui.md`, "How many"; `docs/specs/audio.md`, "The interface").
- **What items do:** an item's tooltip says its attack or defence, what using it gives and what it adds when worn, and the server puts all of it in force but what stamina would use (`docs/specs/server/content.md`, "Bonuses").
- **Build mode:** the owner of a local save, or of a page's world, builds it from the game. B, or the hammer on the taskbar, opens a window with a picture of everything the server's content lets it place (monsters, stones, packs and NPCs, drawn from their models and named from the asset folder) and a list of what is placed, nearest first; a click on a picture picks it, then each click on the ground puts one there, its model following the pointer, with a count, an area, a respawn and a facing; Move, Apply and Delete change or take out what is placed. Its list of the asset folder's items says which classes and what level each needs to be worn, can show only what the builder may wear, and puts them into the bag, onto the ground, into an NPC's shop with a price, among a monster's drops with a chance (and its gold), or among what new characters start with. The server checks every placement against its content, the map, the walls and the builder's reach, puts it in the world at once, and keeps all of it in the save's `world.json` (`docs/specs/server/session.md`, "Build mode"; `docs/specs/protocol/openm2/build.md`).

## Next
- **The server's image as `ghcr.io/openm2-dev/server`:** the next release makes the package, linked to this repository. GHCR makes it private: its owner makes it public then (Package settings, Change visibility), and checks an anonymous `docker compose pull server`.
- **The project's server on this release:** the Windows release pins `play.openm2.net`, and installs join it once it runs this release's server (protocol 4); until then its row says `no answer` or `another version`.
- **Local saves on the LAN:** a save opened to the network (bound beyond `127.0.0.1`, its ports kept in `save.toml`), its link (address and key) to copy for friends' Servers boards, and a cap on the accounts devices' keys make there.
- **Local saves on a real Windows install:** the first release with the server, played from the setup's install: a new save, a game, the launcher closed and opened again, the character still there.
- **An original sample world** in the repo, under `docs/source-policy.md`, "Original content". It needs a rule that lets it through `just no-assets`.
  - The gate: `play` on our own server with only the sample world, and no Metin2 files on the machine.
- **Build mode's next steps:** scenery (buildings, trees and props from the asset folder, with the walls they add); and placements marked in the world while the window is open, picked with a click there.
- **Build mode with more than one player:** ShopBuy names a place of the shop, not what the buyer saw there, so a purchase sent as a builder changes that shop buys what stands there now, at its price. The message could carry the item, count and price the buyer agreed to. A save's own player is alone in it.
- **A page's world written by a newer openm2:** when a write was cut short and an older version of the page opens the world next, it leaves out the newer copy and goes on from the older file, and its next write loses what the copy had. It could refuse, as it does for a newer `world.json`.
- **Fuzz targets** for the parsers and the protocol, run in Linux CI (nightly and cargo-fuzz).
- **The chat window:** the taskbar's other button.
- **Mounts in the interface:**
  - a Mount row in the Skills tab for horseback skills
  - mount lines in the Character tab
  - clicking our own mount to ride
  - name tags raised over riders
  - horseback skills' own motions
- **Deleting characters:** the original asks for a code typed on the select screen.
- **Compose with devices' keys:** a server for friends under Docker with no provider. `compose.yaml` wants a providers file and hands the server neither `OPENM2_KEY_SIGN_IN` nor `OPENM2_OWNER_KEY`.
- **The server's image carries the third-party notices** (`just notices --package m2-server --target x86_64-unknown-linux-gnu`). Today it carries only webpki-roots' terms.
- **The launcher on a real channel on Windows:** an update to a new version, and a manifest edited by hand refused. The first release with its own channel is the first that can show it: the one after it updates from it.

## Open questions
- **Playing in a browser** (**What works**, "In a browser"):
  - WebGPU only, or WebGL2 too for browsers without it;
  - device-key sign-in, which binds to the TLS exporter, and a page can't read it (a world the page serves itself takes its owner's key unsigned, as nothing else reaches it);
  - a page's logout: a page can't wait for the server's answer, so the session finishes on its own while the window has moved on, and a failure in it is not shown;
  - a one-time effect or sound whose file comes late (a first hit, a level gained) is skipped that once: the asset folder's own effects (`[effects]`, `[numbers]`) could be read at the start;
  - a provider whose desktop and web clients are apart (Google's): its own client id for pages, which SignInOptions would give a page's connection and the server would check the ID token against;
  - the import's speed in a page: with twelve helpers, what comes before the files (the actors, the interface, the maps) and after them is 9 s of 48 s, mostly the import's own work between its helpers' jobs; an ordinary computer's import (four processors, three helpers) is untried;
  - a page's keys: winit takes every key pressed on the canvas but the browser's paste keys, so the browser's own (a reload, F5) don't work while the game has the focus; it gives a key before the modifiers it came with, so a Ctrl held as the canvas takes the focus counts from the next key; quitting stops the game, and the page says to reload it;
  - keeping the import: on 127.0.0.1 Chrome refused `persist()` (it grants it to sites it trusts, such as installed ones), so it may clear the import when the disk runs low; it allowed the page 12.9 GB. Firefox's and Safari's import, storage and quotas are untried.
  - Build mode's placements live in their world's file: none is exported or imported yet, so a world built in a page stays there, and placements made on one content don't move to another (a placement whose number the content lacks puts nothing in the world, and stays listed); its shops, drops and start likewise;
  - a page's Singleplayer worlds stay in the browser: none is downloaded or uploaded yet, so none moves to the desktop's saves or to a server; and what changed since the last save (at most 30 s of play) is kept when the page goes only as far as the browser lets the page finish (`pagehide`): a reload kept it in Chrome;
  - the page's module, 15.7 MB before compression with the game and the server's core for Singleplayer (12.2 MB with the game, before the server's content import and core came in; 8.8 MB without the game): its text costs 3 MB, two versions of the font reader among it (skrifa 0.40 for swash, 0.44 for cosmic-text), and it is built without the release's fat LTO or wasm-opt;
  - a whole map in view: in Chrome on a laptop's RTX 2000 Ada, a map of 969 objects draws at about 50 frames a second at 2560 × 1229 pixels and one of 1,938 at about 27 at 3840 × 1838, the same as before their objects were drawn at once, while the page's own work is under 1 ms a frame: the GPU's side sets the rate. Fewer pixels drawn, or what is far left out, may be faster;
- **An item for emotes:** everyone may do them. The client's item table has two masks made for it (71011 and 71033, worn in a unique place), which no shop sells and which would run out with time. A world could ask for one to be worn once its players can get them.
- **Run speeds with a weapon:** walks are timed with the race's run speed without a weapon, on the server and in the client alike. A character holding a weapon runs with that weapon's motion, so its feet may slide a little. Timing by the weapon would need the import to take each weapon kind's run speed, and the server to send it when the weapon changes.
- **Clocks drifting apart:** the client sets its estimate of the server's clock once, from GameTime. The server makes up for moves up to 500 ms old. Over a long session, clocks drifting apart by more than that could get paths refused at their corners. A GameTime now and then would fix it.
- **Monsters that cannot reach a player:** an aggressive monster with no path to a player searches for one again about every tick while the player stays in sight. Remembering whom it could not reach would spare the searches.
- **Floors in the original:** how the original picks among a building's height planes is unknown. openm2 uses the highest floor over the character or the terrain (`render.md`, "Floors"). Also open: whether the collision shapes' plane sizes are sides or half sides, what a shape of kind 1 is, and what `isattributedata` means (`mdatr.md`).
- **Combat and item numbers:** openm2 chooses these itself (`world.md`): the fists, experience from monsters below the player, the levels' curve, what a death costs by level, hit checks, drops' lifetime, pick-up reach, stack size and drop limits. Monster gold may be generous with imported monsters; `drops.toml` could take a gold chance.
- **Sky in the original:**
  - How the original lays the gradient's bands on its box.
  - Whether `CloudScale` is the cloud layer's width or half of it, and whether the layer is flat.
  - What unit `CloudSpeed` is in, and what `CloudColor` does.
  - Whether the fog covers the sky.
  - openm2's choices are in `render.md`, "Maps: the sky".
- **One device key everywhere:** a device's key names its account on every server that takes keys, so two such servers can tell it is the same player. A key per server (derived from the server's key) would not, but a new server key would then mean a new account.
- **Servers open to devices' keys:** anyone who reaches one makes accounts, as many as they like. A cap on accounts, or a list of the keys allowed, may be wanted before such a server is opened to more than friends.
- **Local saves' world is bare:** the imported content has no drops, shops, starting items, packs or levels unless the player writes them into `content/` (which the next import replaces). The original sample world would fill it; until then a save is mostly for walking, fighting and trying game master commands.
- **Deleting and renaming saves:** not in the launcher yet; the player deletes or renames a save's folder (its name is its folder's). Renaming one while its server runs fails, as the server holds its lock.
- **The uninstaller keeps the saves and the device's key:** a new install finds them, but they stay on disk after an uninstall. Asking at uninstall may be wanted.
- **Linking a provider to an account:** a provider's first sign-in makes a new account. Adding a second provider to it would need the player signed in with both at once, never by e-mail.
- **Names in other codepages:** the import decodes names with codepage 1252 only. Other locales' names keep their ASCII and get `?` for the rest. A full decoder (for example `encoding_rs`) is a new dependency, partly under BSD-3, which is a licence decision.
- **Item names in other codepages:** `play` shows an asset folder's names, which are UTF-8. The protocol carries UTF-8, so names from the server show as they are. Only the import's decoding is limited (see "Names in other codepages").
- **Effects in the original:** some effect script values are openm2's reading (`effect.md`):
  - billboard types 0, 4 and 5
  - the rotation and texture animation types
  - `EmittingDirection`
  - whether `MaxEmissionCount` caps the particles alive or born
  - the Bézier positions
  - the units of gravity and air resistance

  openm2 draws effects in the order they were added, unsorted, so blended ones can cover each other wrongly.
- **Sound in the original:**
  - How far the actors' sounds carry, and whether they are heard from the character or the camera.
  - What a sound spot's last number and `maxvolumeareapercentage` do.
  - How `playinterval` and play types other than `LOOP` play.
  - Which hit sound a weapon makes.
  - openm2's rules are in `audio.md`.
- **Skill numbers:** openm2 chooses these itself (`world.md`): a skill's power per level, how long hits count, hits per monster, the states' chances and times, pushes, the mana shield's share, toggles' costs. One thing in the skill table is not read: what its second amount means where the second point is `NONE`.
- **Skills that shoot:** Lightning Claw hits its target only, and doesn't jump on to others yet; a fan's arrows at nobody aren't drawn.
- **Skills in the original:**
  - What the original checks before using a skill (range, mana, cooldown).
  - Whether it walks up to a far target first (openm2 uses the skill where the character stands).
  - What its move's argument and motion number are at a master's grade.
  - Which `_me`/`_target` motion a shaman's blessing plays.
  - Which icon a perfect master shows.
  - openm2's rules are in `ui.md`, "Skills".
- **Shops, minimap and items on the ground in the original:**
  - **Shops:** how near the original walks to an NPC, whether and from how far it closes a shop, what it sends as ShopBuy's count, and how it asks before buying or selling.
  - **Minimap:** its zoom steps and its marks.
  - **Items on the ground:** how items lie on the ground, and its key for picking up.
  - openm2's rules are in `ui.md` and `render.md`.
- **Equipment backdrop:** which place of `equipment_bg_without_ring.tga` belongs to which worn item is openm2's reading of the silhouettes (`ui.md`, "The inventory"). Three places hold nothing.
- **Item and monster list duplicates:**
  - 203 numbers are listed twice in each locale's `item_list.txt`, and 7 in `npclist.txt`. openm2 takes the first line (`script.md`).
  - 21 sub-images go past the image they name. openm2 cuts them to the image.
- **The original's interface font:** its face, size and text effects. openm2 uses the first installed of Tahoma, Verdana, Arial, …, else its own Noto Sans, at 12 px, plain.
- **`ttf-parser` advisory:** ignored in `deny.toml` until cosmic-text moves to fontdb 0.24. Check at each cosmic-text release.
- **GR2 format 7:** two costume models (`shaman_lord.gr2`, `warrior_rabbit1.gr2`) use Granny's format 7. Read them when a costume needs them.
- **`MotionDuration`:** in 450 of 5,992 motion scripts it differs from the animation's length, by up to 33 s. openm2 plays the animation's length. Which one the original uses matters for combo timing.
- **Terrain texture repeat:** a texture with scale s repeats every 3,200 / s cm, chosen by eye (`render.md`, "Terrain").
- **Attribute bits `0x08`, `0x40`, `0x80`:** they cover outlines or whole maps (`map.md`). openm2 reads none of them.
- **Trees:** wind, simpler trees far away, and the trees' own shadows.
- **Map details** (`map.md`):
  - the extra object lines
  - which of two property files with the same id the client keeps
  - how the original blends tiles and draws water
  - whether it adds ambient light
  - a separate light for characters
- **Long walks:** the client sends one move to the end point and one wait at arrival. Whether the original sends more on a long walk is unknown.
- **Motion list weights:** a motion and its variants usually add up to 100, but 282 of 3,437 do not. Whether the weight is a chance of picking the variant is unknown.
- **Weapons in other hands:** unchecked:
  - which hand holds a bell or a fan (openm2: the right)
  - whether daggers and bows sit right at the bones' origins

  Costume bodies and polymorph shapes' motions are not drawn.
- **Combo steps:**
  - Which `argument` the original sends with a combo step's move, and whether it sends `kind` 2 for single attacks.
  - In which order a weapon's combo motions follow each other.
  - openm2 sends the step from 1 (`combat.md`). The motion scripts say `combo_04` and `combo_07` end a chain (`script.md`, "Combo input"). How the original reaches `combo_05` is unknown.
- **Combo and attack timing:** what `ComboInputData`'s times and `AttackingData`'s attack and motion types do in the client, and what motion event types 2 and 7 to 9 are. openm2's reading of the combo window is in `script.md`, and what a hit does there too ("What a hit does"); the rest is kept as numbers.
- **Hit bodies:** model scripts carry collision spheres, mostly two with the same centre, of types 1 and 3 (`script.md`, "Race data"). openm2's swings hit any of them, placed where the model stands. Open:
  - which type the original's swings hit
  - what the other type is for
  - whether an offset from a bone turns with the bone
- **Attacking with the mouse:** whether a click on a monster attacks once or until it dies, how near the original walks first, what Space does without a target, and how big it takes an entity to be. openm2's rules are in `render.md`, "Our fighting".
- **The client's interface scripts:** the client's `root/*.py` would say:
  - which combo motion follows which
  - what the restart window sends
  - which music plays on which map

  openm2 has not read them yet.
- **`LOCAL_` keys:** four `season1/pc/*.msm` scripts name some models only with `LOCAL_*` keys, a locale variant that openm2 does not read.
- **Lighting maps:** some dungeon and guild models name second textures (`…LightingMap`), mostly not shipped. Whether the client uses them is unknown.
- **Archive priority:** the VFS mounts archives in the client's `pack/Index` order, and the first one wins. That is inferred, not confirmed. What the list's path prefixes mean is unknown (`eterpack.md`, "Archive list").
- **Proto details:** the meaning of the item fields at offsets 4 and 60, and the signedness of limit and apply values.
