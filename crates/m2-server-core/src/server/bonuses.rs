//! The bonuses one copy of an item has (`docs/specs/server/world.md`,
//! "Bonuses of one copy"): an item of the bag put onto gear is offered what
//! it does to the gear's bonuses and its chance; the change is then checked
//! again from scratch, one of the item used up and its chance rolled. And
//! what gear found has.

use std::sync::Arc;

use m2_content::{BonusWork, ItemUse, NoBonus, Rolled};
use m2_protocol::profile::openm2::{BonusOffer, ChangeBonuses, ItemBonus, ServerMessage};

use super::items::{BAG, Held, item_set, position_of};
use super::mobs::below;
use super::{Event, Server, Stage};
use crate::time::{ConnId, Millis};

/// What an item put onto gear would do to its bonuses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Plan {
    work: BonusWork,
    /// The item put onto it, and the gear.
    used: Held,
    onto: Held,
    /// The percent chance it works.
    chance: u8,
}

/// The bonuses of `held` as ItemSet, a trade and a stall say them.
pub(super) fn shown_bonuses(held: Held) -> Vec<ItemBonus> {
    let bonuses = held.bonuses.iter();
    bonuses
        .map(|bonus| ItemBonus {
            kind: bonus.kind,
            value: bonus.value,
        })
        .collect()
}

/// Why an item does nothing to the bonuses of `gear`, as a line.
fn why_not(why: NoBonus, gear: &str) -> String {
    match why {
        NoBonus::NotGear => {
            "Only weapons, armour and jewellery have bonuses of their own.".to_owned()
        }
        NoBonus::OnlyWeaponsAndArmour => "It works only on weapons and body armour.".to_owned(),
        NoBonus::Above(level) => {
            format!("It works only on weapons and body armour up to level {level}.")
        }
        NoBonus::HasNone => format!("{gear} has no bonuses to change."),
        NoBonus::Full => format!("{gear} can't take another bonus from it."),
        NoBonus::TooFew => format!("{gear} needs 4 bonuses before it can take the last one."),
        NoBonus::NoOther => format!("There is no other bonus for {gear}."),
    }
}

impl Server {
    /// UseItem on what goes onto gear: a line says so.
    pub(super) fn say_bonuses_go_onto_gear(&mut self, conn: ConnId, work: BonusWork) {
        let line = match work {
            BonusWork::Add => "Put it onto the item you want to give a bonus.",
            BonusWork::AddLast => "Put it onto an item with 4 bonuses to give it a fifth.",
            BonusWork::Change => "Put it onto the item whose bonuses you want to change.",
        };
        self.info(conn, line);
    }

    /// BonusOffer for what the item at bag `slot` would do to the bonuses
    /// of the one at `onto`, or the line that says why nothing.
    pub(super) fn offer_bonuses(&mut self, conn: ConnId, slot: u16, onto: u16) {
        match self.plan_bonuses(conn, slot, onto) {
            Ok(plan) => self.send_bonus_offer(conn, (slot, onto), plan, None),
            Err(line) => self.refuse_bonuses(conn, &line),
        }
    }

    /// Says `line`, if it says anything.
    fn refuse_bonuses(&mut self, conn: ConnId, line: &str) {
        if !line.is_empty() {
            self.info(conn, line);
        }
    }

    /// `plan` at its places; `last` is whether the change asked for just
    /// before worked.
    fn send_bonus_offer(
        &mut self,
        conn: ConnId,
        (slot, onto): (u16, u16),
        plan: Plan,
        last: Option<bool>,
    ) {
        let offer = BonusOffer {
            work: plan.work.number(),
            slot,
            used: plan.used.vnum,
            onto,
            vnum: plan.onto.vnum,
            chance: plan.chance,
            last: match last {
                None => 0,
                Some(true) => 1,
                Some(false) => 2,
            },
        };
        self.send(conn, ServerMessage::BonusOffer(offer));
    }

