//! Emotes in `openm2 play` (`docs/specs/ui.md`, "Emotes"): the character
//! window's Emotes tab, the question of a player that asks us to do one
//! with it, their names and motions.
//!
//! - A click on one does it, those for two with the player we have chosen;
//!   so does a right click. Dragged from the tab, one goes onto a quickslot.
//! - Whoever asks waits for Yes or No; Escape is No.

use std::collections::BTreeMap;

use m2_core::{Command, Emote, EmoteAsk, EmoteNotice, Event, World};
use m2_ui::{Colour, SlotItem, Ui};

use crate::interface::{ids, printable};
use crate::inventory::{NAME_COLOUR, SkillShown};

/// What an emote is called.
pub(crate) fn emote_name(emote: Emote) -> &'static str {
    match emote {
        Emote::Clap => "Clap",
        Emote::Congratulate => "Congratulate",
        Emote::Forgive => "Forgive",
        Emote::Angry => "Anger",
        Emote::Flirt => "Flirt",
        Emote::Sad => "Sadness",
        Emote::Shy => "Shyness",
        Emote::CheerUp => "Cheer on",
        Emote::Tease => "Tease",
        Emote::Joy => "Joy",
        Emote::Cheer1 => "Cheer 1",
        Emote::Cheer2 => "Cheer 2",
        Emote::Dance1 => "Dance 1",
        Emote::Dance2 => "Dance 2",
        Emote::Dance3 => "Dance 3",
        Emote::Dance4 => "Dance 4",
        Emote::Dance5 => "Dance 5",
        Emote::Dance6 => "Dance 6",
        Emote::Kiss => "Kiss",
        Emote::FrenchKiss => "French kiss",
        Emote::Slap => "Slap",
    }
}

/// The classes as the client's files name them in the motions of two, by
/// race.
const PARTNERS: [&str; 4] = ["warrior", "assassin", "sura", "shaman"];

/// The motion of `emote` in the set `action` of a player's actor: a kiss's
/// is made for the class of who it is with (`partner`, its race), and who
/// slaps (`asked`) has another than who is slapped.
pub(crate) fn emote_motion(emote: Emote, asked: bool, partner: u16) -> String {
    let with = |kiss: &str| {
        let partner = PARTNERS[usize::from(partner % 4)];
        format!("{kiss}_with_{partner}")
    };
    let name = match emote {
        Emote::Clap => "clap",
        Emote::Congratulate => "congratulation",
        Emote::Forgive => "forgive",
        Emote::Angry => "angry",
        Emote::Flirt => "attractive",
        Emote::Sad => "sad",
        Emote::Shy => "shy",
        Emote::CheerUp => "cheerup",
        Emote::Tease => "banter",
        Emote::Joy => "joy",
        Emote::Cheer1 => "cheers_1",
        Emote::Cheer2 => "cheers_2",
        Emote::Dance1 => "dance_1",
        Emote::Dance2 => "dance_2",
        Emote::Dance3 => "dance_3",
        Emote::Dance4 => "dance_4",
        Emote::Dance5 => "dance_5",
        Emote::Dance6 => "dance_6",
        Emote::Kiss => return with("kiss"),
        Emote::FrenchKiss => return with("french_kiss"),
        Emote::Slap if asked => "slap_hit",
        Emote::Slap => "slap_hurt",
    };
    name.to_owned()
}

/// The Emotes tab and the question, between frames.
#[derive(Default)]
pub(crate) struct EmoteWindow {
    /// How each shows, as far as the asset folder has pictures.
    shown: BTreeMap<Emote, SkillShown>,
    /// Who the question is about, and what it asks for.
    question: Option<EmoteAsk>,
}

impl EmoteWindow {
    /// The emotes with the asset folder's pictures of them (`icons`).
    pub fn new(icons: &BTreeMap<Emote, String>) -> Self {
        let all = Emote::ALONE.into_iter().chain(Emote::TOGETHER);
        let shown = all.map(|emote| {
            let icon = icons.get(&emote).cloned().unwrap_or_default();
            let name = emote_name(emote).to_owned();
            (emote, SkillShown { icon, name })
        });
        Self {
            shown: shown.collect(),
            question: None,
        }
    }

    /// How each emote shows, for the quickslots.
    pub fn shown(&self) -> BTreeMap<Emote, SkillShown> {
        self.shown.clone()
    }

    /// The emote in cell `cell` of the tab's slot grid `id`.
    pub fn at(id: &str, cell: usize) -> Option<Emote> {
        match id {
            ids::EMOTES_ALONE => Emote::ALONE.get(cell).copied(),
            ids::EMOTES_TOGETHER => Emote::TOGETHER.get(cell).copied(),
            _ => None,
        }
    }

    /// Forgets the game (on leaving it).
    pub fn reset(&mut self, ui: &mut Ui) {
        self.question = None;
        ui.set_visible(ids::EMOTES_QUESTION, false);
    }

