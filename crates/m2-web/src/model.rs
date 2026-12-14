//! A model file read into a part, where each of its textures comes from,
//! and the addresses the page fetches them from.

use anyhow::{Context, Result};
use m2_assets::folder::resolve;
use m2_formats::gltf::Gltf;
use m2_render::{Bounds, Part, Pose};

/// Where the page finds the asset folder: `assets/` beside it.
pub const ASSETS: &str = "assets/";

/// Where a texture's picture comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextureSource {
    /// A PNG stored in the model's file.
    Embedded(Vec<u8>),
    /// A PNG of the asset folder, by its path there.
    File(String),
    /// None: the texture draws white, and this says why.
    Missing(String),
}

/// A model, ready to upload once its textures are there.
#[derive(Debug, Clone)]
pub struct ModelFile {
    /// The file's first model, its meshes one after another.
    pub part: Part,
    /// Where each of the part's textures comes from, in their order.
    pub textures: Vec<TextureSource>,
}

/// The path the page's `?model=` names, as a path in the asset folder:
/// from its root, with or without a leading `/`. Refused when it would
/// leave the folder.
pub fn model_path(requested: &str) -> Result<String, String> {
    resolve("", requested)
}

/// Reads the glTF file (`.glb`) at `path` in the asset folder: its first
/// model, and where each of its textures comes from (a reference relative
/// to the file, or from the folder's root).
pub fn read(path: &str, bytes: &[u8]) -> Result<ModelFile> {
    let gltf = Gltf::parse(bytes).with_context(|| format!("reading {path}"))?;
    let model = gltf.model(0).with_context(|| format!("reading {path}"))?;
    let part = Part::from_model(&model).with_context(|| format!("drawing {path}"))?;
    let textures = model
        .textures
        .iter()
        .map(|texture| {
            if let Some(image) = texture.embedded {
                return match gltf.embedded_image(image) {
                    Ok(png) => TextureSource::Embedded(png.to_vec()),
                    Err(error) => TextureSource::Missing(format!("{path}: image {image}: {error}")),
                };
            }
            match resolve(path, &String::from_utf8_lossy(texture.file.as_bytes())) {
                Ok(file) => TextureSource::File(file),
                Err(why) => TextureSource::Missing(format!("texture {why}")),
            }
        })
        .collect();
    Ok(ModelFile { part, textures })
}

/// The box around a part in its rest pose; `None` for a part without
/// vertices.
pub fn rest_bounds(part: &Part) -> Option<Bounds> {
    part.bounds(&Pose::rest(&part.skeleton).palette(&part.skeleton))
}

/// The address of a file of the asset folder, relative to the page: each
/// name percent-encoded (asset paths have spaces, `ymir work/…`).
pub fn asset_url(path: &str) -> String {
    let mut url = String::from(ASSETS);
    for (i, name) in path.split('/').enumerate() {
        if i > 0 {
            url.push('/');
        }
        for byte in name.bytes() {
            if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
                url.push(char::from(byte));
            } else {
                url.push_str(&format!("%{byte:02X}"));
            }
        }
    }
    url
}
