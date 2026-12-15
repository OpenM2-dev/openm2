//! Effects (`docs/specs/formats/effect.md`; `docs/specs/assets.md`,
//! "Effects"; `render.md`, "Effects"): an asset folder's effect files, with
//! their mesh effects and textures, read once and shared
//! ([`EffectLibrary`]) from wherever the caller's files are
//! ([`ReadAsset`]); the files an effect file names, for a caller that
//! fetches them before it reads the effect ([`effect_files`],
//! [`mesh_pictures`]); and effects placed for good, like a map's fires
//! ([`PlacedEffects`]).

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

use anyhow::Result;
use glam::{Mat4, Vec3};
use m2_assets::AssetFolder;
use m2_assets::effect_file::EffectFile;
use m2_assets::folder::resolve;
use m2_formats::gltf::Gltf;
use m2_formats::mde::MeshEffect;
use m2_formats::script::effect::{EffectData, Element};
use m2_render::{
    EffectGeometry, EffectInstance, EffectModel, ElementParts, Gpu, GpuTexture, Renderer,
    TextureData, View,
};

/// How far from the point looked at a map viewer plays the map's effects,
/// in centimetres.
pub const EFFECT_REACH: f32 = 10_000.0;

/// Where an [`EffectLibrary`] reads the files of an asset folder.
pub trait ReadAsset {
    /// The file at `path` of the asset folder, or why it can't be read.
    fn read_asset(&self, path: &str) -> Result<Cow<'_, [u8]>, String>;

    /// How many reads so far found their file not read yet, as
    /// [`AssetStore::late`](m2_assets::AssetStore::late) counts them; 0
    /// for files that are all there.
    fn late(&self) -> u64 {
        0
    }
}

impl ReadAsset for AssetFolder {
    fn read_asset(&self, path: &str) -> Result<Cow<'_, [u8]>, String> {
        self.read(path).map(Cow::Owned).map_err(|e| e.to_string())
    }
}

/// Effects read from an asset folder (by path), and the textures they use,
/// numbered in the order they were read.
#[derive(Default)]
pub struct EffectLibrary {
    effects: HashMap<Vec<u8>, Option<Arc<EffectModel>>>,
    textures: HashMap<Vec<u8>, Option<u32>>,
    count: u32,
    pending: Vec<TextureData>,
    /// Problems worth telling the user: effects or files that could not be
    /// read.
    pub notes: Vec<String>,
}

impl EffectLibrary {
    /// The effect file at `path` of an asset folder, read from `files` with
    /// its mesh effects and textures the first time. `None` if it cannot be
    /// read (a note says why), or while one of its files is not read yet
    /// ([`ReadAsset::late`]): then nothing of it is kept, and it is read
    /// again the next time.
    pub fn get(&mut self, files: &dyn ReadAsset, path: &[u8]) -> Option<Arc<EffectModel>> {
        if let Some(found) = self.effects.get(path) {
            return found.clone();
        }
        let model = self.unless_late(files, |library| library.read_effect(files, path))?;
        self.effects.insert(path.to_vec(), model.clone());
        model
    }

    /// What `read` made of `files`, `None` if a file it read came late:
    /// the notes it took are dropped too. The textures it read are kept,
    /// whole.
    fn unless_late<T>(
        &mut self,
        files: &dyn ReadAsset,
        read: impl FnOnce(&mut Self) -> T,
    ) -> Option<T> {
        let (late, notes) = (files.late(), self.notes.len());
        let made = read(self);
        if files.late() != late {
            self.notes.truncate(notes);
            return None;
        }
        Some(made)
    }

    /// Whether the effect file at `path` was read before, or tried (not
    /// while its files come late).
    pub fn has_effect(&self, path: &[u8]) -> bool {
        self.effects.contains_key(path)
    }

    /// Whether the picture at `path` was read before, or tried (not while
    /// it comes late).
    pub fn has_picture(&self, path: &str) -> bool {
        self.textures.contains_key(path.as_bytes())
    }

