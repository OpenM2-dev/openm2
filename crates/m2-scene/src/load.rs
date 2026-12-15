//! A map of an asset folder read in steps ([`MapLoad`]), with no I/O: each
//! step either asks for the files it needs next or does one piece of work.
//! The caller reads the files (from disk, or fetched by a page, many at
//! once) and gives them back; a page draws and answers its input between
//! steps. `docs/specs/assets.md`, "Maps", says what a map's files are.
//! The map's effects are read last, into an [`EffectLibrary`]: their files,
//! then the meshes those name, then the pictures. [`MapReading`] steps one
//! on an [`AssetStore`], over many calls while its files come late.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet, VecDeque};
use std::mem;

use anyhow::{Context, Result, anyhow, bail};
use glam::{Mat4, Vec3};
use m2_assets::actor_file::centimetres;
use m2_assets::folder::resolve;
use m2_assets::map_file::{
    AREA_FILE, AreaFile, HEIGHTS, MapFile, ObjectKind, SHADOWS, TILES, WATER, area_folder,
};
use m2_assets::{AssetError, AssetStore};
use m2_formats::script::environment::SkyBox;
use m2_formats::{RawStr, RgbaImage, normalize_name};
use m2_render::terrain::TEXTURE_SPAN;
use m2_render::{AreaInput, AreaMesh, Clouds, MapScale, Season, Sky, TerrainLayer, TextureData};

use crate::effects::{EffectLibrary, ReadAsset, effect_files, mesh_pictures};
use crate::map::{LoadedMap, MapParts, MapSound, map_file_path, object_transform};
use crate::model::{ModelFile, TextureSource};
use crate::rasters::{read_heights, read_tiles, read_water};
use crate::trees::{Forest, built_in};

/// Most bytes of one file given to a load, as an asset folder reads them.
pub const MAX_FILE: usize = m2_assets::vfs::MAX_LOOSE_FILE as usize;

/// What [`MapLoad::step`] asks for, or has made.
#[derive(Debug)]
pub enum Step {
    /// These files of the asset folder, by path: give each to
    /// [`MapLoad::give`], then step again.
    Read(Vec<String>),
    /// A piece of the work done: step again.
    Busy,
    /// The map, read.
    Done(Box<LoadedMap>),
}

/// How far a load is: `done` of `of` pieces of `what`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Progress {
    /// What it is reading.
    pub what: &'static str,
    /// Pieces done.
    pub done: usize,
    /// Pieces in all.
    pub of: usize,
}

/// What an object of a map is.
enum Thing {
    /// A model: a path of the asset folder.
    Model(String),
    /// A tree by recipe and season.
    Tree(String, Season),
    /// An effect file.
    Effect(Vec<u8>),
}

/// An object of a map, placed as the client places it.
struct Placed {
    thing: Thing,
    /// Centimetres.
    position: [f32; 3],
    /// Degrees about x, y and z.
    rotation: [f32; 3],
    /// Centimetres over `position`.
    offset: f32,
}

/// Which files a load has asked for last, its pieces of work waiting on
/// them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    /// Nothing asked yet.
    Start,
    /// The map file.
    MapFile,
    /// The wanted areas' heights: the areas that have them are there.
    Heights,
    /// The areas' other files, the terrain's textures and the sky's
    /// pictures.
    Ground,
    /// The buildings' model files.
    Models,
    /// Their textures' files.
    Textures,
    /// The effect files of the effects placed.
    Effects,
    /// The mesh effects they name.
    EffectMeshes,
    /// The pictures the effects and their meshes name.
    EffectPictures,
    /// The map is made, or reading it failed.
    Over,
}

/// A piece of work, done in one step.
enum Job {
    /// Read area (x, y).
    Area(u32, u32),
    /// Read the terrain texture of the map file's entry n.
    Layer(usize),
    /// Put the terrain's textures in the order of their numbers.
    Layers,
    /// Read the sky's picture k ([`SKY_PICTURES`]).
    SkyPicture(usize),
    /// Make the sky of its bands and pictures.
    Sky,
    /// Read a model file.
    Model(String),
    /// Build the model of a file read, its textures from their files.
    Build(String),
    /// Place the next objects, growing a tree recipe at most.
    Place,
    /// Read an effect file, with its meshes and pictures.
    Effect(Vec<u8>),
}

/// A triangle of a floor, its corners in a model's space.
type Triangle = [[f32; 3]; 3];

