//! The game played by an agent (`crate::agent`, `docs/specs/agent.md`): its
//! steps carried out with the player's own hands (`play/hands.rs`), so a
//! button under another window can't be clicked and a wall is walked
//! around, and what whoever watches sees of it: its pointer, a mark on what
//! it clicks, and a strip with the step under way.
//!
//! The player may take the game over at any time, by a click or a key in
//! its window, and give it back with the strip's button. Who holds the
//! hands is the runner's to say ([`Runner::is_taken`]).

use std::time::Duration;

use m2_core::{Command, Event, Millis, Point, World};
use m2_formats::RgbaImage;
use m2_render::{Gpu, Offscreen, Renderer};
use m2_ui::{Place, Shown, Ui};
use web_time::Instant;
use winit::dpi::PhysicalPosition;
use winit::event::{ElementState, MouseButton};
use winit::keyboard::{Key, KeyCode, ModifiersState, NamedKey, NativeKeyCode, PhysicalKey};

use super::Client;
use crate::agent::report::Names;
use crate::agent::run::{Errand, Missed, NO_FIELD, Player, Runner, Turn};
use crate::agent::steps::{Press, Target};
use crate::agent::{Reply, Requests};
use crate::interface::ids;
use crate::screens::Screen;
use crate::walls;

/// How long the agent's pointer takes to where it clicks, when someone may
/// be watching.
const GLIDE: Duration = Duration::from_millis(180);
/// How long the mark stays on what it clicked.
const MARKED: Duration = Duration::from_millis(600);
/// The widest view an agent is shown, in pixels: a larger one is shrunk to
/// it, since an agent pays by the pixel and reads no more from a larger
/// one.
const WIDEST: u32 = 1280;
/// Half the pointer's size, in layout pixels (`agent.ron`).
const POINTER_HALF: f32 = 8.5;

/// An agent at the game.
pub(super) struct Seat {
    runner: Runner,
    show: Show,
}

/// What shows of the agent.
struct Show {
    /// Someone may watch: the game is in a window. Its pointer glides
    /// instead of jumping.
    watched: bool,
    /// Where its pointer is, once it moved.
    pointer: Option<(f32, f32)>,
    /// Where the pointer goes.
    glide: Option<Glide>,
    /// What it clicked last: the box, and when.
    mark: Option<(m2_ui::Rect, Instant)>,
    /// The box of what the pointer goes to.
    aimed: Option<m2_ui::Rect>,
    /// The button it holds down.
    down: Option<MouseButton>,
}

/// The pointer on its way, in the view's pixels.
#[derive(Debug, Clone, Copy)]
struct Glide {
    from: (f32, f32),
    to: (f32, f32),
    since: Instant,
}

impl Seat {
    pub(super) fn new(requests: Requests, watched: bool) -> Self {
        Self {
            runner: Runner::new(requests),
            show: Show {
                watched,
                pointer: None,
                glide: None,
                mark: None,
                aimed: None,
                down: None,
            },
        }
    }
}

