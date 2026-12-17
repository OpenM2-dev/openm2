//! What openm2 draws of an asset folder (`docs/specs/assets.md`), read
//! without I/O: a map's terrain, water, buildings and their floors, trees,
//! sky and effects, and glTF files' models. A map is read in steps
//! ([`MapLoad`]) that ask for the files they need next; the caller reads
//! them, from disk (`openm2 view map`, `play`) or fetched by a page
//! (`m2-web`), and gives them back. A page draws between steps, so nothing
//! waits on a file.
//!
//! - [`load`]: a map read in steps ([`MapLoad`], [`Step`]).
//! - [`map`]: a map read ([`LoadedMap`]): what it draws, where one stands
//!   on it, where a ray meets it.
//! - [`effects`]: effect files with their meshes and textures, read once
//!   from wherever the caller's files are ([`EffectLibrary`]), and placed
//!   for good ([`PlacedEffects`]).
//! - [`model`]: glTF files' models, with where their textures come from
//!   ([`ModelFile`]), then built ([`LoadedModel`]).
//! - [`rasters`]: an area's rasters, read from their PNG files.
//! - [`floors`]: the floors of a map's buildings ([`Floors`]).
//! - [`trees`]: the built-in tree recipes, and trees grown for a map
//!   ([`Forest`]).
//! - [`draw`]: a map on the GPU ([`GpuMap`]), at once or a piece at a time
//!   ([`MapUpload`]), each model uploaded once and drawn at all its
//!   objects' places at once; its light and fog ([`scene`]), a camera
//!   looking at it ([`Viewpoint`]) and moved by a viewer ([`turn`],
//!   [`zoom`], [`walk`]).
//!
//! Sounds are the caller's: a map names their files
//! ([`LoadedMap::sounds`]).

#![forbid(unsafe_code)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic
)]

pub mod draw;
pub mod effects;
pub mod floors;
pub mod load;
pub mod map;
pub mod model;
pub mod rasters;
pub mod trees;

pub use draw::{GpuMap, MapUpload, Viewpoint, scene, turn, walk, zoom};
pub use effects::{EffectLibrary, PlacedEffects, ReadAsset};
pub use floors::Floors;
pub use load::{MapLoad, MapReading, Progress, Step};
pub use map::{LoadedMap, MapParts, MapSound, object_transform};
pub use model::{LoadedModel, ModelFile, TextureSource};
pub use trees::Forest;