/// A texture file that models use: decoded the first time one does, and
/// how many uses are left.
struct SharedTexture {
    decoded: Option<Result<TextureData, String>>,
    uses: usize,
}

/// A map being read from an asset store whose files may come late (a web
/// page's): each [`MapReading::advance`] goes as far as the files that are
/// there allow, and asks again for those that are not at the next call. A
/// store whose files are all there reads it whole in one call.
pub struct MapReading {
    load: MapLoad,
    /// Files the last step asked for that came late.
    waiting: Vec<String>,
}

impl MapReading {
    /// Starts reading the map `name` (`parts` of it).
    pub fn new(name: &str, parts: MapParts) -> Self {
        Self {
            load: MapLoad::new(name, parts),
            waiting: Vec::new(),
        }
    }

    /// The map file's path in the folder.
    pub fn path(&self) -> &str {
        self.load.path()
    }

    /// How far it is.
    pub fn progress(&self) -> Progress {
        self.load.progress()
    }

    /// Reads on from `folder`, the map's effects into `library` (which
    /// keeps them, read or not; it is the caller's between calls): the map
    /// once it is read, `None` while a file it needs comes late
    /// ([`AssetError::NotYet`]). Any other error ends the reading.
    pub fn advance(
        &mut self,
        folder: &dyn AssetStore,
        library: &mut EffectLibrary,
    ) -> Result<Option<LoadedMap>> {
        mem::swap(&mut self.load.library, library);
        let read = self.steps(folder);
        mem::swap(&mut self.load.library, library);
        read
    }

    /// Steps on while the files the steps ask for are there.
    fn steps(&mut self, folder: &dyn AssetStore) -> Result<Option<LoadedMap>> {
        loop {
            let mut waiting = Vec::new();
            for path in mem::take(&mut self.waiting) {
                if !folder.exists(&path) {
                    self.load.give(&path, None);
                    continue;
                }
                match folder.read(&path) {
                    Ok(bytes) => self.load.give(&path, Some(bytes)),
                    Err(AssetError::NotYet(_)) => waiting.push(path),
                    Err(error) => return Err(error.into()),
                }
            }
            if !waiting.is_empty() {
                self.waiting = waiting;
                return Ok(None);
            }
            match self.load.step()? {
                Step::Read(paths) => self.waiting = paths,
                Step::Busy => {}
                Step::Done(map) => return Ok(Some(*map)),
            }
        }
    }
}

/// A map of an asset folder being read, in steps.
pub struct MapLoad {
    /// The map file's path in the folder.
    path: String,
    parts: MapParts,
    stage: Stage,
    jobs: VecDeque<Job>,
    /// The jobs of the stage, for [`MapLoad::progress`].
    stage_jobs: usize,
    /// Files given and not yet used, by path; `None` where the folder has
    /// none, `Err` where one was refused.
    given: HashMap<String, Result<Option<Vec<u8>>, String>>,
    file: Option<MapFile>,
    /// The wanted areas, until it is known which have heights.
    wanted: Vec<(u32, u32)>,
    placed: Vec<Placed>,
    /// The next object of `placed` to place.
    next_placed: usize,
    /// Each model file read (`None` where it could not be), by path, until
    /// its model is built.
    model_files: HashMap<String, Option<ModelFile>>,
    /// Each model file's index in `map.models` (`None` where it could not
    /// be read), and its floors.
    models_by_path: HashMap<String, (Option<usize>, Vec<Triangle>)>,
    textures: HashMap<String, SharedTexture>,
    /// The terrain's textures read, by number.
    layers: HashMap<u8, TerrainLayer>,
    /// The sky's pictures read, by number ([`SKY_PICTURES`]).
    sky_pictures: HashMap<usize, RgbaImage>,
    forest: Option<Forest>,
    /// (effect file's path, transform) per effect placed, until the
    /// effects are read.
    effect_places: Vec<(Vec<u8>, Mat4)>,
    library: EffectLibrary,
    map: LoadedMap,
}

