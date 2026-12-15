//! Models read for drawing: a model's parts with their textures, and its
//! animations, from an asset folder or from loose files on disk ([`Files`]).
//! The game's actors read theirs here, and so does `openm2 view model`.

use std::borrow::Cow;
use std::collections::BTreeMap;

use anyhow::{Context, Result, bail};
use m2_assets::AssetStore;
use m2_assets::folder::resolve;
use m2_formats::dds::Dds;
use m2_formats::gltf::Gltf;
use m2_formats::gr2::Gr2;
use m2_formats::gr2::model::Gr2File;
use m2_formats::model::{Animation, Model, Texture};
use m2_formats::script::race::{PartEntry, PartList};
use m2_formats::tga::Tga;
use m2_render::{Part, TextureData};

/// Bytes from a name typed on the command line: `\xNN` and `\\` are
/// unescaped, as `ls` prints them.
pub fn name_bytes(name: &str) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut rest = name.as_bytes();
    while let Some((&byte, tail)) = rest.split_first() {
        rest = tail;
        if byte != b'\\' {
            out.push(byte);
            continue;
        }
        match rest {
            [b'x', high, low, tail @ ..] => {
                let hex = [*high, *low];
                let text = std::str::from_utf8(&hex).ok();
                let value = text.and_then(|t| u8::from_str_radix(t, 16).ok());
                out.push(value.with_context(|| format!("bad escape in `{name}`"))?);
                rest = tail;
            }
            [b'\\', tail @ ..] => {
                out.push(b'\\');
                rest = tail;
            }
            // A lone backslash is a path separator.
            _ => out.push(b'\\'),
        }
    }
    Ok(out)
}

/// Where models, textures, effects and sounds are read from: an asset
/// folder's files ([`Assets`], the game's), or loose files on disk
/// (`openm2 view model`'s, in `m2-cli`). Effects are read through
/// [`ReadAsset`](m2_scene::ReadAsset), from an asset folder only.
///
/// An asset folder's files may come late (a web page's store):
/// [`ReadAsset::late`](m2_scene::ReadAsset::late) counts the reads that
/// found theirs not read yet. What the game reads and keeps (a model, an
/// effect, a sound, a picture) is kept only when the count did not move
/// while it was read; otherwise it is read again at a later frame, and
/// no note says it failed.
pub trait Files: m2_scene::ReadAsset {
    /// The file at `path`, as paths are shown: a path of the asset folder
    /// (bytes escaped as `\xNN`), or on disk.
    fn read(&self, path: &str) -> Result<Vec<u8>>;

    /// The file at a path as bytes: a path of an asset folder (UTF-8), or
    /// on disk.
    fn read_bytes(&self, path: &[u8]) -> Result<Vec<u8>>;

    /// True if there is a file at a path ([`Self::read_bytes`]).
    fn has(&self, path: &[u8]) -> bool;

    /// True if there is a file at `path` (as [`Self::read`] takes it).
    fn exists(&self, path: &str) -> bool;

    /// The paths to try for a texture that the model at `model` names.
    fn texture_candidates(&self, model: &str, texture: &[u8]) -> Vec<String>;

    /// The asset folder's files, if these are an asset folder's: actors,
    /// motions, flying effects and the minimap are read only from one.
    fn store(&self) -> Option<&dyn AssetStore>;

    /// A text file ([`Self::read`]).
    fn read_text(&self, path: &str) -> Result<String> {
        String::from_utf8(self.read(path)?).with_context(|| format!("{path} is not UTF-8 text"))
    }
}

/// An asset folder's files, wherever they are kept ([`AssetStore`]).
#[derive(Clone, Copy)]
pub struct Assets<'a>(pub &'a dyn AssetStore);

impl m2_scene::ReadAsset for Assets<'_> {
    fn read_asset(&self, path: &str) -> std::result::Result<Cow<'_, [u8]>, String> {
        self.0.read(path).map(Cow::Owned).map_err(|e| e.to_string())
    }

    fn late(&self) -> u64 {
        self.0.late()
    }
}

