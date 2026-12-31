//! The session's part in emotes (`docs/specs/protocol/openm2/emotes.md`):
//! doing one, being asked for one, and what the server says of them.

use m2_protocol::profile::openm2::{self as msg, ClientMessage};

use super::{Effect, Event, STUNNED, Session, ignored};
use crate::emote::{EMOTE_ASKS, Emote, EmoteAsk, EmoteNotice, Emoting, Refusals};
use crate::time::Millis;
use crate::world::{Entity, EntityKind, EntityState, MoveKind, Pace, Point, Track};

impl Session {
    /// Does `emote`: alone where we stand, our walk stopped, or asks the
    /// player `vid`, whom we see, to do it with us. When it asks us for the
    /// same already, that is a yes.
    pub(super) fn emote(
        &mut self,
        now: Millis,
        emote: Emote,
        vid: Option<u32>,
        out: &mut Vec<Effect>,
    ) {
        if let Some(why) = self.cannot_act() {
            out.push(ignored("Emote", why));
            return;
        }
        let me = self.world.my_entity();
        if me.is_some_and(|me| me.lying(now).is_some()) {
            out.push(ignored("Emote", "our character lies on the ground"));
            return;
        }
        if me.is_some_and(|me| me.shows(EntityState::Stunned)) {
            out.push(ignored("Emote", STUNNED));
            return;
        }
        let vid = match (emote.together(), vid) {
            (false, _) => {
                self.stop(now, out);
                0
            }
            (true, Some(vid)) if self.is_another_player(vid) => {
                if let Some(name) = self.asks_us(vid, emote) {
                    self.answer_emote(now, name, emote, true, out);
                    return;
                }
                vid
            }
            (true, _) => {
                out.push(ignored("Emote", "no other player we see has that vid"));
                return;
            }
        };
        let emote = emote.to_wire();
        let emote = msg::Emote { emote, vid };
        self.send(ClientMessage::Emote(emote), out);
    }

    /// Whether `vid` is a player we see, and not us.
    fn is_another_player(&self, vid: u32) -> bool {
        !self.is_me(vid)
            && self.world.entities.get(&vid).is_some_and(|entity| {
                matches!(
                    entity.kind,
                    EntityKind::Player | EntityKind::TransformedPlayer
                )
            })
    }

    /// The name of player `vid` when it waits for our answer about `emote`.
    fn asks_us(&self, vid: u32, emote: Emote) -> Option<String> {
        let entity = self.world.entities.get(&vid)?;
        let name = &entity.info.as_ref()?.name;
        let mut asks = self.world.emote_asks.iter();
        let same = |ask: &&EmoteAsk| ask.emote == emote && ask.name.eq_ignore_ascii_case(name);
        asks.find(same).map(|ask| ask.name.clone())
    }

    /// Answers a player that asked us to do `emote` with it: it waits no
    /// more. We stop for it.
    pub(super) fn answer_emote(
        &mut self,
        now: Millis,
        name: String,
        emote: Emote,
        accept: bool,
        out: &mut Vec<Effect>,
    ) {
        if self.names_someone_else("AnswerEmote", &name, out) {
            self.forget_emote_ask(&name);
            if accept {
                self.stop(now, out);
            }
            let answer = msg::AnswerEmote {
                name,
                emote: emote.to_wire(),
                accept,
            };
            self.send_in_game("AnswerEmote", ClientMessage::AnswerEmote(answer), out);
        }
    }

    /// Says which requests we refuse.
    pub(super) fn set_refusals(&mut self, refusals: Refusals, out: &mut Vec<Effect>) {
        let refusals = refusals.to_wire();
        let set = ClientMessage::SetRefusals(msg::SetRefusals { refusals });
        self.send_in_game("SetRefusals", set, out);
    }

    fn forget_emote_ask(&mut self, name: &str) {
        self.world
            .emote_asks
            .retain(|ask| !ask.name.eq_ignore_ascii_case(name));
    }

    /// A player asks us to do an emote with it: it waits for our answer, in
    /// place of another it asked for before, the oldest going past
    /// [`EMOTE_ASKS`].
    pub(super) fn on_emote_asked(&mut self, asked: msg::EmoteAsked, out: &mut Vec<Effect>) {
        let emote = Emote::from_wire(asked.emote).filter(|emote| emote.together());
        let Some(emote) = emote else {
            out.push(ignored("EmoteAsked", "an unknown emote"));
            return;
        };
        self.forget_emote_ask(&asked.name);
        let name = asked.name;
        let asks = &mut self.world.emote_asks;
        if asks.len() >= EMOTE_ASKS {
            asks.remove(0);
        }
        asks.push(EmoteAsk {
            name: name.clone(),
            emote,
        });
        out.push(Effect::Event(Event::EmoteAsked { name, emote }));
    }

