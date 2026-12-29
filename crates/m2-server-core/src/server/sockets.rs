//! Spirit stones in the sockets of items (`docs/specs/server/world.md`,
//! "Spirit stones"): a stone of the bag put onto a weapon or a body armour
//! is offered a free socket and its chance; the change is then checked
//! again from scratch, one stone used up and its chance rolled. A stone
//! that breaks leaves its piece in the socket. Two other items take the
//! stones out again and clear the broken ones away.

use std::sync::Arc;

use m2_content::{Content, FREE_SOCKET, Item, ItemUse, SocketWork};
use m2_protocol::profile::openm2::{ChangeSockets, ServerMessage, SocketOffer};

use super::items::{BAG, Bag, Held, item_set, position_of};
use super::mobs::below;
use super::{Event, Server, Stage};
use crate::time::{ConnId, Millis};

/// What an item put onto another would do to its sockets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Plan {
    work: SocketWork,
    /// The item put onto it, and the one with the sockets.
    used: Held,
    onto: Held,
    /// Its sockets when it works, and when it fails.
    works: [u32; 3],
    fails: [u32; 3],
    /// The percent chance it works.
    chance: u8,
}

/// The sockets of `held` as ItemSet says them: those of an item that takes
/// stones that hold nothing are [`FREE_SOCKET`], up to how many it has. Any
/// other item's say what they hold.
pub(super) fn shown_sockets(content: &Content, held: Held) -> [u32; 3] {
    let has = content.item(held.vnum).map_or(0, Item::stone_sockets);
    let mut shown = held.sockets;
    for socket in shown.iter_mut().take(usize::from(has)) {
        if *socket == 0 {
            *socket = FREE_SOCKET;
        }
    }
    shown
}

/// Whether item `vnum` is what a stone that broke left in a socket.
fn broken(content: &Content, vnum: u32) -> bool {
    content.item(vnum).is_some_and(Item::is_broken_stone)
}

/// The sockets of `held` with the broken stones gone and the others moved
/// up; an item that takes no stones keeps what its sockets hold.
pub(super) fn without_broken(content: &Content, held: Held) -> [u32; 3] {
    if !content.item(held.vnum).is_some_and(Item::takes_stones) {
        return held.sockets;
    }
    let mut whole = held
        .sockets
        .into_iter()
        .filter(|vnum| *vnum != 0 && !broken(content, *vnum));
    std::array::from_fn(|_| whole.next().unwrap_or(0))
}

/// Item `vnum`'s name, for a line.
fn name(content: &Content, vnum: u32) -> String {
    content
        .item(vnum)
        .map_or_else(|| format!("item {vnum}"), |item| item.name.clone())
}

/// What stone `used` put into `onto` does: it takes the first free socket.
fn put_in(content: &Content, used: Held, onto: Held) -> Result<Plan, String> {
    let (Some(stone), Some(gear)) = (content.item(used.vnum), content.item(onto.vnum)) else {
        return Err(String::new());
    };
    if !gear.takes_stones() {
        return Err("Spirit stones go only into weapons and body armour.".to_owned());
    }
    if !stone.goes_into(gear) {
        let only = if gear.weapon_damage().is_some() {
            "body armour"
        } else {
            "weapons"
        };
        return Err(format!("{} goes only into {only}.", stone.name));
    }
    let sort = stone.stone_sort();
    let same = content
        .stones_in(gear, onto.sockets)
        .find(|there| sort != 0 && there.stone_sort() == sort);
    if let Some(there) = same {
        return Err(format!(
            "{} already holds a stone of that sort: {}.",
            gear.name, there.name
        ));
    }
    let has = usize::from(gear.stone_sockets());
    if has == 0 {
        return Err(format!("{} has no sockets.", gear.name));
    }
    let Some(free) = onto.sockets.iter().take(has).position(|there| *there == 0) else {
        return Err(format!("{} has no free socket.", gear.name));
    };
    let with = |vnum: u32| {
        let mut sockets = onto.sockets;
        if let Some(socket) = sockets.get_mut(free) {
            *socket = vnum;
        }
        sockets
    };
    Ok(Plan {
        work: SocketWork::PutIn,
        used,
        onto,
        works: with(used.vnum),
        fails: with(content.broken_stone().unwrap_or(0)),
        chance: content.upgrades().sockets().chance,
    })
}

