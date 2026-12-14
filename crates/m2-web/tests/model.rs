//! The model file the page reads, on any system: textures stored in it and
//! beside it, and the addresses it fetches.

use m2_formats::RawStr;
use m2_formats::gltf::{Glb, write_glb};
use m2_formats::model::{Bone, Group, Mesh, Model, Skeleton, Texture, Vertices};
use m2_web::model::{TextureSource, asset_url, model_path, read, rest_bounds};

/// A 1 × 1 PNG.
fn png() -> Vec<u8> {
    m2_render::png::encode(&m2_formats::RgbaImage::new(1, 1).unwrap()).unwrap()
}

/// Two triangles of a 100 × 100 square, each with a texture: the first
/// stored in the file, the second `skin/body.png` beside it.
fn model() -> Model {
    let mesh = Mesh {
        name: RawStr::from("square"),
        vertices: Vertices {
            positions: vec![
                [-50.0, 0.0, 0.0],
                [50.0, 0.0, 0.0],
                [50.0, 0.0, 100.0],
                [-50.0, 0.0, 100.0],
            ],
            normals: vec![[0.0, -1.0, 0.0]; 4],
            uvs: vec![[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
            bone_indices: Vec::new(),
            bone_weights: Vec::new(),
        },
        indices: vec![0, 1, 2, 0, 2, 3],
        groups: vec![
            Group {
                first: 0,
                count: 3,
                texture: Some(0),
            },
            Group {
                first: 3,
                count: 3,
                texture: Some(1),
            },
        ],
        bones: vec![RawStr::from("root")],
    };
    Model {
        name: RawStr::from("square"),
        skeleton: Skeleton {
            name: RawStr::from("root"),
            bones: vec![Bone {
                name: RawStr::from("root"),
                parent: None,
                local: Default::default(),
                inverse_world: [
                    1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
                ],
            }],
        },
        meshes: vec![mesh],
        textures: vec![
            Texture {
                file: RawStr::from("stored.png"),
                embedded: Some(0),
                ..Texture::default()
            },
            Texture::file("skin/body.png"),
        ],
    }
}

fn glb() -> Vec<u8> {
    write_glb(&Glb {
        generator: "test",
        models: &[model()],
        images: &[png()],
        ..Glb::default()
    })
    .unwrap()
}

#[test]
fn reads_the_model_and_where_its_textures_are() {
    let file = read("ymir work/npc/square.glb", &glb()).unwrap();
    assert_eq!(file.part.indices.len(), 6);
    assert_eq!(
        file.textures,
        [
            TextureSource::Embedded(png()),
            TextureSource::File("ymir work/npc/skin/body.png".to_owned()),
        ]
    );
    let bounds = rest_bounds(&file.part).unwrap();
    assert!((bounds.min.z - 0.0).abs() < 1e-3 && (bounds.max.z - 100.0).abs() < 1e-3);
}

#[test]
fn a_texture_that_leaves_the_folder_is_missing() {
    let mut model = model();
    model.textures[1] = Texture::file("../../../secret.png");
    let bytes = write_glb(&Glb {
        generator: "test",
        models: &[model],
        images: &[png()],
        ..Glb::default()
    })
    .unwrap();
    let file = read("npc/square.glb", &bytes).unwrap();
    assert!(matches!(&file.textures[1], TextureSource::Missing(_)));
}

#[test]
fn something_else_is_not_a_model() {
    assert!(read("npc/square.glb", b"not a glb").is_err());
}

#[test]
fn the_page_names_a_model_from_the_folders_root() {
    assert_eq!(model_path("/npc/a.glb").unwrap(), "npc/a.glb");
    assert_eq!(model_path("npc/./a.glb").unwrap(), "npc/a.glb");
    assert_eq!(
        model_path("../a.glb").unwrap_err(),
        "`../a.glb`: it leaves the asset folder"
    );
    assert!(model_path("").is_err());
}

#[test]
fn addresses_encode_each_name() {
    assert_eq!(
        asset_url("ymir work/pc/warrior/warrior_4-1.png"),
        "assets/ymir%20work/pc/warrior/warrior_4-1.png"
    );
    assert_eq!(asset_url("a#b?c/é.png"), "assets/a%23b%3Fc/%C3%A9.png");
}
