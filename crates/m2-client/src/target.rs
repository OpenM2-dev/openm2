//! The buttons under a player's name in the target window of `openm2 play`
//! (`docs/specs/ui.md`, "The target window"): whisper to it, ask it to be
//! our friend, and what there is to do about a party with it.

use m2_core::{Command, Entity, EntityKind, Event, PartyChange, PartyNotice, World};
use m2_ui::{Length, Ui};

use crate::interface::ids;
use crate::messenger::FriendAction;

/// The window's size without buttons, and what a row of them adds.
const SIZE: (f32, f32) = (240.0, 46.0);
const BUTTONS: f32 = 28.0;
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

/// The player the buttons are about.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Shown {
    vid: u32,
    name: String,
    friend: bool,
    party: Option<PartyButton>,
}

/// The target window's buttons between frames.
#[derive(Default)]
pub(crate) struct TargetButtons {
    shown: Option<Shown>,
    /// The player we last asked about a party.
    asked: Option<u32>,
    /// Those whose answer about a party we wait for: who was asked, by
    /// name, and the player we asked it of (another of the party than its
    /// leader, maybe).
    waiting: Vec<(String, u32)>,
}

impl TargetButtons {
    /// Shows the buttons for our target, if it is another player.
    pub fn update(&mut self, ui: &mut Ui, world: &World) {
        let me = world.me.as_ref().map(|me| me.vid);
        self.shown = world
            .target
            .filter(|vid| Some(*vid) != me)
            .and_then(|vid| world.entities.get(&vid))
            .and_then(|entity| shown(entity, world));
        if let Some(shown) = &mut self.shown
            && let Some(PartyButton::Invite | PartyButton::AskToJoin) = shown.party
            && self.waiting.iter().any(|(_, vid)| *vid == shown.vid)
        {
            shown.party = Some(PartyButton::Waiting);
        }
        let shown = self.shown.as_ref();
        let party = shown.and_then(|shown| shown.party);
        let buttons = [
            (ids::TARGET_WHISPER, shown.is_some()),
            (ids::TARGET_FRIEND, shown.is_some_and(|shown| !shown.friend)),
            (ids::TARGET_PARTY, party.is_some()),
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
        let height = SIZE.1 + if count > 0 { BUTTONS } else { 0.0 };
        ui.set_size(ids::TARGET, (Length::Px(SIZE.0), Length::Px(height)));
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
                self.asked = Some(shown.vid);
                Some(match shown.party? {
                    PartyButton::Waiting => return None,
                    PartyButton::Invite => Command::InviteToParty { vid: shown.vid },
                    PartyButton::AskToJoin => Command::AskToJoinParty { vid: shown.vid },
                    PartyButton::SendAway(member) => Command::RemoveFromParty { member },
                })
            }),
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
            Event::PartyNotice { name, notice } => {
                if let PartyNotice::Invited | PartyNotice::AskedToJoin = notice {
                    if let Some(vid) = self.asked
                        && !self.waiting.iter().any(|(who, _)| who == name)
                    {
                        self.waiting.push((name.clone(), vid));
                    }
                    return;
                }
                name
            }
            Event::PartyMember {
                name,
                change: PartyChange::Joined,
            } => name,
            Event::PartyJoined => {
                self.waiting.clear();
                return;
            }
            _ => return,
        };
        self.waiting.retain(|(who, _)| who != answered);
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
    Some(Shown {
        vid: entity.vid,
        name: info.name.clone(),
        friend: world.friends.contains_key(&info.name.to_ascii_lowercase()),
        party: party.filter(|_| same_empire),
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

    fn command(buttons: &mut TargetButtons, id: &str) -> Option<Command> {
        match buttons.clicked(id).unwrap()? {
            FriendAction::Command(command) => Some(command),
            FriendAction::Whisper(_) => None,
        }
    }

    #[test]
    fn a_player_can_be_whispered_to_befriended_and_invited() {
        let (mut ui, mut buttons) = (ui(), TargetButtons::default());
        let all = [ids::TARGET_WHISPER, ids::TARGET_FRIEND, ids::TARGET_PARTY];
        let shown = |ui: &Ui| all.map(|id| ui.is_visible(id));
        let mut world = world(0);
        ui.set_visible(ids::TARGET, true);
        buttons.update(&mut ui, &world);
        assert_eq!(shown(&ui), [true; 3]);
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
        assert_eq!(shown(&ui), [true, false, false]);
        // Ourselves, a monster and nobody have none.
        world.target = Some(US);
        buttons.update(&mut ui, &world);
        assert_eq!(shown(&ui), [false; 3]);
        world.target = Some(BOB);
        world.entities.get_mut(&BOB).unwrap().kind = EntityKind::Monster;
        buttons.update(&mut ui, &world);
        assert_eq!(shown(&ui), [false; 3]);
        world.target = None;
        buttons.update(&mut ui, &world);
        assert_eq!(shown(&ui), [false; 3]);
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
        command(&mut buttons, ids::TARGET_PARTY);
        buttons.on_event(&notice("Dee", PartyNotice::AskedToJoin));
        assert_eq!(text(&mut buttons, &mut ui), "Waiting\u{2026}");
        buttons.on_event(&Event::PartyJoined);
        assert_eq!(text(&mut buttons, &mut ui), "Invite");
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