    /// The effect file at `path` with every particle drawn with the PNG
    /// texture at `texture` instead of its own, as the original client
    /// draws a damage number's digit; read the first time.
    /// `None` if either can't be read (a note says why), or while either
    /// comes late, as for [`Self::get`].
    pub fn retextured(
        &mut self,
        files: &dyn ReadAsset,
        path: &[u8],
        texture: &[u8],
    ) -> Option<Arc<EffectModel>> {
        let mut key = path.to_vec();
        key.push(0);
        key.extend_from_slice(texture);
        if let Some(found) = self.effects.get(&key) {
            return found.clone();
        }
        let model = self.unless_late(files, |library| {
            library.get(files, path).and_then(|base| {
                let number = library.picture(files, &String::from_utf8_lossy(texture))?;
                let mut model = (*base).clone();
                for part in &mut model.parts {
                    if let ElementParts::Particle { textures } = part {
                        *textures = vec![Some(number)];
                    }
                }
                Some(Arc::new(model))
            })
        })?;
        self.effects.insert(key, model.clone());
        model
    }

    /// Puts `model` in as the effect at `path`: one made, not read.
    pub fn insert(&mut self, path: &[u8], model: Arc<EffectModel>) {
        self.effects.insert(path.to_vec(), Some(model));
    }

    /// An effect file, with its mesh effects (glTF) and textures (PNG).
    fn read_effect(&mut self, files: &dyn ReadAsset, path: &[u8]) -> Option<Arc<EffectModel>> {
        let shown = path.escape_ascii().to_string();
        let read = std::str::from_utf8(path)
            .map_err(|_| "not UTF-8".to_owned())
            .and_then(|path| Ok((path, parse_effect(path, &files.read_asset(path)?)?)));
        let (path, data) = match read {
            Ok(read) => read,
            Err(error) => {
                self.notes.push(format!("{shown}: {error}"));
                return None;
            }
        };
        let mut parts = Vec::with_capacity(data.elements.len());
        for element in &data.elements {
            parts.push(match element {
                Element::Particle(p) => ElementParts::Particle {
                    textures: p
                        .particle
                        .textures
                        .iter()
                        .map(|t| {
                            // An empty name draws white, as a texture the
                            // client lacks.
                            (!t.is_empty())
                                .then(|| self.picture(files, &t.to_text()))
                                .flatten()
                        })
                        .collect(),
                },
                Element::Mesh(m) if m.file.is_empty() => ElementParts::Mesh {
                    file: None,
                    textures: Vec::new(),
                },
                Element::Mesh(m) => {
                    let glb = m.file.to_text().into_owned();
                    match self.mesh(files, path, &glb) {
                        Some((file, textures)) => ElementParts::Mesh {
                            file: Some(file),
                            textures,
                        },
                        None => ElementParts::Mesh {
                            file: None,
                            textures: Vec::new(),
                        },
                    }
                }
            });
        }
        Some(Arc::new(EffectModel { data, parts }))
    }

    /// The mesh effect at `glb`, which `effect` names, and the number of
    /// each of its meshes' textures.
    fn mesh(
        &mut self,
        files: &dyn ReadAsset,
        effect: &str,
        glb: &str,
    ) -> Option<(MeshEffect, Vec<Option<u32>>)> {
        let bytes = match files.read_asset(glb) {
            Ok(bytes) => bytes,
            Err(error) => {
                self.notes
                    .push(format!("{effect}: its mesh {glb}: {error}"));
                return None;
            }
        };
        let read = Gltf::parse(&bytes).and_then(|gltf| Ok((gltf.mesh_effect()?, gltf)));
        let (file, gltf) = match read {
            Ok(read) => read,
            Err(error) => {
                self.notes.push(format!("{glb}: {error}"));
                return None;
            }
        };
        let textures = file
            .textures
            .iter()
            .map(|texture| {
                let texture = texture.as_ref()?;
                match texture.embedded {
                    Some(image) => {
                        // Meshes showing the same image share its texture.
                        let key = format!("{glb}#{image}").into_bytes();
                        if let Some(found) = self.textures.get(&key) {
                            return *found;
                        }
                        let decoded = gltf
                            .embedded_image(image)
                            .map_err(anyhow::Error::from)
                            .and_then(|png| Ok(TextureData::from_png(png)?));
                        self.number(key, decoded, glb)
                    }
                    None => {
                        let reference = String::from_utf8_lossy(texture.file.as_bytes());
                        match resolve(glb, &reference) {
                            Ok(path) => self.picture(files, &path),
                            Err(error) => {
                                self.notes.push(error);
                                None
                            }
                        }
                    }
                }
            })
            .collect();
        Some((file.effect, textures))
    }

