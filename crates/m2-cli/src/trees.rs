//! `openm2 view tree`: openm2's trees grown from their recipes, the
//! built-in ones (`m2_scene::trees`) or a file of them. What is grown and
//! why is in `docs/specs/render.md`, "Maps: trees".

use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use clap::{Args, ValueEnum};
use glam::Vec3;
use m2_client::cli::{MAX_SIDE, parse_size};
use m2_formats::RgbaImage;
use m2_render::renderer::OFFSCREEN_FORMAT;
use m2_render::tree_texture::textures;
use m2_render::{
    Bounds, Camera, Gpu, GpuOptions, Offscreen, Part, Renderer, Scene, Season, TreeBook, grow,
};
use m2_scene::trees::{built_in, seed_of};

/// Most trees one `view tree` picture may hold.
const MAX_VARIANTS: u32 = 16;

/// A season on the command line.
#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum SeasonArg {
    Summer,
    Fall,
    Winter,
    Flowers,
}

impl From<SeasonArg> for Season {
    fn from(season: SeasonArg) -> Self {
        match season {
            SeasonArg::Summer => Season::Summer,
            SeasonArg::Fall => Season::Fall,
            SeasonArg::Winter => Season::Winter,
            SeasonArg::Flowers => Season::Flowers,
        }
    }
}

/// `openm2 view tree`
#[derive(Debug, Args)]
pub struct TreeArgs {
    /// A recipe's name, or a tree file's name whose words pick the recipe
    /// and the season (`x_beech_fall.spt`)
    name: String,
    /// The season, instead of the one the name picks
    #[arg(long, value_enum)]
    season: Option<SeasonArg>,
    /// The first tree's seed; the next trees take the next numbers
    #[arg(long, default_value_t = 1)]
    seed: u64,
    /// This many trees of the recipe, in a grid
    #[arg(long, default_value_t = 1)]
    variants: u32,
    /// Recipes from this file instead of the built-in ones (RON, like
    /// crates/m2-scene/trees.ron)
    #[arg(long, value_name = "FILE")]
    trees: Option<PathBuf>,
    /// The PNG to write
    #[arg(long, value_name = "FILE")]
    screenshot: PathBuf,
    /// Size of the picture (of each tree with --variants), WIDTHxHEIGHT
    #[arg(long, default_value = "512x512", value_parser = parse_size)]
    size: (u32, u32),
    /// Camera angle around the tree in degrees
    #[arg(long, default_value_t = 0.0, allow_negative_numbers = true)]
    yaw: f32,
    /// Camera height angle in degrees; 90 looks straight down
    #[arg(long, default_value_t = 10.0, allow_negative_numbers = true)]
    pitch: f32,
    /// Camera distance in metres, instead of framing the trees
    #[arg(long)]
    distance: Option<f32>,
    /// Use a software adapter (no GPU needed; slower)
    #[arg(long)]
    software: bool,
}

/// The box around a part's vertices.
fn bounds(part: &Part) -> Option<Bounds> {
    let mut points = part.vertices.iter().map(|v| Vec3::from(v.position));
    let first = points.next()?;
    Some(points.fold(
        Bounds {
            min: first,
            max: first,
        },
        Bounds::including,
    ))
}

/// Runs `view tree`.
pub fn view_tree(args: TreeArgs) -> Result<ExitCode> {
    if args.variants == 0 || args.variants > MAX_VARIANTS {
        bail!("--variants must be from 1 to {MAX_VARIANTS}");
    }
    let (width, height) = args.size;
    let columns = (args.variants as f32).sqrt().ceil() as u32;
    let rows = args.variants.div_ceil(columns);
    if width * columns > MAX_SIDE || height * rows > MAX_SIDE {
        bail!("the grid of {columns}×{rows} trees is over {MAX_SIDE} pixels; use a smaller --size");
    }
    let book = match &args.trees {
        Some(path) => {
            let text = std::fs::read_to_string(path)
                .with_context(|| format!("reading {}", path.display()))?;
            TreeBook::parse(&text).with_context(|| format!("reading {}", path.display()))?
        }
        None => built_in()?,
    };
    let (name, picked) = if book.recipe(&args.name).is_some() {
        (args.name.clone(), Season::Summer)
    } else {
        let (name, season) = book.pick(args.name.as_bytes());
        eprintln!("`{}` picks `{name}` in {}", args.name, season.name());
        (name.to_owned(), season)
    };
    let season = args.season.map_or(picked, Season::from);
    let recipe = book
        .recipe(&name)
        .with_context(|| format!("no tree recipe `{name}`"))?;

    let seeds: Vec<u64> = (0..u64::from(args.variants))
        .map(|k| args.seed.wrapping_add(k))
        .collect();
    let parts: Vec<Part> = seeds.iter().map(|&s| grow(recipe, season, s)).collect();
    let all = parts
        .iter()
        .filter_map(bounds)
        .reduce(Bounds::union)
        .context("the trees have no vertices")?;

    let gpu = Gpu::headless(GpuOptions {
        software: args.software,
        ..GpuOptions::default()
    })?;
    let renderer = Renderer::new(&gpu, OFFSCREEN_FORMAT, gpu.sample_count(OFFSCREEN_FORMAT))?;
    let textures = textures(recipe, season, seed_of(&name))?;
    let target = Offscreen::new(&gpu, &renderer, width, height)?;
    let mut camera = Camera::framing(
        all,
        args.yaw.to_radians(),
        args.pitch.to_radians(),
        width as f32 / height as f32,
    );
    if let Some(metres) = args.distance {
        camera.distance = metres * 100.0;
    }
    let mut scene = Scene::new(camera);
    scene.background = [0.55, 0.66, 0.78, 1.0];
    let mut sheet = RgbaImage::filled(width * columns, height * rows, [140, 168, 199, 255])?;
    for (k, part) in (0u32..).zip(&parts) {
        let uploaded = renderer.upload(&gpu, part, &textures)?;
        let image = target.render(&gpu, &renderer, &scene, &[&uploaded])?;
        sheet.blit(&image, k % columns * width, k / columns * height);
    }
    std::fs::write(&args.screenshot, m2_render::png::encode(&sheet)?)
        .with_context(|| format!("writing {}", args.screenshot.display()))?;

    let vertices: usize = parts.iter().map(|p| p.vertices.len()).sum();
    let triangles: usize = parts.iter().map(|p| p.indices.len() / 3).sum();
    let seeds = match (seeds.first(), seeds.last()) {
        (Some(first), Some(last)) if first != last => format!("seeds {first} to {last}"),
        _ => format!("seed {}", args.seed),
    };
    println!(
        "wrote {} ({}×{}): `{name}` in {}, {seeds}: {} vertices, {} triangles, up to {:.1} m tall, with {}",
        args.screenshot.display(),
        sheet.width(),
        sheet.height(),
        season.name(),
        vertices / parts.len().max(1),
        triangles / parts.len().max(1),
        all.max.z / 100.0,
        gpu.adapter_name()
    );
    Ok(ExitCode::SUCCESS)
}
