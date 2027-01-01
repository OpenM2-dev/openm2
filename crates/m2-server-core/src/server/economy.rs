//! Build mode's items (`docs/specs/server/session.md`, "Build mode"): the
//! game masters of a world that lets them build it lay items on the
//! ground, and say what an NPC's shop sells, what a monster leaves and what
//! new characters start with, in place of the content's. Every change
//! holds at once, is kept in storage whole ([`StoreRequest::SaveEconomy`])
//! and is told to the players who may build.

use std::collections::BTreeMap;
use std::sync::Arc;

use m2_content::{
    Content, Drop, Errors, GoldDrop, Good, MAX_START_ITEMS, MonsterKind, ShopGood, Start, StartItem,
};
use m2_protocol::profile::openm2::{
    self as msg, AskEconomy, CharacterStart, LayItem, MonsterLoot, ServerMessage, SetLoot, SetShop,
    SetStart, ShopOpened, ShopStock,
};

use super::items::Held;
use super::shops::{OpenShop, shop_goods};
use super::{Effect, Server, Stage, Waiter};
use crate::store::{Economy, KeptDrop, KeptGood, Loot, RequestId, StoreRequest};
use crate::time::{ConnId, Millis};

/// AskEconomy's kinds.
const SHOP: u8 = 0;
const LOOT: u8 = 1;
const START: u8 = 2;

/// A certain chance, in parts per million.
const CERTAIN: u32 = 1_000_000;
/// The most items one MonsterLoot carries.
const LOOT_TOLD: usize = 100;

/// The world's own economy: what storage keeps, and what of it the content
/// has, which is what the world goes by.
#[derive(Debug, Default)]
pub(super) struct WorldEconomy {
    kept: Economy,
    shops: BTreeMap<u32, Vec<ShopGood>>,
    loots: BTreeMap<u32, Loot>,
    start: Option<Start>,
}

impl WorldEconomy {
    /// What `kept` holds that `content` has: an item, NPC or monster it
    /// lacks (the player's client was imported again) is left out here and
    /// stays in what is kept.
    fn new(kept: Economy, content: &Content) -> Self {
        let shops = kept
            .shops
            .iter()
            .filter(|(npc, _)| content.check_shop(**npc, &[]).is_ok())
            .map(|(npc, goods)| {
                let mut sold: Vec<Good> = Vec::new();
                let mut placed = Vec::new();
                for good in goods {
                    sold.push(content_good(*npc, good));
                    match content.check_shop(*npc, &sold) {
                        Ok(all) => placed = all,
                        Err(_) => {
                            sold.pop();
                        }
                    }
                }
                (*npc, placed)
            })
            .collect();
        let loots = kept
            .loots
            .iter()
            .map(|(monster, loot)| {
                let drops = loot
                    .drops
                    .iter()
                    .filter(|drop| content.check_drop(&content_drop(*monster, drop)).is_ok())
                    .copied()
                    .collect();
                (*monster, Loot { drops, ..*loot })
            })
            .collect();
        let start = kept.start.clone().and_then(|mut start| {
            let items = std::mem::take(&mut start.items);
            content.check_start(&start).ok()?;
            for item in items {
                start.items.push(item);
                if content.check_start(&start).is_err() {
                    start.items.pop();
                }
            }
            Some(start)
        });
        Self {
            kept,
            shops,
            loots,
            start,
        }
    }
}

fn content_good(npc: u32, good: &KeptGood) -> Good {
    Good {
        npc,
        item: good.item,
        count: good.count,
        price: Some(good.price),
    }
}

fn content_drop(monster: u32, drop: &KeptDrop) -> Drop {
    Drop {
        monster,
        item: drop.item,
        count: drop.count,
        chance: percent(drop.chance),
    }
}

/// A chance in parts per million, as the content's files say it.
fn percent(ppm: u32) -> f64 {
    f64::from(ppm) / 10_000.0
}

/// The first of `errors` as a line for the builder: `No item 5 in
/// items.toml.`
fn line(errors: &Errors) -> String {
    let why = errors
        .iter()
        .next()
        .map(|error| error.message.as_str())
        .unwrap_or_default();
    let mut chars = why.chars();
    chars.next().map_or_else(String::new, |first| {
        format!("{}{}.", first.to_uppercase(), chars.as_str())
    })
}

/// The races of `mask` (bit `n` race `n`), as the content lists them: none
/// for every race.
fn races(mask: u8) -> Vec<u8> {
    if mask == u8::MAX {
        return Vec::new();
    }
    (0..8).filter(|race| mask & (1 << race) != 0).collect()
}

