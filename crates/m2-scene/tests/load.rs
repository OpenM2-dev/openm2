//! A map read in steps from files in memory, as a page fetches them: what
//! each step asks for, and the map it makes.

use std::collections::HashMap;

use m2_assets::actor_file::References;
use m2_assets::effect_file::EffectFile;
use m2_assets::folder::{FORMAT, to_toml};
use m2_assets::map_file::{AreaFile, MapFile, ObjectFile, TextureFile};
use m2_assets::{AssetError, AssetStore, LateOnce};
use m2_formats::RawStr;
use m2_formats::gltf::{Glb, MeshEffectGlb, write_glb, write_mesh_effect};
use m2_formats::mde::{EffectMesh, Layout, MeshEffect, MeshFrame};
use m2_formats::model::{Group, Mesh, Model, Texture, Vertices};
use m2_formats::script::effect::{
    EffectData, Element, Emitter, MeshElement, ParticleElement, ParticleLook,
};
use m2_render::ElementParts;
use m2_scene::{EffectLibrary, LoadedMap, MapLoad, MapParts, MapReading, Step};

/// A PNG of one colour, `side` pixels a side.
fn png(side: u32) -> Vec<u8> {
    let image = m2_formats::RgbaImage::filled(side, side, [200, 100, 50, 255]).unwrap();
    m2_render::png::encode(&image).unwrap()
}

/// A square floor tile 2 m a side, textured with `texture`, and its floor.
fn tile(texture: &str) -> Vec<u8> {
    let mesh = Mesh {
        name: RawStr::from("tile"),
        vertices: Vertices {
            positions: vec![
                [0.0, 0.0, 0.0],
                [200.0, 0.0, 0.0],
                [200.0, 200.0, 0.0],
                [0.0, 200.0, 0.0],
            ],
            normals: vec![[0.0, 0.0, 1.0]; 4],
            uvs: vec![[0.0, 0.0]; 4],
            bone_indices: Vec::new(),
            bone_weights: Vec::new(),
        },
        indices: vec![0, 1, 2, 0, 2, 3],
        groups: vec![Group {
            first: 0,
            count: 6,
            texture: Some(0),
        }],
        bones: Vec::new(),
    };
    let model = Model {
        name: RawStr::from("tile"),
        meshes: vec![mesh],
        textures: vec![Texture::file(texture)],
        ..Model::default()
    };
    write_glb(&Glb {
        generator: "test",
        models: &[model],
        floors: &[[[0.0, 0.0, 10.0], [200.0, 0.0, 10.0], [200.0, 200.0, 10.0]]],
        ..Glb::default()
    })
    .unwrap()
}

/// References written as they are given.
struct AsWritten;

impl References for AsWritten {
    fn refer(&mut self, game_path: &[u8]) -> String {
        String::from_utf8_lossy(game_path).into_owned()
    }

    fn texture_name(&mut self, game_path: &[u8]) -> String {
        self.refer(game_path)
    }
}

/// A fire: sparks drawn with `spark.png`, and the flame mesh effect beside
/// it.
fn fire() -> Vec<u8> {
    let sparks = ParticleElement {
        emitter: Emitter {
            max_emission_count: 1,
            ..Emitter::default()
        },
        particle: ParticleLook {
            textures: vec![RawStr::from("spark.png")],
            ..ParticleLook::default()
        },
        ..ParticleElement::default()
    };
    let flame = MeshElement {
        file: RawStr::from("flame.glb"),
        ..MeshElement::default()
    };
    let data = EffectData {
        elements: vec![Element::Particle(Box::new(sparks)), Element::Mesh(flame)],
        ..EffectData::default()
    };
    to_toml(&EffectFile::from_effect(&data, None, &mut AsWritten), false)
        .unwrap()
        .into_bytes()
}

/// A mesh effect of one triangle, drawn with `flame.png`.
fn flame() -> Vec<u8> {
    let effect = MeshEffect {
        layout: Layout::EffectData,
        meshes: vec![EffectMesh {
            name: RawStr::from("Plane01"),
            texture: RawStr::default(),
            frames: vec![MeshFrame {
                visibility: 1.0,
                positions: vec![[0.0; 3], [100.0, 0.0, 0.0], [0.0, 100.0, 0.0]],
                indices: vec![0, 1, 2],
                uvs: vec![[0.0; 2]; 3],
                uv_indices: vec![0, 1, 2],
            }],
        }],
    };
    write_mesh_effect(&MeshEffectGlb {
        generator: "test",
        effect: &effect,
        textures: &[Some(RawStr::from("flame.png"))],
    })
    .unwrap()
}