    /// The number of the PNG texture at `path`, read the first time;
    /// `None` if it can't be, or while it comes late (not kept, and no
    /// note).
    fn picture(&mut self, files: &dyn ReadAsset, path: &str) -> Option<u32> {
        if let Some(found) = self.textures.get(path.as_bytes()) {
            return *found;
        }
        let late = files.late();
        let decoded = files
            .read_asset(path)
            .map_err(anyhow::Error::msg)
            .and_then(|png| Ok(TextureData::from_png(&png)?));
        if files.late() != late {
            return None;
        }
        self.number(path.as_bytes().to_vec(), decoded, path)
    }

    /// Numbers a decoded texture, remembering it by `key`; a note for one
    /// that didn't decode.
    fn number(&mut self, key: Vec<u8>, decoded: Result<TextureData>, what: &str) -> Option<u32> {
        if let Some(found) = self.textures.get(&key) {
            return *found;
        }
        let number = match decoded {
            Ok(texture) => {
                let number = self.count;
                self.count += 1;
                self.pending.push(texture);
                Some(number)
            }
            Err(error) => {
                self.notes.push(format!("texture {what}: {error:#}"));
                None
            }
        };
        self.textures.insert(key, number);
        number
    }

    /// Textures read since the last call, in number order: the caller
    /// uploads them after those it has.
    pub fn take_pending(&mut self) -> Vec<TextureData> {
        std::mem::take(&mut self.pending)
    }
}

/// Uploads the textures an effect library read since the last upload.
pub fn upload_pending(
    gpu: &Gpu,
    renderer: &Renderer,
    library: &mut EffectLibrary,
    uploaded: &mut Vec<GpuTexture>,
) -> Result<()> {
    for texture in library.take_pending() {
        uploaded.push(renderer.upload_texture(gpu, &texture)?);
    }
    Ok(())
}

/// An effect file's script, its references made paths of the folder.
fn parse_effect(path: &str, bytes: &[u8]) -> Result<EffectData, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "it is not UTF-8 text".to_owned())?;
    let file = EffectFile::parse(text)?;
    Ok(file.to_effect(&|reference| resolve(path, reference))?.0)
}

/// The files the effect file at `path` names, from its bytes: its
/// particles' pictures and its mesh effects, by path, as an
/// [`EffectLibrary`] reads them. None if it can't be read: the library
/// says why when it reads it.
pub fn effect_files(path: &str, bytes: &[u8]) -> (Vec<String>, Vec<String>) {
    let Ok(data) = parse_effect(path, bytes) else {
        return (Vec::new(), Vec::new());
    };
    let mut pictures = Vec::new();
    let mut meshes = Vec::new();
    for element in &data.elements {
        match element {
            Element::Particle(p) => pictures.extend(
                p.particle
                    .textures
                    .iter()
                    .filter(|t| !t.is_empty())
                    .map(|t| t.to_text().into_owned()),
            ),
            Element::Mesh(m) if !m.file.is_empty() => meshes.push(m.file.to_text().into_owned()),
            Element::Mesh(_) => {}
        }
    }
    (pictures, meshes)
}

/// The pictures of the asset folder that the mesh effect at `glb` names
/// (not those stored in it), from its bytes, as an [`EffectLibrary`] reads
/// them. None if it can't be read.
pub fn mesh_pictures(glb: &str, bytes: &[u8]) -> Vec<String> {
    let Ok(file) = Gltf::parse(bytes).and_then(|gltf| gltf.mesh_effect()) else {
        return Vec::new();
    };
    file.textures
        .iter()
        .flatten()
        .filter(|texture| texture.embedded.is_none())
        .filter_map(|texture| resolve(glb, &String::from_utf8_lossy(texture.file.as_bytes())).ok())
        .collect()
}

/// Effects placed in a scene for good, like a map's fires: each plays round
/// and round, starting again when it has played out.
#[derive(Default)]
pub struct PlacedEffects {
    effects: Vec<PlacedEffect>,
}

