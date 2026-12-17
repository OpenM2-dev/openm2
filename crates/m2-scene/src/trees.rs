//! openm2's trees on a map: the built-in recipes ([`TREES`]), and trees
//! grown once per recipe, season and variant and placed many times
//! ([`Forest`]). What is grown and why is in `docs/specs/render.md`,
//! "Maps: trees".

use std::collections::HashMap;
use std::f32::consts::TAU;

use anyhow::{Context, Result};
use glam::{Mat4, Vec3};
use m2_render::tree::Rng;
use m2_render::tree_texture::textures;
use m2_render::{Season, TreeBook, grow};

use crate::model::LoadedModel;

/// The built-in recipes (RON), and the words of tree files' names that pick
/// them.
pub const TREES: &str = include_str!("../trees.ron");

/// Trees grown of each recipe and season on a map; each spot takes one.
pub const VARIANTS: u64 = 4;

/// The built-in recipes, read.
pub fn built_in() -> Result<TreeBook> {
    TreeBook::parse(TREES).context("the built-in trees (crates/m2-scene/trees.ron)")
}

/// A recipe's seed: the same name always grows the same trees.
pub fn seed_of(name: &str) -> u64 {
    name.bytes().fold(0xCBF2_9CE4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01B3)
    })
}

/// The trees of a map: grown once per recipe, season and variant, placed
/// many times.
pub struct Forest {
    book: TreeBook,
    grown: HashMap<(String, Season), Vec<usize>>,
}

impl Forest {
    /// A forest growing `book`'s recipes.
    pub fn new(book: TreeBook) -> Self {
        Self {
            book,
            grown: HashMap::new(),
        }
    }

    /// The tree of `recipe` in `season` at `position`: its model, an index
    /// into `models` (where a recipe's trees are added the first time it is
    /// placed), and the turn and size this spot gives it, to apply before
    /// the object's own placement.
    pub fn place_recipe(
        &mut self,
        recipe: &str,
        season: Season,
        position: [f32; 3],
        models: &mut Vec<LoadedModel>,
    ) -> Result<(usize, Mat4)> {
        let key = (recipe.to_owned(), season);
        if !self.grown.contains_key(&key) {
            let recipe = self
                .book
                .recipe(&key.0)
                .with_context(|| format!("no tree recipe `{}`", key.0))?;
            let seed = seed_of(&key.0);
            let textures = textures(recipe, season, seed)?;
            let mut indexes = Vec::new();
            for variant in 1..=VARIANTS {
                let part = grow(recipe, season, seed.wrapping_add(variant));
                models.push(LoadedModel {
                    parts: vec![(part, textures.clone())],
                });
                indexes.push(models.len() - 1);
            }
            self.grown.insert(key.clone(), indexes);
        }
        let [x, y, z] = position.map(f32::to_bits);
        let mut rng = Rng::new(u64::from(x) << 32 ^ u64::from(y) ^ u64::from(z).rotate_left(17));
        let variant = (rng.next_u64() % VARIANTS) as usize;
        let index = self
            .grown
            .get(&key)
            .and_then(|indexes| indexes.get(variant))
            .copied()
            .context("a grown tree is missing")?;
        let turn = Mat4::from_rotation_z(rng.range(0.0, TAU));
        Ok((
            index,
            turn * Mat4::from_scale(Vec3::splat(rng.range(0.9, 1.1))),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use m2_render::tree::MAX_TREE_VERTICES;

    #[test]
    fn every_built_in_recipe_grows_in_every_season() {
        let book = built_in().unwrap();
        for (name, recipe) in &book.recipes {
            for season in Season::ALL {
                let part = grow(recipe, season, seed_of(name));
                assert!(!part.vertices.is_empty(), "{name} in {season:?}");
                assert!(part.vertices.len() <= MAX_TREE_VERTICES, "{name}");
                let textures = textures(recipe, season, seed_of(name)).unwrap();
                assert_eq!(textures.len(), 2, "{name}");
            }
        }
    }

    #[test]
    fn the_built_in_words_pick_recipes_and_seasons() {
        let book = built_in().unwrap();
        for (file, recipe, season) in [
            ("d:/ymir work/tree/x1_redoak_rt2.spt", "oak", Season::Summer),
            ("x2_coconutpalm_rt_01.spt", "palm", Season::Summer),
            ("x2_palmetto_rt_01.spt", "palmetto", Season::Summer),
            ("x1_beech_rt_winter02.spt", "beech", Season::Winter),
            (
                "x3_umbrellathorn_rt_flowers2.spt",
                "acacia",
                Season::Flowers,
            ),
            ("x2_japanesemaple_rt_fall.spt", "maple", Season::Fall),
            ("christmastree.spt", "spruce", Season::Summer),
            ("unknown.spt", "beech", Season::Summer),
        ] {
            assert_eq!(book.pick(file.as_bytes()), (recipe, season), "{file}");
        }
    }

    #[test]
    fn a_spot_always_gets_the_same_tree() {
        let mut forest = Forest::new(built_in().unwrap());
        let mut models = Vec::new();
        let spot = [100.0, 200.0, 0.0];
        let first = forest
            .place_recipe("beech", Season::Summer, spot, &mut models)
            .unwrap();
        let again = forest
            .place_recipe("beech", Season::Summer, spot, &mut models)
            .unwrap();
        assert_eq!(first, again);
        assert_eq!(models.len(), VARIANTS as usize);
        forest
            .place_recipe("beech", Season::Fall, [0.0; 3], &mut models)
            .unwrap();
        assert_eq!(models.len(), 2 * VARIANTS as usize);
    }
}