impl MapLoad {
    /// Starts reading the map `name` names: a map file's path in the asset
    /// folder, or the folder of one (`metin2_map_a1`).
    pub fn new(name: &str, parts: MapParts) -> Self {
        Self {
            path: map_file_path(name),
            parts,
            stage: Stage::Start,
            jobs: VecDeque::new(),
            stage_jobs: 0,
            given: HashMap::new(),
            file: None,
            wanted: Vec::new(),
            placed: Vec::new(),
            next_placed: 0,
            model_files: HashMap::new(),
            models_by_path: HashMap::new(),
            textures: HashMap::new(),
            layers: HashMap::new(),
            sky_pictures: HashMap::new(),
            forest: None,
            effect_places: Vec::new(),
            library: EffectLibrary::default(),
            map: LoadedMap::default(),
        }
    }

    /// Reads the map's effects into `library`, which may hold effects read
    /// before: those aren't read again, and the map's textures are numbered
    /// after theirs.
    #[must_use]
    pub fn with_library(mut self, library: EffectLibrary) -> Self {
        self.library = library;
        self
    }

    /// The library the map's effects were read into, with their textures
    /// to upload ([`EffectLibrary::take_pending`]).
    pub fn into_library(self) -> EffectLibrary {
        self.library
    }

    /// The map file's path in the asset folder.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Gives a file the last step asked for: its bytes, or `None` where the
    /// folder has no such file. A file over [`MAX_FILE`] is refused.
    pub fn give(&mut self, path: &str, bytes: Option<Vec<u8>>) {
        let file = match bytes {
            Some(bytes) if bytes.len() > MAX_FILE => Err(format!(
                "{} MiB: at most {} MiB",
                bytes.len() >> 20,
                MAX_FILE >> 20
            )),
            bytes => Ok(bytes),
        };
        self.given.insert(path.to_owned(), file);
    }

    /// How far it is.
    pub fn progress(&self) -> Progress {
        let what = match self.stage {
            Stage::Start | Stage::MapFile => "the map file",
            Stage::Heights | Stage::Ground => "the ground",
            Stage::Models => "the buildings",
            Stage::Textures => "their textures",
            Stage::Effects | Stage::EffectMeshes | Stage::EffectPictures | Stage::Over => {
                "the effects"
            }
        };
        Progress {
            what,
            done: self.stage_jobs.saturating_sub(self.jobs.len()),
            of: self.stage_jobs,
        }
    }

    /// The next step: asks for files, does a piece of work, or hands over
    /// the map. An error ends the load.
    pub fn step(&mut self) -> Result<Step> {
        let step = self.next();
        if step.is_err() {
            self.stage = Stage::Over;
            self.jobs.clear();
        }
        step
    }

    fn next(&mut self) -> Result<Step> {
        if let Some(job) = self.jobs.pop_front() {
            self.run(job)?;
            return Ok(Step::Busy);
        }
        match self.stage {
            Stage::Start => {
                self.stage = Stage::MapFile;
                Ok(Step::Read(vec![self.path.clone()]))
            }
            Stage::MapFile => self.read_map_file(),
            Stage::Heights => self.ask_ground(),
            Stage::Ground => Ok(self.ask_models()),
            Stage::Models => Ok(self.ask_textures()),
            Stage::Textures if self.effect_places.is_empty() => Ok(self.finish()),
            Stage::Textures => Ok(self.ask_effects()),
            Stage::Effects => Ok(self.ask_effect_meshes()),
            Stage::EffectMeshes => Ok(self.ask_effect_pictures()),
            Stage::EffectPictures => Ok(self.finish()),
            Stage::Over => bail!("the map is read, or reading it failed"),
        }
    }

    /// Queues `jobs` as the stage's work and asks for `files`, if any.
    fn ask(&mut self, stage: Stage, files: Vec<String>, jobs: VecDeque<Job>) -> Step {
        self.stage = stage;
        self.stage_jobs = jobs.len();
        self.jobs = jobs;
        if files.is_empty() {
            Step::Busy
        } else {
            Step::Read(files)
        }
    }

    /// Takes a file given: its bytes, or `None` where the folder has none.
    fn take(&mut self, path: &str) -> Result<Option<Vec<u8>>> {
        match self.given.remove(path) {
            Some(Ok(bytes)) => Ok(bytes),
            Some(Err(why)) => Err(anyhow!("{path}: {why}")),
            None => Err(anyhow!("{path} was asked for and not given")),
        }
    }

    /// A file the folder must have, left for another use.
    fn peek_file(&self, path: &str) -> Result<&[u8]> {
        match self.given.get(path) {
            Some(Ok(Some(bytes))) => Ok(bytes),
            Some(Ok(None)) => bail!("{path}: no such file in the asset folder"),
            Some(Err(why)) => bail!("{path}: {why}"),
            None => bail!("{path} was asked for and not given"),
        }
    }