/// What taking the stones out of `onto` does: each leaves a broken one.
fn take_out(content: &Content, used: Held, onto: Held) -> Result<Plan, String> {
    if stones(content, onto).next().is_none() {
        let gear = name(content, onto.vnum);
        return Err(format!("There is no stone to take out of {gear}."));
    }
    let left = content.broken_stone().unwrap_or(0);
    let works = onto
        .sockets
        .map(|vnum| if whole(content, vnum) { left } else { vnum });
    Ok(Plan {
        work: SocketWork::TakeOut,
        used,
        onto,
        works,
        fails: onto.sockets,
        chance: 100,
    })
}

/// What clearing the broken stones out of `onto` does.
fn clear(content: &Content, used: Held, onto: Held) -> Result<Plan, String> {
    let takes = content.item(onto.vnum).is_some_and(Item::takes_stones);
    if !takes || !onto.sockets.iter().any(|vnum| broken(content, *vnum)) {
        let gear = name(content, onto.vnum);
        return Err(format!("There is no broken stone in {gear}."));
    }
    Ok(Plan {
        work: SocketWork::Clear,
        used,
        onto,
        works: without_broken(content, onto),
        fails: onto.sockets,
        chance: 100,
    })
}

/// Whether item `vnum` is a spirit stone that isn't broken.
fn whole(content: &Content, vnum: u32) -> bool {
    content
        .item(vnum)
        .is_some_and(|item| item.is_spirit_stone() && !item.is_broken_stone())
}

/// The whole stones in `gear`, by number.
fn stones(content: &Content, gear: Held) -> impl Iterator<Item = u32> {
    let holds = content.item(gear.vnum).is_some_and(Item::takes_stones);
    gear.sockets
        .into_iter()
        .filter(move |vnum| holds && whole(content, *vnum))
}

impl Server {
    /// UseItem on what goes onto an item with sockets: a line says so.
    pub(super) fn say_where_it_goes(&mut self, conn: ConnId, held: Held, work: SocketWork) {
        let fits = self
            .content
            .item(held.vnum)
            .and_then(|item| m2_content::stone_fits(item.kind, item.wear_flags));
        let line = match (work, fits) {
            (SocketWork::PutIn, Some(fits)) => match (fits.weapons, fits.armour) {
                (true, false) => "Put the stone onto a weapon in your bag.",
                (false, true) => "Put the stone onto a body armour in your bag.",
                _ => "Put the stone onto a weapon or a body armour in your bag.",
            },
            (SocketWork::PutIn, None) => return,
            (SocketWork::TakeOut, _) => "Put it onto the item whose stones you want to take out.",
            (SocketWork::Clear, _) => "Put it onto the item whose broken stones you want to clear.",
        };
        self.info(conn, line);
    }

    /// SocketOffer for what the item at bag `slot` would do to the sockets
    /// of the one at `onto`, or the line that says why nothing.
    pub(super) fn offer_sockets(&mut self, conn: ConnId, slot: u16, onto: u16) {
        let plan = match self.plan_sockets(conn, slot, onto) {
            Ok(plan) => plan,
            Err(line) => {
                if !line.is_empty() {
                    self.info(conn, &line);
                }
                return;
            }
        };
        let after = Held {
            sockets: plan.works,
            ..plan.onto
        };
        let offer = SocketOffer {
            work: plan.work.number(),
            slot,
            used: plan.used.vnum,
            onto,
            vnum: plan.onto.vnum,
            sockets: shown_sockets(&self.content, after),
            chance: plan.chance,
        };
        self.send(conn, ServerMessage::SocketOffer(offer));
    }