    /// Escape on the question: No. What to send, if it was shown.
    pub fn cancel_question(&mut self, ui: &mut Ui) -> Option<Command> {
        self.answer(ui, false)
    }

    fn answer(&mut self, ui: &mut Ui, accept: bool) -> Option<Command> {
        let EmoteAsk { name, emote } = self.question.take()?;
        ui.set_visible(ids::EMOTES_QUESTION, false);
        Some(Command::AnswerEmote {
            name,
            emote,
            accept,
        })
    }

    /// A click on one of the question's buttons, with the command to send;
    /// `None` if it was not one of theirs.
    pub fn clicked(&mut self, ui: &mut Ui, id: &str) -> Option<Option<Command>> {
        match id {
            ids::EMOTES_QUESTION_YES | ids::EMOTES_QUESTION_NO => {
                Some(self.answer(ui, id == ids::EMOTES_QUESTION_YES))
            }
            _ => None,
        }
    }

    /// Writes the emotes into the tab, the tooltip under the pointer, and
    /// the question of who has waited longest.
    pub fn update(&mut self, ui: &mut Ui, world: &World) {
        for (grid, emotes) in [
            (ids::EMOTES_ALONE, &Emote::ALONE[..]),
            (ids::EMOTES_TOGETHER, &Emote::TOGETHER[..]),
        ] {
            for (cell, emote) in emotes.iter().enumerate() {
                let item = self.shown.get(emote).map(|shown| SlotItem {
                    icon: shown.icon.clone(),
                    name: shown.name.clone(),
                    count: 0,
                    height: 1,
                    dimmed: false,
                    pending: false,
                    cooldown: None,
                });
                ui.set_slot(grid, cell, item);
            }
        }
        let hovered = ui.hovered_slot().and_then(|(id, cell)| Self::at(id, cell));
        if let Some(emote) = hovered {
            ui.set_tooltip(tooltip(emote));
        }
        self.update_question(ui, world);
    }

    fn update_question(&mut self, ui: &mut Ui, world: &World) {
        // One that ended, or asks for something else by now, takes its
        // question away; what is held down was for that one.
        if let Some(ask) = &self.question
            && !world.emote_asks.contains(ask)
        {
            self.question = None;
            ui.set_visible(ids::EMOTES_QUESTION, false);
            ui.unpress(ids::EMOTES_QUESTION_YES);
            ui.unpress(ids::EMOTES_QUESTION_NO);
        }
        if self.question.is_none()
            && let Some(ask) = world.emote_asks.first()
        {
            ui.set_text(ids::EMOTES_QUESTION_TEXT, &question(ask, printable));
            ui.put_home(ids::EMOTES_QUESTION);
            ui.set_visible(ids::EMOTES_QUESTION, true);
            ui.raise(ids::EMOTES_QUESTION);
            self.question = Some(ask.clone());
        }
    }
}

/// The lines over an emote.
pub(crate) fn tooltip(emote: Emote) -> Vec<(String, Colour)> {
    vec![(emote_name(emote).to_owned(), NAME_COLOUR)]
}

/// What a player asks us, its name as `show` writes it.
pub(crate) fn question(ask: &EmoteAsk, show: impl Fn(&str) -> String) -> String {
    let name = show(&ask.name);
    match ask.emote {
        Emote::Kiss => format!("{name} wants to kiss you."),
        Emote::FrenchKiss => format!("{name} wants to give you a French kiss."),
        Emote::Slap => format!("{name} wants to slap you."),
        other => format!("{name} asks for an emote: {}.", emote_name(other)),
    }
}