    /// Takes a file the folder must have.
    fn take_file(&mut self, path: &str) -> Result<Vec<u8>> {
        self.take(path)?
            .with_context(|| format!("{path}: no such file in the asset folder"))
    }

    fn file(&self) -> Result<&MapFile> {
        self.file.as_ref().context("the map file is not read yet")
    }

    /// The path of a file of area (`x`, `y`).
    fn area_path(&self, x: u32, y: u32, name: &str) -> Option<String> {
        Some(format!("{}{name}", area_folder(&self.path, x, y)?))
    }

    /// Reads the map file, then asks for the wanted areas' heights.
    fn read_map_file(&mut self) -> Result<Step> {
        let path = self.path.clone();
        let bytes = self
            .take(&path)
            .with_context(|| format!("reading the map {path}"))?
            .with_context(|| format!("reading the map {path}: no such file in the asset folder"))?;
        let text = String::from_utf8(bytes)
            .map_err(|_| anyhow!("reading {path}: it is not UTF-8 text"))?;
        let file = MapFile::parse(&text)
            .map_err(anyhow::Error::msg)
            .with_context(|| format!("reading {path}"))?;
        let [w, h] = file.size;
        let area_side = MapScale {
            cell: file.cell_cm(),
            height: file.height_cm(),
        }
        .area();
        let wanted = |x: u32, y: u32| match (self.parts.focus, self.parts.radius) {
            (Some((cx, cy)), Some(radius)) => {
                let nearest =
                    |c: f32, i: u32| c.clamp(i as f32 * area_side, (i + 1) as f32 * area_side);
                let (dx, dy) = (nearest(cx, x) - cx, nearest(cy, y) - cy);
                (dx * dx + dy * dy).sqrt() <= radius
            }
            _ => true,
        };
        self.wanted = (0..h)
            .flat_map(|y| (0..w).map(move |x| (x, y)))
            .filter(|&(x, y)| wanted(x, y))
            .collect();
        self.map.environment = file
            .environment(&|reference| resolve(&path, reference))
            .unwrap_or_else(|error| {
                self.map.notes.push(format!("environment: {error}"));
                None
            });
        self.file = Some(file);
        let heights = self
            .wanted
            .iter()
            .filter_map(|&(x, y)| self.area_path(x, y, HEIGHTS))
            .collect();
        Ok(self.ask(Stage::Heights, heights, VecDeque::new()))
    }

    /// Keeps the wanted areas that have heights, then asks for their other
    /// files, the terrain's textures and the sky's pictures.
    fn ask_ground(&mut self) -> Result<Step> {
        let mut present = Vec::new();
        for (x, y) in mem::take(&mut self.wanted) {
            let Some(path) = self.area_path(x, y, HEIGHTS) else {
                continue;
            };
            match self.given.get(&path) {
                // Kept for the area's piece of work.
                Some(Ok(Some(_)) | Err(_)) => present.push((x, y)),
                _ => {
                    self.given.remove(&path);
                }
            }
        }
        if present.is_empty() {
            bail!("no areas to draw (is the point inside the map, and the radius large enough?)");
        }
        let mut files = Vec::new();
        for &(x, y) in &present {
            for name in [TILES, AREA_FILE, SHADOWS, WATER] {
                files.extend(self.area_path(x, y, name));
            }
        }
        files.extend(
            self.file()?
                .textures
                .iter()
                .filter_map(|texture| resolve(&self.path, &texture.file).ok()),
        );
        let mut jobs: VecDeque<Job> = present.iter().map(|&(x, y)| Job::Area(x, y)).collect();
        jobs.extend((0..self.file()?.textures.len()).map(Job::Layer));
        jobs.push_back(Job::Layers);
        if let Some(sky) = self.map.environment.as_ref().and_then(|e| e.sky.as_ref()) {
            for k in 0..SKY_PICTURES {
                if let Some((_, name)) = sky_picture(sky, k) {
                    files.push(picture_path(name));
                    jobs.push_back(Job::SkyPicture(k));
                }
            }
            jobs.push_back(Job::Sky);
        }
        files.sort();
        files.dedup();
        Ok(self.ask(Stage::Ground, files, jobs))
    }

