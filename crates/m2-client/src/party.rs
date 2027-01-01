//! Our party in `openm2 play` (`docs/specs/ui.md`, "The party";
//! `docs/specs/protocol/openm2/parties.md`): its members under the affects
//! bar, a row each with the role, the name and the health.
//!
//! - A click on a member's name makes it our target, if we see it. Its
//!   leader's click on a member's role shows the roles free to give it
//!   beside it, and sending it away; its own role pressed again is taken
//!   back.
//! - The button under the rows opens the menu: how the experience is
//!   shared, which the leader chooses, and leaving, which for the leader
//!   ends the party.
//! - A player that invites us or asks to join gets the question, Yes or No.
//!   What else happens to the party is a line in the chat ([`party_line`]).

use m2_core::{
    Command, Event, Party, PartyAsk, PartyChange, PartyEnd, PartyMember, PartyNotice, PartyRole,
    PartyShare, World,
};
use m2_ui::{Colour, Ui};

use crate::interface::{ids, printable};
use crate::inventory::grouped;

/// The most members the window has rows for: as many as a party has.
const ROWS: usize = ids::PARTY_ROWS.len();
/// From one row to the next, in layout pixels: a row and a gap.
const ROW_STEP: f32 = 38.0;
/// From one role button to the next.
const GIVE_STEP: f32 = 23.0;
/// The menu's board under its button.
const BOARD_BELOW: f32 = 22.0;
/// The letters of a name a row has room for.
const NAME_LETTERS: usize = 12;

const TITLE_COLOUR: Colour = [255, 225, 150, 255];
const DETAIL_COLOUR: Colour = [220, 220, 220, 255];

/// A role's name.
pub(crate) fn role_name(role: PartyRole) -> String {
    match role {
        PartyRole::None => "No role".to_owned(),
        PartyRole::Leader => "Leader".to_owned(),
        PartyRole::Attacker => "Attacker".to_owned(),
        PartyRole::Tank => "Tank".to_owned(),
        PartyRole::Buffer => "Buffer".to_owned(),
        PartyRole::SkillMaster => "Skill master".to_owned(),
        PartyRole::Berserker => "Berserker".to_owned(),
        PartyRole::Defender => "Defender".to_owned(),
        PartyRole::Other(role) => format!("Role {role}"),
    }
}

/// What a role gives; none for those that give nothing.
fn role_gives(role: PartyRole) -> Option<&'static str> {
    Some(match role {
        PartyRole::Attacker => "more attack",
        PartyRole::Tank => "more health",
        PartyRole::Buffer => "skills that last longer",
        PartyRole::SkillMaster => "more mana",
        PartyRole::Berserker => "faster attacks",
        PartyRole::Defender => "more defence",
        PartyRole::None | PartyRole::Leader | PartyRole::Other(_) => return None,
    })
}

/// What a member's role gives it now: `Attack +70`.
pub(crate) fn bonus_line(role: PartyRole, bonus: u16) -> Option<String> {
    if bonus == 0 {
        return None;
    }
    let by = grouped(bonus.into());
    Some(match role {
        PartyRole::Attacker => format!("Attack +{by}"),
        PartyRole::Tank => format!("Most health +{by}"),
        PartyRole::Buffer => format!("Skills last {by} s longer"),
        PartyRole::SkillMaster => format!("Most mana +{by}"),
        PartyRole::Berserker => format!("Attack speed +{by}%"),
        PartyRole::Defender => format!("Defence +{by}"),
        PartyRole::None | PartyRole::Leader | PartyRole::Other(_) => return None,
    })
}

/// The skin's look of a role's button.
fn role_look(role: PartyRole) -> &'static str {
    match role {
        PartyRole::Leader => "party_leader",
        PartyRole::Attacker => "party_attacker",
        PartyRole::Tank => "party_tank",
        PartyRole::Buffer => "party_buffer",
        PartyRole::SkillMaster => "party_skill_master",
        PartyRole::Berserker => "party_berserker",
        PartyRole::Defender => "party_defender",
        PartyRole::None | PartyRole::Other(_) => "party_none",
    }
}