impl Client<'_> {
    /// How many of the view's pixels one of the agent's stands for, each
    /// way: 1, or more for a view wider than [`WIDEST`].
    fn agent_scale(&self) -> u32 {
        self.view.0.div_ceil(WIDEST).max(1)
    }

    /// Whether an agent plays and has the game: the player's pointer is not
    /// the game's.
    pub(super) fn agent_plays(&self) -> bool {
        self.agent
            .as_ref()
            .is_some_and(|seat| !seat.runner.is_taken())
    }

    /// The agent's frame, before the game's own. True if it ends the game.
    pub(super) fn agent_turn(&mut self) -> bool {
        self.with_agent(|seat, client| {
            let mut acting = Acting {
                client,
                show: &mut seat.show,
            };
            acting.glide();
            seat.runner.turn(&mut acting) == Turn::Stop
        })
        .unwrap_or(false)
    }

    /// The player clicked or typed while the agent had the game: it is
    /// theirs, from the next click or key on.
    pub(super) fn agent_taken(&mut self) {
        self.with_agent(|seat, client| {
            seat.runner.take(&mut Acting {
                client,
                show: &mut seat.show,
            });
        });
    }

    /// The player gives the game back.
    pub(super) fn agent_given(&mut self) {
        self.with_agent(|seat, client| {
            seat.runner.give_back(&mut Acting {
                client,
                show: &mut seat.show,
            });
        });
    }

    /// The game ended, for `why`: the agent hears it.
    pub(super) fn agent_ended(&mut self, why: &str) {
        if let Some(seat) = &mut self.agent {
            seat.runner.ended(why);
        }
    }

    fn with_agent<T>(&mut self, act: impl FnOnce(&mut Seat, &mut Self) -> T) -> Option<T> {
        let mut seat = self.agent.take()?;
        let result = act(&mut seat, self);
        self.agent = Some(seat);
        Some(result)
    }

    /// Puts what shows of the agent over every window, or hides it all
    /// (`shown` false, for a picture the agent asked for).
    pub(super) fn show_agent(&mut self, shown: bool) {
        let Some(seat) = &self.agent else {
            return;
        };
        let ui = &mut self.interface.ui;
        let scale = ui.scale();
        let taken = seat.runner.is_taken();
        let text = if taken {
            "You have the game: the agent waits".to_owned()
        } else {
            match seat.runner.step() {
                Some(step) => format!("Agent: {step}"),
                None => "The agent plays. Click or type to take over".to_owned(),
            }
        };
        // One line of the strip.
        let text: String = if text.chars().count() > 64 {
            text.chars().take(63).chain(['…']).collect()
        } else {
            text
        };
        ui.set_text(ids::AGENT_TEXT, &crate::interface::printable(&text));
        ui.set_visible(ids::AGENT_GIVE, taken);
        ui.set_visible(ids::AGENT_STRIP, shown);

        let mark = seat
            .show
            .mark
            .filter(|(_, since)| since.elapsed() < MARKED && !taken);
        if let Some((rect, _)) = mark {
            ui.set_pos(ids::AGENT_MARK, (rect.x / scale, rect.y / scale));
            let side = |pixels: f32| m2_ui::Length::Px(pixels / scale);
            ui.set_size(ids::AGENT_MARK, (side(rect.w), side(rect.h)));
        }
        ui.set_visible(ids::AGENT_MARK, shown && mark.is_some());
        let pointer = seat.show.pointer.filter(|_| !taken);
        if let Some((x, y)) = pointer {
            let at = (x / scale - POINTER_HALF, y / scale - POINTER_HALF);
            ui.set_pos(ids::AGENT_POINTER, at);
        }
        ui.set_visible(ids::AGENT_POINTER, shown && pointer.is_some());
        for window in [ids::AGENT_MARK, ids::AGENT_STRIP, ids::AGENT_POINTER] {
            ui.raise(window);
        }
    }

    /// Draws the picture the agent asked for, if it did, into a target of
    /// its own, `size` large: the game as it is, without what shows of the
    /// agent.
    pub(super) fn agent_picture(&mut self, gpu: &Gpu, renderer: &Renderer, size: (u32, u32)) {
        let Some((of, answer)) = self
            .agent
            .as_mut()
            .and_then(|seat| seat.runner.take_picture())
        else {
            return;
        };
        let reply = self.picture_of(gpu, renderer, size, of.as_deref());
        answer(reply.map_err(|error| format!("{error:#}")));
    }

    fn picture_of(
        &mut self,
        gpu: &Gpu,
        renderer: &Renderer,
        (width, height): (u32, u32),
        of: Option<&str>,
    ) -> anyhow::Result<Reply> {
        let target = Offscreen::new(gpu, renderer, width, height)?;
        self.pictured = true;
        let drawn = self.frame(gpu, renderer, target.attachments(), target.view(), 0.0);
        self.pictured = false;
        drawn?;
        let mut image = target.read(gpu)?;
        let mut from = (0.0, 0.0);
        if let Some(id) = of {
            let rect = self
                .interface
                .ui
                .rect(id)
                .filter(|_| self.interface.ui.is_visible(id))
                .ok_or_else(|| anyhow::anyhow!("`{id}` is not shown"))?;
            image = cut(&image, rect).ok_or_else(|| anyhow::anyhow!("`{id}` is off the screen"))?;
            from = (rect.x.max(0.0), rect.y.max(0.0));
        }
        let scale = self.agent_scale();
        let image = shrunk(&image, scale)
            .ok_or_else(|| anyhow::anyhow!("the picture is too small to see"))?;
        let size = format!("{}x{}", image.width(), image.height());
        let text = match of {
            None => format!("the view, {size}: `click X,Y` counts its pixels"),
            Some(id) => format!(
                "`{id}`, {size}, its corner at {},{} of the view",
                (from.0 / scale as f32).round(),
                (from.1 / scale as f32).round()
            ),
        };
        let png = m2_render::png::encode(&image)?;
        Ok(Reply::Picture { png, text })
    }
}