    /// The model files the objects name, each once, in the order they are
    /// first placed.
    fn model_paths(&self) -> Vec<String> {
        let mut seen = HashSet::new();
        self.placed
            .iter()
            .filter_map(|placed| match &placed.thing {
                Thing::Model(path) if seen.insert(path.as_str()) => Some(path.clone()),
                _ => None,
            })
            .collect()
    }

    /// Asks for the model files the objects name.
    fn ask_models(&mut self) -> Step {
        // The ground's pictures, kept while two of its textures could name
        // one.
        self.given.clear();
        let files = self.model_paths();
        let jobs = files.iter().cloned().map(Job::Model).collect();
        self.ask(Stage::Models, files, jobs)
    }

    /// Asks for the files of the models' textures; then builds the models
    /// and places the objects.
    fn ask_textures(&mut self) -> Step {
        self.textures.clear();
        for file in self.model_files.values().flatten() {
            for texture in file.texture_files() {
                self.textures
                    .entry(texture.to_owned())
                    .or_insert(SharedTexture {
                        decoded: None,
                        uses: 0,
                    })
                    .uses += 1;
            }
        }
        let mut files: Vec<String> = self.textures.keys().cloned().collect();
        files.sort();
        let mut jobs: VecDeque<Job> = self.model_paths().into_iter().map(Job::Build).collect();
        if !self.placed.is_empty() {
            jobs.push_back(Job::Place);
        }
        self.ask(Stage::Textures, files, jobs)
    }

    /// The effect files the map places, each once, in the order they are
    /// first placed: those whose paths are text (the library notes the
    /// others).
    fn effect_paths(&self) -> Vec<String> {
        let mut seen = HashSet::new();
        self.effect_places
            .iter()
            .filter_map(|(path, _)| std::str::from_utf8(path).ok())
            .filter(|path| seen.insert(*path))
            .map(str::to_owned)
            .collect()
    }

    /// Asks for the effect files the map places, but those the library has
    /// read before.
    fn ask_effects(&mut self) -> Step {
        self.given.clear();
        self.textures.clear();
        let files = self
            .effect_paths()
            .into_iter()
            .filter(|path| !self.library.has_effect(path.as_bytes()))
            .collect();
        self.ask(Stage::Effects, files, VecDeque::new())
    }

    /// Asks for the mesh effects the effect files name.
    fn ask_effect_meshes(&mut self) -> Step {
        let mut meshes = Vec::new();
        for path in self.effect_paths() {
            if let Some(Ok(Some(bytes))) = self.given.get(&path) {
                meshes.extend(effect_files(&path, bytes).1);
            }
        }
        meshes.sort();
        meshes.dedup();
        self.ask(Stage::EffectMeshes, meshes, VecDeque::new())
    }

    /// Asks for the pictures the effect files and their meshes name, but
    /// those the library has; then reads each effect.
    fn ask_effect_pictures(&mut self) -> Step {
        let mut pictures = Vec::new();
        for path in self.effect_paths() {
            let Some(Ok(Some(bytes))) = self.given.get(&path) else {
                continue;
            };
            let (named, meshes) = effect_files(&path, bytes);
            pictures.extend(named);
            for glb in meshes {
                if let Some(Ok(Some(bytes))) = self.given.get(&glb) {
                    pictures.extend(mesh_pictures(&glb, bytes));
                }
            }
        }
        pictures.retain(|picture| !self.library.has_picture(picture));
        pictures.sort();
        pictures.dedup();
        let mut seen = HashSet::new();
        let jobs = self
            .effect_places
            .iter()
            .filter(|(path, _)| seen.insert(path.as_slice()))
            .map(|(path, _)| Job::Effect(path.clone()))
            .collect();
        self.ask(Stage::EffectPictures, pictures, jobs)
    }

    /// Places the effects read, and hands over the map.
    fn finish(&mut self) -> Step {
        for (path, place) in mem::take(&mut self.effect_places) {
            if let Some(effect) = self.library.get(&Given(&self.given), &path) {
                self.map.effects.push((effect, place));
            }
        }
        self.map.notes.append(&mut self.library.notes);
        self.given.clear();
        self.textures.clear();
        self.stage = Stage::Over;
        Step::Done(Box::new(mem::take(&mut self.map)))
    }