    /// What became of a request, or why we do no emote; a request to us that
    /// ended is forgotten.
    pub(super) fn on_emote_notice(&mut self, notice: msg::EmoteNotice, out: &mut Vec<Effect>) {
        let what = EmoteNotice::from_wire(notice.notice);
        // A wall in the way: both had agreed, so nobody waits any more.
        if matches!(what, EmoteNotice::Ended | EmoteNotice::Blocked) {
            self.forget_emote_ask(&notice.name);
        }
        out.push(Effect::Event(Event::EmoteNotice {
            name: notice.name,
            notice: what,
        }));
    }

    /// A player does an emote. Of two, the one that asked walks to where it
    /// stands for it, both face each other, and it starts as that walk ends.
    pub(super) fn on_entity_emote(
        &mut self,
        now: Millis,
        did: &msg::EntityEmote,
        out: &mut Vec<Effect>,
    ) {
        let other = (did.other != 0).then_some(did.other);
        let known = Emote::from_wire(did.emote).filter(|e| e.together() == other.is_some());
        let Some(emote) = known else {
            out.push(ignored("EntityEmote", "an unknown emote"));
            return;
        };
        let seen = |vid| self.world.entities.contains_key(&vid);
        if !seen(did.vid) || other.is_some_and(|other| !seen(other)) {
            out.push(ignored("EntityEmote", "no such entity"));
            return;
        }
        // What they did before is over.
        self.world.end_emote(did.vid);
        let Some(other) = other else {
            let Some(entity) = self.world.entities.get_mut(&did.vid) else {
                return;
            };
            // It stands: a walk that got there is over, an attack too.
            entity.action = MoveKind::Wait;
            entity.argument = 0;
            entity.emote = Some(Emoting {
                emote,
                with: None,
                asked: true,
                starts: now,
                at: entity.track.to,
            });
            out.push(Effect::Event(Event::Emote {
                vid: did.vid,
                emote,
                with: None,
            }));
            return;
        };
        let spot = Point::new(did.x, did.y);
        let starts = now.plus(u64::from(did.walk));
        self.world.end_emote(other);
        // The server has the other standing: what we still draw of its last
        // walk ends there. Only we may have walked off again already, which
        // the server hears later: then neither does it.
        let ours = self.is_me(other);
        let stands = |entity: &Entity| match ours {
            true => entity.track.point(now),
            false => entity.track.to,
        };
        let walks_off = |entity: &Entity| ours && entity.track.is_moving(now);
        let them = self.world.entities.get(&other);
        let off = them.is_some_and(walks_off);
        let there = them.map(stands);
        let (Some(there), Some(asker)) = (there, self.world.entities.get_mut(&did.vid)) else {
            return;
        };
        asker.track = if did.walk == 0 {
            Track::still(spot, now)
        } else {
            Track {
                from: asker.track.point(now),
                to: spot,
                start: now,
                duration: u64::from(did.walk),
                pace: Pace::Walk,
            }
        };
        asker.action = MoveKind::Wait;
        asker.argument = 0;
        asker.attacked = None;
        asker.angle = spot.angle_to(there);
        asker.emote = (!off).then_some(Emoting {
            emote,
            with: Some(other),
            asked: true,
            starts,
            at: spot,
        });
        let angle = asker.angle;
        if self.is_me(did.vid) {
            // A walk of ours still on its way to the server ends here too:
            // it goes on with this one where it hears of its end.
            self.end_walk();
            self.send_move(now, MoveKind::Wait, spot, angle, out);
        }
        let them = self.world.entities.get_mut(&other).filter(|_| !off);
        if let Some(entity) = them {
            entity.emote = Some(Emoting {
                emote,
                with: Some(did.vid),
                asked: false,
                starts,
                at: there,
            });
            entity.action = MoveKind::Wait;
            entity.argument = 0;
            entity.angle = there.angle_to(spot);
        }
        // It took our asking back for a yes: it asks us no more.
        let who = if ours { did.vid } else { other };
        if (ours || self.is_me(did.vid))
            && let Some(name) = self.asks_us(who, emote)
        {
            self.forget_emote_ask(&name);
        }
        out.push(Effect::Event(Event::Emote {
            vid: did.vid,
            emote,
            with: Some(other),
        }));
    }
}
