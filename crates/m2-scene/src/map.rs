//! A map read ([`LoadedMap`]): what it draws, where one stands on it, and
//! where a ray meets it.

use std::sync::Arc;

use glam::{Mat4, Vec3};
use m2_assets::map_file::MAP_FILE;
use m2_formats::script::environment::Environment;
use m2_render::{AreaMesh, Bounds, EffectModel, Sky, TerrainLayer};

use crate::floors::Floors;
use crate::model::LoadedModel;

/// What of a map [`crate::MapLoad`] reads.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MapParts {
    /// Only the areas within `radius` centimetres of `focus` (centimetres
    /// east and south of the map's top left corner), when both are given.
    pub focus: Option<(f32, f32)>,
    /// See `focus`.
    pub radius: Option<f32>,
    /// Buildings, trees, effects and sound spots.
    pub objects: bool,
    /// The effects, with the objects, read with their meshes and pictures.
    pub effects: bool,
}

impl Default for MapParts {
    /// The whole map, with everything on it.
    fn default() -> Self {
        Self {
            focus: None,
            radius: None,
            objects: true,
            effects: true,
        }
    }
}

/// A sound spot of a map, placed.
#[derive(Debug, Clone, PartialEq)]
pub struct MapSound {
    /// Where it is, world centimetres.
    pub position: Vec3,
    /// The sound file's path in the asset folder.
    pub sound: Vec<u8>,
    /// How far it is heard, in centimetres.
    pub range: f32,
    /// The share of `range` heard at full loudness, as the area file says it.
    pub full: f32,
}

/// Everything a map draws, and where one stands on it.
#[derive(Debug, Default)]
pub struct LoadedMap {
    /// Its areas' terrain and water.
    pub areas: Vec<AreaMesh>,
    /// The terrain's textures by tile value, from 1.
    pub layers: Vec<Option<TerrainLayer>>,
    /// Models by path, then the trees grown for it.
    pub models: Vec<LoadedModel>,
    /// (model, transform) per placed object.
    pub objects: Vec<(usize, Mat4)>,
    /// (effect, transform) per placed effect that could be read; their
    /// textures are numbered by the load's [`crate::EffectLibrary`].
    pub effects: Vec<(Arc<EffectModel>, Mat4)>,
    /// The sound spots.
    pub sounds: Vec<MapSound>,
    /// The floors of the buildings and dungeon blocks.
    pub floors: Floors,
    /// The number of objects with floors.
    pub floored: usize,
    /// Its light, fog and sky, as its map file says them.
    pub environment: Option<Environment>,
    /// The environment's sky, with its pictures.
    pub sky: Option<Sky>,
    /// What could not be read, and was left out.
    pub notes: Vec<String>,
}

impl LoadedMap {
    /// The box around the terrain.
    pub fn bounds(&self) -> Option<Bounds> {
        self.areas
            .iter()
            .map(|a| a.bounds)
            .reduce(|a, b| a.union(b))
    }

    /// The terrain's height at world (`x`, `y`).
    pub fn height_at(&self, x: f32, y: f32) -> Option<f32> {
        self.areas.iter().find_map(|a| a.height_at(x, y))
    }

    /// The water's height at world (`x`, `y`), where a cell is under
    /// water.
    pub fn water_at(&self, x: f32, y: f32) -> Option<f32> {
        self.areas.iter().find_map(|a| a.water_at(x, y))
    }

    /// The height one stands at at world (`x`, `y`): the highest floor over
    /// it, or the terrain where that is higher.
    pub fn ground_at(&self, x: f32, y: f32) -> Option<f32> {
        match (self.height_at(x, y), self.floors.height_at(x, y)) {
            (Some(terrain), Some(floor)) => Some(terrain.max(floor)),
            (terrain, floor) => terrain.or(floor),
        }
    }

    /// Where a ray from `origin` along the unit vector `direction` first
    /// meets the ground ([`Self::ground_at`]), within `reach` centimetres;
    /// `None` if it does not (it points at the sky, or leaves the areas
    /// loaded).
    pub fn pick(&self, origin: Vec3, direction: Vec3, reach: f32) -> Option<Vec3> {
        let above = |p: Vec3| self.ground_at(p.x, p.y).map(|h| p.z - h);
        // March in steps of a metre, then halve the last step until it is
        // under a centimetre.
        const STEP: f32 = 100.0;
        let mut previous = 0.0;
        let mut along = 0.0;
        while along < reach {
            along += STEP;
            let point = origin + direction * along;
            if above(point).is_some_and(|d| d <= 0.0) {
                let (mut low, mut high) = (previous, along);
                while high - low > 1.0 {
                    let middle = (low + high) * 0.5;
                    if above(origin + direction * middle).is_some_and(|d| d <= 0.0) {
                        high = middle;
                    } else {
                        low = middle;
                    }
                }
                let hit = origin + direction * high;
                return Some(Vec3::new(hit.x, hit.y, self.ground_at(hit.x, hit.y)?));
            }
            previous = along;
        }
        None
    }
}