    fn run(&mut self, job: Job) -> Result<()> {
        match job {
            Job::Area(x, y) => self.read_area(x, y),
            Job::Layer(index) => self.read_layer(index),
            Job::Layers => self.order_layers(),
            Job::SkyPicture(k) => {
                self.read_sky_picture(k);
                Ok(())
            }
            Job::Sky => {
                self.make_sky();
                Ok(())
            }
            Job::Model(path) => {
                self.read_model(path);
                Ok(())
            }
            Job::Build(path) => {
                self.build_model(&path);
                Ok(())
            }
            Job::Place => self.place(),
            Job::Effect(path) => {
                self.library.get(&Given(&self.given), &path);
                Ok(())
            }
        }
    }

    /// Area (`x`, `y`): its heights and tiles, which it must have, its
    /// shadows and water where it has them, and with the objects its
    /// objects and sound spots.
    fn read_area(&mut self, x: u32, y: u32) -> Result<()> {
        let path = |load: &Self, name: &str| {
            load.area_path(x, y, name)
                .with_context(|| format!("area {x} {y} is past the last"))
        };
        let heights_path = path(self, HEIGHTS)?;
        let heights = read_heights(&self.take_file(&heights_path)?)
            .with_context(|| format!("reading {heights_path}"))?;
        let tiles_path = path(self, TILES)?;
        let tiles = read_tiles(&self.take_file(&tiles_path)?)
            .with_context(|| format!("reading {tiles_path}"))?;
        let file_path = path(self, AREA_FILE)?;
        let file = match self.take(&file_path)? {
            Some(bytes) => {
                let text = String::from_utf8(bytes)
                    .map_err(|_| anyhow!("reading {file_path}: it is not UTF-8 text"))?;
                AreaFile::parse(&text)
                    .map_err(anyhow::Error::msg)
                    .with_context(|| format!("reading {file_path}"))?
            }
            None => AreaFile::default(),
        };
        let shadows_path = path(self, SHADOWS)?;
        let shadows = match self.take(&shadows_path)? {
            Some(bytes) => Some(picture(&bytes, &shadows_path)?),
            None => None,
        };
        let map = self.file()?;
        let scale = MapScale {
            cell: map.cell_cm(),
            height: map.height_cm(),
        };
        let water_path = path(self, WATER)?;
        let water = match self.take(&water_path)? {
            Some(bytes) => Some(
                read_water(&bytes, file.water_steps(scale.height))
                    .with_context(|| format!("reading {water_path}"))?,
            ),
            None => None,
        };
        self.map.areas.push(AreaMesh::new(&AreaInput {
            x,
            y,
            heights: &heights,
            tiles: &tiles,
            shadows: shadows.as_ref(),
            water: water.as_ref(),
            scale,
        })?);
        if self.parts.objects {
            self.read_objects(&file_path, &file);
        }
        Ok(())
    }

    /// The objects and sound spots of the area file at `path`.
    fn read_objects(&mut self, path: &str, file: &AreaFile) {
        for object in &file.objects {
            let thing = match object.kind() {
                Ok(ObjectKind::Model(model)) => resolve(path, model).map(Thing::Model),
                Ok(ObjectKind::Effect(effect)) => {
                    resolve(path, effect).map(|found| Thing::Effect(found.into_bytes()))
                }
                Ok(ObjectKind::Tree { recipe, season }) => Ok(Thing::Tree(
                    recipe.to_owned(),
                    Season::ALL
                        .into_iter()
                        .find(|s| s.name() == season)
                        .unwrap_or_default(),
                )),
                Err(error) => Err(error),
            };
            match thing {
                Ok(thing) => self.placed.push(Placed {
                    thing,
                    position: object.position(),
                    rotation: object.rotation(),
                    offset: object.offset(),
                }),
                Err(error) => self.map.notes.push(error),
            }
        }
        for spot in &file.sounds {
            match resolve(path, &spot.file) {
                Ok(sound) => self.map.sounds.push(MapSound {
                    position: Vec3::from(spot.at.map(centimetres)),
                    sound: sound.into_bytes(),
                    range: centimetres(spot.range),
                    full: spot.full as f32,
                }),
                Err(error) => self.map.notes.push(error),
            }
        }
    }

