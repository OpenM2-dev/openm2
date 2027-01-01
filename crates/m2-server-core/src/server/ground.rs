//! Items on the ground (`docs/specs/server/world.md`, "The ground"):
//! dropping, picking up, what monsters leave behind, who sees what, and
//! how long items lie there.

use std::collections::BTreeSet;
use std::sync::Arc;

use m2_content::{GOLD_VNUM, Item, Rolled, bonus};
use m2_protocol::profile::openm2::{
    DropItem, GroundItemAdd, GroundItemRemove, ItemOwnership, PickUp, ServerMessage,
};

use super::grid::within;
use super::hello::shown;
use super::items::{BAG, Held, INVENTORY, item_set};
use super::mobs::below;
use super::{Holder, Server};
use crate::time::{ConnId, Millis};

/// How far a monster's drops land from where it died, east and south, at
/// most (openm2: QCX puts them all on one point).
const SCATTER: u32 = 50;

/// An item lying on the ground.
#[derive(Debug, Clone)]
pub(super) struct GroundItem {
    /// The item's number; [`GOLD_VNUM`] for gold.
    vnum: u32,
    /// How many of the item; 0 for gold.
    count: u8,
    /// The item's sockets, and the bonuses of this copy of it.
    sockets: [u32; 3],
    bonuses: Rolled,
    /// How much gold, for gold.
    gold: u32,
    at: (i32, i32),
    /// Who alone may pick it up while it is owned: a character's number
    /// and its name.
    owner: Option<(u32, String)>,
    owned_until: Millis,
    expires: Millis,
    /// The players that see it.
    watchers: BTreeSet<ConnId>,
}

/// The longest item name in a chat line, in bytes.
const ITEM_NAME_SHOWN: usize = 64;

impl Server {
    /// Whether the player on `conn` may drop something now: it may handle
    /// its items, and neither [`crate::Config::drop_burst`] drops in
    /// [`crate::Config::drop_window`] nor
    /// [`crate::Config::max_ground_items`] on the ground stop it (openm2).
    fn may_drop(&mut self, now: Millis, conn: ConnId) -> bool {
        if !self.may_handle_items(now, conn) || self.ground.len() >= self.config.max_ground_items {
            return false;
        }
        let (burst, window) = (self.config.drop_burst, self.config.drop_window);
        let Some(player) = self.player_mut(conn) else {
            return false;
        };
        player.drops.retain(|at| now.since(*at) < window);
        player.drops.len() < burst
    }

    /// DropItem: some or all of a bag item (never a worn one) goes to the
    /// ground where the player stands, with no owner (QCX). The count must
    /// be 1 to its stack, all of it when something sets it apart
    /// ([`Held::is_plain`]). Nothing while dead or when [`Server::may_drop`]
    /// says no. The player is saved at once, so the item leaves storage
    /// before anyone can pick it up and be saved with it.
    pub(super) fn drop_item(&mut self, now: Millis, conn: ConnId, drop: DropItem) {
        if !self.may_drop(now, conn) || drop.window != INVENTORY || drop.slot >= BAG {
            return;
        }
        let Some(player) = self.player_mut(conn) else {
            return;
        };
        let Some(held) = player.bag.get(drop.slot) else {
            return;
        };
        let Some((dropped, after)) = held.parts(drop.count) else {
            return;
        };
        let at = player.position(now);
        player.bag.set(drop.slot, after);
        player.drops.push(now);
        self.send(conn, item_set(&self.content, drop.slot, after));
        self.lay(dropped, 0, at, None, now);
        self.save(now, conn);
    }

    /// DropGold: `amount` of the purse, 1 to what it holds, goes to the
    /// ground where the player stands, with no owner, as [`Server::drop_item`]
    /// does an item.
    pub(super) fn drop_gold(&mut self, now: Millis, conn: ConnId, amount: u32) {
        if !self.may_drop(now, conn) {
            return;
        }
        let Some(player) = self.player_mut(conn) else {
            return;
        };
        if amount == 0 || amount > player.character.gold {
            return;
        }
        let at = player.position(now);
        player.character.gold -= amount;
        player.drops.push(now);
        self.send_points(conn);
        self.lay(Held::new(GOLD_VNUM, 0), amount, at, None, now);
        self.save(now, conn);
    }

