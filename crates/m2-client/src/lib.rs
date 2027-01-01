//! The game's client (`openm2 play`): the screens from the Servers board to
//! the loading screen, then the world around our character drawn and heard,
//! the interface's windows over it, and the session with the server that
//! plays it (`docs/specs/client.md`). `openm2 view ui` shows its screens
//! without a server.
//!
//! The command-line tool (`m2-cli`) parses the flags and calls [`play::run`],
//! [`uiview::run`] and [`key::key`]. What its other commands share with the
//! game is public too: the server's flags and the session's log lines
//! ([`cli`]), the settings files ([`config`], [`servers`], [`settings`]),
//! models read for drawing ([`parts`]), the window's [`surface::Surface`],
//! the maps of an asset folder ([`map_folder`]) and their walk masks
//! ([`walls`]), effects in the world ([`world_effects`]), and what the
//! import makes for the game ([`source`], the built-in skin and the client's
//! text in [`interface`]).
//!
//! A program may play in the player's place ([`agent`]): it is told what
//! the game shows in words, and its steps go the way the player's clicks
//! and keys go.
//!
//! What the game reads and keeps goes through small interfaces, so that a
//! client other than the desktop's can give its own: the asset folder's
//! files (`m2_assets::AssetStore`, under [`parts::Files`]), the player's
//! files ([`player_file::PlayerFile`]) and the clipboard. Its clock is
//! `web-time`'s, the system's on the desktop. Its network ([`net`]) is the
//! desktop's threads or, built for wasm32, a page's driver, behind the same
//! calls; the device's key (`key`) is the desktop's only.

#[macro_use]
mod say;
mod actors;
mod affects;
pub mod agent;
mod amount;
mod bonuses;
mod build;
mod build_button;
mod build_items;
mod build_list;
mod character;
mod choose_skill;
pub mod cli;
mod clipboard;
pub mod config;
mod duel;
mod emotes;
mod fight;
mod glows;
mod ground;
mod guild;
pub mod interface;
mod inventory;
mod item_sounds;
mod item_values;
#[cfg(not(target_arch = "wasm32"))]
pub mod key;
pub mod map_folder;
mod marks;
mod menu;
mod messenger;
mod minimap;
mod nametags;
pub mod net;
pub mod parts;
mod party;
mod pictures;
pub mod play;
pub mod player_file;
mod screens;
mod server_list;
pub mod servers;
pub mod settings;
mod shop;
mod skills;
mod sockets;
pub mod source;
mod stable;
mod stall;
mod steer;
mod storeroom;
pub mod surface;
mod target;
mod teacher;
mod trading;
pub mod uiview;
mod upgrade;
pub mod walls;
mod whisper;
pub mod world_effects;
mod world_sounds;