/// The party's windows between frames.
pub(crate) struct PartyWindow {
    /// The party as last shown.
    party: Option<Party>,
    /// The members of the rows, by number.
    rows: Vec<u16>,
    /// The members we see: who may be our target.
    seen: Vec<u16>,
    /// The member the leader's buttons are about.
    picked: Option<u16>,
    /// The roles of its buttons.
    gives: Vec<PartyRole>,
    /// The menu is open.
    menu: bool,
    /// The question shown, if any.
    question: Option<PartyAsk>,
}

impl PartyWindow {
    pub fn new() -> Self {
        Self {
            party: None,
            rows: Vec::new(),
            seen: Vec::new(),
            picked: None,
            gives: Vec::new(),
            menu: false,
            question: None,
        }
    }

    /// Forgets the game (on leaving it).
    pub fn reset(&mut self, ui: &mut Ui) {
        *self = Self::new();
        ui.set_visible(ids::PARTY, false);
        ui.set_visible(ids::PARTY_QUESTION, false);
    }

    /// Escape on the question: No. What to send, if it was shown.
    pub fn cancel_question(&mut self, ui: &mut Ui) -> Option<Command> {
        self.answer(ui, false)
    }

    /// Escape on the rest: the leader's buttons and the menu go. True if
    /// any was open.
    pub fn cancel(&mut self) -> bool {
        let open = self.menu || self.picked.is_some();
        self.menu = false;
        self.picked = None;
        open
    }

    fn answer(&mut self, ui: &mut Ui, accept: bool) -> Option<Command> {
        let PartyAsk { name, .. } = self.question.take()?;
        ui.set_visible(ids::PARTY_QUESTION, false);
        Some(Command::AnswerParty { name, accept })
    }

    /// True if we lead the party shown.
    fn leads(&self) -> bool {
        self.party.as_ref().is_some_and(Party::leads)
    }

    fn member(&self, number: u16) -> Option<&PartyMember> {
        self.party.as_ref()?.members.get(&number)
    }

    /// A click in the party's windows, with the command to send; `None` if
    /// it was not one of theirs.
    pub fn clicked(&mut self, ui: &mut Ui, id: &str) -> Option<Option<Command>> {
        let row = |buttons: &[&str]| buttons.iter().position(|button| *button == id);
        if let Some(row) = row(&ids::PARTY_STATES) {
            let us = self.party.as_ref().map(|party| party.you);
            let member = self.rows.get(row).copied();
            self.picked = member
                .filter(|member| self.leads() && Some(*member) != us)
                .filter(|member| self.picked != Some(*member));
            return Some(None);
        }
        if let Some(row) = row(&ids::PARTY_PICKS) {
            let member = self.rows.get(row).filter(|n| self.seen.contains(n));
            let vid = member.and_then(|number| self.member(*number)?.vid);
            return Some(vid.map(|vid| Command::Target { vid }));
        }
        if let Some(at) = row(&ids::PARTY_GIVES) {
            let (role, member) = (self.gives.get(at).copied(), self.picked.take());
            return Some(role.zip(member).and_then(|(role, member)| {
                // Its own again takes it back.
                let role = if self.member(member)?.role == role {
                    PartyRole::None
                } else {
                    role
                };
                Some(Command::SetPartyRole { member, role })
            }));
        }
        let share = |share| {
            let party = self.party.as_ref()?;
            (party.leads() && party.share != share).then_some(Command::SetPartyShare { share })
        };
        Some(match id {
            ids::PARTY_EXPEL => self
                .picked
                .take()
                .map(|member| Command::RemoveFromParty { member }),
            ids::PARTY_MENU => {
                self.menu = !self.menu;
                None
            }
            ids::PARTY_BY_LEVEL => share(PartyShare::Level),
            ids::PARTY_EVENLY => share(PartyShare::Even),
            ids::PARTY_LEAVE | ids::PARTY_DISBAND => {
                self.menu = false;
                self.party.is_some().then_some(Command::LeaveParty)
            }
            ids::PARTY_QUESTION_YES | ids::PARTY_QUESTION_NO => {
                self.answer(ui, id == ids::PARTY_QUESTION_YES)
            }
            _ => return None,
        })
    }

