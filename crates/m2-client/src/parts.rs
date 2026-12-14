//! Models read for drawing: a model's parts with their textures, and its
//! animations, from an asset folder or from loose files on disk ([`Files`]).
//! The game's actors read theirs here, and so does `openm2 view model`.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result, bail};
use m2_assets::folder::{AssetFolder, resolve};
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

/// Where model and texture paths are read from.
pub enum Files<'a> {
    /// Paths on disk (`view model`'s loose files).
    Disk,
    /// Paths in an asset folder.
    Assets(&'a AssetFolder),
}

/// Effects are read from an asset folder only.
impl m2_scene::ReadAsset for Files<'_> {
    fn read_asset(&self, path: &str) -> std::result::Result<std::borrow::Cow<'_, [u8]>, String> {
        match self {
            Files::Disk => Err("effects are read from an asset folder".to_owned()),
            Files::Assets(folder) => folder.read_asset(path),
        }
    }
}

impl Files<'_> {
    /// The file at `path`: a path of the asset folder (bytes escaped as
    /// `\xNN`), or on disk.
    pub fn read(&self, path: &str) -> Result<Vec<u8>> {
        match self {
            Files::Disk => std::fs::read(path).with_context(|| format!("reading {path}")),
            Files::Assets(folder) => folder
                .read(&asset_path(path)?)
                .with_context(|| format!("reading {path}")),
        }
    }

    /// Reads the file at a path as bytes: a path of an asset folder
    /// (UTF-8), a path on disk.
    pub fn read_bytes(&self, path: &[u8]) -> Result<Vec<u8>> {
        let shown = || path.escape_ascii().to_string();
        match self {
            Files::Disk => {
                let path = String::from_utf8_lossy(path).into_owned();
                std::fs::read(&path).with_context(|| format!("reading {path}"))
            }
            Files::Assets(folder) => {
                let path = std::str::from_utf8(path)
                    .with_context(|| format!("{} is not UTF-8", shown()))?;
                folder.read(path).with_context(|| format!("reading {path}"))
            }
        }
    }

    /// True if there is a file at a path ([`Self::read_bytes`]).
    pub fn has(&self, path: &[u8]) -> bool {
        match self {
            Files::Disk => Path::new(String::from_utf8_lossy(path).as_ref()).is_file(),
            Files::Assets(folder) => std::str::from_utf8(path).is_ok_and(|p| folder.exists(p)),
        }
    }

    /// The paths to try for a texture that the model at `model` names.
    pub fn texture_candidates(&self, model: &str, texture: &[u8]) -> Vec<String> {
        let gltf = model.to_ascii_lowercase().ends_with(".glb");
        match self {
            // A glTF file's images are paths relative to it.
            Files::Assets(_) => asset_path(model)
                .ok()
                .and_then(|model| resolve(&model, &String::from_utf8_lossy(texture)).ok())
                .into_iter()
                .collect(),
            Files::Disk if gltf => {
                let folder = Path::new(model).parent().unwrap_or(Path::new(""));
                vec![
                    folder
                        .join(String::from_utf8_lossy(texture).as_ref())
                        .to_string_lossy()
                        .into_owned(),
                ]
            }
            Files::Disk => {
                let name = String::from_utf8_lossy(texture);
                let file = name.rsplit(['\\', '/']).next().unwrap_or(&name).to_owned();
                let folder = Path::new(model).parent().unwrap_or(Path::new(""));
                let lower = file.to_ascii_lowercase();
                let mut paths = vec![folder.join(&file).to_string_lossy().into_owned()];
                if lower != file {
                    paths.push(folder.join(lower).to_string_lossy().into_owned());
                }
                paths
            }
        }
    }

    /// True if there is a file at `path` (as [`Self::read`] takes it).
    pub fn exists(&self, path: &str) -> bool {
        match self {
            Files::Disk => Path::new(path).is_file(),
            Files::Assets(folder) => asset_path(path).is_ok_and(|p| folder.exists(&p)),
        }
    }

    /// A text file of an asset folder.
    pub fn read_text(&self, path: &str) -> Result<String> {
        String::from_utf8(self.read(path)?).with_context(|| format!("{path} is not UTF-8 text"))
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
    files: &Files<'_>,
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
pub fn read_gr2(files: &Files<'_>, path: &str) -> Result<Gr2File> {
    let bytes = files.read(path)?;
    let gr2 = Gr2::parse(&bytes).with_context(|| format!("reading {path}"))?;
    Gr2File::read(&gr2).with_context(|| format!("reading {path}"))
}

/// The first model of a GR2 or glTF file, with the images a glTF file holds
/// for it (by their index in the file).
pub fn read_model(files: &Files<'_>, path: &str) -> Result<(Model, BTreeMap<usize, Vec<u8>>)> {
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
pub fn read_animation(files: &Files<'_>, path: &str) -> Result<Animation> {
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

fn read_texture(files: &Files<'_>, path: &str) -> Result<TextureData> {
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
