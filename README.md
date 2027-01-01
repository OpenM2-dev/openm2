<h1 align="center"><img src="branding/openm2-banner.png" alt="openm2" width="640"></h1>

<p align="center">
  <b>Our own open-source game engine: a client, a server and the protocol between them,<br>written from scratch in Rust.</b>
</p>

<p align="center">
  <a href="https://github.com/OpenM2-dev/openm2/releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/OpenM2-dev/openm2?label=release"></a>
  <a href="#license"><img alt="License: MIT or Apache-2.0" src="https://img.shields.io/badge/license-MIT%20or%20Apache--2.0-blue"></a>
  <img alt="Written in Rust" src="https://img.shields.io/badge/written%20in-Rust-b7410e">
</p>

<p align="center">
  <a href="https://github.com/OpenM2-dev/openm2/releases/latest/download/openm2-setup.exe"><b>Download for Windows</b></a> ·
  <a href="https://web.openm2.net"><b>Play in your browser</b></a> ·
  <a href="#run-your-own-server">Run a server</a> ·
  <a href="#documentation">Docs</a> ·
  <a href="https://discord.gg/ZFzyGby7xd">Discord</a> ·
  <a href="https://openm2.net">openm2.net</a>
</p>

openm2 has a 3D client for Windows and the browser, and a server that decides what happens in the world. They talk over TLS 1.3, players sign in without passwords, and the world is plain files you can edit.

> [!NOTE]
> **openm2 is early.** You can walk the maps and warp between them, fight with weapon combos, bows and skills, level up, shop, upgrade your gear and put spirit stones in it, ride mounts, fish, chat, whisper, keep friends, join parties, found guilds, trade with other players, duel them, open a shop of your own, keep items in a storeroom and use emotes. Guilds have no levels, land or wars yet. What comes next is in [the roadmap](docs/roadmap.md).

## What you get

**If you play**
- The game runs on Windows, and in Chrome or Edge with nothing to install. In the browser it is the same client, built to WebAssembly and drawn with WebGPU, and your game files stay in your browser.
- openm2 turns your game files into glTF, PNG and TOML once, in about a minute, and plays from those.
- Singleplayer is a world of your own on your computer, with no account and no internet. You are its game master, and Build mode lets you place monsters and NPCs from inside the game.
- The launcher updates itself from manifests signed with Ed25519, and downloads only what changed.

**If you run a server**
- Players sign in with Google, Microsoft, GitLab, Keycloak, Clerk or another OpenID Connect provider, or with their device's own key. The server stores no passwords, so it has none to leak.
- Every connection uses TLS 1.3. Players trust your server by its certificate, or by its key the first time they join, as with SSH.
- The server checks everything a client sends, works out every fight itself, and holds players and monsters to the maps' walls.
- Spawns, drops, shops, starting items and skill training are TOML files you edit. Maps, monsters and items are imported from your game files beside them.
- Accounts and characters live in PostgreSQL, with its TLS checked by default, or in a single file for a small world.
- Each release publishes a small Docker image (distroless, non-root) to GHCR, and the repo's compose file runs it with Postgres. Traces and metrics go out over OpenTelemetry.

**If you read the code**
- Every parser returns an error instead of crashing on bad input, and property tests feed them random and damaged data.
- The protocol is versioned and declared in one file, which its code and docs are generated from. Every message has a byte-exact test.
- The client's and the server's logic never read a clock or touch a socket, so tests replay them exactly. A headless bot plays the real server in CI.

## How it works

```mermaid
flowchart LR
    client["Your game files"]
    assets["Asset folder<br/>glTF · PNG · TOML"]
    content["Content folder<br/>TOML · walk masks"]
    game["openm2<br/>the game"]
    server["openm2-server"]
    db[("PostgreSQL<br/>or a save file")]
    client -->|assets import| assets --> game
    client -->|content import| content --> server
    game <-->|"openm2/1 over TLS 1.3"| server
    server --> db
```

The client and the server are built together and tested against each other. [architecture.md](docs/architecture.md) explains the design and the reasons behind it.

## Play

**On Windows:**