impl Files for Assets<'_> {
    fn read(&self, path: &str) -> Result<Vec<u8>> {
        self.0
            .read(&asset_path(path)?)
            .with_context(|| format!("reading {path}"))
    }

    fn read_bytes(&self, path: &[u8]) -> Result<Vec<u8>> {
        let path = std::str::from_utf8(path)
            .with_context(|| format!("{} is not UTF-8", path.escape_ascii()))?;
        self.0.read(path).with_context(|| format!("reading {path}"))
    }

    fn has(&self, path: &[u8]) -> bool {
        std::str::from_utf8(path).is_ok_and(|p| self.0.exists(p))
    }

    fn exists(&self, path: &str) -> bool {
        asset_path(path).is_ok_and(|p| self.0.exists(&p))
    }

    /// Relative to the model, as every reference in an asset folder is.
    fn texture_candidates(&self, model: &str, texture: &[u8]) -> Vec<String> {
        asset_path(model)
            .ok()
            .and_then(|model| resolve(&model, &String::from_utf8_lossy(texture)).ok())
            .into_iter()
            .collect()
    }

    fn store(&self) -> Option<&dyn AssetStore> {
        Some(self.0)
    }
}

/// A path of an asset folder, from text that may escape bytes as `\xNN`
/// (as game paths are shown).
fn asset_path(text: &str) -> Result<String> {
    String::from_utf8(name_bytes(text)?).with_context(|| format!("`{text}` is not UTF-8"))
}

/// A part with its textures, read and decoded.
pub struct LoadedPart {
    /// The model, ready to draw.
    pub part: Part,
    /// Its textures in the order the part names them; `None` for one not
    /// found or not read.
    pub textures: Vec<Option<TextureData>>,
}

/// A model to draw, and the textures it uses instead of its own.
pub struct PartSpec {
    /// The model file: a path in the asset folder, or on disk.
    pub path: String,
    /// Texture file name (lowercase) and the texture drawn instead.
    pub skins: Vec<(String, String)>,
}

impl PartSpec {
    /// The model at `path` with its own textures.
    pub fn plain(path: &str) -> Self {
        Self {
            path: path.to_owned(),
            skins: Vec::new(),
        }
    }

    /// A shape or hair style of a model script.
    pub fn from_script(list: &PartList, entry: &PartEntry) -> Self {
        let skins = entry
            .skins
            .iter()
            .filter_map(|skin| {
                let target = skin.target.as_ref()?;
                Some((
                    file_name(&skin.source.to_string()),
                    list.resolve(entry, target).escape_ascii().to_string(),
                ))
            })
            .collect();
        Self {
            path: list.resolve(entry, &entry.model).escape_ascii().to_string(),
            skins,
        }
    }
}

/// The file name of a path, lowercase.
pub fn file_name(path: &str) -> String {
    path.rsplit(['\\', '/'])
        .next()
        .unwrap_or(path)
        .to_ascii_lowercase()
}