/// The races of a starting item, as the wire's mask.
fn race_mask(item: &StartItem) -> u8 {
    (0..8)
        .filter(|race| item.for_race(*race))
        .fold(0, |mask, race| mask | (1 << race))
}

impl Server {
    /// The same server, with `economy` in place of its content's, as
    /// storage kept it (Build mode). What the content lacks stays in the
    /// list and out of the world.
    #[must_use]
    pub fn with_economy(mut self, economy: Economy) -> Self {
        self.economy = WorldEconomy::new(economy, &self.content);
        self
    }

    /// The world's own economy, as storage keeps it.
    pub fn economy(&self) -> &Economy {
        &self.economy.kept
    }

    /// What the shop of NPCs numbered `npc` sells: a builder's, else the
    /// content's; empty without one.
    pub(super) fn shop_of(&self, npc: u32) -> &[ShopGood] {
        self.economy
            .shops
            .get(&npc)
            .map_or_else(|| self.content.shop(npc), Vec::as_slice)
    }

    /// What a builder said monster `monster` leaves, if one did.
    pub(super) fn own_loot(&self, monster: u32) -> Option<&Loot> {
        self.economy.loots.get(&monster)
    }

    /// What new characters start with: a builder's, else the content's.
    pub(super) fn start_kit(&self) -> &Start {
        self.economy
            .start
            .as_ref()
            .unwrap_or_else(|| self.content.start())
    }

    /// True if the player on `conn` may send one of these messages; else
    /// the connection closes.
    fn economy_allowed(&mut self, now: Millis, conn: ConnId) -> bool {
        if self.stage(conn) != Some(Stage::Game) {
            self.close(now, conn, "building out of turn");
            return false;
        }
        if !self.may_build(conn) {
            self.close(now, conn, "building a world it may not build");
            return false;
        }
        true
    }

    /// LayItem: an item on the ground, for anyone to take, as one dropped
    /// there.
    pub(super) fn lay_item(&mut self, now: Millis, conn: ConnId, lay: LayItem) {
        if !self.economy_allowed(now, conn) {
            return;
        }
        let at = (lay.x, lay.y);
        let refused = match self.content.item(lay.vnum) {
            None => Some(format!("No item {}.", lay.vnum)),
            Some(_) if lay.vnum == m2_content::GOLD_VNUM => Some(format!("No item {}.", lay.vnum)),
            Some(item) if lay.count == 0 || lay.count > item.stack() => Some(format!(
                "{} comes 1 to {} at a time.",
                item.name,
                item.stack()
            )),
            Some(_) => self.reaches(now, conn, at).err().or_else(|| {
                (self.ground.len() >= self.config.max_ground_items)
                    .then(|| "Too much lies on the ground already.".to_owned())
            }),
        };
        if let Some(why) = refused {
            self.info(conn, &why);
            return;
        }
        self.lay(Held::new(lay.vnum, lay.count), 0, at, None, now);
        self.built(
            conn,
            format!(
                "laid {} of item {} at ({}, {})",
                lay.count, lay.vnum, at.0, at.1
            ),
        );
    }

    /// AskEconomy: the shop, loot or start asked about.
    pub(super) fn ask_economy(&mut self, now: Millis, conn: ConnId, ask: AskEconomy) {
        if !self.economy_allowed(now, conn) {
            return;
        }
        let told = match ask.kind {
            SHOP => self.shop_stock(ask.number),
            LOOT => self.monster_loot(ask.number),
            START => self.character_start(),
            _ => {
                self.close(now, conn, "asking about a kind that is none");
                return;
            }
        };
        self.send(conn, told);
    }

    /// SetShop: what every NPC of a number sells. The players who have such
    /// a shop open are shown it anew.
    pub(super) fn set_shop(&mut self, now: Millis, conn: ConnId, set: SetShop) {
        if !self.economy_allowed(now, conn) {
            return;
        }
        let npc = set.npc;
        let content = Arc::clone(&self.content);
        if content
            .monster(npc)
            .is_none_or(|monster| monster.kind != MonsterKind::Npc)
        {
            self.refuse(conn, &format!("No NPC {npc}."), self.shop_stock(npc));
            return;
        }
        let change = match set.offers {
            None => {
                self.economy.kept.shops.remove(&npc);
                self.economy.shops.remove(&npc);
                format!("the shop of NPC {npc} is the content's again")
            }
            Some(offers) => {
                let goods: Vec<Good> = offers
                    .iter()
                    .map(|offer| Good {
                        npc,
                        item: offer.vnum,
                        count: offer.count,
                        price: offer
                            .price
                            .or_else(|| least_price(&content, offer.vnum, offer.count)),
                    })
                    .collect();
                let placed = match content.check_shop(npc, &goods) {
                    Ok(placed) if self.room_for(&self.economy.kept.shops, npc) => placed,
                    Ok(_) => {
                        let why = self.too_many("shops");
                        self.refuse(conn, &why, self.shop_stock(npc));
                        return;
                    }
                    Err(errors) => {
                        self.refuse(conn, &line(&errors), self.shop_stock(npc));
                        return;
                    }
                };
                let kept = placed
                    .iter()
                    .map(|good| KeptGood {
                        item: good.item,
                        count: good.count,
                        price: good.price,
                    })
                    .collect();
                let change = format!("the shop of NPC {npc} sells {} goods", placed.len());
                self.economy.kept.shops.insert(npc, kept);
                self.economy.shops.insert(npc, placed);
                change
            }
        };
        self.economy_changed(conn, &self.shop_stock(npc), change);
        self.show_shop_again(npc);
    }

