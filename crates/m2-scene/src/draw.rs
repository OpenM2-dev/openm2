//! A map on the GPU ([`GpuMap`]), the light, colours and fog of its
//! environment ([`scene`]), and a camera looking at it ([`Viewpoint`]),
//! moved as a viewer drags, scrolls and walks ([`turn`], [`zoom`], [`walk`]).

use anyhow::{Context, Result, bail};
use glam::{Mat4, Vec3};
use m2_render::{
    Camera, Fog, Gpu, GpuArea, GpuPart, GpuPlaced, GpuSky, GpuTerrainSet, Renderer, Scene, World,
};

use crate::map::LoadedMap;

/// What a map looks like on the GPU.
pub struct GpuMap {
    /// The terrain's textures.
    pub set: GpuTerrainSet,
    /// Its areas' terrain and water.
    pub areas: Vec<GpuArea>,
    /// Each placed model's parts, each drawn at every object placing it.
    pub placed: Vec<GpuPlaced>,
    /// The sky.
    pub sky: Option<GpuSky>,
}

impl GpuMap {
    /// Uploads `map`, a repeat of a terrain texture covering `span`
    /// centimetres at scale 1, all at once ([`MapUpload`] goes a piece at
    /// a time).
    pub fn upload(gpu: &Gpu, renderer: &Renderer, map: &LoadedMap, span: f32) -> Result<Self> {
        let mut upload = MapUpload::new(span);
        while upload.step(gpu, renderer, map)? {}
        upload.finish()
    }

    /// What the renderer draws of it: `areas` of its own, its objects, and
    /// `parts` drawn once each (characters, items).
    pub fn world<'a>(&'a self, areas: &'a [&'a GpuArea], parts: &'a [&'a GpuPart]) -> World<'a> {
        World {
            terrain: Some(&self.set),
            areas,
            parts,
            placed: &self.placed,
            sky: self.sky.as_ref(),
            ..World::default()
        }
    }
}

/// A map being uploaded a piece at a time, so that a page draws and answers
/// its input in between: the terrain's textures, then each area, each
/// model with every place its objects put it, and the sky.
pub struct MapUpload {
    span: f32,
    set: Option<GpuTerrainSet>,
    areas: Vec<GpuArea>,
    /// Each model's places, by its index in the map: taken as the model
    /// goes up.
    places: Option<Vec<Vec<Mat4>>>,
    /// The models up so far.
    models: usize,
    /// Their parts, at their places.
    placed: Vec<GpuPlaced>,
    sky: Option<Option<GpuSky>>,
}

impl MapUpload {
    /// An upload of a map, a repeat of a terrain texture covering `span`
    /// centimetres at scale 1.
    pub fn new(span: f32) -> Self {
        Self {
            span,
            set: None,
            areas: Vec::new(),
            places: None,
            models: 0,
            placed: Vec::new(),
            sky: None,
        }
    }

    /// Uploads the next piece of `map`, the same map every time; false
    /// once every piece is up.
    pub fn step(&mut self, gpu: &Gpu, renderer: &Renderer, map: &LoadedMap) -> Result<bool> {
        if self.set.is_none() {
            self.set = Some(renderer.upload_layers(gpu, &map.layers, self.span)?);
        } else if let Some(area) = map.areas.get(self.areas.len()) {
            self.areas.push(renderer.upload_area(gpu, area)?);
        } else if let Some(model) = map.models.get(self.models) {
            let places = self
                .places
                .get_or_insert_with(|| places_by_model(map))
                .get_mut(self.models)
                .map(std::mem::take)
                .unwrap_or_default();
            self.models += 1;
            // A model no object places is never drawn: it isn't uploaded.
            if !places.is_empty() {
                for (part, textures) in &model.parts {
                    let part = renderer.upload(gpu, part, textures)?;
                    self.placed.push(renderer.place(gpu, part, &places)?);
                }
            }
        } else if self.sky.is_none() {
            let sky = map.sky.as_ref().map(|sky| renderer.upload_sky(gpu, sky));
            self.sky = Some(sky.transpose()?);
        } else {
            return Ok(false);
        }
        Ok(true)
    }

    /// How far it is: pieces up, of pieces in all.
    pub fn progress(&self, map: &LoadedMap) -> (usize, usize) {
        let done = usize::from(self.set.is_some())
            + self.areas.len()
            + self.models
            + usize::from(self.sky.is_some());
        (done, map.areas.len() + map.models.len() + 2)
    }

    /// The map on the GPU, once [`Self::step`] says every piece is up.
    pub fn finish(self) -> Result<GpuMap> {
        let (Some(set), Some(sky)) = (self.set, self.sky) else {
            bail!("the map is not uploaded yet");
        };
        Ok(GpuMap {
            set,
            areas: self.areas,
            placed: self.placed,
            sky,
        })
    }
}

/// Where `map`'s objects place each of its models, by the model's index;
/// objects naming no model are left out.
fn places_by_model(map: &LoadedMap) -> Vec<Vec<Mat4>> {
    let mut places = vec![Vec::new(); map.models.len()];
    for (model, transform) in &map.objects {
        if let Some(list) = places.get_mut(*model) {
            list.push(*transform);
        }
    }
    places
}