/// The part of `image` in `rect`; none if it is outside.
fn cut(image: &RgbaImage, rect: m2_ui::Rect) -> Option<RgbaImage> {
    let within = |at: f32, most: u32| at.round().clamp(0.0, most as f32) as u32;
    let (left, right) = (
        within(rect.x, image.width()),
        within(rect.right(), image.width()),
    );
    let (top, bottom) = (
        within(rect.y, image.height()),
        within(rect.bottom(), image.height()),
    );
    let (width, height) = (right.checked_sub(left)?, bottom.checked_sub(top)?);
    if width == 0 || height == 0 {
        return None;
    }
    image.crop(left, top, width, height)
}

/// `image` with each `by` × `by` pixels as one, their average; what is left
/// over at the right and the bottom goes. None if nothing is left.
fn shrunk(image: &RgbaImage, by: u32) -> Option<RgbaImage> {
    if by <= 1 {
        return Some(image.clone());
    }
    let (width, height) = (image.width() / by, image.height() / by);
    if width == 0 || height == 0 {
        return None;
    }
    let (row, by) = (image.width() as usize * 4, by as usize);
    let mut pixels = Vec::with_capacity(width as usize * height as usize * 4);
    for lines in image.pixels().chunks_exact(row * by) {
        for x in 0..width as usize {
            let mut sums = [0u32; 4];
            for line in lines.chunks_exact(row) {
                for pixel in line.as_chunks::<4>().0.iter().skip(x * by).take(by) {
                    for (sum, value) in sums.iter_mut().zip(pixel) {
                        *sum += u32::from(*value);
                    }
                }
            }
            let count = (by * by) as u32;
            pixels.extend(sums.map(|sum| (sum / count) as u8));
        }
    }
    RgbaImage::from_pixels(width, height, pixels)
}

/// The game as the agent's steps act on it.
struct Acting<'s, 'c, 'a> {
    client: &'c mut Client<'a>,
    show: &'s mut Show,
}

impl Acting<'_, '_, '_> {
    /// Moves the pointer on along its glide.
    fn glide(&mut self) {
        let Some(Glide { from, to, since }) = self.show.glide else {
            return;
        };
        let part = (since.elapsed().as_secs_f32() / GLIDE.as_secs_f32()).min(1.0);
        let at = if part >= 1.0 {
            self.show.glide = None;
            to
        } else {
            (
                from.0 + (to.0 - from.0) * part,
                from.1 + (to.1 - from.1) * part,
            )
        };
        self.pointer_at(at);
    }

    fn pointer_at(&mut self, at: (f32, f32)) {
        self.show.pointer = Some(at);
        self.client
            .pointer_moved(PhysicalPosition::new(f64::from(at.0), f64::from(at.1)));
    }

    /// Off any errand, but no key or button let go of.
    fn off_errands(&mut self) {
        let game = &mut self.client.game;
        game.fighter.stop();
        game.gatherer.stop();
        game.talker.stop();
        game.charging = None;
        game.uncharged = None;
    }

    /// Where on the screen the ground this many metres east and south of our
    /// character is, if a click reaches it.
    fn ground_spot(&mut self, east: f64, south: f64) -> Result<(f32, f32), String> {
        self.in_game()?;
        let (world, now) = self.client.world_now().ok_or("no session runs")?;
        let here = world
            .my_entity()
            .map(|me| me.track.at(now))
            .ok_or("your character is not in the world yet")?;
        let (width, height) = self.client.view;
        let (width, height) = (width as f32, height as f32);
        let game = &self.client.game;
        let spot = game
            .to_scene(here.0 + east * 100.0, here.1 + south * 100.0)
            .and_then(|point| game.on_screen(point, (width, height)))
            .filter(|(x, y)| (0.0..width).contains(x) && (0.0..height).contains(y))
            .ok_or("that ground is out of view: turn the camera, or go nearer")?;
        if self.client.interface.ui.is_over(spot.0, spot.1) {
            return Err("a window is over that ground: close it".to_owned());
        }
        Ok(spot)
    }

    /// The game's screen, for what only it has.
    fn in_game(&self) -> Result<(), String> {
        if self.client.in_game() {
            Ok(())
        } else {
            Err(format!(
                "you are not in the game: the screen is {}",
                self.screen()
            ))
        }
    }
}