/// Reads models and their textures: `overrides` first, then each part's
/// skins, then the textures the model names.
pub fn load_parts(
    files: &dyn Files,
    specs: &[PartSpec],
    overrides: &[(String, String)],
    notes: &mut Vec<String>,
) -> Result<Vec<LoadedPart>> {
    let mut parts = Vec::new();
    for spec in specs {
        let path = &spec.path;
        let (model, embedded) = read_model(files, path)?;
        let part = Part::from_model(&model).with_context(|| format!("drawing {path}"))?;
        let mut textures = Vec::new();
        for texture in &part.textures {
            let shown = texture.file.to_string();
            // --texture first, then the script's skins, then the model's own.
            let replacement = overrides
                .iter()
                .chain(&spec.skins)
                .find(|(n, _)| *n == file_name(&shown))
                .map(|(_, replacement)| replacement);
            let stored = texture.embedded.and_then(|image| embedded.get(&image));
            if let (Some(bytes), None) = (stored, replacement) {
                match TextureData::from_png(bytes) {
                    Ok(data) => textures.push(Some(data.with_alpha(texture.alpha))),
                    Err(error) => {
                        notes.push(format!("{path}: image {shown}: {error:#}"));
                        textures.push(None);
                    }
                }
                continue;
            }
            let candidates = files.texture_candidates(path, texture.file.as_bytes());
            let own = || candidates.iter().find(|c| files.exists(c));
            let found = match replacement {
                Some(replacement) if files.exists(replacement) => Some(replacement),
                Some(replacement) => {
                    notes.push(format!(
                        "texture not found: {replacement} (instead of {shown}); using the model's own"
                    ));
                    own()
                }
                None => own(),
            };
            let Some(found) = found else {
                notes.push(format!(
                    "texture not found: {shown} (tried {})",
                    candidates.join(", ")
                ));
                textures.push(None);
                continue;
            };
            match read_texture(files, found) {
                Ok(data) => textures.push(Some(data.with_alpha(texture.alpha))),
                Err(error) => {
                    notes.push(format!("texture {found}: {error:#}"));
                    textures.push(None);
                }
            }
        }
        parts.push(LoadedPart { part, textures });
    }
    Ok(parts)
}

/// The GR2 file at `path`, read.
pub fn read_gr2(files: &dyn Files, path: &str) -> Result<Gr2File> {
    let bytes = files.read(path)?;
    let gr2 = Gr2::parse(&bytes).with_context(|| format!("reading {path}"))?;
    Gr2File::read(&gr2).with_context(|| format!("reading {path}"))
}

/// The first model of a GR2 or glTF file, with the images a glTF file holds
/// for it (by their index in the file).
pub fn read_model(files: &dyn Files, path: &str) -> Result<(Model, BTreeMap<usize, Vec<u8>>)> {
    if path.to_ascii_lowercase().ends_with(".glb") {
        let bytes = files.read(path)?;
        let gltf = Gltf::parse(&bytes).with_context(|| format!("reading {path}"))?;
        let model = gltf.model(0).with_context(|| format!("reading {path}"))?;
        let mut images = BTreeMap::new();
        for image in model.textures.iter().filter_map(|t: &Texture| t.embedded) {
            let png = gltf
                .embedded_image(image)
                .with_context(|| format!("reading {path}"))?;
            images.insert(image, png.to_vec());
        }
        return Ok((model, images));
    }
    let file = read_gr2(files, path)?;
    let model = file
        .model(0)
        .with_context(|| format!("{path} has no model"))?;
    Ok((model, BTreeMap::new()))
}

/// The first animation of a GR2 or glTF file.
pub fn read_animation(files: &dyn Files, path: &str) -> Result<Animation> {
    let animation = if path.to_ascii_lowercase().ends_with(".glb") {
        let bytes = files.read(path)?;
        let gltf = Gltf::parse(&bytes).with_context(|| format!("reading {path}"))?;
        gltf.animations()
            .with_context(|| format!("reading {path}"))?
            .into_iter()
            .next()
    } else {
        read_gr2(files, path)?
            .animations
            .first()
            .map(|a| a.to_animation())
    };
    animation.with_context(|| format!("{path} holds no animation"))
}

fn read_texture(files: &dyn Files, path: &str) -> Result<TextureData> {
    let bytes = files.read(path)?;
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".dds") {
        Ok(TextureData::from_dds(&Dds::parse(&bytes)?)?)
    } else if lower.ends_with(".tga") {
        Ok(TextureData::from_tga(&Tga::parse(&bytes)?)?)
    } else if lower.ends_with(".png") {
        Ok(TextureData::from_png(&bytes)?)
    } else {
        bail!("only .dds, .tga and .png textures are read")
    }
}
