# Server: storage

What openm2's server stores and what it asks of storage. The core never waits on storage: it asks with a request (`m2_server_core::StoreRequest`) and goes on with the answer when it comes back (`StoreAnswer`), so a slow database never holds up other players.

Three stores answer the same requests by the same rules (`crates/m2-server/tests/storage.rs` checks them all), and a world in a browser's page keeps a save's file by them too ([below](#in-a-page)):
- **Postgres** (`m2_server::store::PgStore`): what `openm2-server serve` uses, at `OPENM2_DATABASE_URL`. [Below](#postgres): the schema and the migrations.
- **A save's folder** (`FileStore`, `serve --save DIR`): one file, written at every change, for a server on the player's own machine. [Below](#in-a-save-folder).
- **In memory** (`MemoryStore`, `serve --memory`): lost when the server stops. For the tests (which then need no database) and quick tries.

## Accounts
| Field | What |
|---|---|
| id | number, given by storage |
| name | the provider's id, a colon and 13 letters and digits (below); unique, compared without case |
| empire | 1 to 3, once the account has a character; none before |

- **No passwords**: every account belongs to a provider's player, or to a device's key on a server that takes keys, and is made at their first sign-in. There is no default account, no operator's command to add one, and no other way to register. An **identity** ties it to the provider: the issuer (1 to 512 bytes) and the player's subject there (1 to 255 bytes), unique together; it is found again by them only, never by name or e-mail. Its name is the provider's id, a colon and the first 13 characters of the base32 (RFC 4648, lowercase) of the SHA-256 of the issuer, a zero byte and the subject, such as `google:nixzoi2rkfeta`. A device's key is an identity too: the issuer `openm2:key` and the key, `ed25519:` and 64 hex digits, as the subject, under the provider id `key` (`key:…`).

## Characters
| Field | What |
|---|---|
| id | number, given by storage, never 0 |
| account | whose |
| slot | 0 to 3, unique per account |
| name | 1 to 24 ASCII letters and digits; unique, compared without case |
| class | 0 to 7 (class and gender) |
| level | 1 to 255 |
| st, ht, dx, iq | strength, vitality, dexterity, intelligence |
| x, y | where it stands, in world units |
| empire | 1 to 3 |
| playtime | seconds played |
| hp, sp | health and mana; health 0 is dead ([`world.md`](world.md), "Dying") |
| exp | experience towards the next level |
| quarters | the quarters of its level it has had the status points of, 0 to 3 ([`world.md`](world.md), "Experience and levels") |
| grown | the health and mana its levels gave it; none for a character from before they were kept, whose levels the server counts as average ones ([`world.md`](world.md), "Points") |
| guard | the item it used that takes its next death's price, 0 for none ([`world.md`](world.md), "Dying") |
| gold | gold |
| stat_points, skill_points | status and skill points not spent yet |
| saves | how many times the server saved it |
| items | what it holds: for each, its place (0 to 89 in the bag, 90 and up worn), the item's number, how many and its three sockets (a weapon's or a body armour's spirit stones, a fishing pole's points and bait, 0 for nothing; [`world.md`](world.md), "Items"), and the bonuses of this copy, up to five, each a number and what it adds ([`world.md`](world.md), "Bonuses of one copy"). Storage checks only that the numbers fit (a place up to 65,535, a number above 0, a count 1 to 255, sockets 0 to 4,294,967,295, a bonus's 1 to 255 and 1 to 65,535); the core checks where items may be when the character is selected |
| quickslots | its quickslots that hold something: index 0 to 31, kind, position |
| skill group | 0 before one is chosen, then 1 or 2 ([`world.md`](world.md), "Skills") |
| skills | the skills it has learned: for each, its number (1 to 255), level (1 to 40) and `next_read`, when it may train again (Unix seconds, 0 for any time; [`world.md`](world.md), "Training"). Storage checks only that the numbers fit |
| read bonus | the percent added to its next skill book's or soul stone's chance, 0 to 100 |
| friends | loaded with it, never written by a save or a new character: each friend's number, name and account (the core finds the friend's connection by it; it never goes on the wire), by name in lowercase ("Friends", below) |

## Storerooms
What lies in an account's storeroom ([`storerooms.md`](storerooms.md)): items by place, 0 to 134, each with its number, how many, its three sockets and its bonuses, checked by storage as a character's items are. It is loaded with the account's characters and written with whichever of them plays, in the same write, only when it changed since; so it goes by that character's save count, and has none of its own. It goes with the account.

## Guilds
The world's guilds ([`guilds.md`](guilds.md)): for each its number, its name, its mark (768 bytes, or none), its 15 ranks (name and rights), its members (the character and its rank; their names, classes and levels are the characters') and the messages on its board (number, who wrote it, text, whether it is an announcement). Names are unique without case, and a character is in one guild at most. The server loads them all once, before it lets anyone in, and holds them while it runs. Members and messages go with their character.

## Requests
| Request | Answer |
|---|---|
| IdentityLogin {provider, issuer, subject} | the account of that identity, made (with its identity, at once) if there is none; or "unavailable". Two first sign-ins at once make one account |
| LoadCharacters {account} | the account's characters with their items, quickslots, skills and friends, and what lies in its storeroom, or an error |
| CreateCharacter {account, character} | the character with its id, stored with its starting items; or "name taken", "no room" (the slot is taken or there are four), "unavailable". The account takes the character's empire if it had none |
| SaveCharacter {account, character, storeroom} | done, or an error; everything but the name, class, slot and empire is written, its items, quickslots and skills in place of the stored ones, and the storeroom, when the save has one, in place of what lay there, all at once, only for a character of that account, and only when the save's count is higher than the one stored (an older or repeated save is skipped, its items too, and answers done) |
| SaveTogether {saves} | done, or an error: several characters, each with its account, saved as SaveCharacter does each, all or none ([below](#saved-together)). One that is not of its account is an error, and none is written |

| SaveGuilds {guilds, gone, saves} | done, or an error: the guilds given, whole, in place of those with their numbers, those numbered in `gone` taken out, and the characters of who paid for one saved as SaveCharacter does each, all or none. Two guilds of one name, a character in two or one that does not exist is an error |
| AddFriendship {characters} | done, or an error: two characters become friends, both ways, in either order; a friendship stored already stays as it is. The same character twice, or one that does not exist, is an error |
| RemoveFriendship {characters} | done, or an error: two characters stop being friends, in either order; one not stored is no error, the same character twice is |

- A failed save is logged; the player plays on.
- **Saves in order** (openm2): requests run side by side at the edge, so two saves of one character can land in either order (the 5-minute save and the one on leaving). Each save counts one more than the last (`Character::saves`, starting from what storage holds), and storage keeps only a higher count. What builders made has no such count: SavePlacements and SaveEconomy each carry all of it, so the edge hands them over one at a time, in the order the core asked, and the last is the one kept.
- **A login waits for its saves** (openm2): while a save of an account is under way, the core holds back loading its characters; they load once the last save has landed, so a player who leaves and logs straight back in finds what it just saved. A friendship's write counts as a save under way of both its characters' accounts.

## Friends
openm2's own. A friendship is between two characters, both ways: one record, the lower character number first, so it can never be half. It goes with either character. It is written on its own (AddFriendship, RemoveFriendship) when the players make or end it, never by a save; a character's friends come with it when its account's characters load.
- **No item in two places** (openm2): a character's items are written only with the character, so storage never holds half a save; and a player who drops something is saved at once ([`world.md`](world.md), "The ground"), so the item has left its storage before anyone can pick it up and be saved with it. Players who trade are saved together (below).

## Saved together
What one player gave another in a trade is never in storage twice, nor gone from it, whatever fails and in whatever order the writes land (openm2, `server/bonds.rs`). Writes don't wait for each other, so one write for both at the trade is not enough: the next save of one of them alone could land before it.
- **From the trade on** every save of either, for whatever reason (the time, leaving the game, a drop), writes both (SaveTogether), until one that has the trade in it is stored. One who left the game is written as it left.
- One who trades again meanwhile brings the third player in: all of them are written together then.
- **A write that failed** is tried again after 5 s (`Config::save_again`), and once more as the server stops. Until then storage has them all as they were before the trade.
- An account's characters are loaded only once its trades are stored, so nobody comes back with what it gave away: it waits, as for any save under way.
- **A server that stops** tries again every half second what it still has to write, and waits for it, 10 s at most.

**A guild and who paid for it** (`server/guilds.rs`) are bound in the same way, in the guilds' writes: until one that has both is stored, every save of the founder waits for the next of them instead of going out alone, and one who left is written as it left. So storage never has the gold gone without the guild, nor the guild without the gold gone. Its characters are loaded only after that, and it trades with nobody and buys at no player's shop meanwhile.

## Placements
openm2's own: what builders placed in the world (Build mode, [`session.md`](session.md)), the whole list at once.
- **Each:** its number (from 1), what it puts in the world (a group of a monster or stone, a group of packs, or an NPC, with the content's number), its centre in world units, the way they face in degrees or none, the count, the area's radius in world units and the respawn in seconds.
- **Kept** by a save's folder and the store in memory: SavePlacements replaces the stored list, and the server reads it at start. A database refuses it (Build mode needs a save) and keeps none.
- **Written** on its own, never with a save of a character; a failed write is logged, and the world goes on with what it holds.

## The economy
openm2's own: what builders put in place of the content's shops, drops and start (Build mode, [`session.md`](session.md)), all of it at once.
- **Each shop:** its NPC's number and its goods in order (item, count, price); one without goods is a shop taken away. **Each monster's loot:** its number, the least and most gold, the gold's chance and its items (item, count, chance), chances in parts per million. **The start**, if there is one: the level, the gold and the items (item, count, the classes and genders that get it, none for all, and whether they wear it).
- **Kept** as the placements are: SaveEconomy replaces what is stored, the server reads it at start, a database refuses it and keeps none, and a failed write is logged.

## In a save folder
openm2's own: a world on the player's own machine needs no database (`docs/server.md`, "Saves").
- **The folder** holds `world.json` (the save), `world.lock` (held while a server runs on it) and, as the server's data folder, `tls/` ([`../../server.md`](../../server.md), "TLS"). `serve --save` makes the folder if there is none, and an empty world without `world.json`.
- **One server at a time:** the server holds `world.lock` (the system's file lock) from opening the save to its end; a second one on the same folder stops at start (`another openm2-server holds the save …`). The system lets go of the lock when the server ends, even when it crashes.
- **`world.json`** is JSON, at most 64 MiB:
  ```json
  {
    "format": 2,
    "next_account": 1, "next_character": 1,
    "accounts": [{"id": 1, "name": "key:abcdefghijklm", "empire": 3}],
    "identities": [{"issuer": "openm2:key", "subject": "ed25519:…", "account": 1}],
    "characters": [{"account": 1, "id": 1, "slot": 0, "name": "Hero", "class": 0, "level": 1,
      "st": 6, "ht": 4, "dx": 3, "iq": 3, "x": 963400, "y": 278200, "empire": 3, "playtime": 0,
      "hp": 100, "sp": 50, "exp": 0, "gold": 0, "stat_points": 0, "skill_points": 0, "saves": 0,
      "items": [{"slot": 0, "vnum": 27001, "count": 5, "sockets": [0, 0, 0]}],
      "quickslots": [{"index": 0, "kind": 1, "position": 0}],
      "skill_group": 0, "skills": [{"skill": 1, "level": 1, "next_read": 0}], "read_bonus": 0,
      "mount_level": 0, "mount_stamina": 0, "mount_skill_points": 0, "incognito": false}],
    "friendships": [],
    "placements": [{"id": 1, "kind": "monster", "number": 101, "x": 963800, "y": 278200,
      "rotation": null, "count": 5, "radius": 800, "respawn": 60}],
    "shops": [{"npc": 9001, "goods": [{"item": 27001, "count": 5, "price": 160}]}],
    "loot": [{"monster": 101, "gold": [20, 60], "gold_chance": 750000,
      "drops": [{"item": 27001, "count": 1, "chance": 250000}]}],
    "start": {"level": 5, "gold": 10000,
      "items": [{"item": 10, "count": 1, "races": [0, 4], "wear": true}]}
  }
  ```
  The fields are the ones above ("Accounts", "Characters", "Placements", "The economy"), a friendship its two characters, the lower number first. `next_account` and `next_character` are the last numbers given out.
- **Its format** is the oldest that holds what is in it, so an older server still opens a world without the newer parts. A server reads all five, and one with a part its format doesn't have is damaged:
  - **5** when an item, a character's or a storeroom's, has bonuses of its own: `"bonuses": [[15, 7], [1, 500]]` beside its `sockets`, a number and what it adds each, left out when it has none;
  - else **4** when something lies in a storeroom or there is a guild: `"storerooms": [{"account": 1, "items": [{"slot": 0, "vnum": 27001, "count": 5, "sockets": [0, 0, 0]}]}]`, by account, those with nothing in them left out; `"guilds": [{"id": 1, "name": "Wolves", "ranks": [{"name": "Leader", "rights": 7}, …], "members": [{"character": 1, "rank": 1}], "posts": [{"id": 1, "writer": 1, "text": "At eight", "announcement": true}], "mark": "ff00…"}]`, by number, the messages from the oldest, the mark in hex; none left out when empty, as are `posts`, `mark` and an `announcement` that is false;
  - else **3** when a character has any of `grown` (`[health, mana]`), `quarters` or `guard`, each left out when there is none (`grown` at level 1 too);
  - else **2** when builders made anything (placements, shops, loot or a start; each left out when there is none);
  - else **1**.
- **Read at start, and checked** as a database's constraints would: the format (a newer one is refused as newer, an older or missing one as damaged), no unknown field, numbers given out at most up to `next_…`, accounts' and characters' names unique without case, a character's name, slot, class, empire, skill group, read bonus, quarters, items (a number and a count in a place of their own, with up to five bonuses, no two of one number), quickslots (0 to 31, each once) and skills (learned once, 1 to 40), identities, friendships and storerooms naming what is there, an account's storeroom once and something in it (a number and a count in a place of their own), a guild's number once, its name unique without case, its members in no other, and they and its writers characters that are there, placements numbered from 1 and each once, of a kind that is `monster`, `pack` or `npc`, a rotation below 360, an NPC one with a rotation and no area or respawn, a group of at least one, a shop and a loot each once a number, a shop's goods at most its places, goods and items at least one, the least gold not above the most, chances from 1 to 1,000,000, a start's level at least 1 and its classes 0 to 7. A save that breaks a rule is refused with its path and the first rule broken, and left as it is.
- **Every change is written before it is answered:** the whole save goes to `world.json.tmp`, is synced to the disk, then renamed over `world.json` (on Windows tried again for half a second while another program holds the file), and on Unix the folder is synced too. So the file is always one whole save, this one or the one before; a `world.json.tmp` found at start is a write that never finished, and is deleted. A request that changes nothing (a sign-in of an account that is there, a load, an older save) writes nothing.
- **A failed write changes nothing:** the request answers an error (a creation "unavailable"), what the server holds stays what is on disk, and the error is logged.
- **Requests run one at a time**, each with its write: plenty for one machine's players.

## In a page
openm2's own: a world played in a browser's page (`m2_server::page`) keeps the same `world.json`, in the browser's own storage instead of a folder.
- **The same file and checks:** the format above, at most 64 MiB, read once when the world opens with every rule above. A file that breaks one is refused with the first rule broken, and left as it is.
- **The same rules, answered at once:** the page steps the server core itself, and each request is answered in turn by the store in memory's rules, before the core goes on. There are no requests side by side.
- **Written after each change, by the page:** after a step that changed something, the world hands the page the whole file to write. A write that fails is said in the page and tried again with the next change, or when the world closes if none came after it; what the world holds is then ahead of what is kept. A page can be closed at any time, so the characters in game are saved every 30 s (5 minutes on a machine), and at once when the game ends.
- **Where `m2-web` keeps it** (its `?singleplayer`, [`../update.md`](../update.md), "Local saves"): in the browser's own storage for the page (the origin private file system), `worlds/<name>/world.json`, beside the page's `save.toml`. The worker that serves the world holds the browser's handles on `world.json` and `world.json.tmp` for as long as it runs, so a second tab can't open the world; one that finds them held tries again for 3 s (a page just reloaded may still be letting go), then says the world is being played elsewhere.
- **A write that can't be torn without a rename:** the browser's storage can't rename a file held open, so a write goes whole to `world.json.tmp` (emptied first, then flushed), then whole over `world.json` (the same), and then `world.json.tmp` is emptied. Cut short anywhere, one of the two holds a whole world. On opening, a `world.json.tmp` that passes every check above is the newer: it is taken and written over `world.json`. One that doesn't (a write cut short before it was whole; a prefix of a world never reads as one) is left out, and `world.json` is read.

## Postgres
- **Tables** (`crates/m2-server/src/store/migrations/`): `accounts` and `characters` with the fields above, plus `created_at` on both and `saved_at` on characters. Migration 0002 added health, mana, experience, gold, the points and the save count; characters from before it got the largest health and mana a column holds, which the server brings down to their maxima when they enter, so they enter with both full. Migration 0003 added `items` (character, place, number, count; one row a place) and `quickslots` (character, place, kind, position), deleted with their character. Migration 0004 added `skill_group` to characters (0 for those from before it) and `skills` (character, skill, level; one row a skill learned), deleted with their character. Migration 0005 made `password_hash` optional and added `identities` (issuer, subject, account; the issuer and subject the primary key), deleted with their account. Migration 0006 deleted every account without an identity, its characters, items, quickslots and skills with it, and dropped `password_hash`. Migration 0007 added `next_read` to skills and `read_bonus` to characters, 0 for those from before it. Names are unique through indexes on `lower(name)` (`accounts_name_key`, `characters_name_key`); a character's slot through `(account_id, slot)` (`characters_slot_key`). Checks keep every number in the range the core uses (a slot 0 to 3, a class 0 to 7, stats 0 to 255, …). Deleting an account deletes its characters. Migration 0008 added `friendships` (`first_id`, `second_id`, `created_at`; the pair the primary key, `first_id < second_id`, each side deleted with its character; an index on `second_id`). Migration 0009 added `mount_level` (0 to 255), `mount_stamina` (0 to 65,535) and `mount_skill_points` (0 to 255) to characters, 0 for those from before it, written by a newer save like the skill group. Migration 0010 added `incognito` to characters (a game master's character whose mark doesn't show, `/gm off`), false for those from before it, saved with the character's row. Migration 0011 let quickslots be 0 to 31 (four pages of eight), the check named `quickslots_place_check` as before; those saved before stay where they were, on the first page. Migration 0012 added `socket0`, `socket1` and `socket2` to items (0 to 4,294,967,295), 0 for those from before it. Migration 0013 added `grown_hp` and `grown_sp` to characters (both or neither, none for those from before it), `quarters` (0 to 3) and `guard` (0 to 4,294,967,295), 0 for those from before it, written by a newer save. Migration 0014 added `storeroom_items` (`account_id`, `slot`, `vnum`, `count`, `socket0` to `socket2`; the account and the slot the primary key), deleted with their account. Migration 0015 added `guilds` (`id`, `name`, `mark`; a unique index on `lower(name)`), `guild_ranks`, `guild_members` (the character the primary key) and `guild_posts`, deleted with their guild, the last two with their character too. Migration 0016 added `bonuses` to `items` and `storeroom_items`: up to five pairs of a number and what it adds, one after another, none for those from before it.
- **Queries** are SQL with bound parameters only, written in `store/postgres.rs`; no query is built from text.
- **Loading** reads the characters, then their items, quickslots and skills, then the storeroom, in one transaction.
- **Saving** is one transaction: `UPDATE … WHERE saves < $count`; when it changes a row, the character's items, quickslots and skills are deleted and written again (`INSERT … SELECT … FROM UNNEST(…)`), and so is the storeroom when the save has one, then it commits; when it changes no row, a second query tells an older save (done) from a character that is not the account's (an error), and nothing is written.
- **Saving guilds** is one transaction: those gone are deleted, then every member, message and rank of those that changed, then each is written again whole; then the characters with them. Everyone is out of the changed guilds before anyone is in one again, so who went from one to another is never in two.
- **Creating a character** runs in one transaction: the account's row is locked (`FOR UPDATE`), so two creations of one account count its characters one after the other; a broken name index answers "name taken", a broken slot key "no room"; then the account takes the character's empire if it had none, and the starting items are written.
- **Migrations:** numbered SQL files compiled into the binary. `openm2-server serve` and `openm2-server migrate` apply the ones the database lacks, in order, in one transaction, under an advisory lock (two servers starting together do not both migrate), and record them in `openm2_migrations`. A database with a migration this server does not know (a newer server migrated it) is refused. A migration is never changed once released; a change is a new file.
- **One world per database** (openm2):
  - `openm2-server serve` takes a session advisory lock (`pg_try_advisory_lock`) on a connection of its own, after the migrations and before it listens, and keeps it while it runs. It lets go after its last saves on stopping.
  - A second server started on the same database logs that it waits, and waits (`pg_advisory_lock`) until the first lets go, or until its own Ctrl+C or SIGTERM.
  - Postgres lets go of the lock when its connection closes, so a crashed server never keeps the world.
  - The lock is a guard against starting two servers, not a lease: a server whose lock connection breaks does not notice.
  - `serve --memory` takes none.
- **Connections:** at most 8, waiting 5 s for a free one, and one more for the world's lock. The URL holds the database's password: it comes only from `OPENM2_DATABASE_URL` and is never printed.
- **TLS** (`docs/server.md`, "The database's TLS"; checked by `crates/m2-server/tests/postgres_tls.rs`):
  - **The default is `verify-full` (openm2):** when neither the URL's `sslmode` (or `ssl-mode`) nor `PGSSLMODE` names a mode, the connection requires TLS and checks the database's certificate against webpki-roots, plus the URL's `sslrootcert`, and its name against the URL's host.
  - **A mode the URL names is kept.** `compose.yaml`'s database beside the server says `sslmode=disable`.
  - **A TLS failure is not tried again:** no TLS offered, an unknown authority, another name (`OpenError::Tls`). Only a database that doesn't answer is tried again, for 30 s at start.
  - **At start the server logs** the host, the port and the mode. It warns about `require`, `prefer` and `allow`, which don't check the certificate.
- **Errors** are logged without the URL. A login storage cannot check closes the connection; a character it cannot create is refused (CharacterCreateFailed 1).