/// The chat line for what became of a request for an emote together, or why
/// we do none, with names as `show` writes them.
pub(crate) fn emote_line(event: &Event, show: impl Fn(&str) -> String) -> Option<String> {
    let Event::EmoteNotice { name, notice } = event else {
        return None;
    };
    let name = show(name);
    Some(match notice {
        EmoteNotice::Sent => format!("You asked {name}: waiting for an answer."),
        EmoteNotice::NotFound => "That player is not here.".to_owned(),
        EmoteNotice::TooFar => format!("{name} is too far away for that."),
        EmoteNotice::Busy => format!("{name} cannot do that now."),
        EmoteNotice::TooMany => "Too many requests: wait a little.".to_owned(),
        EmoteNotice::Declined => format!("{name} does not want to."),
        EmoteNotice::Unanswered => format!("{name} did not answer."),
        EmoteNotice::Ended => format!("The request of {name} has ended."),
        EmoteNotice::Refused => format!("{name} takes no requests for emotes together."),
        EmoteNotice::Riding => "Get off your mount first.".to_owned(),
        EmoteNotice::Blocked => format!("Something is in the way between you and {name}."),
        EmoteNotice::Other(notice) => format!("Emote, {name}: {notice}."),
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use m2_ui::{Fonts, Layout, Skins};

    use super::*;
    use crate::interface::{CHARACTER, EMOTES, SKIN};

    fn ui() -> Ui {
        let mut ui = Ui::new(Skins::parse(SKIN).unwrap(), Fonts::empty());
        for layout in [CHARACTER, EMOTES] {
            ui.add(&Layout::parse(layout).unwrap()).unwrap();
        }
        ui
    }

    fn ask(name: &str, emote: Emote) -> EmoteAsk {
        EmoteAsk {
            name: name.to_owned(),
            emote,
        }
    }

    #[test]
    fn every_emote_has_a_name_a_motion_and_a_cell() {
        let all: Vec<Emote> = Emote::ALONE.into_iter().chain(Emote::TOGETHER).collect();
        let names: BTreeSet<&str> = all.iter().map(|emote| emote_name(*emote)).collect();
        assert_eq!(names.len(), 21);
        let motions: BTreeSet<String> = all
            .iter()
            .flat_map(|emote| (0..8).map(|race| emote_motion(*emote, true, race)))
            .chain([emote_motion(Emote::Slap, false, 0)])
            .collect();
        assert_eq!(motions.len(), 18 + 4 + 4 + 2);
        assert_eq!(emote_motion(Emote::Kiss, true, 5), "kiss_with_assassin");
        assert_eq!(emote_motion(Emote::Kiss, false, 3), "kiss_with_shaman");
        assert_eq!(emote_motion(Emote::Slap, true, 0), "slap_hit");
        assert_eq!(emote_motion(Emote::Slap, false, 0), "slap_hurt");

        let icons = BTreeMap::from([(Emote::Joy, "joy.png".to_owned())]);
        let (mut ui, mut window) = (ui(), EmoteWindow::new(&icons));
        window.update(&mut ui, &World::default());
        let mut cells = 0;
        for (grid, emotes) in [
            (ids::EMOTES_ALONE, &Emote::ALONE[..]),
            (ids::EMOTES_TOGETHER, &Emote::TOGETHER[..]),
        ] {
            for (cell, emote) in emotes.iter().enumerate() {
                assert_eq!(EmoteWindow::at(grid, cell), Some(*emote));
                let shown = ui.slot(grid, cell).unwrap();
                assert_eq!(shown.name, emote_name(*emote));
                assert_eq!(shown.icon.is_empty(), *emote != Emote::Joy);
                cells += 1;
            }
        }
        assert_eq!(cells, 21);
        assert_eq!(EmoteWindow::at(ids::EMOTES_TOGETHER, 3), None);
        assert_eq!(EmoteWindow::at(ids::INVENTORY_BAG, 0), None);
    }

    #[test]
    fn the_question_answers_who_asked_for_what_it_asked() {
        let (mut ui, mut window) = (ui(), EmoteWindow::default());
        let mut world = World::default();
        window.update(&mut ui, &world);
        assert!(!ui.is_visible(ids::EMOTES_QUESTION));
        world.emote_asks = vec![ask("Bob", Emote::Kiss), ask("Cid", Emote::Slap)];
        window.update(&mut ui, &world);
        assert!(ui.is_visible(ids::EMOTES_QUESTION));
        let text = |ui: &Ui| ui.text(ids::EMOTES_QUESTION_TEXT).unwrap().to_owned();
        assert_eq!(text(&ui), "Bob wants to kiss you.");
        // Bob asks for something else by now: the oldest is Cid's.
        world.emote_asks = vec![ask("Cid", Emote::Slap), ask("Bob", Emote::Slap)];
        window.update(&mut ui, &world);
        assert_eq!(text(&ui), "Cid wants to slap you.");
        let answer = |name: &str, accept| {
            Some(Some(Command::AnswerEmote {
                name: name.to_owned(),
                emote: Emote::Slap,
                accept,
            }))
        };
        let yes = window.clicked(&mut ui, ids::EMOTES_QUESTION_YES);
        assert_eq!(yes, answer("Cid", true));
        world.emote_asks.remove(0);
        window.update(&mut ui, &world);
        assert_eq!(text(&ui), "Bob wants to slap you.");
        assert_eq!(
            window.cancel_question(&mut ui),
            answer("Bob", false).unwrap()
        );
        assert!(!ui.is_visible(ids::EMOTES_QUESTION));
        assert_eq!(window.cancel_question(&mut ui), None);
        assert_eq!(window.clicked(&mut ui, ids::TRADING_ACCEPT), None);
    }

    #[test]
    fn every_notice_has_a_line_of_its_own() {
        let line = |notice| {
            let name = "Bob".to_owned();
            let event = Event::EmoteNotice { name, notice };
            emote_line(&event, ToOwned::to_owned).unwrap()
        };
        let lines: BTreeSet<String> = (1..=12).map(|n| line(EmoteNotice::from_wire(n))).collect();
        assert_eq!(lines.len(), 12);
        assert!(lines.contains("Emote, Bob: 12."));
    }
}
