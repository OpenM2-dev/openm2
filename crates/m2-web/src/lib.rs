//! openm2 in a browser, its first steps (`docs/roadmap.md`, "Playing in a
//! browser"): a model or a map of an asset folder, fetched over HTTP and
//! drawn with `m2-render` on WebGPU in the page's canvas.
//!
//! - [`query`]: what the page's address asks for, `?model=PATH` or
//!   `?map=NAME` with where to look from. Plain Rust, tested on any system,
//!   like [`model`]: a model's path and box, and the addresses the page
//!   fetches files from.
//! - `page`, in the browser only: the canvas and the GPU, files fetched many
//!   at once, a frame whenever the browser asks for one; `model_page`, a
//!   model turning slowly; `map_page`, a map read in steps
//!   (`m2_scene::MapLoad`) while the page stays responsive, then walked over
//!   with the desktop map window's controls.
//!
//! `just web --assets DIR` builds it and serves the page with the asset
//! folder on 127.0.0.1.

#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

#[cfg(target_arch = "wasm32")]
mod map_page;
pub mod model;
#[cfg(target_arch = "wasm32")]
mod model_page;
#[cfg(target_arch = "wasm32")]
mod page;
pub mod query;
