//! glTF files read into parts with where their textures come from, then
//! built.

use m2_formats::RawStr;
use m2_formats::gltf::{Glb, write_glb};
use m2_formats::model::{Bone, Group, Mesh, Model, Skeleton, Texture, Vertices};
use m2_scene::{ModelFile, TextureSource};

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

fn glb(model: Model) -> Vec<u8> {
    write_glb(&Glb {
        generator: "test",
        models: &[model],
        images: &[png()],
        ..Glb::default()
    })
    .unwrap()
}

#[test]
fn reads_the_model_and_where_its_textures_are() {
    let file = ModelFile::read("ymir work/npc/square.glb", &glb(model())).unwrap();
    assert_eq!(file.parts.len(), 1);
    let (part, sources) = &file.parts[0];
    assert_eq!(part.indices.len(), 6);
    assert_eq!(
        sources,
        &[
            TextureSource::Embedded(png()),
            TextureSource::File("ymir work/npc/skin/body.png".to_owned()),
        ]
    );
    assert_eq!(
        file.texture_files().collect::<Vec<_>>(),
        ["ymir work/npc/skin/body.png"]
    );
}

#[test]
fn a_texture_that_leaves_the_folder_is_missing() {
    let mut model = model();
    model.textures[1] = Texture::file("../../../secret.png");
    let file = ModelFile::read("npc/square.glb", &glb(model)).unwrap();
    assert!(matches!(&file.parts[0].1[1], TextureSource::Missing(_)));
    assert_eq!(file.texture_files().count(), 0);
}

#[test]
fn a_model_is_built_with_the_textures_found_and_notes_for_the_rest() {
    let file = ModelFile::read("npc/square.glb", &glb(model())).unwrap();
    let mut notes = Vec::new();
    let model = file.build("npc/square.glb", &mut notes, |source| match source {
        TextureSource::Embedded(png) => Ok(m2_render::TextureData::from_png(&png)?),
        _ => anyhow::bail!("no such file"),
    });
    let textures = &model.parts[0].1;
    assert!(textures[0].is_some());
    assert!(textures[1].is_none());
    assert_eq!(
        notes,
        ["npc/square.glb: texture skin/body.png: no such file"]
    );
}

#[test]
fn something_else_is_not_a_model() {
    assert!(ModelFile::read("npc/square.glb", b"not a glb").is_err());
}
