//! An asset folder's maps (`docs/specs/assets.md`, "Maps"): a map file and
//! its areas' files and rasters, read for `assets check`, the walls, the
//! minimap and the atlas; the map `view map` and `play` draw, read with
//! `m2_scene::MapLoad` ([`read_map`]); and the rasters written from the
//! client's, for `assets import`. The folder is read through an
//! [`AssetStore`]: on disk for the desktop's client and the tools.

use std::mem;

use anyhow::{Context, Result};
use m2_assets::AssetStore;
use m2_assets::folder::{IMPORT_TEXT, resolve};
use m2_assets::map_file::{
    AREA_FILE, ATTRIBUTES, AreaFile, HEIGHTS, MINIMAP, MapFile, SHADOWS, TILES, WATER, area_folder,
};
use m2_formats::RgbaImage;
use m2_formats::map::grid::{AttrMap, Grid, HeightMap};
use m2_formats::map::points::MapPoint;
use m2_render::png::{decode_any, encode_grey8, encode_grey16};
use m2_scene::effects::EffectLibrary;
use m2_scene::map::map_file_path;
use m2_scene::rasters::{read_attributes, read_heights, read_tiles, read_water};
use m2_scene::{LoadedMap, MapLoad, MapParts, Step};

use crate::parts::Files;
use crate::source::Source;

/// A map of an asset folder.
pub struct AssetMap<'a> {
    /// The asset folder the map is in.
    pub folder: &'a dyn AssetStore,
    /// The map file's path in the folder.
    pub path: String,
    /// The map file, read.
    pub file: MapFile,
}

impl<'a> AssetMap<'a> {
    /// The map `name` names: a map file's path, or the folder of one
    /// (`metin2_map_a1`, holding `metin2_map_a1/map.toml`).
    pub fn open(folder: &'a dyn AssetStore, name: &str) -> Result<Self> {
        let path = map_file_path(name);
        let text = folder
            .read_text(&path)
            .with_context(|| format!("reading the map {path}"))?;
        let file = MapFile::parse(&text)
            .map_err(anyhow::Error::msg)
            .with_context(|| format!("reading {path}"))?;
        Ok(Self { folder, path, file })
    }

    /// The path of a file of area (`x`, `y`).
    pub fn area_path(&self, x: u32, y: u32, name: &str) -> Option<String> {
        Some(format!("{}{name}", area_folder(&self.path, x, y)?))
    }

    /// The folder's path of a reference of the map file.
    pub fn resolve(&self, reference: &str) -> Result<String, String> {
        resolve(&self.path, reference)
    }

    fn optional(&self, x: u32, y: u32, name: &str) -> Option<String> {
        self.area_path(x, y, name)
            .filter(|path| self.folder.exists(path))
    }

    /// True if area (`x`, `y`) is there: it has heights.
    pub fn has_area(&self, x: u32, y: u32) -> bool {
        self.optional(x, y, HEIGHTS).is_some()
    }

    /// Reads area (`x`, `y`) as `view map` does (`m2_scene::MapLoad`), for
    /// `assets check`: its heights and tiles, which it must have, its file,
    /// and its shadows and water if it has them.
    pub fn check_area(&self, x: u32, y: u32) -> Result<()> {
        let read = |name: &str| -> Result<(String, Vec<u8>)> {
            let path = self
                .area_path(x, y, name)
                .with_context(|| format!("area {x} {y} is past the last"))?;
            let bytes = self.folder.read(&path)?;
            Ok((path, bytes))
        };
        let (path, bytes) = read(HEIGHTS)?;
        read_heights(&bytes).with_context(|| format!("reading {path}"))?;
        let (path, bytes) = read(TILES)?;
        read_tiles(&bytes).with_context(|| format!("reading {path}"))?;
        let file = match self.optional(x, y, AREA_FILE) {
            Some(path) => AreaFile::parse(&self.folder.read_text(&path)?)
                .map_err(anyhow::Error::msg)
                .with_context(|| format!("reading {path}"))?,
            None => AreaFile::default(),
        };
        if let Some(path) = self.optional(x, y, SHADOWS) {
            decode_any(&self.folder.read(&path)?).with_context(|| format!("reading {path}"))?;
        }
        if let Some(path) = self.optional(x, y, WATER) {
            let steps = file.water_steps(self.file.height_cm());
            read_water(&self.folder.read(&path)?, steps)
                .with_context(|| format!("reading {path}"))?;
        }
        Ok(())
    }

