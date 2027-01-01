//! The buttons under a player's name in the target window of `openm2 play`
//! (`docs/specs/ui.md`, "The target window"): whisper to it, ask it to be
//! our friend, what there is to do about a party with it, to invite it to our
//! guild, to trade, and to duel. While we fight it there are none, as in the client.

use m2_core::{
    Command, DuelStage, Entity, EntityKind, Event, GuildChange, GuildNotice, PartyChange,
    PartyNotice, TradeNotice, World,
};
use m2_ui::{Length, Ui};

use crate::interface::ids;
use crate::messenger::FriendAction;

/// The window's size without buttons, what a row of them adds, and the space
/// beside a row wider than the window.
const SIZE: (f32, f32) = (240.0, 46.0);
const BUTTONS: f32 = 28.0;
const BESIDE: f32 = 14.0;
/// From one button to the next.
const STEP: f32 = 67.0;

/// What the party button does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PartyButton {
    /// Nothing: what we asked of it waits for an answer.
    Waiting,
    Invite,
    AskToJoin,
    /// Sends a member of ours away, by its number.
    SendAway(u16),
}

/// What the guild button does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GuildButton {
    /// Nothing: our invitation waits for an answer.
    Waiting,
    Invite,
}

/// What the trade button does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TradeButton {
    /// Nothing: our request waits for an answer.
    Waiting,
    Ask,
}

/// What the duel button does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DuelButton {
    /// Nothing: our request waits for an answer.
    Waiting,
    Ask,
    /// Agrees to the duel they asked for.
    Agree,
    /// Takes our revenge for the one they won.
    Avenge,
}

/// The player the buttons are about.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Shown {
    vid: u32,
    name: String,
    friend: bool,
    party: Option<PartyButton>,
    /// `None` unless we may invite it to our guild.
    guild: Option<GuildButton>,
    /// `None` while we trade.
    trade: Option<TradeButton>,
    /// `None` for one of our party, and while the other may take revenge on
    /// us: that is for them to begin.
    duel: Option<DuelButton>,
}

/// The target window's buttons between frames.
#[derive(Default)]
pub(crate) struct TargetButtons {
    shown: Option<Shown>,
    /// The players whose party we asked to join, until the server says who
    /// it asked: its leader, by name.
    joining: Vec<u32>,
    /// Those whose answer about a party we wait for.
    waiting: Vec<Waiting>,
    /// Those we asked to trade and whose answer we wait for, by name.
    trading: Vec<String>,
    /// Those we invited to our guild, likewise.
    guild: Vec<String>,
}

/// Someone whose answer about a party we wait for.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Waiting {
    /// Who was asked.
    who: String,
    /// For a request to join, the player we made it at, maybe another than
    /// who was asked; `None` for an invitation.
    joining: Option<u32>,
}