    /// SetLoot: what every monster of a number leaves.
    pub(super) fn set_loot(&mut self, now: Millis, conn: ConnId, set: SetLoot) {
        if !self.economy_allowed(now, conn) {
            return;
        }
        let monster = set.monster;
        let content = Arc::clone(&self.content);
        if content
            .monster(monster)
            .is_none_or(|monster| monster.kind == MonsterKind::Npc)
        {
            let why = format!("No monster {monster}.");
            self.refuse(conn, &why, self.monster_loot(monster));
            return;
        }
        let change = match set.loot {
            None => {
                self.economy.kept.loots.remove(&monster);
                self.economy.loots.remove(&monster);
                format!("monster {monster} leaves what the content says again")
            }
            Some(loot) => {
                let loot = match checked_loot(&content, monster, &loot) {
                    Ok(loot) if self.room_for(&self.economy.kept.loots, monster) => loot,
                    Ok(_) => {
                        let why = self.too_many("monsters' drops");
                        self.refuse(conn, &why, self.monster_loot(monster));
                        return;
                    }
                    Err(errors) => {
                        self.refuse(conn, &line(&errors), self.monster_loot(monster));
                        return;
                    }
                };
                let change = format!(
                    "monster {monster} leaves {} to {} gold and {} items",
                    loot.gold[0],
                    loot.gold[1],
                    loot.drops.len()
                );
                self.economy.kept.loots.insert(monster, loot.clone());
                self.economy.loots.insert(monster, loot);
                change
            }
        };
        self.economy_changed(conn, &self.monster_loot(monster), change);
    }

    /// SetStart: what new characters start with; those there are keep what
    /// they have.
    pub(super) fn set_start(&mut self, now: Millis, conn: ConnId, set: SetStart) {
        if !self.economy_allowed(now, conn) {
            return;
        }
        let change = match set.start {
            None => {
                self.economy.kept.start = None;
                self.economy.start = None;
                "new characters start as the content says again".to_owned()
            }
            Some(start) => {
                let start = self.content_start(&start);
                if let Err(errors) = self.content.check_start(&start) {
                    self.refuse(conn, &line(&errors), self.character_start());
                    return;
                }
                let change = format!(
                    "new characters start at level {} with {} gold and {} items",
                    start.level,
                    start.gold,
                    start.items.len()
                );
                self.economy.kept.start = Some(start.clone());
                self.economy.start = Some(start);
                change
            }
        };
        self.economy_changed(conn, &self.character_start(), change);
    }

    /// A start as the content says it. An item without races goes to those
    /// that may use it, worn if it is worn somewhere; to all when none may.
    fn content_start(&self, start: &msg::Start) -> Start {
        let items = start
            .items
            .iter()
            .map(|item| {
                let known = self.content.item(item.vnum);
                let (mask, wear) = match known {
                    Some(known) if item.races == 0 => {
                        (known.races(), known.wear_position().is_some())
                    }
                    _ => (item.races, item.worn),
                };
                StartItem {
                    item: item.vnum,
                    count: item.count,
                    races: races(mask),
                    wear,
                }
            })
            .collect();
        Start {
            level: start.level,
            gold: start.gold,
            items,
        }
    }

    /// Whether `kept`, shops or loots, may hold one for `number`: it does
    /// already, or there is room.
    fn room_for<T>(&self, kept: &BTreeMap<u32, T>, number: u32) -> bool {
        kept.contains_key(&number) || kept.len() < usize::from(self.config.max_economy)
    }

    fn too_many(&self, what: &str) -> String {
        format!(
            "This world changes {} {what} at most.",
            self.config.max_economy
        )
    }

    /// Nothing changed: the builder is told why, and `now`, how it is.
    fn refuse(&mut self, conn: ConnId, why: &str, now: ServerMessage) {
        self.info(conn, why);
        self.send(conn, now);
    }