    /// Area (`x`, `y`)'s movement flags, if it has them.
    pub fn attributes(&self, x: u32, y: u32) -> Result<Option<AttrMap>> {
        let Some(path) = self.optional(x, y, ATTRIBUTES) else {
            return Ok(None);
        };
        read_attributes(&self.folder.read(&path)?)
            .with_context(|| format!("reading {path}"))
            .map(Some)
    }

    /// Area (`x`, `y`) from above, if it has a picture of it.
    pub fn minimap(&self, x: u32, y: u32) -> Result<Option<RgbaImage>> {
        let Some(path) = self.optional(x, y, MINIMAP) else {
            return Ok(None);
        };
        Ok(Some(
            decode_any(&self.folder.read(&path)?)
                .with_context(|| format!("reading {path}"))?
                .0,
        ))
    }

    /// The map's atlas picture, if it names one.
    pub fn atlas(&self) -> Result<Option<RgbaImage>> {
        let Some(reference) = &self.file.atlas else {
            return Ok(None);
        };
        let path = self.resolve(reference).map_err(anyhow::Error::msg)?;
        Ok(Some(
            decode_any(&self.folder.read(&path)?)
                .with_context(|| format!("reading {path}"))?
                .0,
        ))
    }
}

/// Area (`x`, `y`)'s picture from above of an asset folder's map file
/// `map`, if it has one.
pub(crate) fn area_minimap(
    files: &dyn Files,
    map: &[u8],
    x: u32,
    y: u32,
) -> Result<Option<RgbaImage>> {
    let Some(folder) = files.store() else {
        return Ok(None);
    };
    let map = std::str::from_utf8(map).context("the map's path is not UTF-8")?;
    let Some(area) = area_folder(map, x, y) else {
        return Ok(None);
    };
    let path = format!("{area}{MINIMAP}");
    if !folder.exists(&path) {
        return Ok(None);
    }
    Ok(Some(
        decode_any(&folder.read(&path)?)
            .with_context(|| format!("reading {path}"))?
            .0,
    ))
}

/// Map `map`'s atlas picture and the points its atlas marks: an asset
/// folder's map file's picture and marks. Notes say what could not be
/// read.
pub(crate) fn atlas_of(
    source: &Source,
    map: &[u8],
) -> (Option<RgbaImage>, Vec<MapPoint>, Vec<String>) {
    let mut notes = Vec::new();
    let opened = std::str::from_utf8(map)
        .context("the map's path is not UTF-8")
        .and_then(|map| AssetMap::open(source.folder.as_ref(), map));
    let map = match opened {
        Ok(map) => map,
        Err(error) => {
            notes.push(format!("{error:#}"));
            return (None, Vec::new(), notes);
        }
    };
    let picture = map.atlas().unwrap_or_else(|error| {
        notes.push(format!("atlas picture: {error:#}"));
        None
    });
    (picture, map.file.points(), notes)
}

/// [`HEIGHTS`] of the client's heights, marked as imported.
pub fn heights_png(heights: &HeightMap) -> Result<Vec<u8>> {
    let grid = &heights.grid;
    Ok(encode_grey16(
        grid.width(),
        grid.height(),
        grid.values(),
        Some(IMPORT_TEXT),
    )?)
}

/// An 8-bit grey raster of a grid, marked as imported.
pub fn grey_png(grid: &Grid<u8>) -> Result<Vec<u8>> {
    Ok(encode_grey8(
        grid.width(),
        grid.height(),
        grid.values(),
        Some(IMPORT_TEXT),
    )?)
}

/// Reads the map `name` of `folder` (`parts` of it), its effects into
/// `library`.
pub fn read_map(
    folder: &dyn AssetStore,
    name: &str,
    parts: MapParts,
    library: &mut EffectLibrary,
) -> Result<LoadedMap> {
    let mut load = MapLoad::new(name, parts).with_library(mem::take(library));
    let map = read_steps(&mut load, folder);
    // Kept when the map fails too: it holds the effects read before.
    *library = load.into_library();
    map
}

/// Steps `load` to its end, reading the files it asks for from `folder`.
fn read_steps(load: &mut MapLoad, folder: &dyn AssetStore) -> Result<LoadedMap> {
    loop {
        match load.step()? {
            Step::Read(paths) => {
                for path in paths {
                    let bytes = if folder.exists(&path) {
                        Some(folder.read(&path)?)
                    } else {
                        None
                    };
                    load.give(&path, bytes);
                }
            }
            Step::Busy => {}
            Step::Done(map) => return Ok(*map),
        }
    }
}