impl TargetButtons {
    /// Shows the buttons for our target, if it is another player.
    pub fn update(&mut self, ui: &mut Ui, world: &World) {
        let me = world.me.as_ref().map(|me| me.vid);
        let was = self.shown.take();
        self.shown = world
            .target
            .filter(|vid| Some(*vid) != me)
            .and_then(|vid| world.entities.get(&vid))
            .and_then(|entity| shown(entity, world));
        if let Some(shown) = &mut self.shown {
            let waits = self.waiting.iter().any(|waiting| match shown.party {
                Some(PartyButton::Invite) => waiting.joining.is_none() && waiting.who == shown.name,
                Some(PartyButton::AskToJoin) => waiting.joining == Some(shown.vid),
                _ => false,
            });
            if waits {
                shown.party = Some(PartyButton::Waiting);
            }
            if shown.guild.is_some() && self.guild.contains(&shown.name) {
                shown.guild = Some(GuildButton::Waiting);
            }
            if shown.trade.is_some() && self.trading.contains(&shown.name) {
                shown.trade = Some(TradeButton::Waiting);
            }
        }
        // A button held down that means something else by now is no click:
        // another player, or another thing to do about a party with it.
        let of = |shown: &Option<Shown>| shown.as_ref().map(|shown| (shown.vid, shown.party));
        if of(&was) != of(&self.shown) {
            ui.unpress(ids::TARGET_PARTY);
        }
        let of = |shown: &Option<Shown>| shown.as_ref().map(|shown| (shown.vid, shown.guild));
        if of(&was) != of(&self.shown) {
            ui.unpress(ids::TARGET_GUILD);
        }
        let of = |shown: &Option<Shown>| shown.as_ref().map(|shown| (shown.vid, shown.trade));
        if of(&was) != of(&self.shown) {
            ui.unpress(ids::TARGET_TRADE);
        }
        let of = |shown: &Option<Shown>| shown.as_ref().map(|shown| (shown.vid, shown.duel));
        if of(&was) != of(&self.shown) {
            ui.unpress(ids::TARGET_DUEL);
        }
        let of = |shown: &Option<Shown>| shown.as_ref().map(|shown| shown.vid);
        if of(&was) != of(&self.shown) {
            ui.unpress(ids::TARGET_WHISPER);
            ui.unpress(ids::TARGET_FRIEND);
        }
        let shown = self.shown.as_ref();
        let party = shown.and_then(|shown| shown.party);
        let guild = shown.and_then(|shown| shown.guild);
        let trade = shown.and_then(|shown| shown.trade);
        let duel = shown.and_then(|shown| shown.duel);
        let buttons = [
            (ids::TARGET_WHISPER, shown.is_some()),
            (ids::TARGET_FRIEND, shown.is_some_and(|shown| !shown.friend)),
            (ids::TARGET_PARTY, party.is_some()),
            (ids::TARGET_GUILD, guild.is_some()),
            (ids::TARGET_TRADE, trade.is_some()),
            (ids::TARGET_DUEL, duel.is_some()),
        ];
        // Those there are, side by side in the middle.
        let count = buttons.iter().filter(|(_, there)| *there).count();
        let mut x = STEP * (1.0 - count as f32) / 2.0;
        for (id, there) in buttons {
            ui.set_visible(id, there);
            if there {
                ui.set_pos(id, (x, SIZE.1 - 2.0));
                x += STEP;
            }
        }
        if let Some(party) = party {
            ui.set_latched(ids::TARGET_PARTY, party == PartyButton::Waiting);
            let text = match party {
                PartyButton::Waiting => "Waiting\u{2026}",
                PartyButton::Invite => "Invite",
                PartyButton::AskToJoin => "Ask to join",
                PartyButton::SendAway(_) => "Send away",
            };
            ui.set_text(ids::TARGET_PARTY, text);
        }
        if let Some(guild) = guild {
            let waiting = guild == GuildButton::Waiting;
            ui.set_latched(ids::TARGET_GUILD, waiting);
            let text = if waiting {
                "Waiting\u{2026}"
            } else {
                "To guild"
            };
            ui.set_text(ids::TARGET_GUILD, text);
        }
        if let Some(trade) = trade {
            let waiting = trade == TradeButton::Waiting;
            ui.set_latched(ids::TARGET_TRADE, waiting);
            let text = if waiting { "Waiting\u{2026}" } else { "Trade" };
            ui.set_text(ids::TARGET_TRADE, text);
        }
        if let Some(duel) = duel {
            ui.set_latched(ids::TARGET_DUEL, duel == DuelButton::Waiting);
            let text = match duel {
                DuelButton::Waiting => "Waiting\u{2026}",
                DuelButton::Ask => "Duel",
                DuelButton::Agree => "Agree",
                DuelButton::Avenge => "Revenge",
            };
            ui.set_text(ids::TARGET_DUEL, text);
        }
        let width = SIZE.0.max(STEP * count as f32 + BESIDE);
        let height = SIZE.1 + if count > 0 { BUTTONS } else { 0.0 };
        ui.set_size(ids::TARGET, (Length::Px(width), Length::Px(height)));
    }

    /// A click on one of the buttons: what it asks for; `None` if it was
    /// none of them.
    pub fn clicked(&mut self, id: &str) -> Option<Option<FriendAction>> {
        let shown = self.shown.as_ref();
        let command = match id {
            ids::TARGET_WHISPER => {
                return Some(shown.map(|shown| FriendAction::Whisper(shown.name.clone())));
            }
            ids::TARGET_FRIEND => shown.map(|shown| Command::AskFriend {
                name: shown.name.clone(),
            }),
            ids::TARGET_PARTY => shown.and_then(|shown| {
                Some(match shown.party? {
                    PartyButton::Waiting => return None,
                    PartyButton::Invite => Command::InviteToParty { vid: shown.vid },
                    PartyButton::AskToJoin => {
                        if !self.joining.contains(&shown.vid) {
                            self.joining.push(shown.vid);
                        }
                        Command::AskToJoinParty { vid: shown.vid }
                    }
                    PartyButton::SendAway(member) => Command::RemoveFromParty { member },
                })
            }),
            ids::TARGET_GUILD => shown
                .filter(|shown| shown.guild == Some(GuildButton::Invite))
                .map(|shown| Command::InviteToGuild { vid: shown.vid }),
            ids::TARGET_TRADE => shown
                .filter(|shown| shown.trade == Some(TradeButton::Ask))
                .map(|shown| Command::AskToTrade { vid: shown.vid }),
            ids::TARGET_DUEL => shown
                .filter(|shown| shown.duel.is_some_and(|duel| duel != DuelButton::Waiting))
                .map(|shown| Command::AskToDuel { vid: shown.vid }),
            _ => return None,
        };
        Some(command.map(FriendAction::Command))
    }
}

