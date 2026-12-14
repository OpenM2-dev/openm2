//! `openm2 view map`: draw a map (terrain, water, buildings, trees,
//! effects, the sky) into a PNG (`--screenshot`) or a window, from an
//! asset folder's map, read with `m2_scene::MapLoad` from disk. `play`
//! reads its maps here too ([`read_map`]).

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use anyhow::{Context, Result};
use clap::Args;
use glam::Mat4;
use m2_assets::AssetFolder;
use m2_render::renderer::OFFSCREEN_FORMAT;
use m2_render::terrain::TEXTURE_SPAN;
use m2_render::{
    Camera, EffectGeometry, EffectModel, Gpu, GpuArea, GpuOptions, GpuPart, Offscreen, Renderer,
    World,
};
use m2_scene::{GpuMap, LoadedMap, LoadedModel, MapLoad, MapParts, MapSound, Step, Viewpoint};

use crate::effects::{EffectLibrary, PlacedEffects, upload_pending};
use crate::view::Files;
use crate::world_sounds::SoundSpot;

/// `openm2 view map`
#[derive(Debug, Args)]
pub struct MapArgs {
    /// A map folder of the asset folder (holding its map.toml, e.g.
    /// `metin2_map_a1`), or a map file
    pub(crate) map: String,
    /// The asset folder to read the map from (openm2's own formats)
    #[arg(long, value_name = "DIR")]
    assets: PathBuf,
    /// The point looked at, in metres from the map's top left corner: X,Y
    /// (east, south). Without it, the middle of the map
    #[arg(long, value_name = "X,Y", value_parser = parse_point)]
    at: Option<(f32, f32)>,
    /// Raise the point looked at this many metres over the ground, to look
    /// up at the sky with a negative `--pitch`
    #[arg(
        long,
        value_name = "METRES",
        default_value_t = 0.0,
        allow_negative_numbers = true
    )]
    above: f32,
    /// Camera distance from the point, in metres. Without it, far enough to
    /// see the whole map
    #[arg(long, value_name = "METRES")]
    distance: Option<f32>,
    /// Camera angle around the point in degrees; 0 looks north
    #[arg(long, default_value_t = 0.0, allow_negative_numbers = true)]
    yaw: f32,
    /// Camera height angle in degrees; 90 looks straight down
    #[arg(long, default_value_t = 50.0, allow_negative_numbers = true)]
    pitch: f32,
    /// Only the areas within this many metres of the point
    #[arg(long, value_name = "METRES")]
    radius: Option<f32>,
    /// Leave out buildings, dungeon blocks, trees and effects
    #[arg(long)]
    no_objects: bool,
    /// Leave out the effects
    #[arg(long)]
    no_effects: bool,
    /// Draw the buildings' floors (the height planes characters stand on)
    /// in magenta over them
    #[arg(long, conflicts_with = "no_objects")]
    floors: bool,
    /// Seconds the map's effects have played when the picture is taken
    #[arg(long, default_value_t = 3.0)]
    effect_time: f32,
    /// Draw the environment's fog (it hides everything past 100–200 m)
    #[arg(long)]
    pub(crate) fog: bool,
    /// Centimetres one repeat of a terrain texture covers at scale 1
    #[arg(long, default_value_t = TEXTURE_SPAN, hide = true)]
    pub(crate) texture_span: f32,
    /// Write a PNG instead of opening a window
    #[arg(long, value_name = "FILE")]
    pub(crate) screenshot: Option<PathBuf>,
    /// Size of the picture, WIDTHxHEIGHT
    #[arg(long, default_value = "1024x768", value_parser = crate::view::parse_size)]
    pub(crate) size: (u32, u32),
    /// Use a software adapter (no GPU needed; slower)
    #[arg(long)]
    software: bool,
}

fn parse_point(text: &str) -> Result<(f32, f32), String> {
    let (x, y) = text
        .split_once(',')
        .ok_or_else(|| format!("`{text}` is not X,Y"))?;
    let number = |s: &str| {
        s.trim()
            .parse::<f32>()
            .ok()
            .filter(|n| n.is_finite())
            .ok_or_else(|| format!("`{s}` is not a number"))
    };
    Ok((number(x)?, number(y)?))
}

/// The effects placed on a map, read.
pub(crate) type MapEffects = Vec<(Arc<EffectModel>, Mat4)>;

/// Reads the map `name` of `folder` (`parts` of it), its files from disk,
/// and the effect files it places through `library`.
pub(crate) fn read_map(
    folder: &AssetFolder,
    name: &str,
    parts: MapParts,
    library: &mut EffectLibrary,
) -> Result<(LoadedMap, MapEffects)> {
    let mut load = MapLoad::new(name, parts);
    let mut map = loop {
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
            Step::Done(map) => break *map,
        }
    };
    let files = Files::Assets(folder);
    let effects = map
        .effects
        .iter()
        .filter_map(|(path, place)| Some((library.get(&files, path)?, *place)))
        .collect();
    map.notes.append(&mut library.notes);
    Ok((map, effects))
}