    /// The economy changed: kept, told to the builders, and recorded.
    fn economy_changed(&mut self, conn: ConnId, told: &ServerMessage, change: String) {
        self.next_request += 1;
        let request = RequestId(self.next_request);
        self.requests.insert(request, Waiter::Economy);
        self.out.push(Effect::Store {
            request,
            what: StoreRequest::SaveEconomy {
                economy: self.economy.kept.clone(),
            },
        });
        self.tell_builders(told);
        self.built(conn, change);
    }

    /// The players with a shop of NPC `npc` open see what it sells now.
    fn show_shop_again(&mut self, npc: u32) {
        let open: Vec<(ConnId, u32)> = self
            .conns
            .keys()
            .filter_map(|conn| {
                let OpenShop::Npc { vid, vnum } = self.player(*conn)?.shop? else {
                    return None;
                };
                (vnum == npc).then_some((*conn, vid))
            })
            .collect();
        for (conn, vid) in open {
            let goods = shop_goods(self.shop_of(npc));
            self.send(conn, ServerMessage::ShopOpened(ShopOpened { vid, goods }));
        }
    }

    fn shop_stock(&self, npc: u32) -> ServerMessage {
        let goods = self.shop_of(npc);
        ServerMessage::ShopStock(ShopStock {
            npc,
            own: self.economy.shops.contains_key(&npc),
            goods: goods
                .iter()
                .map(|good| msg::ShopGood {
                    position: good.position,
                    vnum: good.item,
                    price: good.price,
                    count: good.count,
                })
                .collect(),
        })
    }

    fn monster_loot(&self, monster: u32) -> ServerMessage {
        let own = self.own_loot(monster);
        let (gold, gold_chance, drops) = match own {
            Some(loot) => (loot.gold, loot.gold_chance, loot.drops.clone()),
            None => {
                let (gold, chance) = match self.content.gold(monster) {
                    Some(gold) => (gold.amount, gold.chance_ppm()),
                    None => (
                        self.content
                            .monster(monster)
                            .map_or([0, 0], |monster| monster.gold),
                        CERTAIN,
                    ),
                };
                let drops = self.content.drops(monster).iter().map(|drop| KeptDrop {
                    item: drop.item,
                    count: drop.count,
                    chance: drop.chance_ppm(),
                });
                (gold, chance, drops.take(LOOT_TOLD).collect())
            }
        };
        ServerMessage::MonsterLoot(MonsterLoot {
            monster,
            own: own.is_some(),
            loot: msg::Loot {
                gold_least: gold[0],
                gold_most: gold[1],
                gold_chance,
                drops: drops
                    .iter()
                    .map(|drop| msg::LootDrop {
                        vnum: drop.item,
                        count: drop.count,
                        chance: drop.chance,
                    })
                    .collect(),
            },
        })
    }

    fn character_start(&self) -> ServerMessage {
        let start = self.start_kit();
        ServerMessage::CharacterStart(CharacterStart {
            own: self.economy.start.is_some(),
            start: msg::Start {
                level: start.level,
                gold: start.gold,
                items: start
                    .items
                    .iter()
                    .take(MAX_START_ITEMS)
                    .map(|item| msg::StartItem {
                        vnum: item.item,
                        count: item.count,
                        races: race_mask(item),
                        worn: item.wear,
                    })
                    .collect(),
            },
        })
    }
}

/// The price of a good a builder gave none: the item's own, or for one
/// without, what it sells back for, the least the content's rules allow.
/// `None` for an item that is none, or a price past what is counted: the
/// rules say so.
fn least_price(content: &Content, item: u32, count: u8) -> Option<u32> {
    let item = content.item(item)?;
    let each = item.buy_price.max(item.sell_value());
    each.checked_mul(u32::from(count))
}

/// The loot a builder asks for, if the content's rules let `monster` leave
/// it.
fn checked_loot(content: &Content, monster: u32, loot: &msg::Loot) -> Result<Loot, Errors> {
    let gold = [loot.gold_least, loot.gold_most];
    if gold != [0, 0] {
        content.check_gold(&GoldDrop {
            monster,
            amount: gold,
            chance: percent(loot.gold_chance),
        })?;
    }
    let drops: Vec<KeptDrop> = loot
        .drops
        .iter()
        .map(|drop| KeptDrop {
            item: drop.vnum,
            count: drop.count,
            chance: drop.chance,
        })
        .collect();
    for drop in &drops {
        content.check_drop(&content_drop(monster, drop))?;
    }
    Ok(Loot {
        gold,
        gold_chance: if gold == [0, 0] {
            CERTAIN
        } else {
            loot.gold_chance
        },
        drops,
    })
}
