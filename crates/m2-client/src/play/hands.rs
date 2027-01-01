//! The player's hands: the pointer, its buttons and the keys, and what the
//! game does with them. The window passes on what winit tells it
//! (`play.rs`), and an agent that plays (`play/agent.rs`) what it does
//! itself, so both go the same way: first the interface, then the world
//! under the pointer (`docs/specs/ui.md`, "Input"; `docs/specs/render.md`,
//! "Playing").

use m2_core::{Command, EntityKind};
use web_time::Instant;
use winit::dpi::PhysicalPosition;
use winit::event::{ElementState, MouseButton};
use winit::keyboard::{Key, KeyCode, ModifiersState, NamedKey, PhysicalKey};

use super::{CLICK_SLOP, Client, OUR_SHOP, Picked, REEL_GAP, TURN};
use crate::fight::can_fight;
use crate::screens::Screen;
use crate::steer::Way;
use crate::walls;

/// What the player holds: the pointer's place, its buttons, the modifier
/// keys.
#[derive(Debug, Default)]
pub(super) struct Hands {
    cursor: Option<PhysicalPosition<f64>>,
    /// Where the left button went down on the ground, for telling a click
    /// from a drag.
    pressed_at: Option<PhysicalPosition<f64>>,
    /// True while the right button turns the camera.
    turning: bool,
    /// The modifier keys held: with Shift, digits 1 to 4 choose the
    /// quickslot bar's page; with Ctrl, fields paste and copy.
    pub(super) held: ModifiersState,
}

/// The digit of a digit key of the main rows, 1 to 9, by its place on the
/// keyboard.
fn digit_of(key: PhysicalKey) -> Option<u8> {
    let PhysicalKey::Code(code) = key else {
        return None;
    };
    let digit = match code {
        KeyCode::Digit1 => 1,
        KeyCode::Digit2 => 2,
        KeyCode::Digit3 => 3,
        KeyCode::Digit4 => 4,
        KeyCode::Digit5 => 5,
        KeyCode::Digit6 => 6,
        KeyCode::Digit7 => 7,
        KeyCode::Digit8 => 8,
        KeyCode::Digit9 => 9,
        _ => return None,
    };
    Some(digit)
}