/// A map's sound spots, to play.
pub(crate) fn sound_spots(sounds: &[MapSound]) -> Vec<SoundSpot> {
    sounds
        .iter()
        .map(|spot| SoundSpot {
            position: spot.position,
            sound: spot.sound.clone(),
            falloff: m2_audio::Falloff::spot(spot.range, spot.full),
        })
        .collect()
}

/// Reads the map the arguments name: its areas (within `--radius` of
/// `--at`, if given), its texture set, its environment, the models of its
/// buildings and its effects (read into the library returned with it); with
/// `--floors`, the floors as a model of their own.
pub(crate) fn load(args: &MapArgs) -> Result<(LoadedMap, MapEffects, EffectLibrary)> {
    let to_cm = |metres: f32| metres * 100.0;
    let parts = MapParts {
        focus: args.at.map(|(x, y)| (to_cm(x), to_cm(y))),
        radius: args.radius.map(to_cm),
        objects: !args.no_objects,
        effects: !args.no_effects,
    };
    let mut library = EffectLibrary::default();
    let folder = AssetFolder::new(&args.assets);
    let (mut map, effects) = read_map(&folder, &args.map, parts, &mut library)?;
    if args.floors {
        let (part, textures) = map.floors.part(FLOOR_COLOUR)?;
        map.models.push(LoadedModel {
            parts: vec![(part, textures)],
        });
        map.objects.push((map.models.len() - 1, Mat4::IDENTITY));
        println!(
            "floors: {} triangles of {} objects",
            map.floors.len(),
            map.floored
        );
    }
    Ok((map, effects, library))
}

/// The colour `--floors` draws floors in.
const FLOOR_COLOUR: [u8; 4] = [255, 0, 255, 255];

/// The camera from the arguments: around `--at` (or the middle of the map),
/// `--distance` away (or far enough for the whole map).
pub(crate) fn camera(args: &MapArgs, map: &LoadedMap, aspect: f32) -> Result<Camera> {
    Viewpoint {
        at: args.at,
        above: args.above,
        distance: args.distance,
        yaw: args.yaw,
        pitch: args.pitch,
    }
    .camera(map, aspect)
}

/// Runs `view map`.
pub fn view_map(args: MapArgs) -> Result<ExitCode> {
    let (map, effects, mut library) = load(&args)?;
    for note in &map.notes {
        eprintln!("note: {note}");
    }
    let options = GpuOptions {
        software: args.software,
        ..GpuOptions::default()
    };
    match &args.screenshot {
        Some(out) => {
            let (width, height) = args.size;
            let gpu = Gpu::headless(options)?;
            let renderer =
                Renderer::new(&gpu, OFFSCREEN_FORMAT, gpu.sample_count(OFFSCREEN_FORMAT))?;
            let uploaded = GpuMap::upload(&gpu, &renderer, &map, args.texture_span)?;
            let mut textures = Vec::new();
            upload_pending(&gpu, &renderer, &mut library, &mut textures)?;
            let target = Offscreen::new(&gpu, &renderer, width, height)?;
            let camera = camera(&args, &map, width as f32 / height as f32)?;
            let scene = m2_scene::scene(&map, camera, args.fog);
            let areas: Vec<&GpuArea> = uploaded.areas.iter().collect();
            let parts: Vec<&GpuPart> = uploaded.parts.iter().collect();
            let placed = PlacedEffects::new(&effects, args.effect_time.max(0.0));
            let mut geometry = EffectGeometry::default();
            placed.draw(&camera.view(), camera.target, f32::INFINITY, &mut geometry);
            let gpu_effects = renderer.upload_effects(&gpu, &geometry)?;
            let world = World {
                effects: Some(&gpu_effects),
                effect_textures: &textures,
                // The clouds where they are when the effects are drawn.
                seconds: args.effect_time.max(0.0),
                ..uploaded.world(&areas, &parts)
            };
            let image = target.render_world(&gpu, &renderer, &scene, &world)?;
            std::fs::write(out, m2_render::png::encode(&image)?)
                .with_context(|| format!("writing {}", out.display()))?;
            println!(
                "wrote {} ({width}×{height}: {} areas, {} objects, {} effects) with {}",
                out.display(),
                map.areas.len(),
                map.objects.len(),
                placed.len(),
                gpu.adapter_name()
            );
        }
        None => crate::window::run_map(&args, map, effects, library, options)?,
    }
    Ok(ExitCode::SUCCESS)
}