/// The path of the map file `name` names in an asset folder: a map file's
/// path, or the folder of one (`metin2_map_a1`, holding
/// `metin2_map_a1/map.toml`).
pub fn map_file_path(name: &str) -> String {
    let name = name.trim_matches('/');
    if name.ends_with(".toml") {
        name.to_owned()
    } else if name.is_empty() {
        MAP_FILE.to_owned()
    } else {
        format!("{name}/{MAP_FILE}")
    }
}

/// The object's placement: its position, raised by its height offset, and
/// its rotations (degrees) about z, then y, then x.
pub fn object_transform(position: [f32; 3], rotation: [f32; 3], offset: f32) -> Mat4 {
    let [x, y, z] = position;
    let [rx, ry, rz] = rotation.map(f32::to_radians);
    Mat4::from_translation(Vec3::new(x, y, z + offset))
        * Mat4::from_rotation_z(rz)
        * Mat4::from_rotation_y(ry)
        * Mat4::from_rotation_x(rx)
}

#[cfg(test)]
mod tests {
    use m2_formats::map::grid::{HeightMap, TileMap};
    use m2_render::{AreaInput, MapScale};

    use super::*;

    /// An area of flat ground 10 m up, with a floor 1 m over it on the 2 m
    /// square south-east of 10 m east, 8 m south, and one under the ground
    /// further east.
    fn map() -> LoadedMap {
        let area = AreaMesh::new(&AreaInput {
            x: 0,
            y: 0,
            heights: &HeightMap::flat(2000),
            tiles: &TileMap::filled(1),
            shadows: None,
            water: None,
            scale: MapScale {
                cell: 200.0,
                height: 0.5,
            },
        })
        .unwrap();
        let square = |x: f32, z: f32| {
            [
                [
                    [x, -1000.0, z],
                    [x + 200.0, -1000.0, z],
                    [x + 200.0, -800.0, z],
                ],
                [[x, -1000.0, z], [x + 200.0, -800.0, z], [x, -800.0, z]],
            ]
        };
        let mut floors = Floors::default();
        floors.add(&square(1000.0, 1100.0), Mat4::IDENTITY);
        floors.add(&square(2000.0, 900.0), Mat4::IDENTITY);
        LoadedMap {
            areas: vec![area],
            floors,
            floored: 2,
            ..LoadedMap::default()
        }
    }

    #[test]
    fn one_stands_on_a_floor_over_the_ground_not_under_it() {
        let map = map();
        assert_eq!(map.height_at(1100.0, -900.0), Some(1000.0));
        assert_eq!(map.ground_at(1100.0, -900.0), Some(1100.0));
        assert_eq!(map.ground_at(500.0, -900.0), Some(1000.0));
        assert_eq!(map.ground_at(2100.0, -900.0), Some(1000.0));
        // Off the map, nothing.
        assert_eq!(map.ground_at(-500.0, 500.0), None);
    }

    #[test]
    fn a_ray_meets_a_floor() {
        let map = map();
        // Straight down onto the floor.
        let hit = map
            .pick(Vec3::new(1100.0, -900.0, 5000.0), Vec3::NEG_Z, 10_000.0)
            .unwrap();
        assert!((hit.z - 1100.0).abs() < 0.01, "{hit}");
        // At knee height from the west, onto its edge.
        let hit = map
            .pick(Vec3::new(500.0, -900.0, 1050.0), Vec3::X, 10_000.0)
            .unwrap();
        assert!((hit.x - 1000.0).abs() < 2.0, "{hit}");
        assert!((hit.z - 1100.0).abs() < 0.01, "{hit}");
    }

    #[test]
    fn a_map_is_named_by_its_folder_or_its_file() {
        assert_eq!(map_file_path("metin2_map_a1"), "metin2_map_a1/map.toml");
        assert_eq!(map_file_path("/maps/a1/"), "maps/a1/map.toml");
        assert_eq!(map_file_path("maps/a1.toml"), "maps/a1.toml");
        assert_eq!(map_file_path(""), "map.toml");
    }
}