    /// Writes the party into its rows, the leader's buttons and the menu,
    /// the tooltip under the pointer, and the question of who has waited
    /// longest.
    pub fn update(&mut self, ui: &mut Ui, world: &World) {
        self.update_question(ui, world);
        self.party.clone_from(&world.party);
        let Some(party) = self.party.clone() else {
            self.cancel();
            self.rows.clear();
            self.seen.clear();
            ui.set_visible(ids::PARTY, false);
            return;
        };
        ui.set_visible(ids::PARTY, true);
        let rows: Vec<u16> = party.members.keys().copied().take(ROWS).collect();
        // A button held down over someone else's row by now is no click.
        for (row, (state, pick)) in ids::PARTY_STATES.iter().zip(ids::PARTY_PICKS).enumerate() {
            if self.rows.get(row) != rows.get(row) {
                ui.unpress(state);
                ui.unpress(pick);
            }
        }
        self.rows = rows;
        let sees = |member: &PartyMember| {
            member
                .vid
                .is_some_and(|vid| world.entities.contains_key(&vid))
        };
        let seen = party.members.iter().filter(|(_, member)| sees(member));
        self.seen = seen.map(|(number, _)| *number).collect();
        for (row, id) in ids::PARTY_ROWS.iter().enumerate() {
            let member = self
                .rows
                .get(row)
                .and_then(|number| party.members.get(number));
            ui.set_visible(id, member.is_some());
            if let Some(member) = member {
                show_member(ui, row, member);
            }
        }
        self.update_orders(ui, &party);
        self.update_menu(ui, &party);
        if let Some(lines) = self.tooltip(ui, &party) {
            ui.set_tooltip(lines);
        }
    }

    fn update_question(&mut self, ui: &mut Ui, world: &World) {
        // One that ended takes its question away.
        if let Some(question) = &self.question
            && !world.party_asks.contains(question)
        {
            self.question = None;
            ui.set_visible(ids::PARTY_QUESTION, false);
            // What is held down was for that one, not for the next.
            ui.unpress(ids::PARTY_QUESTION_YES);
            ui.unpress(ids::PARTY_QUESTION_NO);
        }
        if self.question.is_none()
            && let Some(ask) = world.party_asks.first()
        {
            let name = printable(&ask.name);
            let text = if ask.join {
                format!("{name} asks to join your party.")
            } else {
                format!("{name} invites you to a party.")
            };
            ui.set_text(ids::PARTY_QUESTION_TEXT, &text);
            ui.put_home(ids::PARTY_QUESTION);
            ui.set_visible(ids::PARTY_QUESTION, true);
            ui.raise(ids::PARTY_QUESTION);
            self.question = Some(ask.clone());
        }
    }

    /// The buttons beside the member picked: its own role held down, and
    /// those free.
    fn update_orders(&mut self, ui: &mut Ui, party: &Party) {
        let picked = self
            .picked
            .filter(|_| party.leads())
            .and_then(|number| Some((number, party.members.get(&number)?)));
        self.picked = picked.map(|(number, _)| number);
        ui.set_visible(ids::PARTY_ORDERS, picked.is_some());
        let gave = std::mem::take(&mut self.gives);
        let Some((number, member)) = picked else {
            return;
        };
        self.gives.extend(
            PartyRole::GIVEN
                .iter()
                .filter(|role| party.open_roles.contains(role) || member.role == **role),
        );
        let row = self.rows.iter().position(|n| *n == number).unwrap_or(0);
        ui.set_pos(ids::PARTY_ORDERS, (110.0, row as f32 * ROW_STEP));
        for (at, button) in ids::PARTY_GIVES.iter().enumerate() {
            let role = self.gives.get(at).copied();
            if gave.get(at).copied() != role {
                ui.unpress(button);
            }
            ui.set_visible(button, role.is_some());
            if let Some(role) = role {
                ui.set_look(button, role_look(role));
                ui.set_latched(button, member.role == role);
            }
        }
        ui.set_pos(ids::PARTY_EXPEL, (self.gives.len() as f32 * GIVE_STEP, 0.0));
    }