fn object(at: [f64; 3]) -> ObjectFile {
    ObjectFile {
        at,
        ..ObjectFile::default()
    }
}

/// An asset folder in memory: map `m`, 2 × 1 areas of which only the west
/// one is there, a terrain texture, and on it two tiles sharing a
/// texture (one placed twice), a tile whose file is missing, a tree, a
/// fire placed twice and an effect whose file is missing.
fn folder() -> HashMap<String, Vec<u8>> {
    let map = MapFile {
        format: FORMAT,
        size: [2, 1],
        cell: 2.0,
        height_step: 0.5,
        textures: vec![TextureFile {
            number: 1,
            file: "ground.png".to_owned(),
            repeat: [4.0, 4.0],
        }],
        ..MapFile::default()
    };
    let area = AreaFile {
        format: FORMAT,
        objects: vec![
            ObjectFile {
                model: Some("/houses/a.glb".to_owned()),
                ..object([10.0, -10.0, 0.0])
            },
            ObjectFile {
                model: Some("/houses/a.glb".to_owned()),
                ..object([20.0, -10.0, 0.0])
            },
            ObjectFile {
                model: Some("/houses/b.glb".to_owned()),
                ..object([30.0, -10.0, 0.0])
            },
            ObjectFile {
                model: Some("/houses/gone.glb".to_owned()),
                ..object([40.0, -10.0, 0.0])
            },
            ObjectFile {
                tree: Some("beech".to_owned()),
                ..object([50.0, -10.0, 0.0])
            },
            ObjectFile {
                effect: Some("/fire.effect.toml".to_owned()),
                ..object([60.0, -10.0, 0.0])
            },
            ObjectFile {
                effect: Some("/smoke.effect.toml".to_owned()),
                ..object([70.0, -10.0, 0.0])
            },
            ObjectFile {
                effect: Some("/fire.effect.toml".to_owned()),
                ..object([80.0, -10.0, 0.0])
            },
        ],
        ..AreaFile::default()
    };
    // Flat ground at 0.
    let heights = vec![0u16; 131 * 131];
    let tiles = vec![1u8; 258 * 258];
    HashMap::from([
        (
            "m/map.toml".to_owned(),
            to_toml(&map, false).unwrap().into_bytes(),
        ),
        (
            "m/000000/heights.png".to_owned(),
            m2_render::png::encode_grey16(131, 131, &heights, None).unwrap(),
        ),
        (
            "m/000000/tiles.png".to_owned(),
            m2_render::png::encode_grey8(258, 258, &tiles, None).unwrap(),
        ),
        (
            "m/000000/area.toml".to_owned(),
            to_toml(&area, false).unwrap().into_bytes(),
        ),
        ("m/ground.png".to_owned(), png(8)),
        ("houses/a.glb".to_owned(), tile("wall.png")),
        ("houses/b.glb".to_owned(), tile("wall.png")),
        ("houses/wall.png".to_owned(), png(4)),
        ("fire.effect.toml".to_owned(), fire()),
        ("flame.glb".to_owned(), flame()),
        ("spark.png".to_owned(), png(2)),
        ("flame.png".to_owned(), png(2)),
    ])
}

/// Reads map `m` of `files`, each step's files given at once; the files
/// each step asked for, in order, and the map.
fn load(files: &HashMap<String, Vec<u8>>, parts: MapParts) -> (Vec<Vec<String>>, LoadedMap) {
    let (asked, map, _) = load_into(files, parts, EffectLibrary::default());
    (asked, map)
}

/// As [`load`], its effects read into `library`, which it gives back.
fn load_into(
    files: &HashMap<String, Vec<u8>>,
    parts: MapParts,
    library: EffectLibrary,
) -> (Vec<Vec<String>>, LoadedMap, EffectLibrary) {
    let mut load = MapLoad::new("m", parts).with_library(library);
    let mut asked = Vec::new();
    let map = loop {
        match load.step().unwrap() {
            Step::Read(paths) => {
                for path in &paths {
                    load.give(path, files.get(path).cloned());
                }
                asked.push(paths);
            }
            Step::Busy => {}
            Step::Done(map) => break *map,
        }
    };
    (asked, map, load.into_library())
}