impl TargetButtons {
    /// Forgets the game (on leaving it).
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Learns whose answer we wait for: from a request that went out until
    /// anything else is heard of it.
    pub fn on_event(&mut self, event: &Event) {
        let answered = match event {
            // A trade's words name who we asked: until anything else is
            // heard of it, we wait.
            Event::TradeNotice { name, notice } => {
                self.trading.retain(|asked| asked != name);
                if *notice == TradeNotice::Sent {
                    self.trading.push(name.clone());
                }
                return;
            }
            Event::TradeOpened { name } => {
                self.trading.retain(|asked| asked != name);
                return;
            }
            Event::GuildNotice { name, notice } => {
                self.guild.retain(|asked| asked != name);
                if *notice == GuildNotice::Invited {
                    self.guild.push(name.clone());
                }
                return;
            }
            Event::GuildMember {
                name,
                change: GuildChange::Joined,
            } => {
                self.guild.retain(|asked| asked != name);
                return;
            }
            Event::GuildEnded { .. } => {
                self.guild.clear();
                return;
            }
            Event::PartyNotice { name, notice } => {
                // Of two requests to join under way, the server's answers
                // don't say which is whose: then neither is waited for.
                let joining = std::mem::take(&mut self.joining);
                let joining = match (notice, joining.as_slice()) {
                    (PartyNotice::Invited, _) => {
                        self.joining = joining;
                        None
                    }
                    (PartyNotice::AskedToJoin, [vid]) => Some(*vid),
                    (PartyNotice::AskedToJoin, _) => return,
                    _ => {
                        self.waiting.retain(|waiting| waiting.who != *name);
                        return;
                    }
                };
                let waiting = Waiting {
                    who: name.clone(),
                    joining,
                };
                if !self.waiting.contains(&waiting) {
                    self.waiting.push(waiting);
                }
                return;
            }
            Event::PartyMember {
                name,
                change: PartyChange::Joined,
            } => name,
            // In a party now: we ask to join none, and our invitations wait
            // on but for those of who is in it. By the event, not by the
            // world: a window that was not drawn hears of it late.
            Event::PartyJoined { members } => {
                self.joining.clear();
                self.waiting
                    .retain(|waiting| waiting.joining.is_none() && !members.contains(&waiting.who));
                return;
            }
            _ => return,
        };
        self.waiting.retain(|waiting| waiting.who != *answered);
    }
}

fn shown(entity: &Entity, world: &World) -> Option<Shown> {
    if !matches!(
        entity.kind,
        EntityKind::Player | EntityKind::TransformedPlayer
    ) {
        return None;
    }
    let info = entity.info.as_ref()?;
    let stands = world.duels.get(&entity.vid).map(|duel| duel.stage);
    if stands == Some(DuelStage::Fight) {
        return None;
    }
    let ours = world.party.as_ref();
    let fellow = ours.and_then(|party| party.member_of(entity.vid));
    let same_empire = world.me.as_ref().is_some_and(|me| me.empire == info.empire);
    let party = match (ours, fellow) {
        (Some(party), Some((member, _))) => party.leads().then_some(PartyButton::SendAway(member)),
        // Only a leader invites, and only who is in no party.
        (Some(party), None) => (party.leads() && !entity.in_party()).then_some(PartyButton::Invite),
        (None, _) if entity.in_party() => Some(PartyButton::AskToJoin),
        (None, _) => Some(PartyButton::Invite),
    };
    let may_invite = world
        .guild
        .as_ref()
        .is_some_and(|guild| guild.rights().invite);
    let duel = match stands {
        _ if fellow.is_some() => None,
        None => Some(DuelButton::Ask),
        Some(DuelStage::Asked) => Some(DuelButton::Waiting),
        Some(DuelStage::Asks) => Some(DuelButton::Agree),
        Some(DuelStage::Lost) => Some(DuelButton::Avenge),
        Some(DuelStage::Won | DuelStage::Fight) => None,
    };
    Some(Shown {
        vid: entity.vid,
        name: info.name.clone(),
        friend: world.friends.contains_key(&info.name.to_ascii_lowercase()),
        party: party.filter(|_| same_empire),
        guild: (may_invite && same_empire && info.guild == 0).then_some(GuildButton::Invite),
        trade: world.trade.is_none().then_some(TradeButton::Ask),
        duel,
    })
}

