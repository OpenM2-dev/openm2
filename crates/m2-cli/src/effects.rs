//! `openm2 view effect`, which plays an effect file of an asset folder
//! (read with `m2_scene::EffectLibrary`) and draws moments of it into a PNG.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result, bail};
use clap::Args;
use glam::{Mat4, Vec3};
use m2_assets::AssetFolder;
use m2_assets::fly_file::FLY_SUFFIX;
use m2_client::cli::parse_size;
use m2_client::parts::{Assets, Files, name_bytes};
use m2_client::world_effects::WorldEffects;
use m2_formats::RgbaImage;
use m2_render::renderer::OFFSCREEN_FORMAT;
use m2_render::{
    Bounds, Camera, EffectGeometry, EffectInstance, EffectModel, Gpu, GpuOptions, Offscreen,
    Renderer, Scene, World,
};
use m2_scene::effects::{EffectLibrary, upload_pending};

/// Seconds per step when an effect is played for a picture.
pub(crate) const STEP: f32 = 1.0 / 60.0;
/// Most moments one picture may hold.
const MAX_FRAMES: u32 = 64;
/// Largest picture side, in pixels.
const MAX_SIDE: u32 = 4096;

/// `openm2 view effect`
#[derive(Debug, Args)]
pub struct EffectArgs {
    /// The effect file's path in the asset folder (.effect.toml), or a
    /// flying effect's (.fly.toml), flown at a target
    path: String,
    /// The asset folder (docs/specs/assets.md)
    #[arg(long, value_name = "DIR")]
    assets: PathBuf,
    /// Write a PNG (a window is not available for effects yet)
    #[arg(long, value_name = "FILE")]
    screenshot: PathBuf,
    /// The moment drawn, in seconds after the effect starts
    #[arg(long, default_value_t = 0.3)]
    time: f32,
    /// This many moments in a grid, spread over --duration seconds
    #[arg(long, default_value_t = 1)]
    frames: u32,
    /// With --frames: the seconds the moments are spread over
    #[arg(long, default_value_t = 1.0)]
    duration: f32,
    /// Size of the picture (of each moment with --frames), WIDTHxHEIGHT
    #[arg(long, default_value = "512x512", value_parser = parse_size)]
    size: (u32, u32),
    /// Camera angle around the effect in degrees; 0 looks from the front
    /// (from −Y)
    #[arg(long, default_value_t = 0.0, allow_negative_numbers = true)]
    yaw: f32,
    /// Camera height angle in degrees
    #[arg(long, default_value_t = 20.0, allow_negative_numbers = true)]
    pitch: f32,
    /// Distance from the camera to the effect's centre in metres (default:
    /// framing its bounding sphere)
    #[arg(long)]
    distance: Option<f32>,
    /// The randomness: the same seed plays the effect the same way
    #[arg(long, default_value_t = 1)]
    seed: u64,
    /// A flying effect's target: this many metres ahead (−Y) of where it
    /// leaves, both 1 m up
    #[arg(long, default_value_t = 10.0)]
    target: f32,
    /// Use a software adapter (no GPU needed; slower)
    #[arg(long)]
    software: bool,
}

/// Runs `view effect`.
pub fn view_effect(args: EffectArgs) -> Result<ExitCode> {
    if args.frames == 0 || args.frames > MAX_FRAMES {
        bail!("--frames must be from 1 to {MAX_FRAMES}");
    }
    let (width, height) = args.size;
    let columns = (args.frames as f32).sqrt().ceil() as u32;
    let rows = args.frames.div_ceil(columns);
    if width * columns > MAX_SIDE || height * rows > MAX_SIDE {
        bail!(
            "the grid of {columns}×{rows} moments is over {MAX_SIDE} pixels; use a smaller --size"
        );
    }
    let folder = AssetFolder::new(&args.assets);
    let files = Assets(&folder);
    let path = name_bytes(&args.path)?;
    if args.path.to_ascii_lowercase().ends_with(FLY_SUFFIX) {
        return view_flight(&args, &files, &path, (width, height), (columns, rows));
    }
    let mut library = EffectLibrary::default();
    let model = library.get(&files, &path);
    for note in &library.notes {
        eprintln!("note: {note}");
    }
    let model = model.with_context(|| format!("reading {}", args.path))?;
    let times: Vec<f32> = if args.frames == 1 {
        vec![args.time.max(0.0)]
    } else {
        (0..args.frames)
            .map(|k| args.duration.max(0.0) * (k + 1) as f32 / args.frames as f32)
            .collect()
    };

    let gpu = Gpu::headless(GpuOptions {
        software: args.software,
        ..GpuOptions::default()
    })?;
    let renderer = Renderer::new(&gpu, OFFSCREEN_FORMAT, gpu.sample_count(OFFSCREEN_FORMAT))?;
    let mut textures = Vec::new();
    upload_pending(&gpu, &renderer, &mut library, &mut textures)?;
    let target = Offscreen::new(&gpu, &renderer, width, height)?;

    let radius = model
        .data
        .bounding_radius
        .filter(|r| *r > 1.0)
        .unwrap_or(150.0);
    let centre = Vec3::from(
        model
            .data
            .bounding_centre
            .unwrap_or([0.0, 0.0, radius * 0.5]),
    );
    let mut camera = Camera::framing(
        Bounds {
            min: centre - Vec3::splat(radius),
            max: centre + Vec3::splat(radius),
        },
        args.yaw.to_radians(),
        args.pitch.to_radians(),
        width as f32 / height as f32,
    );
    if let Some(metres) = args.distance {
        camera.distance = metres * 100.0;
    }
    let mut scene = Scene::new(camera);
    scene.background = [0.1, 0.11, 0.13, 1.0];

    let place = Mat4::IDENTITY;
    let mut instance = EffectInstance::new(&model, args.seed);
    let mut sheet = RgbaImage::filled(width * columns, height * rows, [26, 28, 33, 255])?;
    let mut geometry = EffectGeometry::default();
    for (k, &time) in (0u32..).zip(&times) {
        while instance.age() + STEP * 0.5 < time {
            instance.advance(&model, STEP, place);
        }
        geometry.clear();
        instance.draw(&model, place, &camera.view(), &mut geometry);
        let effects = renderer.upload_effects(&gpu, &geometry)?;
        let image = target.render_world(
            &gpu,
            &renderer,
            &scene,
            &World {
                effects: Some(&effects),
                effect_textures: &textures,
                ..World::default()
            },
        )?;
        sheet.blit(&image, k % columns * width, k / columns * height);
    }
    std::fs::write(&args.screenshot, m2_render::png::encode(&sheet)?)
        .with_context(|| format!("writing {}", args.screenshot.display()))?;
    report(&args.screenshot, &sheet, &times, &instance, &model, &gpu);
    Ok(ExitCode::SUCCESS)
}

