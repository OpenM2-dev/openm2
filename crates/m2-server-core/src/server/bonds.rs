//! Saving players that traded (`docs/specs/server/storage.md`, "Saved
//! together"): until what one gave the other is in storage, each save of one
//! of them writes all of them, so storage never holds an item with both or
//! with neither, in whatever order the saves land or fail.

use std::collections::{BTreeMap, BTreeSet};

use super::{Event, Server, Stage, Waiter};
use crate::store::{AccountId, Character, RequestId, StoreError, StoreRequest};
use crate::time::{ConnId, Millis};

/// Players bound by trades that aren't in storage yet: two, or more when
/// one of them traded again meanwhile.
#[derive(Debug, Default)]
pub(super) struct Bond {
    /// Each account's character as the last save of them had it, which is
    /// its last word once it left the game.
    characters: BTreeMap<AccountId, Option<Character>>,
    /// The first save with all their trades in it: once it or a later one
    /// is stored, they are bound no more.
    whole: RequestId,
    /// When they are saved again, after a save that failed.
    again: Option<Millis>,
}

impl Server {
    /// Saves two players that traded, both or neither: they, and whoever
    /// either is bound to already, are saved together from now on until
    /// that is stored.
    pub(super) fn save_together(&mut self, now: Millis, traders: [ConnId; 2]) {
        self.last_bond = self.last_bond.wrapping_add(1);
        let id = self.last_bond;
        let mut bond = Bond::default();
        let accounts = traders.map(|conn| {
            let state = self.conns.get(&conn)?;
            state.account.as_ref().map(|account| account.id)
        });
        for account in accounts.into_iter().flatten() {
            let before = self.bonded.get(&account);
            if let Some(before) = before.and_then(|before| self.bonds.remove(before)) {
                bond.characters.extend(before.characters);
            }
            bond.characters.entry(account).or_default();
            for bound in bond.characters.keys() {
                self.bonded.insert(*bound, id);
            }
        }
        self.bonds.insert(id, bond);
        let request = self.save_bond(now, id);
        if let Some(bond) = self.bonds.get_mut(&id) {
            bond.whole = request;
        }
    }

    /// Saves all players of a bond at once: those in the game as they are
    /// now, the others as they left it.
    pub(super) fn save_bond(&mut self, now: Millis, id: u32) -> RequestId {
        let bound: Vec<AccountId> = self
            .bonds
            .get(&id)
            .map(|bond| bond.characters.keys().copied().collect())
            .unwrap_or_default();
        for account in &bound {
            let playing = self.online.get(account).copied();
            let playing = playing.filter(|conn| self.stage(*conn) == Some(Stage::Game));
            let saved = playing.and_then(|conn| self.save_of(now, conn));
            if let (Some((_, character)), Some(bond)) = (saved, self.bonds.get_mut(&id)) {
                bond.characters.insert(*account, Some(character));
            }
        }
        let characters: Vec<(AccountId, Character)> = self
            .bonds
            .get_mut(&id)
            .map(|bond| {
                bond.again = None;
                let all = bond.characters.iter();
                all.filter_map(|(account, c)| Some((*account, c.clone()?)))
                    .collect()
            })
            .unwrap_or_default();
        for account in &bound {
            *self.saving.entry(*account).or_default() += 1;
        }
        let what = StoreRequest::SaveTogether { characters };
        let request = self.store(Waiter::SaveTogether, what);
        self.joint.insert(request, bound);
        request
    }

    /// A save of bound players was stored, or failed: with all their trades
    /// stored they are bound no more, and after a failure they are saved
    /// again ([`crate::Config::save_again`]).
    pub(super) fn bond_saved(
        &mut self,
        now: Millis,
        request: RequestId,
        result: Result<(), StoreError>,
    ) {
        let accounts = self.joint.remove(&request).unwrap_or_default();
        let bonds: BTreeSet<u32> = accounts
            .iter()
            .filter_map(|account| self.bonded.get(account).copied())
            .collect();
        match result {
            Ok(()) => {
                for id in bonds {
                    let whole = self.bonds.get(&id).is_some_and(|b| b.whole <= request);
                    if whole && let Some(bond) = self.bonds.remove(&id) {
                        for account in bond.characters.keys() {
                            self.bonded.remove(account);
                        }
                    }
                }
            }
            Err(error) => {
                self.event(Event::StoreFailed {
                    what: "save players that traded",
                    error: error.0,
                });
                let again = now.plus(self.config.save_again);
                for id in bonds {
                    if let Some(bond) = self.bonds.get_mut(&id) {
                        bond.again.get_or_insert(again);
                    }
                }
            }
        }
        for account in accounts {
            self.saved(account);
        }
    }

    /// The server is stopping: bound players whose save failed are saved
    /// once more now.
    pub(super) fn last_bonds(&mut self, now: Millis) {
        for bond in self.bonds.values_mut() {
            bond.again = bond.again.map(|_| now);
        }
        self.bonds_tick(now);
    }

    /// Bound players whose save failed are saved again once it is time.
    pub(super) fn bonds_tick(&mut self, now: Millis) {
        let due: Vec<u32> = self
            .bonds
            .iter()
            .filter(|(_, bond)| bond.again.is_some_and(|again| now >= again))
            .map(|(id, _)| *id)
            .collect();
        for id in due {
            self.save_bond(now, id);
        }
    }
}