    /// PickUp: an item the player sees, within
    /// [`crate::Config::pick_up_reach`] (openm2: QCX checks no distance),
    /// that is not someone else's while it is owned; a fellow of its party's
    /// it may take, unless the item may not be given. Gold goes to the
    /// purse up to [`crate::Config::max_gold`], shared by its party
    /// ([`Self::take_gold`]), an item into the bag, a fellow's into its own
    /// while that has room; then
    /// it leaves the ground at once (QCX waits for its next map update and
    /// can give it twice). Anything else is ignored; someone else's item,
    /// a full purse or bag get a line in the chat.
    pub(super) fn pick_up(&mut self, now: Millis, conn: ConnId, pick: PickUp) {
        if !self.may_handle_items(now, conn) {
            return;
        }
        let vid = pick.vid;
        let Some(player) = self.player(conn) else {
            return;
        };
        let Some(item) = self.ground.get(&vid) else {
            return;
        };
        if !player.seen.contains(&vid)
            || !within(player.position(now), item.at, self.config.pick_up_reach)
        {
            return;
        }
        let me = player.character.id;
        let content = Arc::clone(&self.content);
        let (vnum, count, gold) = (item.vnum, item.count, item.gold);
        let (sockets, bonuses) = (item.sockets, item.bonuses);
        // Someone else's: a fellow of our party's may be taken for it.
        let theirs = item
            .owner
            .as_ref()
            .filter(|(owner, _)| *owner != me && now < item.owned_until)
            .map(|(owner, _)| *owner);
        let given = vnum == GOLD_VNUM || content.item(vnum).is_some_and(Item::may_be_given);
        let fellow = theirs
            .filter(|_| given)
            .and_then(|owner| self.fellow(conn, owner));
        if theirs.is_some() && fellow.is_none() {
            self.info(conn, "That is not yours yet.");
            return;
        }
        if vnum == GOLD_VNUM {
            if !self.take_gold(conn, gold, now) {
                self.info(conn, "You cannot carry more gold.");
                return;
            }
        } else {
            let held = Held {
                vnum,
                count,
                sockets,
                bonuses,
            };
            let name = content
                .item(vnum)
                .map_or("an item", |item| item.name.as_str());
            let mut name = shown(name, ITEM_NAME_SHOWN);
            if count > 1 {
                name = format!("{name} ({count})");
            }
            let of = |c| {
                self.player(c)
                    .map(|p| p.character.name.clone())
                    .unwrap_or_default()
            };
            let (mine, theirs) = (of(conn), fellow.map(of).unwrap_or_default());
            if let Some(fellow) = fellow.filter(|fellow| self.take_item(*fellow, held)) {
                self.info(conn, &format!("You picked up {name} for {theirs}."));
                self.info(fellow, &format!("{mine} picked up {name} for you."));
            } else if self.take_item(conn, held) {
                self.info(conn, &format!("You picked up {name}."));
                if let Some(fellow) = fellow {
                    let line = format!("Your bag is full: {mine} picked up your {name}.");
                    self.info(fellow, &line);
                }
            } else {
                self.info(conn, "Your bag is full.");
                return;
            }
        }
        self.remove_ground(vid);
    }

    /// `held` goes into the bag of the player on `conn`, all of it or
    /// nothing. Returns whether it did.
    fn take_item(&mut self, conn: ConnId, held: Held) -> bool {
        let content = Arc::clone(&self.content);
        let changes = self
            .player_mut(conn)
            .and_then(|player| player.bag.give_held(&content, held));
        let Some(changes) = changes else {
            return false;
        };
        for (slot, held) in changes {
            self.send(conn, item_set(&content, slot, Some(held)));
        }
        true
    }

    /// `gold` picked up by the player on `conn` goes to its purse, or as
    /// much to each member of its party near it
    /// ([`Self::gold_shared_by`]), what is left over and what the others
    /// can't carry to the player. False, with nothing given, when the
    /// player can't carry its own part.
    fn take_gold(&mut self, conn: ConnId, gold: u32, now: Millis) -> bool {
        let most = self.config.max_gold;
        let sharers = self.gold_shared_by(conn, now);
        let share = gold / u32::try_from(sharers.len()).unwrap_or(1).max(1);
        let fits = |purse: u32, more: u32| purse.checked_add(more).filter(|sum| *sum <= most);
        let taking: Vec<ConnId> = sharers
            .into_iter()
            .filter(|other| *other != conn && share > 0)
            .filter(|other| {
                self.player(*other)
                    .is_some_and(|p| fits(p.character.gold, share).is_some())
            })
            .collect();
        let given = share.saturating_mul(u32::try_from(taking.len()).unwrap_or(0));
        let Some(own) = self
            .player(conn)
            .and_then(|p| fits(p.character.gold, gold.saturating_sub(given)))
        else {
            return false;
        };
        if let Some(player) = self.player_mut(conn) {
            player.character.gold = own;
        }
        self.send_points(conn);
        for other in taking {
            if let Some(player) = self.player_mut(other) {
                player.character.gold = player.character.gold.saturating_add(share);
            }
            self.send_points(other);
        }
        true
    }