/// `view effect` of a flying effect: it leaves 1 m up and flies at a
/// target `--target` metres ahead, as `play` flies it; moments of its
/// flight in a grid, seen from its side.
fn view_flight(
    args: &EffectArgs,
    files: &dyn Files,
    path: &[u8],
    (width, height): (u32, u32),
    (columns, rows): (u32, u32),
) -> Result<ExitCode> {
    const TARGET: u32 = 1;
    let from = Vec3::new(0.0, 0.0, 100.0);
    let aim = Vec3::new(0.0, -args.target.max(0.1) * 100.0, 100.0);
    let mut world = WorldEffects::default();
    let launched = world.launch(files, path, from, TARGET);
    for note in &world.library.notes {
        eprintln!("note: {note}");
    }
    if !launched {
        bail!("reading {}", args.path);
    }
    let times: Vec<f32> = if args.frames == 1 {
        vec![args.time.max(0.0)]
    } else {
        (0..args.frames)
            .map(|k| args.duration.max(0.0) * (k + 1) as f32 / args.frames as f32)
            .collect()
    };
    let gpu = Gpu::headless(GpuOptions {
        software: args.software,
        ..GpuOptions::default()
    })?;
    let renderer = Renderer::new(&gpu, OFFSCREEN_FORMAT, gpu.sample_count(OFFSCREEN_FORMAT))?;
    let mut textures = Vec::new();
    upload_pending(&gpu, &renderer, &mut world.library, &mut textures)?;
    let target = Offscreen::new(&gpu, &renderer, width, height)?;
    let centre = (from + aim) * 0.5;
    let reach = from.distance(aim) * 0.5 + 300.0;
    // The path with a metre and a half around it.
    let margin = Vec3::splat(150.0);
    let mut camera = Camera::framing(
        Bounds {
            min: from.min(aim) - margin,
            max: from.max(aim) + margin,
        },
        (args.yaw + 90.0).to_radians(),
        args.pitch.to_radians(),
        width as f32 / height as f32,
    );
    if let Some(metres) = args.distance {
        camera.distance = metres * 100.0;
    }
    let mut scene = Scene::new(camera);
    scene.background = [0.1, 0.11, 0.13, 1.0];
    let mut sheet = RgbaImage::filled(width * columns, height * rows, [26, 28, 33, 255])?;
    let mut geometry = EffectGeometry::default();
    let mut age = 0.0;
    let mut landed = None;
    for (k, &time) in (0u32..).zip(&times) {
        while age + STEP * 0.5 < time {
            world.fly(files, STEP, &[(TARGET, aim)]);
            world.advance(STEP, centre, reach * 4.0, &[]);
            age += STEP;
            if landed.is_none() && world.flying() == 0 {
                landed = Some(age);
            }
        }
        upload_pending(&gpu, &renderer, &mut world.library, &mut textures)?;
        geometry.clear();
        world.draw(&camera.view(), centre, reach * 4.0, &mut geometry);
        let effects = renderer.upload_effects(&gpu, &geometry)?;
        let image = target.render_world(
            &gpu,
            &renderer,
            &scene,
            &World {
                effects: Some(&effects),
                effect_textures: &textures,
                ..World::default()
            },
        )?;
        sheet.blit(&image, k % columns * width, k / columns * height);
    }
    std::fs::write(&args.screenshot, m2_render::png::encode(&sheet)?)
        .with_context(|| format!("writing {}", args.screenshot.display()))?;
    println!(
        "wrote {} ({}×{}, {} moments up to {:.2} s; {}) with {}",
        args.screenshot.display(),
        sheet.width(),
        sheet.height(),
        times.len(),
        times.last().copied().unwrap_or_default(),
        match landed {
            Some(at) => format!(
                "it reached its target {:.1} m away after {at:.2} s",
                args.target
            ),
            None => "still flying".to_owned(),
        },
        gpu.adapter_name()
    );
    Ok(ExitCode::SUCCESS)
}

fn report(
    out: &Path,
    sheet: &RgbaImage,
    times: &[f32],
    instance: &EffectInstance,
    model: &EffectModel,
    gpu: &Gpu,
) {
    let what = match times {
        [time] => format!("t = {time:.2} s"),
        _ => format!(
            "{} moments up to {:.2} s, left to right, top to bottom",
            times.len(),
            times.last().copied().unwrap_or_default()
        ),
    };
    println!(
        "wrote {} ({}×{}, {what}; {} particles alive at the end{}) with {}",
        out.display(),
        sheet.width(),
        sheet.height(),
        instance.particle_count(),
        if instance.finished(model) {
            ", finished"
        } else {
            ""
        },
        gpu.adapter_name()
    );
}