#[test]
fn each_step_asks_for_the_files_the_last_named() {
    let (asked, _) = load(&folder(), MapParts::default());
    assert_eq!(asked[0], ["m/map.toml"]);
    assert_eq!(asked[1], ["m/000000/heights.png", "m/001000/heights.png"]);
    // Only the area that has heights, the terrain's texture.
    assert_eq!(
        asked[2],
        [
            "m/000000/area.toml",
            "m/000000/shadows.png",
            "m/000000/tiles.png",
            "m/000000/water.png",
            "m/ground.png",
        ]
    );
    // Each model file once, in the order they are first placed.
    assert_eq!(
        asked[3],
        ["houses/a.glb", "houses/b.glb", "houses/gone.glb"]
    );
    // Their texture once, though two models use it.
    assert_eq!(asked[4], ["houses/wall.png"]);
    // The effect files, each once; the meshes they name; then the
    // pictures both name.
    assert_eq!(asked[5], ["fire.effect.toml", "smoke.effect.toml"]);
    assert_eq!(asked[6], ["flame.glb"]);
    assert_eq!(asked[7], ["flame.png", "spark.png"]);
    assert_eq!(asked.len(), 8);
}

#[test]
fn the_map_has_what_its_files_say() {
    let (_, map) = load(&folder(), MapParts::default());
    assert_eq!(map.areas.len(), 1);
    assert_eq!(map.layers.len(), 1);
    assert!(map.layers[0].is_some());
    // Two tiles, then the four grown beeches.
    assert_eq!(map.models.len(), 2 + 4);
    for model in &map.models[..2] {
        assert!(model.parts[0].1[0].is_some(), "the shared wall texture");
    }
    // Three tiles and the tree: the missing tile is left out with a note.
    assert_eq!(map.objects.len(), 4);
    assert_eq!(map.objects[0].0, map.objects[1].0);
    // The missing effect too.
    assert_eq!(
        map.notes,
        [
            "houses/gone.glb: houses/gone.glb: no such file in the asset folder",
            "smoke.effect.toml: smoke.effect.toml: no such file in the asset folder",
        ]
    );
    // Each placed tile's floor, 10 cm up.
    assert_eq!(map.floored, 3);
    assert_eq!(map.floors.len(), 3);
    assert_eq!(map.ground_at(1_150.0, -950.0), Some(10.0));
    assert_eq!(map.height_at(1_150.0, -950.0), Some(0.0));
    // The fire where it is placed, twice, read once with its pictures.
    assert_eq!(map.effects.len(), 2);
    assert!(std::sync::Arc::ptr_eq(&map.effects[0].0, &map.effects[1].0));
    assert_eq!(map.effects[0].1.w_axis.x, 6_000.0);
    let parts = &map.effects[0].0.parts;
    assert_eq!(
        parts[0],
        ElementParts::Particle {
            textures: vec![Some(0)]
        }
    );
    assert!(
        matches!(&parts[1], ElementParts::Mesh { file: Some(_), textures } if textures == &[Some(1)]),
        "{parts:?}"
    );
}

#[test]
fn effects_read_before_are_not_asked_for_again() {
    let files = folder();
    let (_, _, mut library) = load_into(&files, MapParts::default(), EffectLibrary::default());
    assert_eq!(library.take_pending().len(), 2);
    let (asked, map, mut library) = load_into(&files, MapParts::default(), library);
    assert_eq!(asked.len(), 5);
    assert_eq!(map.effects.len(), 2);
    // Nothing new to upload; the missing effect isn't noted again.
    assert!(library.take_pending().is_empty());
    assert!(
        map.notes.iter().all(|n| !n.contains("smoke")),
        "{:?}",
        map.notes
    );
}

#[test]
fn without_effects_their_files_are_not_asked_for() {
    let parts = MapParts {
        effects: false,
        ..MapParts::default()
    };
    let (asked, map) = load(&folder(), parts);
    assert_eq!(asked.len(), 5);
    assert!(map.effects.is_empty());
    assert_eq!(map.objects.len(), 4);
}

#[test]
fn without_objects_it_reads_only_the_ground() {
    let parts = MapParts {
        objects: false,
        ..MapParts::default()
    };
    let (asked, map) = load(&folder(), parts);
    assert_eq!(asked.len(), 3);
    assert_eq!(map.areas.len(), 1);
    assert!(map.models.is_empty() && map.objects.is_empty() && map.effects.is_empty());
}

