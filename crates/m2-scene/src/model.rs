//! glTF files' models (`.glb`, `docs/specs/formats/gltf.md`): read into
//! parts with where each texture comes from ([`ModelFile`]), then built
//! once their textures' files are there ([`LoadedModel`]).

use anyhow::{Context, Result};
use m2_assets::folder::resolve;
use m2_formats::gltf::Gltf;
use m2_render::{Part, TextureData};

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

/// A glTF file's models, ready to build once their textures are there.
#[derive(Debug, Clone)]
pub struct ModelFile {
    /// Each of its models (scenes) that has meshes, as a part, with where
    /// each of the part's textures comes from, in their order.
    pub parts: Vec<(Part, Vec<TextureSource>)>,
    /// The triangles of its floors (height planes), in its own space.
    pub floors: Vec<[[f32; 3]; 3]>,
}

impl ModelFile {
    /// Reads the glTF file at `path` in the asset folder: every model that
    /// has meshes, where each of its textures comes from (stored in the
    /// file, or a reference relative to it or from the folder's root), and
    /// its floors.
    pub fn read(path: &str, bytes: &[u8]) -> Result<Self> {
        let gltf = Gltf::parse(bytes).with_context(|| format!("reading {path}"))?;
        let mut parts = Vec::new();
        for index in 0..gltf.model_count() {
            let model = gltf
                .model(index)
                .with_context(|| format!("reading {path}"))?;
            if model.meshes.is_empty() {
                continue;
            }
            let part = Part::from_model(&model).with_context(|| format!("drawing {path}"))?;
            let sources = part
                .textures
                .iter()
                .map(|texture| {
                    if let Some(image) = texture.embedded {
                        return match gltf.embedded_image(image) {
                            Ok(png) => TextureSource::Embedded(png.to_vec()),
                            Err(error) => TextureSource::Missing(error.to_string()),
                        };
                    }
                    match resolve(path, &String::from_utf8_lossy(texture.file.as_bytes())) {
                        Ok(file) => TextureSource::File(file),
                        Err(why) => TextureSource::Missing(why),
                    }
                })
                .collect();
            parts.push((part, sources));
        }
        let floors = gltf
            .floors()
            .with_context(|| format!("reading {path}'s floors"))?;
        Ok(Self { parts, floors })
    }

    /// The files of the asset folder its textures come from, each as often
    /// as a texture names it.
    pub fn texture_files(&self) -> impl Iterator<Item = &str> {
        self.parts
            .iter()
            .flat_map(|(_, sources)| sources)
            .filter_map(|source| match source {
                TextureSource::File(file) => Some(file.as_str()),
                _ => None,
            })
    }

    /// The model, its textures made by `texture` from where each comes
    /// from; `None` draws white. `notes` says why a texture is missing.
    pub fn build(
        self,
        path: &str,
        notes: &mut Vec<String>,
        mut texture: impl FnMut(TextureSource) -> Result<TextureData>,
    ) -> LoadedModel {
        let parts = self
            .parts
            .into_iter()
            .map(|(part, sources)| {
                let textures = part
                    .textures
                    .iter()
                    .zip(sources)
                    .map(|(name, source)| {
                        let made = match source {
                            TextureSource::Missing(why) => Err(anyhow::Error::msg(why)),
                            source => texture(source),
                        };
                        match made {
                            Ok(data) => Some(data.with_alpha(name.alpha)),
                            Err(error) => {
                                notes.push(format!("{path}: texture {}: {error:#}", name.file));
                                None
                            }
                        }
                    })
                    .collect();
                (part, textures)
            })
            .collect();
        LoadedModel { parts }
    }
}

/// A model, read once and drawn wherever it is placed: its parts, each with
/// its textures (`None` draws white).
#[derive(Debug, Clone, Default)]
pub struct LoadedModel {
    /// Its parts and their textures.
    pub parts: Vec<(Part, Vec<Option<TextureData>>)>,
}