struct PlacedEffect {
    model: Arc<EffectModel>,
    place: Mat4,
    instance: EffectInstance,
    seed: u64,
}

impl PlacedEffects {
    /// Effects at their places, each some way into its playing (about
    /// `warm` seconds), so they do not all start together and a picture
    /// shows them going.
    pub fn new(placed: &[(Arc<EffectModel>, Mat4)], warm: f32) -> Self {
        let effects = placed
            .iter()
            .zip(1u64..)
            .map(|((model, place), seed)| {
                let mut effect = PlacedEffect {
                    instance: EffectInstance::new(model, seed),
                    model: Arc::clone(model),
                    place: *place,
                    seed,
                };
                effect.advance(warm * (0.5 + (seed % 7) as f32 / 14.0), WARM_STEP);
                effect
            })
            .collect();
        Self { effects }
    }

    /// How many effects there are.
    pub fn len(&self) -> usize {
        self.effects.len()
    }

    /// Whether there are none.
    pub fn is_empty(&self) -> bool {
        self.effects.is_empty()
    }

    /// Moves the effects within `reach` centimetres of `centre` on by
    /// `seconds`; the others wait.
    pub fn advance(&mut self, seconds: f32, centre: Vec3, reach: f32) {
        for effect in &mut self.effects {
            if effect.near(centre, reach) {
                effect.advance(seconds, seconds);
            }
        }
    }

    /// Adds the triangles of the effects within `reach` of `centre`.
    pub fn draw(&self, view: &View, centre: Vec3, reach: f32, out: &mut EffectGeometry) {
        for effect in &self.effects {
            if effect.near(centre, reach) {
                effect.instance.draw(&effect.model, effect.place, view, out);
            }
        }
    }
}

/// Seconds per step when effects are moved on in a hurry.
const WARM_STEP: f32 = 1.0 / 30.0;

impl PlacedEffect {
    fn near(&self, centre: Vec3, reach: f32) -> bool {
        self.place.w_axis.truncate().distance_squared(centre) <= reach * reach
    }