/// A key as the window would tell it: what it means, its place on the
/// keyboard, what it types.
fn key_of(press: &Press) -> Option<(Key, PhysicalKey, Option<String>)> {
    let elsewhere = PhysicalKey::Unidentified(NativeKeyCode::Unidentified);
    let named = match press.key.as_str() {
        "enter" => NamedKey::Enter,
        "escape" => NamedKey::Escape,
        "tab" => NamedKey::Tab,
        "space" => return Some((Key::Named(NamedKey::Space), elsewhere, Some(" ".to_owned()))),
        "backspace" => NamedKey::Backspace,
        "delete" => NamedKey::Delete,
        "left" => NamedKey::ArrowLeft,
        "right" => NamedKey::ArrowRight,
        "up" => NamedKey::ArrowUp,
        "down" => NamedKey::ArrowDown,
        "home" => NamedKey::Home,
        "end" => NamedKey::End,
        "f1" => NamedKey::F1,
        "f2" => NamedKey::F2,
        "f3" => NamedKey::F3,
        "f4" => NamedKey::F4,
        "f5" => NamedKey::F5,
        "f6" => NamedKey::F6,
        "f7" => NamedKey::F7,
        "f8" => NamedKey::F8,
        "f9" => NamedKey::F9,
        "f10" => NamedKey::F10,
        "f11" => NamedKey::F11,
        "f12" => NamedKey::F12,
        letter => {
            let digit = match letter {
                "1" => Some(KeyCode::Digit1),
                "2" => Some(KeyCode::Digit2),
                "3" => Some(KeyCode::Digit3),
                "4" => Some(KeyCode::Digit4),
                _ => None,
            };
            if letter.chars().count() != 1 {
                return None;
            }
            return Some((
                Key::Character(letter.into()),
                digit.map_or(elsewhere, PhysicalKey::Code),
                Some(letter.to_owned()),
            ));
        }
    };
    Some((Key::Named(named), elsewhere, None))
}

