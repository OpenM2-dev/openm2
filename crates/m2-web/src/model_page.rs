//! `?model=PATH`: a model of the asset folder, its textures stored in it
//! or beside it, turning slowly in its rest pose.

use std::collections::HashMap;

use anyhow::{Context, Result, anyhow};
use m2_render::{Camera, GpuPart, Pose, Scene, TextureData};
use m2_scene::{ModelFile, TextureSource};
use web_sys::{HtmlCanvasElement, Window};

use crate::model::rest_bounds;
use crate::page::{Files, Screen, animate, status};

/// How fast the model turns, in radians a second.
const TURN: f32 = 0.4;
/// The camera's height angle, in radians.
const PITCH: f32 = 0.25;

/// Shows the model at `path`, its files read from `files`.
pub(crate) async fn show(
    window: Window,
    canvas: HtmlCanvasElement,
    files: Files,
    path: String,
) -> Result<()> {
    status(&format!("Loading {path}…"));
    let file = ModelFile::read(&path, &files.read(&path).await?)?;
    let mut textures: Vec<String> = file.texture_files().map(str::to_owned).collect();
    textures.sort();
    textures.dedup();
    let fetched: HashMap<String, Option<Vec<u8>>> = textures
        .iter()
        .cloned()
        .zip(files.read_all(&textures).await?)
        .collect();
    let mut notes = Vec::new();
    let model = file.build(&path, &mut notes, |source| match source {
        TextureSource::Embedded(png) => Ok(TextureData::from_png(&png)?),
        TextureSource::File(file) => match fetched.get(&file) {
            Some(Some(png)) => Ok(TextureData::from_png(png)?),
            _ => Err(anyhow!("{file}: no such file in the asset folder")),
        },
        TextureSource::Missing(why) => Err(anyhow!(why)),
    });
    let bounds = rest_bounds(model.parts.iter().map(|(part, _)| part))
        .context("the model has no vertices")?;

    let mut screen = Screen::open(window, canvas).await?;
    let mut parts = Vec::new();
    for (part, textures) in &model.parts {
        let uploaded = screen.renderer.upload(&screen.gpu, part, textures)?;
        let palette = Pose::rest(&part.skeleton).palette(&part.skeleton);
        screen
            .renderer
            .set_palette(&screen.gpu, &uploaded, &palette);
        parts.push(uploaded);
    }
    screen.gpu.check("uploading the model")?;

    notes.insert(
        0,
        format!("{path}, drawn with {}", screen.gpu.adapter_name()),
    );
    status(&notes.join("\n"));
    let mut start = None;
    animate(move |now| {
        screen.fit();
        let start = *start.get_or_insert(now);
        let seconds = ((now - start) / 1000.0) as f32;
        let camera = Camera::framing(bounds, seconds * TURN, PITCH, screen.aspect());
        let Some((frame, view)) = screen.surface.frame(&screen.gpu)? else {
            return Ok(());
        };
        let drawn: Vec<&GpuPart> = parts.iter().collect();
        screen.renderer.draw(
            &screen.gpu,
            &screen.attachments,
            &view,
            &Scene::new(camera),
            &drawn,
        )?;
        screen.surface.present(&screen.gpu, frame);
        Ok(())
    });
    Ok(())
}