    /// Moves on by `seconds` in steps of at most `step`, starting again
    /// when played out.
    fn advance(&mut self, seconds: f32, step: f32) {
        let mut left = seconds;
        while left > 0.0 {
            let dt = left.min(step.max(1e-3));
            self.instance.advance(&self.model, dt, self.place);
            left -= dt;
            if self.instance.finished(&self.model) {
                self.seed = self.seed.wrapping_add(0x1000);
                self.instance = EffectInstance::new(&self.model, self.seed);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::HashSet;

    use m2_assets::actor_file::References;
    use m2_assets::folder::to_toml;
    use m2_formats::RawStr;
    use m2_formats::gltf::{MeshEffectGlb, write_mesh_effect};
    use m2_formats::mde::{EffectMesh, Layout, MeshFrame};
    use m2_formats::script::effect::{Emitter, MeshElement, ParticleElement, ParticleLook};

    use super::*;

    /// References written as the client names them.
    struct AsWritten;

    impl References for AsWritten {
        fn refer(&mut self, game_path: &[u8]) -> String {
            String::from_utf8_lossy(game_path).into_owned()
        }

        fn texture_name(&mut self, game_path: &[u8]) -> String {
            self.refer(game_path)
        }
    }

    /// An asset folder in memory, which remembers what was read.
    #[derive(Default)]
    struct Memory {
        files: HashMap<String, Vec<u8>>,
        read: RefCell<Vec<String>>,
    }

    impl ReadAsset for Memory {
        fn read_asset(&self, path: &str) -> Result<Cow<'_, [u8]>, String> {
            self.read.borrow_mut().push(path.to_owned());
            self.files
                .get(path)
                .map(|bytes| Cow::Borrowed(bytes.as_slice()))
                .ok_or_else(|| "no such file".to_owned())
        }
    }

    fn png(rgba: [u8; 4]) -> Vec<u8> {
        let image = m2_formats::RgbaImage::filled(2, 2, rgba).unwrap();
        m2_render::png::encode(&image).unwrap()
    }

    /// An effect file of these elements.
    fn effect(elements: Vec<Element>) -> Vec<u8> {
        let data = EffectData {
            elements,
            ..EffectData::default()
        };
        to_toml(&EffectFile::from_effect(&data, None, &mut AsWritten), false)
            .unwrap()
            .into_bytes()
    }

    /// A particle element drawing these pictures.
    fn particles(pictures: &[&str]) -> Element {
        Element::Particle(Box::new(ParticleElement {
            emitter: Emitter {
                max_emission_count: 1,
                ..Emitter::default()
            },
            particle: ParticleLook {
                textures: pictures.iter().map(|p| RawStr::from(*p)).collect(),
                ..ParticleLook::default()
            },
            ..ParticleElement::default()
        }))
    }

    /// A mesh effect of one triangle a mesh, its meshes' pictures by file.
    fn mesh_glb(pictures: &[Option<&str>]) -> Vec<u8> {
        let frame = MeshFrame {
            visibility: 1.0,
            positions: vec![[0.0; 3], [100.0, 0.0, 0.0], [0.0, 100.0, 0.0]],
            indices: vec![0, 1, 2],
            uvs: vec![[0.0; 2]; 3],
            uv_indices: vec![0, 1, 2],
        };
        let effect = MeshEffect {
            layout: Layout::EffectData,
            meshes: pictures
                .iter()
                .map(|_| EffectMesh {
                    name: RawStr::from("Plane01"),
                    texture: RawStr::default(),
                    frames: vec![frame.clone()],
                })
                .collect(),
        };
        let textures: Vec<Option<RawStr>> = pictures.iter().map(|p| p.map(RawStr::from)).collect();
        write_mesh_effect(&MeshEffectGlb {
            generator: "test",
            effect: &effect,
            textures: &textures,
        })
        .unwrap()
    }

    /// A fire: particles with a picture and none, and a mesh effect whose
    /// meshes name a picture of their own, none, and the particles' one.
    fn fire_folder() -> Memory {
        let mut folder = Memory::default();
        let mesh = Element::Mesh(MeshElement {
            file: RawStr::from("flames/flame.glb"),
            ..MeshElement::default()
        });
        let fire = effect(vec![particles(&["spark.png", ""]), mesh]);
        folder.files.insert("fx/fire.effect.toml".into(), fire);
        folder.files.insert(
            "fx/flames/flame.glb".into(),
            mesh_glb(&[Some("flame.png"), None, Some("../spark.png")]),
        );
        folder
            .files
            .insert("fx/spark.png".into(), png([255, 200, 0, 255]));
        folder
            .files
            .insert("fx/flames/flame.png".into(), png([255, 0, 0, 255]));
        folder
    }

    #[test]
    fn an_effect_reads_the_files_it_is_said_to_name() {
        let folder = fire_folder();
        let fire = folder.files["fx/fire.effect.toml"].clone();
        // Its references made paths of the folder, as the library reads
        // them.
        let (pictures, meshes) = effect_files("fx/fire.effect.toml", &fire);
        assert_eq!(pictures, ["fx/spark.png"]);
        assert_eq!(meshes, ["fx/flames/flame.glb"]);
        let glb = &folder.files["fx/flames/flame.glb"];
        let named = mesh_pictures("fx/flames/flame.glb", glb);
        assert_eq!(named, ["fx/flames/flame.png", "fx/spark.png"]);

        let mut library = EffectLibrary::default();
        let model = library.get(&folder, b"fx/fire.effect.toml").unwrap();
        assert!(library.notes.is_empty(), "{:?}", library.notes);
        let mut read = folder.read.take();
        read.sort();
        let mut said = vec!["fx/fire.effect.toml".to_owned()];
        said.extend(pictures);
        said.extend(meshes);
        said.extend(named);
        said.sort();
        said.dedup();
        assert_eq!(read, said);
        // Each picture numbered once; the particle's empty one white.
        assert_eq!(
            model.parts[0],
            ElementParts::Particle {
                textures: vec![Some(0), None]
            }
        );
        let ElementParts::Mesh { file, textures } = &model.parts[1] else {
            panic!("{:?}", model.parts[1]);
        };
        assert!(file.is_some());
        assert_eq!(textures, &[Some(1), None, Some(0)]);
        assert_eq!(library.take_pending().len(), 2);
        assert!(library.has_effect(b"fx/fire.effect.toml"));
        assert!(library.has_picture("fx/spark.png"));
        assert!(!library.has_picture("fx/other.png"));
    }

    /// An asset folder whose files each come late once, as a web page's.
    struct Late {
        folder: Memory,
        asked: RefCell<HashSet<String>>,
    }

    impl ReadAsset for Late {
        fn read_asset(&self, path: &str) -> Result<Cow<'_, [u8]>, String> {
            if self.asked.borrow_mut().insert(path.to_owned()) {
                return Err(format!("{path}: not read yet"));
            }
            self.folder.read_asset(path)
        }

        fn late(&self) -> u64 {
            self.asked.borrow().len() as u64
        }
    }

    /// While any of its files comes late, an effect is not kept, and no
    /// note says it failed; once they are read it is the same as read at
    /// once, each picture read and numbered once.
    #[test]
    fn an_effect_whose_files_come_late_is_read_again_until_they_are_there() {
        let late = Late {
            folder: fire_folder(),
            asked: RefCell::default(),
        };
        let mut library = EffectLibrary::default();
        let mut tries = 0;
        let model = loop {
            tries += 1;
            assert!(tries < 10, "never read");
            match library.get(&late, b"fx/fire.effect.toml") {
                Some(model) => break model,
                None => {
                    assert!(library.notes.is_empty(), "{:?}", library.notes);
                    assert!(!library.has_effect(b"fx/fire.effect.toml"));
                }
            }
        };
        // The effect file; its mesh and the particles' picture; the mesh's
        // own picture.
        assert_eq!(tries, 4);
        let at_once = EffectLibrary::default()
            .get(&fire_folder(), b"fx/fire.effect.toml")
            .unwrap();
        assert_eq!(model.parts, at_once.parts);
        assert_eq!(library.take_pending().len(), 2);
        assert!(library.notes.is_empty(), "{:?}", library.notes);

        // A digit's picture that comes late is not kept either.
        let digit = late.folder.files["fx/spark.png"].clone();
        let mut late = late;
        late.folder.files.insert("fx/digit.png".into(), digit);
        let path = b"fx/fire.effect.toml";
        assert!(library.retextured(&late, path, b"fx/digit.png").is_none());
        let model = library.retextured(&late, path, b"fx/digit.png").unwrap();
        assert_eq!(
            model.parts[0],
            ElementParts::Particle {
                textures: vec![Some(2)]
            }
        );
        assert!(library.notes.is_empty(), "{:?}", library.notes);
    }

    #[test]
    fn a_file_that_is_not_an_effect_names_nothing() {
        assert_eq!(
            effect_files("a.effect.toml", b"\xff\xfe"),
            (Vec::new(), Vec::new())
        );
        assert!(mesh_pictures("a.glb", b"not a glb").is_empty());
    }

    #[test]
    fn a_retextured_effect_draws_its_particles_with_the_picture_given() {
        let mut folder = Memory::default();
        // A damage number's digit: one particle naming its own picture.
        folder.files.insert(
            "digit.effect.toml".into(),
            effect(vec![particles(&["own.png"])]),
        );
        folder.files.insert("own.png".into(), png([255, 0, 0, 255]));
        folder
            .files
            .insert("seven.png".into(), png([255, 220, 0, 255]));
        let mut library = EffectLibrary::default();
        let textures = |model: &EffectModel| match &model.parts[..] {
            [ElementParts::Particle { textures }] => textures.clone(),
            other => panic!("{other:?}"),
        };
        let own = library.get(&folder, b"digit.effect.toml").unwrap();
        let seven = library
            .retextured(&folder, b"digit.effect.toml", b"seven.png")
            .unwrap();
        // Its own picture first, then the one given in its place; the
        // effect as read stays as it was.
        assert_eq!(textures(&own), [Some(0)]);
        assert_eq!(textures(&seven), [Some(1)]);
        assert_eq!(library.take_pending().len(), 2);
        // Read once.
        let again = library
            .retextured(&folder, b"digit.effect.toml", b"seven.png")
            .unwrap();
        assert!(Arc::ptr_eq(&seven, &again));
        // A picture the folder lacks: nothing, and a note.
        assert!(
            library
                .retextured(&folder, b"digit.effect.toml", b"eight.png")
                .is_none()
        );
        assert_eq!(library.notes.len(), 1, "{:?}", library.notes);
    }
}