    /// The terrain texture of the map file's entry `index`: from the file
    /// given, left for another entry that names it too.
    fn read_layer(&mut self, index: usize) -> Result<()> {
        let Some(texture) = self.file()?.textures.get(index).cloned() else {
            return Ok(());
        };
        let image = resolve(&self.path, &texture.file)
            .map_err(anyhow::Error::msg)
            .and_then(|found| picture(self.peek_file(&found)?, &found));
        match image {
            Ok(image) => {
                let scale = MapFile::client_scale(&texture, TEXTURE_SPAN);
                self.layers
                    .insert(texture.number, TerrainLayer { image, scale });
            }
            Err(error) => {
                let file = &texture.file;
                self.map
                    .notes
                    .push(format!("terrain texture {file}: {error:#}"));
            }
        }
        Ok(())
    }

    /// The terrain's textures by tile value, from 1.
    fn order_layers(&mut self) -> Result<()> {
        let last = self.file()?.textures.iter().map(|t| t.number).max();
        self.map.layers = (1..=last.unwrap_or(0))
            .map(|n| self.layers.remove(&n))
            .collect();
        self.layers.clear();
        Ok(())
    }

    /// The sky's picture `k` ([`SKY_PICTURES`]).
    fn read_sky_picture(&mut self, k: usize) {
        let Some(sky) = self.map.environment.as_ref().and_then(|e| e.sky.as_ref()) else {
            return;
        };
        let Some((what, name)) = sky_picture(sky, k) else {
            return;
        };
        let path = picture_path(name);
        match self
            .peek_file(&path)
            .and_then(|bytes| picture(bytes, &path))
        {
            Ok(image) => {
                self.sky_pictures.insert(k, image);
            }
            Err(error) => {
                self.map
                    .notes
                    .push(format!("sky {what} {}: {error:#}", path.escape_debug()));
            }
        }
    }

    /// What the environment's sky draws (`docs/specs/render.md`, "Maps: the
    /// sky"): the gradient's rows in pairs, the upper bands first; its
    /// pictures when it is drawn with them; its clouds. None when it has
    /// neither bands nor pictures.
    fn make_sky(&mut self) {
        let mut pictures = mem::take(&mut self.sky_pictures);
        let Some(sky) = self.map.environment.as_ref().and_then(|e| e.sky.as_ref()) else {
            return;
        };
        let rgb = |[r, g, b, _]: [f32; 4]| [r, g, b];
        let bands: Vec<[[f32; 3]; 2]> = sky
            .gradient
            .as_chunks::<2>()
            .0
            .iter()
            .map(|[top, bottom]| [rgb(*top), rgb(*bottom)])
            .collect();
        let upper = bands.len().min(sky.upper_bands as usize);
        let (upper, rest) = bands.split_at(upper);
        let lower: Vec<_> = rest
            .iter()
            .take(sky.lower_bands as usize)
            .copied()
            .collect();
        let faces = sky
            .textured
            .then(|| std::array::from_fn(|k| pictures.remove(&k)));
        if upper.is_empty() && lower.is_empty() && faces.is_none() {
            return;
        }
        let clouds = pictures.remove(&6).map(|image| Clouds {
            image,
            height: sky.cloud_height,
            reach: sky.cloud_scale,
            repeats: sky.cloud_texture_scale,
            speed: sky.cloud_speed,
        });
        let sky = Sky {
            upper: upper.to_vec(),
            lower,
            faces,
            clouds,
        };
        self.map.sky = Some(sky);
    }

    /// Reads a model file: where its textures come from, and its floors.
    fn read_model(&mut self, path: String) {
        let file = self
            .take_file(&path)
            .and_then(|bytes| ModelFile::read(&path, &bytes));
        let file = match file {
            Ok(file) => Some(file),
            Err(error) => {
                self.map.notes.push(format!("{path}: {error:#}"));
                None
            }
        };
        self.model_files.insert(path, file);
    }

    /// Builds the model of the file read at `path`.
    fn build_model(&mut self, path: &str) {
        let Some(Some(file)) = self.model_files.remove(path) else {
            self.models_by_path
                .insert(path.to_owned(), (None, Vec::new()));
            return;
        };
        let floors = file.floors.clone();
        let mut notes = Vec::new();
        let model = file.build(path, &mut notes, |source| match source {
            TextureSource::Embedded(png) => Ok(TextureData::from_png(&png)?),
            TextureSource::File(file) => self.texture(&file),
            TextureSource::Missing(why) => Err(anyhow::Error::msg(why)),
        });
        self.map.notes.append(&mut notes);
        self.map.models.push(model);
        self.models_by_path
            .insert(path.to_owned(), (Some(self.map.models.len() - 1), floors));
    }