    /// What monster `vnum` leaves where it died: gold, and each of its drops
    /// by its chance. The gold is the first of `owners`' and the items
    /// theirs in turn, one in a party's its members' in turn
    /// ([`Self::loot_turn`]), for [`crate::Config::owner_time`]. The gold is the
    /// operator's `[[gold]]` for it (`drops.toml`) by its chance, else its
    /// own range whenever its most is above 0 (openm2: QCX drops no gold).
    /// A builder's loot for it takes the place of all of these.
    pub(super) fn drop_loot(&mut self, vnum: u32, at: (i32, i32), owners: &[ConnId], now: Millis) {
        let content = Arc::clone(&self.content);
        let Some(monster) = content.monster(vnum) else {
            return;
        };
        let Some(first) = owners.first().copied() else {
            return;
        };
        let mut turns = owners.iter().cycle();
        let own = self.own_loot(vnum).cloned();
        let (gold, chance) = match (&own, content.gold(vnum)) {
            (Some(loot), _) => (loot.gold, Some(loot.gold_chance)),
            (None, Some(gold)) => (gold.amount, Some(gold.chance_ppm())),
            (None, None) => (monster.gold, None),
        };
        let [least, most] = match chance {
            Some(chance) if below(&mut self.world_rng, 1_000_000) >= chance => [0, 0],
            _ => gold,
        };
        // What the first wears may double each.
        let worn = self.gear(first).bonuses;
        if most > 0 {
            let mut gold = self.roll(least, most);
            if self.chance(worn.of(bonus::DOUBLE_GOLD)) {
                gold = gold.saturating_mul(2);
            }
            // A pile no purse holds could never be taken.
            let gold = gold.min(self.config.max_gold);
            if gold > 0 {
                let place = self.scatter(at);
                let owner = self.owner(first);
                self.lay(Held::new(GOLD_VNUM, 0), gold, place, owner, now);
            }
        }
        let drops: Vec<(Held, u32)> = match own {
            Some(loot) => loot
                .drops
                .iter()
                .map(|drop| (Held::new(drop.item, drop.count), drop.chance))
                .collect(),
            None => content
                .drops(vnum)
                .iter()
                .map(|drop| (Held::new(drop.item, drop.count), drop.chance_ppm()))
                .collect(),
        };
        let times = if !drops.is_empty() && self.chance(worn.of(bonus::DOUBLE_DROPS)) {
            2
        } else {
            1
        };
        for (item, chance) in drops {
            if below(&mut self.world_rng, 1_000_000) < chance {
                for _ in 0..times {
                    let place = self.scatter(at);
                    let whose = turns.next().copied().unwrap_or(first);
                    let whose = self.loot_turn(whose, at, now);
                    let owner = self.owner(whose);
                    let item = self.found(item);
                    self.lay(item, 0, place, owner, now);
                }
            }
        }
    }

    /// The player on `conn` as an item's owner.
    fn owner(&self, conn: ConnId) -> Option<(u32, String)> {
        self.player(conn)
            .map(|player| (player.character.id, player.character.name.clone()))
    }

    /// A point up to [`SCATTER`] from `at` each way.
    fn scatter(&mut self, at: (i32, i32)) -> (i32, i32) {
        let mut offset = || {
            i32::try_from(below(&mut self.world_rng, 2 * SCATTER + 1)).unwrap_or(0)
                - i32::try_from(SCATTER).unwrap_or(0)
        };
        let (dx, dy) = (offset(), offset());
        (at.0.saturating_add(dx), at.1.saturating_add(dy))
    }

    /// Lays an item (or gold) on the ground at `at`: it takes a vid, and
    /// the players that see the spot see it. Nothing past
    /// [`crate::Config::max_ground_items`].
    pub(super) fn lay(
        &mut self,
        item: Held,
        gold: u32,
        at: (i32, i32),
        owner: Option<(u32, String)>,
        now: Millis,
    ) {
        if self.ground.len() >= self.config.max_ground_items {
            return;
        }
        let vid = self.take_vid(Holder::Ground);
        let owned_until = now.plus(self.config.owner_time);
        let expires = now.plus(self.config.ground_time.max(1));
        if owner.is_some() {
            self.ground_timers.insert((owned_until, vid));
        }
        self.ground_timers.insert((expires, vid));
        self.ground.insert(
            vid,
            GroundItem {
                vnum: item.vnum,
                count: item.count,
                sockets: item.sockets,
                bonuses: item.bonuses,
                gold,
                at,
                owner,
                owned_until,
                expires,
                watchers: BTreeSet::new(),
            },
        );
        self.grid.insert_ground(vid, at);
        let view = self.config.view_radius;
        for conn in self.grid.players_around(at, view) {
            if self
                .player(conn)
                .is_some_and(|player| within(player.seen_from, at, view))
            {
                self.link_ground(conn, vid);
            }
        }
    }