impl Player for Acting<'_, '_, '_> {
    fn world(&mut self) -> Option<(World, Millis)> {
        self.client.world_now()
    }

    fn events(&mut self) -> Vec<Event> {
        self.client
            .connection
            .as_ref()
            .map(|connection| connection.heard())
            .unwrap_or_default()
    }

    fn screen(&self) -> &'static str {
        match self.client.interface.screen() {
            Screen::Login => "login",
            Screen::Select => "select",
            Screen::Create => "create",
            Screen::Loading => "loading",
            Screen::Game => "game",
        }
    }

    fn failure(&self) -> Option<String> {
        self.client.last_failure.clone()
    }

    fn map(&self) -> Option<(String, Point)> {
        let map = self.client.game.map.as_ref()?;
        let [x, y] = map.entry.base;
        let corner = |base| i32::try_from(base).unwrap_or(i32::MAX);
        Some((
            map.entry.name().to_owned(),
            Point::new(corner(x), corner(y)),
        ))
    }

    fn names(&self) -> Names<'_> {
        let game = &self.client.game;
        Names {
            items: game.items.as_ref(),
            monsters: game.monsters.as_ref(),
            skills: game.skills.as_ref(),
        }
    }

    fn outline(&self) -> Vec<Shown> {
        let mut outline = self.client.interface.ui.outline();
        outline.retain(|shown| !shown.window.starts_with("agent."));
        outline
    }

    fn tooltip(&self) -> Vec<String> {
        let ui = &self.client.interface.ui;
        ui.tooltip().iter().map(|(line, _)| line.clone()).collect()
    }

    fn carried(&self) -> Option<String> {
        let held = self.client.interface.ui.held()?;
        Some(held.name.clone())
    }

    fn spot(&mut self, target: &Target) -> Result<(f32, f32), Missed> {
        self.show.aimed = None;
        let (width, height) = self.client.view;
        match target {
            Target::Widget { id, .. } if id.starts_with("agent.") => {
                Err(Missed::never(format!("there is no `{id}`")))
            }
            Target::Widget { id, cell } => {
                let ui = &self.client.interface.ui;
                let place = cell.map_or(Place::Middle, Place::Cell);
                let spot = ui.spot(id, place).map_err(missed)?;
                self.show.aimed = match cell {
                    None => ui.rect(id),
                    Some(_) => Some(around(spot)),
                };
                Ok(spot)
            }
            Target::Pixel(x, y) => {
                // The pixels of the pictures the agent sees.
                let scale = self.client.agent_scale();
                let spot = ((x + 0.5) * scale as f32, (y + 0.5) * scale as f32);
                if spot.0 < width as f32 && spot.1 < height as f32 {
                    self.show.aimed = Some(around(spot));
                    Ok(spot)
                } else {
                    let (width, height) = (width / scale, height / scale);
                    Err(Missed::never(format!("the view is {width}x{height}")))
                }
            }
            Target::Ground(east, south) => {
                let spot = self.ground_spot(*east, *south).map_err(Missed::never)?;
                self.show.aimed = Some(around(spot));
                Ok(spot)
            }
        }
    }

    fn slider(&mut self, id: &str, value: f32) -> Result<(f32, f32), Missed> {
        let ui = &self.client.interface.ui;
        self.show.aimed = ui.rect(id);
        ui.spot(id, Place::Value(value)).map_err(missed)
    }

    fn point(&mut self, at: (f32, f32)) {
        match self.show.pointer {
            Some(from) if self.show.watched => {
                self.show.glide = Some(Glide {
                    from,
                    to: at,
                    since: Instant::now(),
                });
            }
            _ => self.pointer_at(at),
        }
    }

    fn gliding(&self) -> bool {
        self.show.glide.is_some()
    }

    fn button(&mut self, right: bool, down: bool) {
        let button = if right {
            MouseButton::Right
        } else {
            MouseButton::Left
        };
        if down {
            self.show.down = Some(button);
            self.show.mark = self.show.aimed.map(|rect| (rect, Instant::now()));
            self.client.mouse_input(button, ElementState::Pressed);
        } else {
            self.show.down = None;
            self.client.mouse_input(button, ElementState::Released);
        }
    }

    fn shift(&mut self, held: bool) {
        self.client.modifiers(if held {
            ModifiersState::SHIFT
        } else {
            ModifiersState::empty()
        });
    }

    fn wheel(&mut self, notches: f32) -> Result<(), String> {
        self.client.wheel(notches);
        Ok(())
    }

    fn key(&mut self, press: &Press, down: bool) -> Result<(), String> {
        let (key, place, text) =
            key_of(press).ok_or_else(|| format!("`{}` is no key", press.key))?;
        if down {
            if press.shift {
                self.client.modifiers(ModifiersState::SHIFT);
            }
            self.client.interface.hurry();
            // Escape with nothing to close would close the window: only the
            // player does that.
            let _ = self.client.key_down(&key, place, text.as_deref());
        } else {
            self.client.key_up(&key);
            self.client.modifiers(ModifiersState::empty());
        }
        Ok(())
    }

    fn type_text(&mut self, text: &str, replace: bool) -> Result<(), String> {
        typed(&mut self.client.interface.ui, text, replace)
    }

    /// As a player says it: Enter opens the chat's line, Enter sends it.
    fn say(&mut self, text: &str) -> Result<(), String> {
        self.in_game()?;
        let interface = &mut self.client.interface;
        interface.ui.blur();
        interface.key(&Key::Named(NamedKey::Enter), None);
        if interface.ui.focused() != Some(ids::CHAT_INPUT) {
            return Err("the chat's line did not open".to_owned());
        }
        interface.ui.set_text(ids::CHAT_INPUT, "");
        interface.ui.text_input(text);
        let typed = interface.ui.text(ids::CHAT_INPUT).unwrap_or_default();
        if typed != text {
            let most = typed.chars().count();
            interface.key(&Key::Named(NamedKey::Escape), None);
            return Err(format!("the chat's line takes {most} characters"));
        }
        interface.key(&Key::Named(NamedKey::Enter), None);
        Ok(())
    }

    fn camera(
        &mut self,
        yaw: Option<f32>,
        pitch: Option<f32>,
        distance: Option<f32>,
    ) -> Result<(), String> {
        self.in_game()?;
        let camera = &mut self.client.game.camera;
        if let Some(yaw) = yaw {
            camera.yaw = yaw.to_radians();
        }
        if let Some(pitch) = pitch {
            camera.pitch = pitch.to_radians().clamp(0.05, 1.5);
        }
        if let Some(distance) = distance {
            camera.distance = (distance * 100.0).clamp(300.0, 10_000.0);
        }
        Ok(())
    }

    fn begin(&mut self, errand: Errand) -> Result<(), String> {
        self.in_game()?;
        self.off_errands();
        match errand {
            Errand::Walk(to) => {
                let (world, now) = self.client.world_now().ok_or("no session runs")?;
                let from = world
                    .my_entity()
                    .map(|me| me.track.point(now))
                    .ok_or("your character is not in the world yet")?;
                let path = walls::path(self.client.game.walls(), from, to);
                if path.is_empty() {
                    return Err("there are walls all round".to_owned());
                }
                self.send(Command::MoveTo { path })
            }
            Errand::Attack(vid) => {
                self.client.game.fighter.press_on(vid);
                Ok(())
            }
            Errand::Talk(vid) => {
                self.client.game.talker.go_to(vid);
                Ok(())
            }
            Errand::PickUp(vid) => {
                self.client.game.gatherer.go_for(vid);
                Ok(())
            }
        }
    }

    fn on(&self, errand: Errand) -> bool {
        let game = &self.client.game;
        match errand {
            Errand::Walk(_) => false,
            Errand::Attack(vid) => game.fighter.foe() == Some(vid),
            Errand::Talk(vid) => game.talker.npc() == Some(vid),
            Errand::PickUp(vid) => game.gatherer.item() == Some(vid),
        }
    }

    fn stop(&mut self) {
        self.show.glide = None;
        if self.show.down.take().is_some() {
            // Let go of nowhere: a button half pressed is not clicked.
            self.client.interface.ui.pointer_left();
            self.client.interface.ui.release();
        }
        self.client.let_go();
        self.off_errands();
        // The walk under way is the session's.
        let _ = self.send(Command::Stop);
    }

    fn skill(&mut self, skill: u8, at: Option<u32>) -> Result<(), String> {
        self.in_game()?;
        let (world, now) = self.client.world_now().ok_or("no session runs")?;
        // What became of one before, clicked in a window say, is not this
        // one's.
        self.client.game.uncharged = None;
        match self.client.game.use_skill(&world, now, skill, at)? {
            Some(command) => self.send(command),
            None => Err("the last skill still plays, or you are dead".to_owned()),
        }
    }

    fn charging(&mut self) -> Result<bool, String> {
        let game = &mut self.client.game;
        match game.uncharged.take() {
            Some(why) => Err(why),
            None => Ok(game.charging.is_some()),
        }
    }

    fn send(&mut self, command: Command) -> Result<(), String> {
        match &self.client.connection {
            Some(connection) if connection.remote.send(command) => Ok(()),
            _ => Err("no session runs".to_owned()),
        }
    }
}

