//! An area's rasters (`docs/specs/assets.md`, "Maps"), read from their PNG
//! files into the client's grids, and written from them by the import.

use anyhow::{Context, Result, bail};
use m2_assets::folder::IMPORT_TEXT;
use m2_assets::map_file::{HEIGHTS_SIDE, TILES_SIDE};
use m2_formats::map::grid::{AttrMap, Grid, HeightMap, MAX_SIDE, TileMap, WaterMap};
use m2_render::png::{decode_grey8, decode_grey16, encode_grey8, encode_grey16};

/// Fails unless a raster is `side` × `side`.
fn sides(what: &str, width: u32, height: u32, side: u32) -> Result<()> {
    if width != side || height != side {
        bail!("{what} {width}×{height}: an area's are {side}×{side}");
    }
    Ok(())
}

/// `heights.png`: 16-bit grey, [`HEIGHTS_SIDE`] a side.
pub fn read_heights(bytes: &[u8]) -> Result<HeightMap> {
    let (width, height, samples) = decode_grey16(bytes)?;
    sides("heights", width, height, HEIGHTS_SIDE)?;
    let grid = Grid::new(width, height, samples).context("the heights end early")?;
    Ok(HeightMap { grid })
}

/// `tiles.png`: 8-bit grey, [`TILES_SIDE`] a side.
pub fn read_tiles(bytes: &[u8]) -> Result<TileMap> {
    let (width, height, samples) = decode_grey8(bytes)?;
    sides("tiles", width, height, TILES_SIDE)?;
    let grid = Grid::new(width, height, samples).context("the tiles end early")?;
    Ok(TileMap { grid })
}

/// An 8-bit grey raster of any size up to the client's grids' largest.
fn small_grid(what: &str, bytes: &[u8]) -> Result<Grid<u8>> {
    let (width, height, samples) = decode_grey8(bytes)?;
    let largest = u32::from(MAX_SIDE);
    if width > largest || height > largest {
        bail!("{what} {width}×{height}: at most {largest} a side");
    }
    Grid::new(width, height, samples).with_context(|| format!("the {what} end early"))
}

/// `water.png`: a layer per cell, its heights in steps from the area file.
pub fn read_water(bytes: &[u8], heights: Vec<i32>) -> Result<WaterMap> {
    Ok(WaterMap {
        layers: small_grid("water", bytes)?,
        heights,
    })
}

/// `attributes.png`: flags per square.
pub fn read_attributes(bytes: &[u8]) -> Result<AttrMap> {
    Ok(AttrMap {
        grid: small_grid("attributes", bytes)?,
    })
}

/// `heights.png` of the client's heights, marked as imported.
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
