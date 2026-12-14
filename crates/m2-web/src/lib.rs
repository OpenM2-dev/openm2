//! openm2 in a browser, its first step (`docs/roadmap.md`, "Playing in a
//! browser"): one model of an asset folder, fetched over HTTP and drawn
//! with `m2-render` on WebGPU in the page's canvas, turning slowly.
//!
//! - [`model`]: a model file read into a part, where each of its textures
//!   comes from, and the addresses the page fetches. Plain Rust, tested on
//!   any system.
//! - `page`, in the browser only: the canvas, the fetches, the GPU and a
//!   frame whenever the browser asks for one.
//!
//! `just web --assets DIR` builds it and serves the page with the asset
//! folder on 127.0.0.1; the page's `?model=PATH` names the model, a `.glb`
//! file's path in the folder.

#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

pub mod model;
#[cfg(target_arch = "wasm32")]
mod page;