/// Types `text` into the field with the keyboard, in place of what is there
/// if `replace`. Fails if the field didn't take all of it.
fn typed(ui: &mut Ui, text: &str, replace: bool) -> Result<(), String> {
    let field = ui.focused().map(str::to_owned).ok_or(NO_FIELD)?;
    if replace {
        ui.set_text(&field, "");
    }
    let length = |ui: &Ui| ui.text(&field).map_or(0, |text| text.chars().count());
    // A chosen text gives way to what is typed, once the field takes some.
    let chosen = ui.is_text_chosen(&field);
    let before = length(ui);
    ui.text_input(text);
    let there = match (chosen, ui.is_text_chosen(&field)) {
        (true, false) => 0,
        _ => before,
    };
    let (took, all) = (length(ui).saturating_sub(there), text.chars().count());
    if took < all {
        return Err(format!(
            "`{field}` took only {took} of the {all} characters"
        ));
    }
    Ok(())
}

/// Why the interface has no spot to click.
fn missed(why: m2_ui::OutOfReach) -> Missed {
    Missed {
        may_pass: why.may_pass(),
        why: why.to_string(),
    }
}

/// The box a click at `spot` is marked with.
fn around((x, y): (f32, f32)) -> m2_ui::Rect {
    m2_ui::Rect::new(x - 12.0, y - 12.0, 24.0, 24.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_over_a_chosen_text_takes_all_of_it() {
        let mut ui = Ui::new(
            m2_ui::Skins::parse(crate::interface::SKIN).unwrap(),
            m2_ui::Fonts::empty(),
        );
        let layout = m2_ui::Layout::parse(crate::interface::AMOUNT).unwrap();
        ui.add(&layout).unwrap();
        ui.set_text(ids::AMOUNT_VALUE, "1");
        ui.focus(ids::AMOUNT_VALUE);
        ui.choose_text(ids::AMOUNT_VALUE);
        assert!(typed(&mut ui, "a", false).is_err(), "the 1 is still there");
        assert_eq!(ui.text(ids::AMOUNT_VALUE), Some("1"));
        assert_eq!(typed(&mut ui, "40", false), Ok(()));
        assert_eq!(ui.text(ids::AMOUNT_VALUE), Some("40"));
        assert_eq!(typed(&mut ui, "5", false), Ok(()));
        assert_eq!(ui.text(ids::AMOUNT_VALUE), Some("405"));
        // Letters it doesn't take.
        assert!(typed(&mut ui, "ab", false).is_err());
    }

    /// 5 × 4 pixels, the red of each its number.
    fn numbered() -> RgbaImage {
        let pixels = (0..20u8).flat_map(|n| [n, 0, 0, 255]).collect();
        RgbaImage::from_pixels(5, 4, pixels).unwrap()
    }

    #[test]
    fn text_a_field_has_no_room_for_is_told() {
        const FIELD: &str =
            r#"(windows: [(id: "name", size: (100, 20), kind: Edit(max_chars: 8))])"#;
        let skins = m2_ui::Skins::parse(
            r#"(font: (families: ["Tahoma"], size: 12), text_colour: (0, 0, 0, 255), skins: {})"#,
        );
        let mut ui = Ui::new(skins.unwrap(), m2_ui::Fonts::empty());
        ui.add(&m2_ui::Layout::parse(FIELD).unwrap()).unwrap();
        let why = typed(&mut ui, "Ann", false).unwrap_err();
        assert_eq!(why, NO_FIELD);
        ui.focus("name");
        assert_eq!(typed(&mut ui, "Ann", false), Ok(()));
        assert_eq!(typed(&mut ui, " Lee", false), Ok(()));
        assert_eq!(
            typed(&mut ui, "ann", false),
            Err("`name` took only 1 of the 3 characters".to_owned())
        );
        assert_eq!(typed(&mut ui, "éé", true), Ok(()));
        assert_eq!(ui.text("name"), Some("éé"));
    }

    fn reds(image: &RgbaImage) -> Vec<u8> {
        let (pixels, _) = image.pixels().as_chunks::<4>();
        pixels.iter().map(|pixel| pixel[0]).collect()
    }

    #[test]
    fn a_picture_is_cut_to_the_window_asked_for() {
        let image = numbered();
        let part = cut(&image, m2_ui::Rect::new(1.0, 2.0, 2.0, 9.0)).unwrap();
        assert_eq!((part.width(), part.height()), (2, 2));
        assert_eq!(reds(&part), [11, 12, 16, 17]);
        assert_eq!(cut(&image, m2_ui::Rect::new(9.0, 0.0, 4.0, 4.0)), None);
        assert_eq!(cut(&image, m2_ui::Rect::new(-9.0, 0.0, 4.0, 4.0)), None);
    }

    #[test]
    fn a_large_picture_is_shrunk_by_averaging() {
        let image = numbered();
        assert_eq!(shrunk(&image, 1).unwrap(), image);
        let half = shrunk(&image, 2).unwrap();
        assert_eq!((half.width(), half.height()), (2, 2));
        assert_eq!(reds(&half), [3, 5, 13, 15]);
        assert_eq!(shrunk(&image, 5), None);
    }

    #[test]
    fn every_key_a_step_names_is_one_the_window_knows() {
        for name in crate::agent::steps::KEYS {
            let press = Press {
                key: name.to_owned(),
                shift: false,
            };
            assert!(key_of(&press).is_some(), "{name}");
        }
        let letter = Press {
            key: "é".to_owned(),
            shift: false,
        };
        let (key, _, text) = key_of(&letter).unwrap();
        assert_eq!(
            (key, text.as_deref()),
            (Key::Character("é".into()), Some("é"))
        );
    }
}