impl Client<'_> {
    /// A mouse button went down or up.
    pub(super) fn mouse_input(&mut self, button: MouseButton, state: ElementState) {
        if state == ElementState::Pressed {
            self.interface.hurry();
        }
        match (button, state) {
            (MouseButton::Left, ElementState::Pressed) => {
                // A click on the interface is not a walk, nor one that
                // puts back what the pointer carries, nor one on an
                // entity.
                let taken = self.interface.ui.press();
                // An item of the bag let go over an NPC asks it about
                // upgrading the item.
                let on_npc = !taken && self.in_game() && self.drop_on_npc();
                let put_back = !taken && !on_npc && self.in_game() && self.interface.world_press();
                // Build mode placing or moving something: the click is
                // its.
                let built = !taken && !on_npc && !put_back && self.in_game() && self.build_press();
                let mut on_entity = false;
                if !taken
                    && !on_npc
                    && !put_back
                    && !built
                    && self.in_game()
                    && let Some(at) = self.hands.cursor
                {
                    on_entity = self.press_world(at);
                }
                self.hands.pressed_at =
                    if taken || on_npc || put_back || built || on_entity || !self.in_game() {
                        None
                    } else {
                        self.hands.cursor
                    };
            }
            (MouseButton::Left, ElementState::Released) => {
                // An item dragged from the bag and let go off the
                // windows, over an NPC, asks it about upgrading it; over
                // anything else it stays on the pointer, for a click.
                let off_windows = self
                    .hands
                    .cursor
                    .is_some_and(|at| !self.interface.ui.is_over(at.x as f32, at.y as f32));
                self.interface.ui.release();
                if off_windows && self.in_game() && self.drop_on_npc() {
                    self.hands.pressed_at = None;
                }
                self.game.fighter.button_up();
                if let (Some(down), Some(up)) = (self.hands.pressed_at.take(), self.hands.cursor)
                    && (down.x - up.x).hypot(down.y - up.y) <= CLICK_SLOP
                {
                    self.click(up);
                }
            }
            (MouseButton::Right, ElementState::Pressed) => {
                // A right click on the interface uses an item; elsewhere
                // dragging turns the camera.
                let taken = self.interface.ui.press_secondary();
                // Build mode placing or moving something stops.
                let stopped = !taken && self.in_game() && self.interface.build_secondary();
                self.hands.turning = !taken && !stopped && self.in_game();
            }
            (MouseButton::Right, ElementState::Released) => self.hands.turning = false,
            _ => {}
        }
    }

    pub(super) fn in_game(&self) -> bool {
        self.interface.screen() == Screen::Game
    }

    /// A spot of the view for a pointer position: `x`, `y` from −1 to 1,
    /// y up, and the view's aspect.
    fn spot(&self, at: PhysicalPosition<f64>) -> Option<(f32, f32, f32)> {
        let (width, height) = self.view;
        if width == 0 || height == 0 {
            return None;
        }
        let x = (at.x / f64::from(width)) as f32 * 2.0 - 1.0;
        let y = 1.0 - (at.y / f64::from(height)) as f32 * 2.0;
        Some((x, y, width as f32 / height as f32))
    }

    /// A click on the ground: walk there around the walls, leaving any
    /// fight.
    fn click(&mut self, at: PhysicalPosition<f64>) {
        if self.reel_in_instead() {
            return;
        }
        let Some((x, y, aspect)) = self.spot(at) else {
            return;
        };
        let Some(to) = self.game.ground_at(aspect, x, y) else {
            return;
        };
        let Some((world, now)) = self.world_now() else {
            return;
        };
        let Some(me) = world.my_entity() else {
            return;
        };
        if me.stall.is_some() {
            self.interface.notice(OUR_SHOP);
            return;
        }
        let game = &mut self.game;
        game.fighter.stop();
        game.gatherer.stop();
        game.talker.stop();
        game.charging = None;
        let path = walls::path(game.walls(), me.track.point(now), to);
        if let Some(connection) = &self.connection
            && !path.is_empty()
        {
            connection.remote.send(Command::MoveTo { path });
        }
    }

    /// The main button went down on the world while Build mode places,
    /// moves or lays something: there, on the ground under the pointer. True if
    /// Build mode took the click, on the ground or not.
    fn build_press(&mut self) -> bool {
        if self.interface.build_aim().is_none() {
            return false;
        }
        let Some((x, y, aspect)) = self.hands.cursor.and_then(|at| self.spot(at)) else {
            return true;
        };
        let Some(point) = self.game.ground_at(aspect, x, y) else {
            return true;
        };
        if let Some(command) = self.interface.build_clicked_ground(point)
            && let Some(connection) = &self.connection
        {
            connection.remote.send(command);
        }
        true
    }

    /// The main button went down on the world: on a monster, go for it
    /// (`fight.rs`); on an item on the ground, go and pick it up
    /// (`ground.rs`); on an NPC, or a player's shop or its sign, go and talk
    /// to it (`shop.rs`); on anyone else, choose them. With our own shop
    /// open, only on that. True if it was on an entity or an item.
    fn press_world(&mut self, at: PhysicalPosition<f64>) -> bool {
        let Some((x, y, aspect)) = self.spot(at) else {
            return false;
        };
        let Some((world, now)) = self.world_now() else {
            return false;
        };
        let Some(me) = world.me.as_ref().map(|me| me.vid) else {
            return false;
        };
        let named = self
            .interface
            .ui
            .label_at(at.x as f32, at.y as f32)
            .and_then(|label| self.game.named.at(label));
        // Our own shop, standing in our place, is one to click.
        let ours = world.keeps_stall();
        let besides = if ours { 0 } else { me };
        let game = &mut self.game;
        let Some(picked) = game.picked_at(besides, aspect, (x, y), named) else {
            return false;
        };
        if ours && picked != Picked::Entity(me) {
            self.interface.notice(OUR_SHOP);
            return true;
        }
        game.charging = None;
        match picked {
            Picked::Item(vid) if world.ground.contains_key(&vid) => {
                game.fighter.stop();
                game.talker.stop();
                game.gatherer.go_for(vid);
            }
            Picked::Entity(vid) => match world.entities.get(&vid) {
                Some(entity) if can_fight(entity) => {
                    game.gatherer.stop();
                    game.talker.stop();
                    game.fighter.press_on(vid);
                }
                Some(entity)
                    if (entity.kind == EntityKind::Npc || entity.stall.is_some())
                        && !entity.dead =>
                {
                    game.fighter.stop();
                    game.gatherer.stop();
                    game.talker.go_to(vid);
                }
                Some(_) => {
                    game.gatherer.stop();
                    game.talker.stop();
                    game.fighter.chose_target(now);
                    if let Some(connection) = &self.connection {
                        connection.remote.send(Command::Target { vid });
                    }
                }
                None => return false,
            },
            Picked::Item(_) => return false,
        }
        true
    }

    /// The main button went down on the world, or a drag from the bag ended
    /// there, while the pointer carries an item of the bag: over another
    /// player, or with gold on the pointer, it is asked to trade
    /// (`trading.rs`); over a living NPC, the item goes back to its place and our character walks up to
    /// the NPC to ask it about upgrading the item (`upgrade.rs`). True if it
    /// did.
    fn drop_on_npc(&mut self) -> bool {
        let Some(at) = self.hands.cursor else {
            return false;
        };
        if let Some(vid) = self.player_at(at) {
            let Some((world, _)) = self.world_now() else {
                return false;
            };
            return self.interface.drop_on_player(&world, vid);
        }
        let Some(vid) = self.npc_at(at) else {
            return false;
        };
        let Some(slot) = self.interface.drop_on_npc() else {
            return false;
        };
        let game = &mut self.game;
        game.charging = None;
        game.fighter.stop();
        game.gatherer.stop();
        game.talker.go_to_upgrade(vid, slot);
        true
    }

    /// Where the pointer is over the world, in the game and off the
    /// windows, as a spot of the view (what is under it shows its ring).
    pub(super) fn pointer(&self) -> Option<(f32, f32, f32)> {
        if !self.in_game() {
            return None;
        }
        let at = self.hands.cursor?;
        if self.interface.ui.is_over(at.x as f32, at.y as f32) {
            return None;
        }
        self.spot(at)
    }

    /// The living NPC under the pointer at `at`, if there is one.
    fn npc_at(&mut self, at: PhysicalPosition<f64>) -> Option<u32> {
        self.living_at(at, |kind| kind == EntityKind::Npc)
    }

    /// The living player under the pointer at `at`, another than us, if
    /// there is one.
    fn player_at(&mut self, at: PhysicalPosition<f64>) -> Option<u32> {
        let player = |kind| matches!(kind, EntityKind::Player | EntityKind::TransformedPlayer);
        self.living_at(at, player)
    }

    /// The living one of a kind `of` picks under the pointer at `at`, if
    /// there is one.
    fn living_at(
        &mut self,
        at: PhysicalPosition<f64>,
        of: impl Fn(EntityKind) -> bool,
    ) -> Option<u32> {
        let (x, y, aspect) = self.spot(at)?;
        let (world, _) = self.world_now()?;
        let me = world.me.as_ref()?.vid;
        let vid = self.game.entity_at(me, aspect, x, y)?;
        world
            .entities
            .get(&vid)
            .filter(|entity| vid != me && of(entity.kind) && !entity.dead)
            .map(|_| vid)
    }

    /// Space with a fishing pole in hand, on foot: reels the
    /// line in if it is out, else casts toward the water 6 m out, from
    /// where we face then 10° to either side in turn up to 180°; with none
    /// a notice says so. Returns whether Space was fishing's.
    fn fishing_key(&mut self) -> bool {
        let Some((world, now)) = self.world_now() else {
            return false;
        };
        let game = &mut self.game;
        if world.riding() || !game.holds_pole(&world) {
            return false;
        }
        let Some(me) = world.my_entity().filter(|me| !me.dead) else {
            return true;
        };
        game.fighter.stop();
        game.gatherer.stop();
        game.talker.stop();
        game.charging = None;
        let command = if me.line.is_some() {
            Some(Command::ReelIn)
        } else {
            game.cast_angle(me.track.point(now), me.angle)
                .map(|angle| Command::Cast { angle })
        };
        match (command, &self.connection) {
            (Some(command), Some(connection)) => {
                connection.remote.send(command);
            }
            (None, _) => self
                .interface
                .notice("There is no water close enough to fish."),
            _ => {}
        }
        true
    }

    /// A move key or a click on the ground while our line is out reels it
    /// in instead of walking, at most every [`REEL_GAP`].
    /// Returns whether it did.
    fn reel_in_instead(&mut self) -> bool {
        let Some((world, _)) = self.world_now() else {
            return false;
        };
        if world.my_entity().is_none_or(|me| me.line.is_none()) {
            return false;
        }
        let game = &mut self.game;
        if game.reeled_at.is_some_and(|at| at.elapsed() < REEL_GAP) {
            return true;
        }
        game.reeled_at = Some(Instant::now());
        if let Some(connection) = &self.connection {
            connection.remote.send(Command::ReelIn);
        }
        true
    }

    /// Space went down: attack the foe, else the target if it can be
    /// fought, else where we face; with a fishing pole, fishing.
    fn attack_key(&mut self) {
        if self.fishing_key() {
            return;
        }
        let target = self.world_now().and_then(|(world, _)| {
            world
                .target
                .filter(|vid| world.entities.get(vid).is_some_and(can_fight))
        });
        self.game.gatherer.stop();
        self.game.talker.stop();
        self.game.fighter.key_down(target);
    }

    /// A movement key went down: the keys lead our character, leaving any
    /// fight, pick-up or talk (`steer.rs`).
    fn move_key(&mut self, way: Way) {
        if self.reel_in_instead() {
            return;
        }
        let game = &mut self.game;
        if game.steering.press(way) {
            game.fighter.stop();
            game.gatherer.stop();
            game.talker.stop();
            game.charging = None;
        }
    }

    /// The pointer moved to `at`, in the view's pixels; while the right
    /// button is held on the world, the camera turns with it.
    pub(super) fn pointer_moved(&mut self, at: PhysicalPosition<f64>) {
        if self.hands.turning
            && let Some(last) = self.hands.cursor
        {
            let camera = &mut self.game.camera;
            camera.yaw -= (at.x - last.x) as f32 * TURN;
            camera.pitch = (camera.pitch + (at.y - last.y) as f32 * TURN).clamp(0.05, 1.5);
        }
        self.hands.cursor = Some(at);
        self.interface.ui.pointer_moved(at.x as f32, at.y as f32);
    }

    /// The wheel turned `lines` (positive away from the player): the log
    /// under the pointer scrolls, else the camera zooms.
    pub(super) fn wheel(&mut self, lines: f32) {
        if !self.interface.wheel(lines) {
            self.zoom(lines);
        }
    }

    /// The camera goes nearer our character by `lines` of the wheel, or
    /// farther.
    pub(super) fn zoom(&mut self, lines: f32) {
        if self.in_game() {
            let camera = &mut self.game.camera;
            camera.distance = (camera.distance * 0.9f32.powf(lines)).clamp(300.0, 10_000.0);
        }
    }

    /// A key went down: `logical` what it means, `physical` its place on
    /// the keyboard, `text` what it types. True if it closes the game
    /// (Escape in the game, where the interface has nothing to do with it).
    pub(super) fn key_down(
        &mut self,
        logical: &Key,
        physical: PhysicalKey,
        text: Option<&str>,
    ) -> bool {
        // Shift and a digit: the key's place, as Shift changes what it
        // types.
        if self.hands.held.shift_key()
            && let Some(digit) = digit_of(physical)
            && self.interface.page_key(digit)
        {
            return false;
        }
        if self.interface.key(logical, text) || !self.in_game() {
            return false;
        }
        match logical {
            Key::Named(NamedKey::Escape) => return true,
            Key::Named(NamedKey::Space) => self.attack_key(),
            Key::Character(c) if c.eq_ignore_ascii_case("f") => {
                self.game.fog = !self.game.fog;
            }
            key => {
                if let Some(way) = Way::of(key) {
                    self.move_key(way);
                }
            }
        }
        false
    }

    /// A key came up.
    pub(super) fn key_up(&mut self, logical: &Key) {
        if *logical == Key::Named(NamedKey::Space) {
            self.game.fighter.key_up();
        } else if let Some(way) = Way::of(logical) {
            self.game.steering.release(way);
        }
    }

    /// The modifier keys held changed.
    pub(super) fn modifiers(&mut self, held: ModifiersState) {
        self.hands.held = held;
        self.interface
            .set_modifiers(held.alt_key(), held.shift_key());
    }

    /// Every key and button is let go of: they come up elsewhere.
    pub(super) fn let_go(&mut self) {
        self.modifiers(ModifiersState::empty());
        self.interface.ui.let_go();
        self.hands.pressed_at = None;
        self.hands.turning = false;
        self.game.fighter.key_up();
        self.game.fighter.button_up();
        self.game.steering.release_all();
    }
}