    /// The texture at `path`: decoded the first time a model uses it, and
    /// handed to the last one that does.
    fn texture(&mut self, path: &str) -> Result<TextureData> {
        if matches!(
            self.textures.get(path),
            Some(SharedTexture { decoded: None, .. })
        ) {
            let decoded = self
                .take_file(path)
                .and_then(|png| Ok(TextureData::from_png(&png)?))
                .map_err(|error| format!("{error:#}"));
            if let Some(shared) = self.textures.get_mut(path) {
                shared.decoded = Some(decoded);
            }
        }
        let Some(shared) = self.textures.get_mut(path) else {
            bail!("{path} was not asked for");
        };
        shared.uses = shared.uses.saturating_sub(1);
        let decoded = if shared.uses == 0 {
            self.textures.remove(path).and_then(|shared| shared.decoded)
        } else {
            shared.decoded.clone()
        };
        decoded
            .with_context(|| format!("{path} was not decoded"))?
            .map_err(anyhow::Error::msg)
    }

    /// Places the next objects, until it grows a tree recipe; then again,
    /// until every object is placed.
    fn place(&mut self) -> Result<()> {
        if self.forest.is_none()
            && self
                .placed
                .iter()
                .any(|p| matches!(p.thing, Thing::Tree(..)))
        {
            self.forest = Some(Forest::new(built_in()?));
        }
        let models_before = self.map.models.len();
        while let Some(object) = self.placed.get(self.next_placed) {
            self.next_placed += 1;
            let place = object_transform(object.position, object.rotation, object.offset);
            match &object.thing {
                Thing::Effect(path) => {
                    if self.parts.effects {
                        self.effect_places.push((path.clone(), place));
                    }
                }
                Thing::Model(path) => {
                    let Some((index, floors)) = self.models_by_path.get(path) else {
                        continue;
                    };
                    if !floors.is_empty() {
                        self.map.floors.add(floors, place);
                        self.map.floored += 1;
                    }
                    if let Some(index) = index {
                        self.map.objects.push((*index, place));
                    }
                }
                Thing::Tree(recipe, season) => {
                    let Some(forest) = self.forest.as_mut() else {
                        continue;
                    };
                    let tree =
                        forest.place_recipe(recipe, *season, object.position, &mut self.map.models);
                    match tree {
                        Ok((index, turn)) => self.map.objects.push((index, place * turn)),
                        Err(error) => self.map.notes.push(format!("tree: {error:#}")),
                    }
                }
            }
            if self.map.models.len() > models_before {
                break;
            }
        }
        if self.next_placed < self.placed.len() {
            self.jobs.push_front(Job::Place);
        }
        Ok(())
    }
}

/// The files given to a load, read as the asset folder's.
struct Given<'a>(&'a HashMap<String, Result<Option<Vec<u8>>, String>>);

impl ReadAsset for Given<'_> {
    fn read_asset(&self, path: &str) -> Result<Cow<'_, [u8]>, String> {
        match self.0.get(path) {
            Some(Ok(Some(bytes))) => Ok(Cow::Borrowed(bytes)),
            Some(Ok(None)) => Err(format!("{path}: no such file in the asset folder")),
            Some(Err(why)) => Err(format!("{path}: {why}")),
            None => Err(format!("{path} was not asked for")),
        }
    }
}

/// The path of a picture an environment names.
fn picture_path(name: &RawStr) -> String {
    String::from_utf8_lossy(&normalize_name(name.as_bytes())).into_owned()
}

/// The sky's pictures, by number: its six faces, then its clouds.
const SKY_PICTURES: usize = 7;

/// The sky's picture `k` ([`SKY_PICTURES`]): what it is and its name, when
/// it has one and it is drawn (the faces only when the sky is drawn with
/// them).
fn sky_picture(sky: &SkyBox, k: usize) -> Option<(&'static str, &RawStr)> {
    let (what, name) = match k {
        6 => ("clouds", &sky.cloud_texture),
        _ => ("picture", sky.faces.get(k).filter(|_| sky.textured)?),
    };
    (!name.is_empty()).then_some((what, name))
}

/// A PNG picture of the asset folder.
fn picture(bytes: &[u8], path: &str) -> Result<RgbaImage> {
    Ok(m2_render::png::decode_any(bytes)
        .with_context(|| format!("reading {path}"))?
        .0)
}