/// The light, colours and fog of the map's environment, or the defaults;
/// fog only with `fog`.
pub fn scene(map: &LoadedMap, camera: Camera, fog: bool) -> Scene {
    let mut scene = Scene::new(camera);
    let bounds = map.bounds();
    scene.far = bounds.map(|b| b.radius() * 4.0 + camera.distance * 2.0);
    scene.background = [0.55, 0.65, 0.8, 1.0];
    let Some(environment) = &map.environment else {
        scene.light = Some(Vec3::new(-0.35, -0.56, 0.75));
        return scene;
    };
    if let Some([x, y, z]) = environment.light_direction {
        scene.light = Some(-Vec3::new(x, y, z));
    }
    let rgb = |c: [f32; 4]| [c[0], c[1], c[2]];
    if let (Some(light), Some(material)) = (environment.background, environment.material) {
        let times = |a: [f32; 4], b: [f32; 4]| [a[0] * b[0], a[1] * b[1], a[2] * b[2]];
        scene.diffuse = times(light.diffuse, material.diffuse);
        let ambient = times(light.ambient, material.ambient);
        let emissive = rgb(material.emissive);
        scene.ambient = [
            ambient[0] + emissive[0],
            ambient[1] + emissive[1],
            ambient[2] + emissive[2],
        ];
    }
    if let Some(setting) = environment.fog {
        let colour = rgb(setting.colour);
        scene.background = [
            f64::from(colour[0]),
            f64::from(colour[1]),
            f64::from(colour[2]),
            1.0,
        ];
        if fog && setting.enabled && setting.far > setting.near {
            scene.fog = Some(Fog {
                start: setting.near,
                end: setting.far,
                colour,
            });
        }
    }
    scene
}

/// Where a camera looks at a map from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewpoint {
    /// The point looked at, in metres east and south of the map's top left
    /// corner; the middle of the map without it.
    pub at: Option<(f32, f32)>,
    /// Metres the point is raised over the ground.
    pub above: f32,
    /// Metres from the point; far enough for the whole map without it.
    pub distance: Option<f32>,
    /// Degrees around the point; 0 looks north.
    pub yaw: f32,
    /// Degrees of height; 90 looks straight down.
    pub pitch: f32,
}

impl Default for Viewpoint {
    /// The whole map, from the south, 50° up.
    fn default() -> Self {
        Self {
            at: None,
            above: 0.0,
            distance: None,
            yaw: 0.0,
            pitch: 50.0,
        }
    }
}

impl Viewpoint {
    /// The camera at this viewpoint on `map`, for a picture `aspect` times
    /// as wide as it is high.
    pub fn camera(&self, map: &LoadedMap, aspect: f32) -> Result<Camera> {
        let bounds = map.bounds().context("the map has no terrain")?;
        // Straight down has no "up" on screen: stay just short of it, so
        // north stays at the top.
        let pitch = self.pitch.clamp(-89.9, 89.9).to_radians();
        let yaw = self.yaw.to_radians();
        let target = match self.at {
            Some((x, y)) => {
                let (x, y) = (x * 100.0, -y * 100.0);
                let z = map.ground_at(x, y).unwrap_or(bounds.center().z);
                Vec3::new(x, y, z)
            }
            None => bounds.center(),
        } + Vec3::Z * self.above * 100.0;
        let mut camera = Camera::framing(bounds, yaw, pitch, aspect);
        camera.target = target;
        if let Some(distance) = self.distance {
            camera.distance = distance * 100.0;
        }
        Ok(camera)
    }
}

/// Radians a camera turns per pixel dragged.
pub const TURN: f32 = 0.01;

/// Turns `camera` around its point as a drag of `dx`, `dy` pixels says,
/// between looking almost along the ground and straight down.
pub fn turn(camera: &mut Camera, dx: f32, dy: f32) {
    camera.yaw -= dx * TURN;
    camera.pitch = (camera.pitch + dy * TURN).clamp(0.05, 1.55);
}

/// Brings `camera` closer by `lines` of a mouse wheel, or further with
/// fewer than none, between 2 m and 5 km away.
pub fn zoom(camera: &mut Camera, lines: f32) {
    camera.distance = (camera.distance * 0.9f32.powf(lines)).clamp(200.0, 500_000.0);
}

/// Moves `camera`'s point over the ground of `map` for `seconds`: `ahead`
/// and `side` are 1 forward or right, -1 back or left, 0 neither; `fast`
/// is four times faster.
pub fn walk(camera: &mut Camera, map: &LoadedMap, ahead: f32, side: f32, fast: bool, seconds: f32) {
    if ahead == 0.0 && side == 0.0 {
        return;
    }
    let (sin, cos) = camera.yaw.sin_cos();
    let forward = Vec3::new(-sin, cos, 0.0);
    let right = Vec3::new(cos, sin, 0.0);
    let speed = camera.distance.max(500.0) * if fast { 2.0 } else { 0.5 };
    let mut target = camera.target + (forward * ahead + right * side) * speed * seconds;
    if let Some(z) = map.ground_at(target.x, target.y) {
        target.z = z;
    }
    camera.target = target;
}