#[cfg(test)]
mod tests {
    use m2_core::{
        Empire, EntityInfo, Friend, Me, Millis, MoveKind, Party, PartyMember, PartyRole,
        PartyShare, Point, Track,
    };
    use m2_ui::{Fonts, Layout, Skins};

    use super::*;
    use crate::interface::{GAME, SKIN};

    const US: u32 = 1;
    const BOB: u32 = 2;

    fn ui() -> Ui {
        let mut ui = Ui::new(Skins::parse(SKIN).unwrap(), Fonts::empty());
        ui.add(&Layout::parse(GAME).unwrap()).unwrap();
        ui
    }

    fn player(vid: u32, name: &str, state: u8) -> Entity {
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
            state,
            affects: 0,
            parts: [0; 4],
            dead: false,
            health: None,
            info: Some(EntityInfo {
                name: name.to_owned(),
                empire: Empire::Shinsoo,
                level: 20,
                guild: 0,
            }),
            mount: 0,
            skills: Vec::new(),
            line: None,
            fall: None,
            attacked: None,
            emote: None,
            stall: None,
        }
    }

    /// We have chosen Bob, whose state is `state`.
    fn world(state: u8) -> World {
        let mut world = World {
            me: Some(Me {
                vid: US,
                name: "Ann".to_owned(),
                class: 0,
                empire: Empire::Shinsoo,
                position: (0, 0, 0),
            }),
            target: Some(BOB),
            ..World::default()
        };
        world.entities.insert(US, player(US, "Ann", 0));
        world.entities.insert(BOB, player(BOB, "Bob", state));
        world
    }

    /// A party we are in as `role`, with the player of `other` in it.
    fn party(role: PartyRole, other: u32) -> Party {
        let member = |name: &str, vid, role| PartyMember {
            name: name.to_owned(),
            vid: Some(vid),
            level: 20,
            health: 100,
            role,
            bonus: 0,
            experience: 0,
        };
        Party {
            you: 1,
            share: PartyShare::Level,
            members: [
                (1, member("Ann", US, role)),
                (2, member("Bob", other, PartyRole::None)),
            ]
            .into(),
            open_roles: Vec::new(),
        }
    }

    /// We are in a party with Bob now.
    fn joined() -> Event {
        Event::PartyJoined {
            members: ["Ann", "Bob"].map(ToOwned::to_owned).into(),
        }
    }

    fn command(buttons: &mut TargetButtons, id: &str) -> Option<Command> {
        match buttons.clicked(id).unwrap()? {
            FriendAction::Command(command) => Some(command),
            FriendAction::Whisper(_) => None,
        }
    }

    #[test]
    fn a_player_can_be_whispered_to_befriended_and_invited() {
        let (mut ui, mut buttons) = (ui(), TargetButtons::default());
        let all = [
            ids::TARGET_WHISPER,
            ids::TARGET_FRIEND,
            ids::TARGET_PARTY,
            ids::TARGET_TRADE,
        ];
        let shown = |ui: &Ui| all.map(|id| ui.is_visible(id));
        let mut world = world(0);
        ui.set_visible(ids::TARGET, true);
        buttons.update(&mut ui, &world);
        assert_eq!(shown(&ui), [true; 4]);
        assert_eq!(ui.text(ids::TARGET_PARTY), Some("Invite"));
        assert_eq!(
            buttons.clicked(ids::TARGET_WHISPER),
            Some(Some(FriendAction::Whisper("Bob".to_owned())))
        );
        let name = "Bob".to_owned();
        assert_eq!(
            command(&mut buttons, ids::TARGET_FRIEND),
            Some(Command::AskFriend { name })
        );
        assert_eq!(
            command(&mut buttons, ids::TARGET_PARTY),
            Some(Command::InviteToParty { vid: BOB })
        );
        assert_eq!(buttons.clicked(ids::RESTART), None);
        // A friend already, and of another empire.
        let friend = Friend {
            name: "Bob".to_owned(),
            online: true,
        };
        world.friends.insert("bob".to_owned(), friend);
        let bob = world.entities.get_mut(&BOB).unwrap();
        bob.info.as_mut().unwrap().empire = Empire::Jinno;
        buttons.update(&mut ui, &world);
        assert_eq!(shown(&ui), [true, false, false, true]);
        // Ourselves, a monster and nobody have none.
        world.target = Some(US);
        buttons.update(&mut ui, &world);
        assert_eq!(shown(&ui), [false; 4]);
        world.target = Some(BOB);
        world.entities.get_mut(&BOB).unwrap().kind = EntityKind::Monster;
        buttons.update(&mut ui, &world);
        assert_eq!(shown(&ui), [false; 4]);
        world.target = None;
        buttons.update(&mut ui, &world);
        assert_eq!(shown(&ui), [false; 4]);
        ui.layout(1280.0, 800.0);
        assert_eq!(ui.rect(ids::TARGET).unwrap().h, SIZE.1);
    }

    #[test]
    fn the_party_button_waits_for_the_answer() {
        let (mut ui, mut buttons) = (ui(), TargetButtons::default());
        let world = world(0);
        let notice = |name: &str, notice| Event::PartyNotice {
            name: name.to_owned(),
            notice,
        };
        let text = |buttons: &mut TargetButtons, ui: &mut Ui| {
            buttons.update(ui, &world);
            ui.text(ids::TARGET_PARTY).unwrap().to_owned()
        };
        assert_eq!(text(&mut buttons, &mut ui), "Invite");
        let invite = command(&mut buttons, ids::TARGET_PARTY);
        assert_eq!(invite, Some(Command::InviteToParty { vid: BOB }));
        // Too many of them: nothing waits.
        buttons.on_event(&notice("", PartyNotice::TooMany));
        assert_eq!(text(&mut buttons, &mut ui), "Invite");
        buttons.on_event(&notice("Bob", PartyNotice::Invited));
        assert_eq!(text(&mut buttons, &mut ui), "Waiting\u{2026}");
        assert_eq!(buttons.clicked(ids::TARGET_PARTY), Some(None));
        // Until he answers, or lets it pass.
        for answer in [PartyNotice::Declined, PartyNotice::Unanswered] {
            buttons.on_event(&notice("Cid", answer));
            assert_eq!(text(&mut buttons, &mut ui), "Waiting\u{2026}");
            buttons.on_event(&notice("Bob", answer));
            assert_eq!(text(&mut buttons, &mut ui), "Invite");
            command(&mut buttons, ids::TARGET_PARTY);
            buttons.on_event(&notice("Bob", PartyNotice::Invited));
        }
        buttons.on_event(&Event::PartyMember {
            name: "Bob".to_owned(),
            change: PartyChange::Joined,
        });
        assert_eq!(text(&mut buttons, &mut ui), "Invite");
        // To join his party it is its leader who is asked, by another name.
        let joining = self::world(4);
        buttons.update(&mut ui, &joining);
        let ask = command(&mut buttons, ids::TARGET_PARTY);
        assert_eq!(ask, Some(Command::AskToJoinParty { vid: BOB }));
        buttons.on_event(&notice("Dee", PartyNotice::AskedToJoin));
        buttons.update(&mut ui, &joining);
        assert_eq!(ui.text(ids::TARGET_PARTY), Some("Waiting\u{2026}"));
        buttons.on_event(&notice("Dee", PartyNotice::Declined));
        buttons.update(&mut ui, &joining);
        assert_eq!(ui.text(ids::TARGET_PARTY), Some("Ask to join"));
    }

    #[test]
    fn the_duel_button_asks_agrees_and_takes_revenge() {
        let (mut ui, mut buttons) = (ui(), TargetButtons::default());
        let mut world = world(0);
        ui.set_visible(ids::TARGET, true);
        let ask = Some(Command::AskToDuel { vid: BOB });
        let duel = |stage| m2_core::Duel {
            name: "Bob".to_owned(),
            stage,
        };
        for (stage, text, does) in [
            (None, "Duel", true),
            (Some(DuelStage::Asked), "Waiting\u{2026}", false),
            (Some(DuelStage::Asks), "Agree", true),
            (Some(DuelStage::Lost), "Revenge", true),
        ] {
            world.duels = stage.map(|stage| (BOB, duel(stage))).into_iter().collect();
            buttons.update(&mut ui, &world);
            assert!(ui.is_visible(ids::TARGET_DUEL), "{stage:?}");
            assert_eq!(ui.text(ids::TARGET_DUEL), Some(text));
            let sent = command(&mut buttons, ids::TARGET_DUEL);
            assert_eq!(sent, ask.clone().filter(|_| does), "{stage:?}");
        }
        // His revenge is his to take; the other buttons stay.
        world.duels = [(BOB, duel(DuelStage::Won))].into();
        buttons.update(&mut ui, &world);
        assert!(!ui.is_visible(ids::TARGET_DUEL) && ui.is_visible(ids::TARGET_TRADE));
        assert_eq!(command(&mut buttons, ids::TARGET_DUEL), None);
        // While we fight there are none.
        world.duels = [(BOB, duel(DuelStage::Fight))].into();
        buttons.update(&mut ui, &world);
        for id in [
            ids::TARGET_WHISPER,
            ids::TARGET_FRIEND,
            ids::TARGET_PARTY,
            ids::TARGET_TRADE,
            ids::TARGET_DUEL,
        ] {
            assert!(!ui.is_visible(id), "{id}");
        }
        // One of our party is no one to fight.
        world.duels.clear();
        world.party = Some(party(PartyRole::Leader, BOB));
        buttons.update(&mut ui, &world);
        assert!(!ui.is_visible(ids::TARGET_DUEL) && ui.is_visible(ids::TARGET_PARTY));
    }

    #[test]
    fn a_duel_button_held_while_it_changes_is_no_click() {
        let (mut ui, mut buttons) = (ui(), TargetButtons::default());
        let mut world = world(0);
        ui.set_visible(ids::TARGET, true);
        buttons.update(&mut ui, &world);
        ui.layout(1280.0, 800.0);
        let button = ui.rect(ids::TARGET_DUEL).unwrap();
        ui.pointer_moved(button.x + button.w / 2.0, button.y + button.h / 2.0);
        ui.press();
        assert!(ui.is_pressed(ids::TARGET_DUEL));
        // He asks us as we press: letting go doesn't agree.
        let asks = m2_core::Duel {
            name: "Bob".to_owned(),
            stage: DuelStage::Asks,
        };
        world.duels.insert(BOB, asks);
        buttons.update(&mut ui, &world);
        assert!(!ui.is_pressed(ids::TARGET_DUEL));
    }

    #[test]
    fn the_trade_button_asks_once_and_waits() {
        let (mut ui, mut buttons) = (ui(), TargetButtons::default());
        let mut world = world(0);
        ui.set_visible(ids::TARGET, true);
        buttons.update(&mut ui, &world);
        let ask = Some(Command::AskToTrade { vid: BOB });
        assert_eq!(command(&mut buttons, ids::TARGET_TRADE), ask);
        let notice = |notice| Event::TradeNotice {
            name: "Bob".to_owned(),
            notice,
        };
        buttons.on_event(&notice(TradeNotice::Sent));
        buttons.update(&mut ui, &world);
        assert_eq!(ui.text(ids::TARGET_TRADE), Some("Waiting\u{2026}"));
        assert_eq!(command(&mut buttons, ids::TARGET_TRADE), None);
        // Held on Waiting while he says no: he is not asked again.
        ui.layout(1280.0, 800.0);
        let button = ui.rect(ids::TARGET_TRADE).unwrap();
        ui.pointer_moved(button.x + button.w / 2.0, button.y + button.h / 2.0);
        ui.press();
        assert!(ui.is_pressed(ids::TARGET_TRADE));
        buttons.on_event(&notice(TradeNotice::Declined));
        buttons.update(&mut ui, &world);
        ui.release();
        assert_eq!(ui.take_events(), []);
        assert_eq!(ui.text(ids::TARGET_TRADE), Some("Trade"));
        assert_eq!(command(&mut buttons, ids::TARGET_TRADE), ask);
        // While we trade there is nobody to ask, and after it there is.
        buttons.on_event(&notice(TradeNotice::Sent));
        let name = "Bob".to_owned();
        buttons.on_event(&Event::TradeOpened { name });
        world.trade = Some(m2_core::Trade {
            vid: BOB,
            name: "Bob".to_owned(),
            turn: 1,
            ours: m2_core::TradeSide::default(),
            theirs: m2_core::TradeSide::default(),
        });
        buttons.update(&mut ui, &world);
        assert!(!ui.is_visible(ids::TARGET_TRADE));
        world.trade = None;
        buttons.update(&mut ui, &world);
        assert_eq!(ui.text(ids::TARGET_TRADE), Some("Trade"));
        // All four stand inside the window.
        ui.layout(1280.0, 800.0);
        let window = ui.rect(ids::TARGET).unwrap();
        for id in [ids::TARGET_WHISPER, ids::TARGET_TRADE] {
            let rect = ui.rect(id).unwrap();
            assert!(rect.x >= window.x && rect.x + rect.w <= window.x + window.w);
        }
    }

    #[test]
    fn the_guild_button_is_there_for_whom_we_may_invite() {
        use m2_core::{Guild, GuildMember, GuildRank, GuildRights};
        let (mut ui, mut buttons) = (ui(), TargetButtons::default());
        let mut world = world(0);
        ui.set_visible(ids::TARGET, true);
        buttons.update(&mut ui, &world);
        assert!(!ui.is_visible(ids::TARGET_GUILD), "we are in none");
        let rank = |invite| GuildRank {
            name: "Scouts".to_owned(),
            rights: GuildRights {
                invite,
                ..GuildRights::default()
            },
        };
        let member = GuildMember {
            name: "Ann".to_owned(),
            class: 0,
            level: 40,
            rank: 2,
            online: true,
        };
        let guild = |invite| Guild {
            id: 7,
            you: 1,
            most: 32,
            ranks: vec![rank(true), rank(invite)],
            members: [(1, member.clone())].into(),
            board: Vec::new(),
        };
        world.guild = Some(guild(false));
        buttons.update(&mut ui, &world);
        assert!(!ui.is_visible(ids::TARGET_GUILD), "our rank may not");
        world.guild = Some(guild(true));
        buttons.update(&mut ui, &world);
        assert_eq!(ui.text(ids::TARGET_GUILD), Some("To guild"));
        let invite = Some(Command::InviteToGuild { vid: BOB });
        assert_eq!(command(&mut buttons, ids::TARGET_GUILD), invite);
        // All six stand inside the window, apart.
        ui.layout(1280.0, 800.0);
        let window = ui.rect(ids::TARGET).unwrap();
        let mut left = window.x;
        for id in [
            ids::TARGET_WHISPER,
            ids::TARGET_FRIEND,
            ids::TARGET_PARTY,
            ids::TARGET_GUILD,
            ids::TARGET_TRADE,
            ids::TARGET_DUEL,
        ] {
            let rect = ui.rect(id).unwrap();
            assert!(ui.is_visible(id) && rect.x >= left, "{id}");
            left = rect.x + rect.w;
        }
        assert!(left <= window.x + window.w);
        // It waits for the answer, whatever that is.
        let notice = |notice| Event::GuildNotice {
            name: "Bob".to_owned(),
            notice,
        };
        for answer in [GuildNotice::Declined, GuildNotice::Unanswered] {
            buttons.on_event(&notice(GuildNotice::Invited));
            buttons.update(&mut ui, &world);
            assert_eq!(ui.text(ids::TARGET_GUILD), Some("Waiting\u{2026}"));
            assert_eq!(command(&mut buttons, ids::TARGET_GUILD), None);
            buttons.on_event(&notice(answer));
            buttons.update(&mut ui, &world);
            assert_eq!(command(&mut buttons, ids::TARGET_GUILD), invite);
        }
        // In a guild by now, or of another empire.
        let info = |world: &mut World, guild, empire| {
            let bob = world.entities.get_mut(&BOB).unwrap();
            let info = bob.info.as_mut().unwrap();
            (info.guild, info.empire) = (guild, empire);
        };
        for (guild, empire) in [(8, Empire::Shinsoo), (0, Empire::Jinno)] {
            info(&mut world, guild, empire);
            buttons.update(&mut ui, &world);
            assert!(!ui.is_visible(ids::TARGET_GUILD));
        }
    }

    #[test]
    fn two_players_asked_at_once_are_waited_for_apart() {
        const CID: u32 = 3;
        let (mut ui, mut buttons) = (ui(), TargetButtons::default());
        let notice = |name: &str, notice| Event::PartyNotice {
            name: name.to_owned(),
            notice,
        };
        for state in [0, 4] {
            let mut world = world(state);
            world.entities.insert(CID, player(CID, "Cid", state));
            let mut at = |buttons: &mut TargetButtons, vid| {
                world.target = Some(vid);
                buttons.update(&mut ui, &world);
                ui.text(ids::TARGET_PARTY).unwrap().to_owned()
            };
            // Both asked before the server says anything of either.
            for vid in [BOB, CID] {
                at(&mut buttons, vid);
                assert!(command(&mut buttons, ids::TARGET_PARTY).is_some());
            }
            if state == 0 {
                for name in ["Bob", "Cid"] {
                    buttons.on_event(&notice(name, PartyNotice::Invited));
                }
                assert_eq!(at(&mut buttons, BOB), "Waiting\u{2026}");
                buttons.on_event(&notice("Bob", PartyNotice::Declined));
                assert_eq!(at(&mut buttons, BOB), "Invite");
                assert_eq!(at(&mut buttons, CID), "Waiting\u{2026}");
                buttons.reset();
            } else {
                // Their leaders' names don't say whose party is whose.
                for name in ["Dee", "Eve"] {
                    buttons.on_event(&notice(name, PartyNotice::AskedToJoin));
                }
                assert_eq!(at(&mut buttons, BOB), "Ask to join");
                assert_eq!(at(&mut buttons, CID), "Ask to join");
            }
        }
    }

    #[test]
    fn who_is_still_asked_is_waited_for_once_another_joined() {
        const CID: u32 = 3;
        let (mut ui, mut buttons) = (ui(), TargetButtons::default());
        let mut world = world(0);
        world.entities.insert(CID, player(CID, "Cid", 0));
        for name in ["Bob", "Cid"] {
            buttons.on_event(&Event::PartyNotice {
                name: name.to_owned(),
                notice: PartyNotice::Invited,
            });
        }
        // Bob accepts, which makes our party; Cid has not answered yet.
        world.party = Some(party(PartyRole::Leader, BOB));
        buttons.on_event(&joined());
        let mut at = |buttons: &mut TargetButtons, world: &mut World, vid| {
            world.target = Some(vid);
            buttons.update(&mut ui, world);
            ui.text(ids::TARGET_PARTY).unwrap().to_owned()
        };
        assert_eq!(at(&mut buttons, &mut world, CID), "Waiting\u{2026}");
        assert_eq!(at(&mut buttons, &mut world, BOB), "Send away");
        // A window not drawn meanwhile hears that he joined and left at
        // once, in no party any more: he can be asked again.
        let mut buttons = TargetButtons::default();
        for name in ["Bob", "Cid"] {
            buttons.on_event(&Event::PartyNotice {
                name: name.to_owned(),
                notice: PartyNotice::Invited,
            });
        }
        world.party = None;
        buttons.on_event(&joined());
        buttons.on_event(&Event::PartyEnded(m2_core::PartyEnd::Ended));
        assert_eq!(at(&mut buttons, &mut world, BOB), "Invite");
        assert_eq!(at(&mut buttons, &mut world, CID), "Waiting\u{2026}");
    }

    #[test]
    fn a_button_held_while_it_changes_is_no_click() {
        let (mut ui, mut buttons) = (ui(), TargetButtons::default());
        let mut world = world(0);
        ui.set_visible(ids::TARGET, true);
        buttons.update(&mut ui, &world);
        command(&mut buttons, ids::TARGET_PARTY);
        buttons.on_event(&Event::PartyNotice {
            name: "Bob".to_owned(),
            notice: PartyNotice::Invited,
        });
        buttons.update(&mut ui, &world);
        // Held on Waiting while he accepts: he is not sent away.
        ui.layout(1280.0, 800.0);
        let at = ui.rect(ids::TARGET_PARTY).unwrap();
        ui.pointer_moved(at.x + 5.0, at.y + 5.0);
        ui.press();
        buttons.update(&mut ui, &world);
        assert!(ui.is_pressed(ids::TARGET_PARTY), "nothing changed yet");
        world.party = Some(party(PartyRole::Leader, BOB));
        buttons.on_event(&joined());
        buttons.update(&mut ui, &world);
        assert_eq!(ui.text(ids::TARGET_PARTY), Some("Send away"));
        ui.release();
        assert_eq!(ui.take_events(), []);
    }

    #[test]
    fn the_party_button_does_what_there_is_to_do() {
        let (mut ui, mut buttons) = (ui(), TargetButtons::default());
        let mut asks = |world: &World| {
            buttons.update(&mut ui, world);
            command(&mut buttons, ids::TARGET_PARTY)
        };
        const IN_PARTY: u8 = 4;
        // He is in one, and we in none.
        let mut world = world(IN_PARTY);
        assert_eq!(asks(&world), Some(Command::AskToJoinParty { vid: BOB }));
        // Each in another's.
        world.party = Some(party(PartyRole::Leader, 9));
        assert_eq!(asks(&world), None);
        // We lead his; then only follow in it.
        world.party = Some(party(PartyRole::Leader, BOB));
        assert_eq!(asks(&world), Some(Command::RemoveFromParty { member: 2 }));
        world.party = Some(party(PartyRole::Attacker, BOB));
        assert_eq!(asks(&world), None);
        // He is in none: only our leader invites him.
        world.entities.get_mut(&BOB).unwrap().state = 0;
        world.party = Some(party(PartyRole::Leader, 9));
        assert_eq!(asks(&world), Some(Command::InviteToParty { vid: BOB }));
        world.party = Some(party(PartyRole::None, 9));
        assert_eq!(asks(&world), None);
    }
}