    /// The menu's button under the last row, and its board.
    fn update_menu(&self, ui: &mut Ui, party: &Party) {
        let below = self.rows.len() as f32 * ROW_STEP;
        ui.set_pos(ids::PARTY_MENU, (0.0, below));
        ui.set_look(
            ids::PARTY_MENU,
            if self.menu {
                "party_menu_open"
            } else {
                "party_menu"
            },
        );
        ui.set_pos(ids::PARTY_BOARD, (0.0, below + BOARD_BELOW));
        ui.set_visible(ids::PARTY_BOARD, self.menu);
        ui.set_latched(ids::PARTY_BY_LEVEL, party.share == PartyShare::Level);
        ui.set_latched(ids::PARTY_EVENLY, party.share == PartyShare::Even);
        let leads = party.leads();
        ui.set_visible(ids::PARTY_LEAVE, !leads);
        ui.set_visible(ids::PARTY_DISBAND, leads);
        let what = if leads { "End the party" } else { "Leave it" };
        ui.set_text(ids::PARTY_LEAVING, what);
    }

    /// Over a member, all about it; over a role to give, what it gives.
    fn tooltip(&self, ui: &Ui, party: &Party) -> Option<Vec<(String, Colour)>> {
        let over = |buttons: &[&str]| buttons.iter().position(|id| ui.is_hovered(id));
        if let Some(at) = over(&ids::PARTY_GIVES) {
            let role = *self.gives.get(at)?;
            let mut lines = vec![(role_name(role), TITLE_COLOUR)];
            lines.extend(role_gives(role).map(|gives| (sentence_case(gives), DETAIL_COLOUR)));
            if self.picked.and_then(|n| self.member(n))?.role == role {
                lines.push(("Click to take it back".to_owned(), DETAIL_COLOUR));
            }
            return Some(lines);
        }
        if ui.is_hovered(ids::PARTY_EXPEL) {
            return Some(vec![("Send away".to_owned(), TITLE_COLOUR)]);
        }
        let row = over(&ids::PARTY_STATES).or_else(|| over(&ids::PARTY_PICKS))?;
        let member = party.members.get(self.rows.get(row)?)?;
        Some(member_lines(member, party))
    }
}

fn sentence_case(words: &str) -> String {
    let mut letters = words.chars();
    letters
        .next()
        .map(|first| first.to_uppercase().chain(letters).collect())
        .unwrap_or_default()
}

/// A member's tooltip.
fn member_lines(member: &PartyMember, party: &Party) -> Vec<(String, Colour)> {
    let mut lines = vec![(printable(&member.name), TITLE_COLOUR)];
    let mut detail = |line: String| lines.push((line, DETAIL_COLOUR));
    detail(format!("Level {}", member.level));
    if member.role != PartyRole::None {
        detail(role_name(member.role));
    }
    if member.vid.is_none() {
        detail("Out of the game".to_owned());
        return lines;
    }
    if let Some(line) = bonus_line(member.role, member.bonus) {
        detail(line);
    }
    if member.experience > 0 {
        detail(format!("Experience +{}%", member.experience));
    } else if member.role != PartyRole::Leader {
        let away = party
            .leader()
            .is_some_and(|(_, leader)| leader.vid.is_none());
        detail(if away {
            "The leader is out of the game".to_owned()
        } else {
            "Away from the leader".to_owned()
        });
    }
    lines
}

