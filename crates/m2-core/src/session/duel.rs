//! The session's part in duels (`docs/specs/protocol/openm2/duels.md`):
//! the command, and what the server says of ours ([`crate::World::duels`]).

use m2_protocol::profile::openm2::{self as msg, ClientMessage};

use super::{Effect, Event, Session, ignored};
use crate::duel::{Duel, DuelEnd, DuelStage};
use crate::time::Millis;
use crate::world::{EntityKind, WhisperKind, WhisperLine};

impl Session {
    /// Asks player `vid` for a duel, agrees to its own, or takes our revenge:
    /// a player we see, unless we wait for what it does or fight it already.
    pub(super) fn ask_to_duel(&mut self, vid: u32, out: &mut Vec<Effect>) {
        let own = self.world.me.as_ref().is_some_and(|me| me.vid == vid);
        let player = self.world.entities.get(&vid).is_some_and(|entity| {
            matches!(
                entity.kind,
                EntityKind::Player | EntityKind::TransformedPlayer
            )
        });
        let stands = self.world.duels.get(&vid).map(|duel| duel.stage);
        let why = if own || !player {
            "no other player we see has that vid"
        } else if stands.is_some_and(|stage| !stage.is_ours_to_begin()) {
            "nothing of that duel is for us to begin"
        } else if let Some(why) = self.cannot_act() {
            why
        } else {
            let ask = msg::AskToDuel { vid };
            self.send(ClientMessage::AskToDuel(ask), out);
            return;
        };
        out.push(ignored("AskToDuel", why));
    }

    /// A duel of ours stands so now. One they ask us for shows as a whisper
    /// of theirs too: who looks elsewhere sees it come.
    pub(super) fn on_duel(&mut self, now: Millis, duel: msg::Duel, out: &mut Vec<Effect>) {
        let msg::Duel {
            vid,
            name,
            stage,
            why,
        } = duel;
        let Some(stage) = DuelStage::from_wire(stage) else {
            if stage != 0 {
                out.push(ignored("Duel", "an unknown stage"));
            } else if self.world.duels.remove(&vid).is_some() {
                let why = DuelEnd::from_wire(why);
                out.push(Effect::Event(Event::DuelOver { vid, name, why }));
            }
            return;
        };
        if stage == DuelStage::Asks {
            let line = WhisperLine {
                at: now,
                kind: WhisperKind::Challenge,
                text: String::new(),
            };
            self.world.push_whisper(&name, line);
        }
        let kept = Duel {
            name: name.clone(),
            stage,
        };
        self.world.duels.insert(vid, kept);
        out.push(Effect::Event(Event::Duel { vid, name, stage }));
    }
}