    /// The player on `conn` sees ground item `vid`: GroundItemAdd, then
    /// its owner's name, empty when anyone may take it (QCX).
    fn link_ground(&mut self, conn: ConnId, vid: u32) {
        let Some(item) = self.ground.get_mut(&vid) else {
            return;
        };
        item.watchers.insert(conn);
        let owner = item
            .owner
            .as_ref()
            .map(|(_, name)| name.clone())
            .unwrap_or_default();
        let add = GroundItemAdd {
            vid,
            vnum: item.vnum,
            x: item.at.0,
            y: item.at.1,
        };
        if let Some(player) = self.player_mut(conn) {
            player.seen.insert(vid);
        }
        self.send(conn, ServerMessage::GroundItemAdd(add));
        self.send(
            conn,
            ServerMessage::ItemOwnership(ItemOwnership { vid, owner }),
        );
    }

    /// The player on `conn` no longer sees ground item `vid`.
    fn unlink_ground(&mut self, conn: ConnId, vid: u32) {
        if let Some(item) = self.ground.get_mut(&vid) {
            item.watchers.remove(&conn);
        }
        if let Some(player) = self.player_mut(conn) {
            player.seen.remove(&vid);
        }
        self.send(
            conn,
            ServerMessage::GroundItemRemove(GroundItemRemove { vid }),
        );
    }

    /// Links the player on `conn` with the ground items now in its view and
    /// unlinks those out of it.
    pub(super) fn update_ground_view(&mut self, conn: ConnId) {
        let Some((at, seen)) = self.player(conn).map(|p| (p.seen_from, p.seen.clone())) else {
            return;
        };
        let view = self.config.view_radius;
        let mut candidates = self.grid.ground_around(at, view);
        candidates.extend(
            seen.iter()
                .filter(|vid| matches!(self.vids.get(vid), Some(Holder::Ground))),
        );
        for vid in candidates {
            let Some(item) = self.ground.get(&vid) else {
                continue;
            };
            let linked = seen.contains(&vid);
            match (within(at, item.at, self.view_distance(linked)), linked) {
                (true, false) => self.link_ground(conn, vid),
                (false, true) => self.unlink_ground(conn, vid),
                _ => {}
            }
        }
    }

    /// A player leaving the world stops watching ground item `vid`.
    pub(super) fn forget_ground_watcher(&mut self, conn: ConnId, vid: u32) {
        if let Some(item) = self.ground.get_mut(&vid) {
            item.watchers.remove(&conn);
        }
    }

    /// Takes ground item `vid` away: the players that see it get
    /// GroundItemRemove, and its vid is free again.
    fn remove_ground(&mut self, vid: u32) {
        let Some(item) = self.ground.remove(&vid) else {
            return;
        };
        self.grid.remove_ground(vid, item.at);
        self.vids.remove(&vid);
        for conn in item.watchers {
            if let Some(player) = self.player_mut(conn) {
                player.seen.remove(&vid);
            }
            self.send(
                conn,
                ServerMessage::GroundItemRemove(GroundItemRemove { vid }),
            );
        }
    }

    /// The ground's part of a tick: owned items become anyone's after
    /// [`crate::Config::owner_time`] (ItemOwnership with no name to those
    /// who see them), and items vanish after
    /// [`crate::Config::ground_time`] (openm2: QCX keeps both forever).
    pub(super) fn ground_tick(&mut self, now: Millis) {
        while let Some(&(at, vid)) = self.ground_timers.first() {
            if at > now {
                break;
            }
            self.ground_timers.pop_first();
            // A vid's timers may outlive its item, or belong to an older
            // item with that vid: each item's own times decide.
            let Some(item) = self.ground.get_mut(&vid) else {
                continue;
            };
            if now >= item.expires {
                self.remove_ground(vid);
            } else if item.owner.is_some() && now >= item.owned_until {
                item.owner = None;
                let watchers = item.watchers.clone();
                for conn in watchers {
                    self.send(
                        conn,
                        ServerMessage::ItemOwnership(ItemOwnership {
                            vid,
                            owner: String::new(),
                        }),
                    );
                }
            }
        }
    }

    /// How many items lie on the ground.
    pub fn ground_items(&self) -> usize {
        self.ground.len()
    }
}