    /// ChangeBonuses: what a BonusOffer showed, checked again from scratch:
    /// both items still at their places in the bag, and all of the offer's
    /// rules. Then one of the item put onto the gear is used up, the chance
    /// is rolled with the world's random numbers, and if it works the gear's
    /// bonuses change. The player gets an ItemSet for each place that
    /// changed, a line, and the next offer: with a chance of 0 when it can
    /// do no more. A refusal gets a line; anything else is ignored. Outside
    /// the game it closes the connection.
    pub(super) fn change_bonuses(&mut self, now: Millis, conn: ConnId, change: ChangeBonuses) {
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
        let plan = match self.plan_bonuses(conn, slot, onto) {
            Ok(plan) => plan,
            Err(line) => {
                self.refuse_bonuses(conn, &line);
                return;
            }
        };
        let content = Arc::clone(&self.content);
        let Some(gear) = content.item(plan.onto.vnum) else {
            return;
        };
        let worked = below(&mut self.world_rng, 100) < u32::from(plan.chance);
        let mut after = plan.onto;
        if worked {
            let rng = &mut self.world_rng;
            let bonuses = plan.onto.bonuses;
            after.bonuses = content
                .rolls()
                .after(plan.work, gear, &bonuses, &mut |n| below(rng, n));
        }
        let Some(player) = self.player_mut(conn) else {
            return;
        };
        let count = plan.used.count.saturating_sub(1);
        let left = (count > 0).then_some(Held { count, ..plan.used });
        player.bag.set(slot, left);
        player.bag.set(onto, Some(after));
        let character = player.character.id;
        self.event(Event::BonusesChanged {
            conn,
            character,
            item: plan.onto.vnum,
            used: plan.used.vnum,
            worked,
        });
        self.send(conn, item_set(&content, slot, left));
        if after != plan.onto {
            self.send(conn, item_set(&content, onto, Some(after)));
        }
        let (name, used) = (&gear.name, self.item_name(plan.used.vnum));
        let line = match (plan.work, worked) {
            (BonusWork::Change, true) => format!("{name} has other bonuses now."),
            (_, true) => format!("{name} has a new bonus."),
            (_, false) => format!("It failed: {name} got no bonus, and the {used} is gone."),
        };
        self.info(conn, &line);
        // The next, from scratch; what can do no more is shown with no
        // chance, so that the player sees what became of the item.
        let next = self
            .plan_bonuses(conn, slot, onto)
            .ok()
            .filter(|next| next.used.vnum == plan.used.vnum)
            .unwrap_or(Plan { chance: 0, ..plan });
        self.send_bonus_offer(conn, (slot, onto), next, Some(worked));
    }

    /// What the item at bag `slot` would do to the bonuses of the one at
    /// `onto`, both of the player on `conn`; else the line that says why
    /// nothing (empty for nothing to say).
    fn plan_bonuses(&self, conn: ConnId, slot: u16, onto: u16) -> Result<Plan, String> {
        let content = &self.content;
        let player = self.player(conn).ok_or_else(String::new)?;
        let held = player.bag.get(slot).ok_or_else(String::new)?;
        let (Some(ItemUse::Bonuses(work)), Some(used)) =
            (content.item_use(held.vnum), content.item(held.vnum))
        else {
            return Err(String::new());
        };
        if position_of(onto).is_some() {
            return Err("Take the item off first.".to_owned());
        }
        if onto >= BAG {
            return Err(String::new());
        }
        let there = player.bag.get(onto).ok_or_else(String::new)?;
        let gear = content.item(there.vnum).ok_or_else(String::new)?;
        if there.count > 1 && gear.gear_kind().is_some() {
            return Err("Change the bonuses of one item at a time.".to_owned());
        }
        let chance = content
            .rolls()
            .chance(used, work, gear, &there.bonuses)
            .map_err(|why| why_not(why, &gear.name))?;
        Ok(Plan {
            work,
            used: held,
            onto: there,
            chance,
        })
    }

    /// `held` as it is found, on the ground or inside another item, or given
    /// by a game master: one piece of gear may have bonuses of its own.
    pub(super) fn found(&mut self, held: Held) -> Held {
        let content = Arc::clone(&self.content);
        let rng = &mut self.world_rng;
        let gear = content.item(held.vnum).filter(|_| held.count == 1);
        let bonuses = gear.map_or(Rolled::default(), |gear| {
            content.rolls().found(gear, &mut |n| below(rng, n))
        });
        Held { bonuses, ..held }
    }
}