#[test]
fn only_the_areas_near_the_point_are_read() {
    // The east area, 256 m east: nothing there has heights.
    let parts = MapParts {
        focus: Some((40_000.0, 10_000.0)),
        radius: Some(1_000.0),
        ..MapParts::default()
    };
    let mut load = MapLoad::new("m", parts);
    let files = folder();
    let mut steps = 0;
    let error = loop {
        steps += 1;
        match load.step() {
            Ok(Step::Read(paths)) => {
                for path in &paths {
                    load.give(path, files.get(path).cloned());
                }
            }
            Ok(_) => {}
            Err(error) => break error,
        }
    };
    assert!(
        format!("{error:#}").starts_with("no areas to draw"),
        "{error:#}"
    );
    assert_eq!(steps, 3);
    // The load is over.
    assert!(load.step().is_err());
}

#[test]
fn a_missing_map_file_is_an_error() {
    let mut load = MapLoad::new("/nowhere/", MapParts::default());
    let Ok(Step::Read(paths)) = load.step() else {
        panic!("the map file first");
    };
    assert_eq!(paths, ["nowhere/map.toml"]);
    load.give("nowhere/map.toml", None);
    let error = load.step().unwrap_err();
    assert_eq!(
        format!("{error:#}"),
        "reading the map nowhere/map.toml: no such file in the asset folder"
    );
}

/// Files in memory as an asset store.
struct Store(HashMap<String, Vec<u8>>);

impl AssetStore for Store {
    fn exists(&self, path: &str) -> bool {
        self.0.contains_key(path)
    }

    fn read(&self, path: &str) -> Result<Vec<u8>, AssetError> {
        self.0
            .get(path)
            .cloned()
            .ok_or_else(|| AssetError::NotFound(RawStr::from(path)))
    }
}

/// A map whose files come late (a page's) is read over calls, one for each
/// step that asks for files and a last; it is the map read at once, which
/// a store whose files are there reads in one call.
#[test]
fn a_map_whose_files_come_late_is_read_over_calls_the_same() {
    let (asked, at_once) = load(&folder(), MapParts::default());
    let late = LateOnce::new(Store(folder()));
    let mut reading = MapReading::new("m", MapParts::default());
    let mut library = EffectLibrary::default();
    let mut calls = 0;
    let map = loop {
        calls += 1;
        assert!(calls < 50, "never read");
        if let Some(map) = reading.advance(&late, &mut library).unwrap() {
            break map;
        }
    };
    assert_eq!(calls, asked.len() + 1);
    assert_eq!(map.areas.len(), at_once.areas.len());
    assert_eq!(map.models.len(), at_once.models.len());
    assert_eq!(map.objects.len(), at_once.objects.len());
    assert_eq!(map.effects.len(), at_once.effects.len());
    assert_eq!(map.notes, at_once.notes);
    // Its effects' pictures are the caller's to upload.
    assert_eq!(library.take_pending().len(), 2);

    let mut reading = MapReading::new("m", MapParts::default());
    let mut library = EffectLibrary::default();
    assert!(
        reading
            .advance(&Store(folder()), &mut library)
            .unwrap()
            .is_some()
    );
}

#[test]
fn a_file_not_given_is_an_error_not_a_hang() {
    let files = folder();
    let mut load = MapLoad::new("m", MapParts::default());
    let Ok(Step::Read(paths)) = load.step() else {
        panic!("the map file first");
    };
    load.give(&paths[0], files.get(&paths[0]).cloned());
    // The heights asked for, none given.
    assert!(matches!(load.step(), Ok(Step::Read(_))));
    let error = load.step().unwrap_err();
    assert!(
        format!("{error:#}").starts_with("no areas to draw"),
        "{error:#}"
    );
}

#[test]
fn two_terrain_textures_may_name_one_file() {
    let mut files = folder();
    let mut map = MapFile::parse(std::str::from_utf8(&files["m/map.toml"]).unwrap()).unwrap();
    map.textures.push(TextureFile {
        number: 2,
        file: "ground.png".to_owned(),
        repeat: [8.0, 8.0],
    });
    files.insert(
        "m/map.toml".to_owned(),
        to_toml(&map, false).unwrap().into_bytes(),
    );
    let (_, map) = load(&files, MapParts::default());
    assert_eq!(map.layers.len(), 2);
    assert!(map.layers.iter().all(Option::is_some));
    assert!(
        map.notes.iter().all(|n| !n.contains("ground")),
        "{:?}",
        map.notes
    );
}
