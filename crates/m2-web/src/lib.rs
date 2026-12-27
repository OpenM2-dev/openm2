//! openm2 in a browser, its first steps (`docs/roadmap.md`, "Playing in a
//! browser"): the launcher's screens, the desktop's, in the page's own
//! canvas; the player's client imported into the browser's own storage;
//! the game, played from that import; Singleplayer, worlds the page serves
//! itself; and, by their addresses, a model or a map of an asset folder,
//! fetched over HTTP or read from the import, and drawn with `m2-render` on
//! WebGPU in the page's canvas, and a server asked how to sign in and
//! signed in to at its providers, over its WebSocket.
//!
//! - [`query`]: what the page's address asks for, `?model=PATH`,
//!   `?map=NAME` with where to look from, `imported=1`, `?server=ADDRESS`,
//!   `?import`, `?play` or `?singleplayer`; without any, the launcher.
//!   Plain Rust, tested on any system, like [`model`] (a model's path and
//!   box, the addresses the page fetches files from, and the launcher's
//!   picture beside the page), [`picked`] (a picked folder's files, found
//!   in any case), [`frames`] (the frames a second the map page shows),
//!   [`kept`] (the files the game's store keeps), [`blocks`] (the picked
//!   files, read a block at a time), [`bundles`] (the import's files kept
//!   in bundles, with an index) and [`worlds`] (a Singleplayer world's
//!   name, its `save.toml`, and the list's order).
//! - `page`, in the browser only: the canvas and the GPU, files read many
//!   at once (served, or the import), a frame whenever the browser asks for
//!   one; `model_page`, a model turning slowly; `map_page`, a map read in
//!   steps (`m2_scene::MapLoad`) while the page stays responsive, then
//!   walked over with the desktop map window's controls, under a line of
//!   the interface's text in the built-in font (`caption`), with its sound
//!   spots and the game's music from the first click or key (`sound`);
//!   `server_page`, the session the login screen runs for a server's ways
//!   in, on the page's driver (`m2_net::web`).
//! - `launcher_page` and `launcher_draw`, in the browser only: the page's
//!   start, the launcher's screens (`m2_launcher_ui`, the desktop's) drawn
//!   in the canvas `launcher` and driven by the page's input, for the
//!   import, the worlds and the game, which the address may ask for at
//!   once.
//! - `importing`, `import_worker`, `client`, `helpers` and `stored`, in
//!   the browser only: the client folder and keys file the player picks,
//!   imported by `m2_import` in a worker (`import.js`), which can read the
//!   picked files synchronously, a step at a time, its heavy work done by
//!   helpers, workers of its own (`help.js`), its files kept in bundles in
//!   the browser's own storage under `imported/` by its writer
//!   (`write.js`) while the import goes on, and their index last.
//! - `play_page` and `late_store`, in the browser only: the game
//!   (`m2_client::play`) in the page's canvas `view`, its files read from
//!   the import in the background as it asks for them, the player's
//!   settings and servers kept in the browser's storage.
//! - `agent`, in the browser only: `window.openm2` with `?agent`, for a
//!   program that plays a world of the page's (`m2_client::agent`).
//! - `hosting`, `world_files` and `server_worker`, in the browser only:
//!   the worlds kept in the browser's storage under `worlds/`, listed, made
//!   and deleted; one played in the page's game, the server core serving it
//!   in a worker of the page (`server.js`, `m2_server::page`) on the
//!   import's server content, its world written after each change.
//!
//! `just web` builds it and serves the page on 127.0.0.1, with an asset
//! folder if given one (`--assets DIR`).

#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

#[cfg(target_arch = "wasm32")]
mod agent;
pub mod blocks;
pub mod bundles;
#[cfg(target_arch = "wasm32")]
mod caption;
#[cfg(target_arch = "wasm32")]
mod client;
pub mod frames;
#[cfg(target_arch = "wasm32")]
mod helpers;
#[cfg(target_arch = "wasm32")]
mod hosting;
#[cfg(target_arch = "wasm32")]
mod import_worker;
#[cfg(target_arch = "wasm32")]
mod importing;
pub mod kept;
#[cfg(target_arch = "wasm32")]
mod late_store;
#[cfg(target_arch = "wasm32")]
mod launcher_draw;
#[cfg(target_arch = "wasm32")]
mod launcher_page;
#[cfg(target_arch = "wasm32")]
mod map_page;
pub mod model;
#[cfg(target_arch = "wasm32")]
mod model_page;
#[cfg(target_arch = "wasm32")]
mod page;
pub mod picked;
#[cfg(target_arch = "wasm32")]
mod play_page;
pub mod query;
#[cfg(target_arch = "wasm32")]
mod server_page;
#[cfg(target_arch = "wasm32")]
mod server_worker;
#[cfg(target_arch = "wasm32")]
mod sound;
#[cfg(target_arch = "wasm32")]
mod stored;
#[cfg(target_arch = "wasm32")]
mod world_files;
pub mod worlds;
