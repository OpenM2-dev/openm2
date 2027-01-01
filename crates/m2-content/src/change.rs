//! Changes to a content's shops, drops and start while a server runs
//! (Build mode, `docs/specs/server/session.md`): checked by the rules the
//! folder's files follow, so that what a builder makes could be written as
//! those files. The content itself never changes.

use crate::error::Errors;
use crate::load::{Ctx, Loc, Located};
use crate::model::{Content, Drop, GoldDrop, Good, ShopGood, Start};
use crate::validate::{
    MAX_START_ITEMS, ShopGrid, check_drop, check_gold, check_good, check_start_gold,
    check_start_item, check_start_level,
};

/// The files these entries would be in.
const SHOPS: &str = "shops.toml";
const DROPS: &str = "drops.toml";
const START: &str = "start.toml";

impl Content {
    /// `goods` as the whole shop of the NPCs numbered `npc` (each good's
    /// own `npc` is not read), laid out in its places in their order. As in
    /// `shops.toml`; an NPC that teaches, keeps a stable or the storerooms,
    /// upgrades or founds guilds has no shop.
    pub fn check_shop(&self, npc: u32, goods: &[Good]) -> Result<Vec<ShopGood>, Errors> {
        let mut ctx = Ctx::new(None);
        let does = if self.teacher(npc).is_some() {
            Some("teaches skills")
        } else if self.mounts().is_some_and(|mounts| mounts.is_stable(npc)) {
            Some("keeps a stable")
        } else if self.upgrades().smith(npc).is_some() {
            Some("upgrades items")
        } else if self.storerooms().is_keeper(npc) {
            Some("keeps the storerooms")
        } else if self.guilds().is_registrar(npc) {
            Some("founds guilds")
        } else {
            None
        };
        if let Some(does) = does.filter(|_| !goods.is_empty()) {
            ctx.file_error(SHOPS, format!("npc {npc} {does}: it has no shop"));
        }
        let mut grid = ShopGrid::default();
        let placed = goods
            .iter()
            .filter_map(|good| {
                let good = Located::new(Good { npc, ..*good }, SHOPS, None);
                check_good(&mut ctx, self, &mut grid, &good)
            })
            .collect();
        ctx.errors.into_result(placed)
    }

    /// Whether `drop` could be in `drops.toml`.
    pub fn check_drop(&self, drop: &Drop) -> Result<(), Errors> {
        let mut ctx = Ctx::new(None);
        check_drop(&mut ctx, self, &Located::new(drop.clone(), DROPS, None));
        ctx.errors.into_result(())
    }

    /// Whether `gold` could be in `drops.toml`.
    pub fn check_gold(&self, gold: &GoldDrop) -> Result<(), Errors> {
        let mut ctx = Ctx::new(None);
        check_gold(&mut ctx, self, &Located::new(gold.clone(), DROPS, None));
        ctx.errors.into_result(())
    }

    /// Whether `start` could be `start.toml`.
    pub fn check_start(&self, start: &Start) -> Result<(), Errors> {
        let mut ctx = Ctx::new(None);
        let loc = Loc {
            file: START.to_owned(),
            span: None,
        };
        check_start_level(&mut ctx, self, &loc, start.level);
        check_start_gold(&mut ctx, &loc, start.gold);
        if start.items.len() > MAX_START_ITEMS {
            ctx.file_error(START, format!("more than {MAX_START_ITEMS} starting items"));
        }
        for item in start.items.iter().take(MAX_START_ITEMS) {
            check_start_item(&mut ctx, self, &Located::new(item.clone(), START, None));
        }
        ctx.errors.into_result(())
    }
}