    /// ChangeSockets: what a SocketOffer showed, checked again from
    /// scratch: both items still at their places in the bag, and all of the
    /// offer's rules. Then one of the item put onto the other is used up,
    /// the chance is rolled with the world's random numbers, and the
    /// sockets change; stones taken out go into the bag. The player gets an
    /// ItemSet for each place that changed and a line. A refusal gets a
    /// line; anything else is ignored. Outside the game it closes the
    /// connection.
    pub(super) fn change_sockets(&mut self, now: Millis, conn: ConnId, change: ChangeSockets) {
        if self.stage(conn) != Some(Stage::Game) {
            self.close(now, conn, "a game message outside the game");
            return;
        }
        let (slot, onto) = (change.slot, change.onto);
        let still = self.player(conn).is_some_and(|player| {
            let there = |slot: u16| player.bag.get(slot).map(|held| held.vnum);
            player.alive()
                && slot < BAG
                && slot != onto
                && there(slot) == Some(change.used)
                && there(onto) == Some(change.vnum)
        });
        if !still {
            return;
        }
        let done = self
            .plan_sockets(conn, slot, onto)
            .and_then(|plan| self.after_sockets(conn, slot, onto, plan));
        let (plan, worked, bag) = match done {
            Ok(done) => done,
            Err(line) => {
                if !line.is_empty() {
                    self.info(conn, &line);
                }
                return;
            }
        };
        let Some(player) = self.player_mut(conn) else {
            return;
        };
        let changes = bag.changes(&player.bag);
        player.bag = bag;
        let character = player.character.id;
        self.event(Event::SocketsChanged {
            conn,
            character,
            item: plan.onto.vnum,
            used: plan.used.vnum,
            worked,
        });
        for (place, held) in changes {
            self.send(conn, item_set(&self.content, place, held));
        }
        let gear = name(&self.content, plan.onto.vnum);
        let used = name(&self.content, plan.used.vnum);
        let line = match (plan.work, worked) {
            (SocketWork::PutIn, true) => format!("{used} is in {gear} now."),
            (SocketWork::PutIn, false) if plan.fails == plan.onto.sockets => {
                format!("{used} broke.")
            }
            (SocketWork::PutIn, false) => {
                format!("{used} broke, and its piece blocks the socket.")
            }
            (SocketWork::TakeOut, _) => format!("The stones of {gear} are in your bag."),
            (SocketWork::Clear, _) => format!("The broken stones in {gear} are gone."),
        };
        self.info(conn, &line);
    }

    /// What the item at bag `slot` would do to the sockets of the one at
    /// `onto`, both of the player on `conn`; else the line that says why
    /// nothing (empty for nothing to say).
    fn plan_sockets(&self, conn: ConnId, slot: u16, onto: u16) -> Result<Plan, String> {
        let content = &self.content;
        let player = self.player(conn).ok_or_else(String::new)?;
        let used = player.bag.get(slot).ok_or_else(String::new)?;
        let Some(ItemUse::Sockets(work)) = content.item_use(used.vnum) else {
            return Err(String::new());
        };
        if position_of(onto).is_some() {
            return Err("Take the item off first.".to_owned());
        }
        if onto >= BAG {
            return Err(String::new());
        }
        let gear = player.bag.get(onto).ok_or_else(String::new)?;
        let has = content.item(gear.vnum).map_or(0, Item::stone_sockets);
        if has > 0 && gear.count > 1 {
            return Err("Change the sockets of one item at a time.".to_owned());
        }
        match work {
            SocketWork::PutIn => put_in(content, used, gear),
            SocketWork::TakeOut => take_out(content, used, gear),
            SocketWork::Clear => clear(content, used, gear),
        }
    }

    /// The bag after `plan`, its chance rolled, and whether it worked: one
    /// of the item at `slot` gone, the sockets of the one at `onto`
    /// changed, and the stones taken out in the bag. A line when they have
    /// no room there.
    fn after_sockets(
        &mut self,
        conn: ConnId,
        slot: u16,
        onto: u16,
        plan: Plan,
    ) -> Result<(Plan, bool, Bag), String> {
        let content = Arc::clone(&self.content);
        let mut bag = self
            .player(conn)
            .map(|player| player.bag.clone())
            .ok_or_else(String::new)?;
        let left = plan.used.count.saturating_sub(1);
        bag.set(
            slot,
            (left > 0).then_some(Held {
                count: left,
                ..plan.used
            }),
        );
        if plan.work == SocketWork::TakeOut {
            for stone in stones(&content, plan.onto) {
                if bag.give(&content, stone, 1).is_none() {
                    return Err("There is no room in your bag for the stones.".to_owned());
                }
            }
        }
        let worked = below(&mut self.world_rng, 100) < u32::from(plan.chance);
        bag.set(
            onto,
            Some(Held {
                sockets: if worked { plan.works } else { plan.fails },
                ..plan.onto
            }),
        );
        Ok((plan, worked, bag))
    }
}
