//! openm2 in a browser, its first steps (`docs/roadmap.md`, "Playing in a
//! browser"): a model or a map of an asset folder, fetched over HTTP or
//! read from the browser's import of the player's own client, and drawn
//! with `m2-render` on WebGPU in the page's canvas; the player's client
//! imported into the browser's own storage; a server asked how to sign in
//! and signed in to at its providers, over its WebSocket; and the game,
//! played from that import.
//!
//! - [`query`]: what the page's address asks for, `?model=PATH`,
//!   `?map=NAME` with where to look from, `imported=1`, `?server=ADDRESS`,
//!   `?import` or `?play`. Plain Rust, tested on any system, like [`model`]
//!   (a model's path and box, and the addresses the page fetches files
//!   from), [`picked`] (a picked folder's files, found in any case),
//!   [`frames`] (the frames a second the map page shows), [`kept`] (the
//!   files the game's store keeps), [`blocks`] (the picked files, read a
//!   block at a time) and [`bundles`] (the import's files kept in bundles,
//!   with an index).
//! - `page`, in the browser only: the canvas and the GPU, files read many
//!   at once (served, or the import), a frame whenever the browser asks for
//!   one; `model_page`, a model turning slowly; `map_page`, a map read in
//!   steps (`m2_scene::MapLoad`) while the page stays responsive, then
//!   walked over with the desktop map window's controls, under a line of
//!   the interface's text in the built-in font (`caption`), with its sound
//!   spots and the game's music from the first click or key (`sound`);
//!   `server_page`, the session the login screen runs for a server's ways
//!   in, on the page's driver (`m2_net::web`).
//! - `import_page`, `import_worker`, `client`, `helpers` and `stored`, in
//!   the browser only: the client folder and keys file the player picks,
//!   imported by `m2_import` in a worker (`import.js`), which can read the
//!   picked files synchronously, a step at a time, its heavy work done by
//!   helpers, workers of its own (`help.js`), its files kept in bundles in
//!   the browser's own storage under `imported/` by its writer
//!   (`write.js`) while the import goes on, and their index last.
//! - `play_page` and `late_store`, in the browser only: the game
//!   (`m2_client::play`) in the page's canvas, its files read from the
//!   import in the background as it asks for them, the player's settings
//!   and servers kept in the browser's storage.
//!
//! `just web` builds it and serves the page on 127.0.0.1, with an asset
//! folder if given one (`--assets DIR`).

#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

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
mod import_page;
#[cfg(target_arch = "wasm32")]
mod import_worker;
pub mod kept;
#[cfg(target_arch = "wasm32")]
mod late_store;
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
mod sound;
#[cfg(target_arch = "wasm32")]
mod stored;