/// Writes a member into row `row`.
fn show_member(ui: &mut Ui, row: usize, member: &PartyMember) {
    let at = |list: &[&'static str; ROWS]| list.get(row).copied().unwrap_or_default();
    ui.set_look(at(&ids::PARTY_STATES), role_look(member.role));
    ui.set_text(at(&ids::PARTY_NAMES), &short_name(member));
    let health = if member.vid.is_some() {
        f32::from(member.health) / 100.0
    } else {
        0.0
    };
    ui.set_value(at(&ids::PARTY_HEALTH), health);
    ui.set_visible(at(&ids::PARTY_EXPERIENCE), member.experience > 0);
    let bonus = at(&ids::PARTY_BONUS);
    ui.set_visible(bonus, bonus_line(member.role, member.bonus).is_some());
    ui.set_look(
        bonus,
        match member.role {
            PartyRole::Tank | PartyRole::Defender => "party_defence",
            _ => "party_attack",
        },
    );
}

/// A name as a row has room for it, in brackets out of the game.
fn short_name(member: &PartyMember) -> String {
    let name = printable(&member.name);
    let away = member.vid.is_none();
    let room = if away { NAME_LETTERS - 2 } else { NAME_LETTERS };
    let name = if name.chars().count() > room {
        let start: String = name.chars().take(room - 1).collect();
        format!("{start}\u{2026}")
    } else {
        name
    };
    if away { format!("({name})") } else { name }
}

/// What an event of our party is as a line, names as `show` writes them;
/// none for other events, and for what the windows show by themselves.
pub(crate) fn party_line(event: &Event, show: impl Fn(&str) -> String) -> Option<String> {
    Some(match event {
        Event::PartyJoined { .. } => "You are in a party.".to_owned(),
        Event::PartyMember { name, change } => {
            let name = show(name);
            match change {
                PartyChange::Joined => format!("{name} joined the party."),
                PartyChange::Left => format!("{name} left the party."),
                PartyChange::Online => format!("{name} of your party is in the game again."),
                PartyChange::Offline => format!("{name} of your party left the game."),
                PartyChange::Role(PartyRole::None) => {
                    format!("{name} has no role in the party any more.")
                }
                PartyChange::Role(role) => {
                    let role = role_name(*role).to_lowercase();
                    format!("{name} is the party's {role} now.")
                }
            }
        }
        Event::PartyEnded(why) => match why {
            PartyEnd::Ended | PartyEnd::Other(_) => "Your party ended.".to_owned(),
            PartyEnd::Left => "You left the party.".to_owned(),
            PartyEnd::SentAway => "The leader sent you away from the party.".to_owned(),
        },
        Event::PartyShare(share) => match share {
            PartyShare::Level => "The party shares experience by level now.".to_owned(),
            PartyShare::Even => "The party shares experience evenly now.".to_owned(),
            PartyShare::Other(share) => {
                format!("The party shares experience another way ({share}).")
            }
        },
        Event::PartyNotice { name, notice } => notice_line(&show(name), *notice)?,
        _ => return None,
    })
}

fn notice_line(name: &str, notice: PartyNotice) -> Option<String> {
    Some(match notice {
        PartyNotice::Invited => {
            format!("You invited {name} to your party: waiting for an answer.")
        }
        PartyNotice::AskedToJoin => {
            format!("You asked {name} to let you into the party: waiting for an answer.")
        }
        PartyNotice::NotFound => "That player is not here.".to_owned(),
        PartyNotice::InParty => format!("{name} is in a party already."),
        PartyNotice::InNoParty => format!("{name} is in no party."),
        PartyNotice::NotLeader => "Only the party's leader invites.".to_owned(),
        PartyNotice::Full => "The party is full.".to_owned(),
        PartyNotice::LevelsApart => {
            format!("The levels of {name} and the party's leader are too far apart.")
        }
        PartyNotice::OtherEmpire => format!("{name} is of another empire."),
        PartyNotice::TooMany => "Too many party requests: wait a little.".to_owned(),
        PartyNotice::Declined => format!("{name} said no."),
        PartyNotice::Unanswered => format!("{name} did not answer."),
        PartyNotice::Ended => format!("The request of {name} has ended."),
        PartyNotice::LeaderAway => format!("{name}, the party's leader, is out of the game."),
        PartyNotice::RoleNotOpen => format!("{name} cannot have that role now."),
        PartyNotice::Refused => format!("{name} takes no party requests."),
        PartyNotice::Other(notice) => format!("Party request, {name}: {notice}."),
    })
}

#[cfg(test)]
mod tests {
    use m2_core::{Entity, EntityKind, Millis, MoveKind, Point, Track};
    use m2_ui::{Fonts, Layout, Skins, UiEvent};

    use super::*;
    use crate::interface::{PARTY, SKIN};

    fn ui() -> Ui {
        let mut ui = Ui::new(Skins::parse(SKIN).unwrap(), Fonts::empty());
        ui.add(&Layout::parse(PARTY).unwrap()).unwrap();
        ui.layout(1280.0, 800.0);
        ui
    }

    fn member(name: &str, vid: u32, role: PartyRole) -> PartyMember {
        PartyMember {
            name: name.to_owned(),
            vid: (vid != 0).then_some(vid),
            level: 30,
            health: 50,
            role,
            bonus: 0,
            experience: 24,
        }
    }

    fn entity(vid: u32) -> Entity {
        Entity {
            vid,
            kind: EntityKind::Player,
            race: 0,
            track: Track::still(Point::new(0, 0), Millis(0)),
            angle: 0,
            z: 0,
            action: MoveKind::Wait,
            argument: 0,
            move_speed: 100,
            attack_speed: 100,
            state: 0,
            affects: 0,
            parts: [0; 4],
            dead: false,
            health: None,
            info: None,
            mount: 0,
            skills: Vec::new(),
            line: None,
            fall: None,
            attacked: None,
            emote: None,
            stall: None,
        }
    }

    /// Ann leads Bob, an attacker, whom we see, and Christopherson, out of
    /// the game; we are number `you`.
    fn world(you: u16) -> World {
        let bob = PartyMember {
            bonus: 70,
            ..member("Bob", 12, PartyRole::Attacker)
        };
        let members = [
            (1, member("Ann", 11, PartyRole::Leader)),
            (2, bob),
            (4, member("Christopherson", 0, PartyRole::None)),
        ];
        let mut world = World {
            party: Some(Party {
                you,
                share: PartyShare::Level,
                members: members.into(),
                open_roles: if you == 1 {
                    vec![PartyRole::Tank, PartyRole::Buffer]
                } else {
                    Vec::new()
                },
            }),
            ..World::default()
        };
        world.entities.insert(12, entity(12));
        world
    }

    fn click(ui: &mut Ui, id: &str) -> Vec<String> {
        ui.layout(1280.0, 800.0);
        let at = ui.rect(id).unwrap();
        ui.pointer_moved(at.x + at.w / 2.0, at.y + at.h / 2.0);
        ui.press();
        ui.release();
        let clicked = |event| match event {
            UiEvent::Clicked(id) => Some(id),
            _ => None,
        };
        ui.take_events().into_iter().filter_map(clicked).collect()
    }

    /// Clicks `id` where it is shown: the command it sends.
    fn press(ui: &mut Ui, window: &mut PartyWindow, world: &World, id: &str) -> Option<Command> {
        assert_eq!(click(ui, id), [id]);
        let command = window.clicked(ui, id).unwrap();
        window.update(ui, world);
        command
    }

    #[test]
    fn each_member_has_a_row() {
        let (mut ui, mut window) = (ui(), PartyWindow::new());
        window.update(&mut ui, &World::default());
        assert!(!ui.is_visible(ids::PARTY));
        let world = world(2);
        window.update(&mut ui, &world);
        assert!(ui.is_visible(ids::PARTY));
        let shown = ids::PARTY_ROWS.map(|row| ui.is_visible(row));
        assert_eq!(shown.iter().filter(|shown| **shown).count(), 3);
        let names: Vec<_> = ids::PARTY_NAMES
            .iter()
            .take(3)
            .map(|id| ui.text(id))
            .collect();
        assert_eq!(
            names,
            [Some("Ann"), Some("Bob"), Some("(Christoph\u{2026})")]
        );
        let looks: Vec<_> = ids::PARTY_STATES
            .iter()
            .take(3)
            .map(|id| ui.look(id))
            .collect();
        assert_eq!(
            looks,
            [
                Some("party_leader"),
                Some("party_attacker"),
                Some("party_none")
            ]
        );
        assert_eq!(ui.value(ids::PARTY_HEALTH[1]), Some(0.5));
        assert_eq!(ui.value(ids::PARTY_HEALTH[2]), Some(0.0), "out of the game");
        assert!(ui.is_visible(ids::PARTY_BONUS[1]) && !ui.is_visible(ids::PARTY_BONUS[0]));
        // Its tooltip says it in words.
        ui.layout(1280.0, 800.0);
        let at = ui.rect(ids::PARTY_STATES[1]).unwrap();
        ui.pointer_moved(at.x + 3.0, at.y + 3.0);
        window.update(&mut ui, &world);
        let lines: Vec<&str> = ui.tooltip().iter().map(|(line, _)| line.as_str()).collect();
        assert_eq!(
            lines,
            [
                "Bob",
                "Level 30",
                "Attacker",
                "Attack +70",
                "Experience +24%"
            ]
        );
        // It ends: nothing is left of it.
        window.update(&mut ui, &World::default());
        assert!(!ui.is_visible(ids::PARTY));
    }

    #[test]
    fn a_member_is_picked_as_the_target_where_we_see_it() {
        let (mut ui, mut window, world) = (ui(), PartyWindow::new(), world(1));
        window.update(&mut ui, &world);
        let bob = press(&mut ui, &mut window, &world, ids::PARTY_PICKS[1]);
        assert_eq!(bob, Some(Command::Target { vid: 12 }));
        // Ann is not near, and the third not in the game.
        for row in [0, 2] {
            let id = ids::PARTY_PICKS[row];
            assert_eq!(press(&mut ui, &mut window, &world, id), None);
        }
    }

    #[test]
    fn its_leader_gives_roles_and_sends_away() {
        let (mut ui, mut window, world) = (ui(), PartyWindow::new(), world(1));
        window.update(&mut ui, &world);
        // Not the leader's own row.
        press(&mut ui, &mut window, &world, ids::PARTY_STATES[0]);
        assert!(!ui.is_visible(ids::PARTY_ORDERS));
        // Bob's: his own role held down, and the two free.
        press(&mut ui, &mut window, &world, ids::PARTY_STATES[1]);
        assert!(ui.is_visible(ids::PARTY_ORDERS));
        let looks: Vec<_> = ids::PARTY_GIVES
            .iter()
            .filter(|id| ui.is_visible(id))
            .map(|id| ui.look(id).unwrap())
            .collect();
        assert_eq!(looks, ["party_attacker", "party_tank", "party_buffer"]);
        let tank = press(&mut ui, &mut window, &world, ids::PARTY_GIVES[1]);
        let role = |role| Some(Command::SetPartyRole { member: 2, role });
        assert_eq!(tank, role(PartyRole::Tank));
        assert!(!ui.is_visible(ids::PARTY_ORDERS), "done");
        // His own again takes it back.
        press(&mut ui, &mut window, &world, ids::PARTY_STATES[1]);
        let none = press(&mut ui, &mut window, &world, ids::PARTY_GIVES[0]);
        assert_eq!(none, role(PartyRole::None));
        // The third's row has the free ones only; sent away.
        press(&mut ui, &mut window, &world, ids::PARTY_STATES[2]);
        assert!(!ui.is_visible(ids::PARTY_GIVES[2]));
        let away = press(&mut ui, &mut window, &world, ids::PARTY_EXPEL);
        assert_eq!(away, Some(Command::RemoveFromParty { member: 4 }));
        // Escape shuts it, and a member's click opens nothing.
        press(&mut ui, &mut window, &world, ids::PARTY_STATES[1]);
        assert!(window.cancel() && !window.cancel());
        let world = self::world(2);
        window.update(&mut ui, &world);
        press(&mut ui, &mut window, &world, ids::PARTY_STATES[2]);
        assert!(!ui.is_visible(ids::PARTY_ORDERS));
    }

    #[test]
    fn the_menu_shares_and_leaves() {
        let (mut ui, mut window, world) = (ui(), PartyWindow::new(), world(1));
        window.update(&mut ui, &world);
        assert!(!ui.is_visible(ids::PARTY_BOARD));
        press(&mut ui, &mut window, &world, ids::PARTY_MENU);
        assert!(ui.is_visible(ids::PARTY_BOARD) && ui.is_visible(ids::PARTY_DISBAND));
        assert!(!ui.is_visible(ids::PARTY_LEAVE));
        // Shared by level already.
        let level = press(&mut ui, &mut window, &world, ids::PARTY_BY_LEVEL);
        assert_eq!(level, None);
        let even = press(&mut ui, &mut window, &world, ids::PARTY_EVENLY);
        let share = PartyShare::Even;
        assert_eq!(even, Some(Command::SetPartyShare { share }));
        // The others only see how, and leave.
        let world = self::world(2);
        window.update(&mut ui, &world);
        assert_eq!(press(&mut ui, &mut window, &world, ids::PARTY_EVENLY), None);
        let leave = press(&mut ui, &mut window, &world, ids::PARTY_LEAVE);
        assert_eq!(leave, Some(Command::LeaveParty));
        assert!(!ui.is_visible(ids::PARTY_BOARD));
    }

    #[test]
    fn who_asks_first_is_asked_about_first() {
        let (mut ui, mut window) = (ui(), PartyWindow::new());
        let ask = |name: &str, join| PartyAsk {
            name: name.to_owned(),
            join,
        };
        let mut world = World {
            party_asks: vec![ask("Ann", false), ask("Bob", true)],
            ..World::default()
        };
        window.update(&mut ui, &world);
        let text = |ui: &Ui| ui.text(ids::PARTY_QUESTION_TEXT).unwrap().to_owned();
        assert_eq!(text(&ui), "Ann invites you to a party.");
        // Ann's ended meanwhile.
        world.party_asks.remove(0);
        window.update(&mut ui, &world);
        assert_eq!(text(&ui), "Bob asks to join your party.");
        let yes = window.clicked(&mut ui, ids::PARTY_QUESTION_YES).unwrap();
        let answer = |accept| Command::AnswerParty {
            name: "Bob".to_owned(),
            accept,
        };
        assert_eq!(yes, Some(answer(true)));
        assert!(!ui.is_visible(ids::PARTY_QUESTION));
        // Escape is a no; without a question it is not ours.
        window.update(&mut ui, &world);
        assert_eq!(window.cancel_question(&mut ui), Some(answer(false)));
        assert_eq!(window.cancel_question(&mut ui), None);
    }

    /// The pointer goes down on `id`; what a release then clicks.
    fn hold(ui: &mut Ui, id: &str) {
        ui.layout(1280.0, 800.0);
        let at = ui.rect(id).unwrap();
        ui.pointer_moved(at.x + at.w / 2.0, at.y + at.h / 2.0);
        ui.press();
    }

    fn let_go(ui: &mut Ui) -> Vec<UiEvent> {
        ui.release();
        ui.take_events()
    }

    #[test]
    fn a_button_held_while_it_changes_is_no_click() {
        let (mut ui, mut window, mut world) = (ui(), PartyWindow::new(), world(1));
        window.update(&mut ui, &world);
        // Tank, held for the third member; then Attacker is free and in its
        // place.
        press(&mut ui, &mut window, &world, ids::PARTY_STATES[2]);
        hold(&mut ui, ids::PARTY_GIVES[0]);
        window.update(&mut ui, &world);
        assert!(ui.is_pressed(ids::PARTY_GIVES[0]), "nothing changed yet");
        let party = world.party.as_mut().unwrap();
        party.open_roles.insert(0, PartyRole::Attacker);
        window.update(&mut ui, &world);
        assert_eq!(let_go(&mut ui), []);
        // The second row, held; its member leaves and the third is there.
        hold(&mut ui, ids::PARTY_STATES[1]);
        world.party.as_mut().unwrap().members.remove(&2);
        window.update(&mut ui, &world);
        assert_eq!(let_go(&mut ui), []);
        // Yes to one, held; it ends, and the next is asked about.
        let ask = |name: &str| PartyAsk {
            name: name.to_owned(),
            join: true,
        };
        world.party_asks = vec![ask("Dee"), ask("Eve")];
        window.update(&mut ui, &world);
        hold(&mut ui, ids::PARTY_QUESTION_YES);
        world.party_asks.remove(0);
        window.update(&mut ui, &world);
        assert!(ui.is_visible(ids::PARTY_QUESTION));
        assert_eq!(let_go(&mut ui), []);
    }

    #[test]
    fn what_happens_to_the_party_has_a_line() {
        let show = |name: &str| format!("<{name}>");
        let member = |change| Event::PartyMember {
            name: "Bob".to_owned(),
            change,
        };
        let line = |event: &Event| party_line(event, show);
        assert_eq!(
            line(&member(PartyChange::Joined)).unwrap(),
            "<Bob> joined the party."
        );
        assert_eq!(
            line(&member(PartyChange::Role(PartyRole::SkillMaster))).unwrap(),
            "<Bob> is the party's skill master now."
        );
        for wire in 1..=16 {
            let notice = Event::PartyNotice {
                name: "Bob".to_owned(),
                notice: PartyNotice::from_wire(wire),
            };
            assert!(line(&notice).is_some(), "{wire}");
        }
        // The question shows these.
        let asked = Event::PartyAsked {
            name: "Bob".to_owned(),
            join: true,
        };
        assert_eq!(line(&asked), None);
        assert_eq!(line(&Event::LoggedOut), None);
    }
}