1. Download [`openm2-setup.exe`](https://github.com/OpenM2-dev/openm2/releases/latest/download/openm2-setup.exe) and run it. It installs openm2 for you alone, without an administrator. (Or unzip [`openm2-windows-x64.zip`](https://github.com/OpenM2-dev/openm2/releases/latest/download/openm2-windows-x64.zip) anywhere you can write.)
2. Start openm2 and show it your game folder (the one with `pack` in it) and its keys file, [`keys.toml`](docs/specs/formats/keys.md). Browse to them, or drop them on its window.
3. Wait about a minute while it converts your game files. It does this once, and later starts take a second or two.
4. Pick **Singleplayer** for a world of your own, or **Multiplayer** to join a server by its address.

**In your browser:** open **[web.openm2.net](https://web.openm2.net)** in Chrome or Edge, with nothing to install. Pick your game folder and its keys file, and the page converts them once, keeping them in your browser. Singleplayer works there too, and Multiplayer joins servers that [let browsers in](docs/server.md#websocket).

## Run your own server

With Docker and PostgreSQL, on a Linux server:

1. Register openm2 at an OpenID Connect provider (Google, Microsoft, Keycloak, Clerk, …) as a desktop app, with PKCE and the redirect URI `http://127.0.0.1/callback`.
2. Get the repo at the [latest release](https://github.com/OpenM2-dev/openm2/releases/latest) (`X.Y.Z` below), and list the provider in `local/providers.toml`:
   ```sh
   git clone https://github.com/OpenM2-dev/openm2.git && cd openm2 && git checkout vX.Y.Z && mkdir -p local
   ```
   ```toml
   [[provider]]
   id = "google"
   name = "Sign in with Google"
   issuer = "https://accounts.google.com"
   client_id = "<your client id>.apps.googleusercontent.com"
   ```
3. Import the world from your game files: their maps, walk masks, monsters, items and skills. On Windows, in a folder where you unzipped [`openm2-windows-x64.zip`](https://github.com/OpenM2-dev/openm2/releases/latest/download/openm2-windows-x64.zip):
   ```powershell
   .\openm2.exe content import --client "C:\Games\My game" --keys "C:\Games\keys.toml" --out content
   ```
   Then copy the `content` folder to the server, as `local/content`.
4. Start it:
   ```sh
   cat > .env <<'EOF'
   OPENM2_IMAGE=ghcr.io/openm2-dev/server:X.Y.Z
   OPENM2_DB_PASSWORD=<a long random password>
   OPENM2_PROVIDERS_FILE=./local/providers.toml
   OPENM2_CONTENT_DIR=./local/content
   OPENM2_PUBLISH=0.0.0.0
   EOF
   docker compose pull server                         # the release's image
   docker compose up -d                               # Postgres, then the server
   docker compose run --rm --no-deps server tls key   # the key to give your players: sha256:…
   ```

Your players pick **Multiplayer** in openm2, press **Add** and type your server's address. At the first join they compare its key with the one you gave them. The server takes TCP ports 11002 and 13001; keep it on the latest release, as players' launchers update by themselves.

[docs/server.md, "With Docker"](docs/server.md#with-docker) has the rest, step by step: becoming a game master, changing the world and restarting, updating to a new release, backups, and what to do when something is wrong. It also covers your own certificate (Let's Encrypt works), a WebSocket for players in a browser, a managed database, telemetry and every setting.

### Make the world yours

Beside the imported files, the content folder takes files of your own: what monsters drop (`drops.toml`), what NPCs sell (`shops.toml`), what new characters start with (`start.toml`), and where monsters and NPCs stand (`spawns/*.toml`):

```toml
format = 1

[[group]]            # five of monster 101, in a circle of 12 metres
map = "<map>"        # a map's name, from maps.toml
at = [250, 80]
radius = 12
monster = 101
count = 5
```

In the game, `/where` says where your character stands, as spawn files write it: `map = "<map>", at = [250.0, 80.0], rotation = 90; world […]`. `openm2-server content check content` says what a folder holds, and the server refuses a broken one, pointing at the file, line and column. Every file and rule is in [docs/specs/server/content.md](docs/specs/server/content.md).

## Documentation

| | |
|---|---|
| [Running a server](docs/server.md) | Docker, PostgreSQL, TLS, sign-in, content, game masters, settings |
| [Building openm2](docs/building.md) | Building from source, and the tools: converters, viewers, the headless bot |
| [Architecture](docs/architecture.md) | The design and the reasons behind it |
| [Specs](docs/specs/) | The protocol, the file formats, the client, the server, updates |
| [Roadmap](docs/roadmap.md) | What works, what's next, open questions |
| [Source policy](docs/source-policy.md) | What may enter the repo |

## Contributing

Found a bug, or have an idea? Open an [issue](https://github.com/OpenM2-dev/openm2/issues), or talk to us on [Discord](https://discord.gg/ZFzyGby7xd). Testers are as welcome as code.

openm2 is built to be maintained mostly by coding agents: small crates with one job each, fast deterministic tests, and one command, `just check`, that says whether a change is good. An agent can also play the game to try what it changed: [`openm2 agent`](docs/specs/agent.md) describes the game to it in words and carries out its steps, while you watch and can take over. Start with [AGENTS.md](AGENTS.md), which has the rules and every command, and [docs/building.md](docs/building.md).

## Security

Get a server's key from its operator, not from the server itself. You sign in at your provider's own page, in your browser: openm2 never sees your password there, keeps no token, and stores no password of its own. The server knows you only by your id at that provider. [architecture.md](docs/architecture.md#security) says how each part is protected.

## License

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.

The project's logo in [`branding/`](branding/) is not under these licences: you may show it unchanged to point at openm2, and builds and forks you ship use their own name and logo ([branding/README.md](branding/README.md)).
