//! The ring of characters on the select and create screens: the account's
//! characters, or the four classes, standing on a ring that turns the one
//! picked to the front, drawn into a picture the interface shows
//! (`docs/specs/render.md`, "The ring of characters"). Who stands on it is the
//! interface's ([`Ring`]).

use anyhow::Result;
use glam::{Mat4, Vec3};
use m2_render::{Camera, Gpu, GpuPart, Offscreen, Renderer, Scene};

use super::{ActorKey, Client, instances};
use crate::actors::{ActorModel, Motion, MotionSound};
use crate::screens::{PLACES, Ring, Screen, Stander};

/// How far from the ring's middle its places are, in centimetres.
const RADIUS: f32 = 70.7;
/// The share of the way left to turn that goes in each sixtieth of a second.
const TURNED: f32 = 0.1;
/// Closer than this, in degrees, the ring has arrived.
const ARRIVED: f32 = 0.05;
/// The camera: how far from the ring, how high it looks from, how much it
/// sees from top to bottom, and the height over the ground it looks at. From
/// the 1550 of the client's scripts, a tall character behind touches the top.
const DISTANCE: f32 = 1700.0;
const PITCH: f32 = 15.0;
const FIELD: f32 = 10.0;
const EYE_LEVEL: f32 = 65.0;
/// The narrowest picture, width over height, that shows the whole ring from
/// [`DISTANCE`]; the camera steps back for a narrower one.
const WHOLE_RING: f32 = 0.8;

/// How long the last pose of a flourish is held, in seconds, before the
/// screen gives way: most end on their best one.
const HELD: f32 = 0.5;

/// The ring of characters, drawn into a picture that the interface shows
/// (`@character`).
#[derive(Default)]
pub(super) struct Showcase {
    picture: Option<Offscreen>,
    /// The screen the ring stands on.
    screen: Option<Screen>,
    /// How far it has turned, in degrees: place `n` is in front at 90 × `n`.
    turned: f32,
    places: [Option<Shown>; PLACES],
    /// Seconds the ring has stood there: into the motion they stand with.
    clock: f32,
    /// Seconds into the flourish of the one chosen.
    flourish: Option<f32>,
    /// True once everyone the screen asks for was drawn.
    pub ready: bool,
}

/// Someone on the ring, ready to draw.
struct Shown {
    who: Stander,
    model: Option<usize>,
    parts: Vec<GpuPart>,
}

/// The degrees left to turn from `from` to `to`, the shorter way round: more
/// than −180 and at most 180.
fn left(from: f32, to: f32) -> f32 {
    180.0 - (180.0 - (to - from)).rem_euclid(360.0)
}

/// Where the ring is `seconds` after it was at `from`, on its way to `to`:
/// fast at first, then slower, the same at any frame rate.
fn turn(from: f32, to: f32, seconds: f32) -> f32 {
    let left = left(from, to) * (1.0 - TURNED).powf(seconds.max(0.0) * 60.0);
    if left.abs() < ARRIVED { to } else { to - left }
}

/// Where place `place` stands with the ring turned by `turned` degrees: the
/// one in front nearest the camera, the next one on its right. Nobody turns
/// with the ring: all face the camera.
fn spot(place: usize, turned: f32) -> Vec3 {
    let angle = (place as f32 * 90.0 - turned).to_radians();
    Vec3::new(angle.sin(), -angle.cos(), 0.0) * RADIUS
}

/// The places in the order their characters are read: the one in front, the
/// ones beside it, the one behind.
fn nearest(front: usize) -> [usize; PLACES] {
    [0, 1, 3, 2].map(|step| (front + step) % PLACES)
}

/// The camera for a picture of `aspect` (width over height).
fn camera(aspect: f32) -> Camera {
    Camera {
        target: Vec3::Z * EYE_LEVEL,
        yaw: 0.0,
        pitch: PITCH.to_radians(),
        distance: DISTANCE * (WHOLE_RING / aspect.max(0.1)).max(1.0),
        fov_y: FIELD.to_radians(),
    }
}

/// What one of the ring does `clock` seconds after it came and, once
/// someone was chosen, `flourish` seconds after that: the motion and the
/// time into it. The chosen one and the others do theirs once, then keep its
/// last pose; without one they stand all along.
fn playing(
    model: &ActorModel,
    chosen: bool,
    clock: f32,
    flourish: Option<f32>,
) -> (Option<&Motion>, f32) {
    let once = if chosen {
        &model.intro.chosen
    } else {
        &model.intro.passed
    };
    match (flourish, once) {
        (Some(since), Some(once)) => (Some(once), since.min(last_pose(once))),
        _ => (model.wait.as_ref(), clock),
    }
}

/// The time of `motion`'s last pose: just before its end, where it would
/// begin again.
fn last_pose(motion: &Motion) -> f32 {
    motion.animation.duration * 0.999
}

/// The sounds of `motion`, done once, that came after `before` seconds into
/// it (without: from its beginning) and up to `now`. Not as the world's
/// motions, which go round: at its end this one would begin again, and all
/// its sounds with it.
fn heard(motion: &Motion, before: Option<f32>, now: f32) -> impl Iterator<Item = &MotionSound> {
    let end = now.min(motion.animation.duration);
    motion
        .sounds
        .iter()
        .filter(move |sound| sound.time <= end && before.is_none_or(|from| sound.time > from))
}

impl Client<'_> {
    /// Draws the ring of characters the screen shows into the picture the
    /// interface shows, on a `width` × `height` screen.
    pub(super) fn draw_showcase(
        &mut self,
        gpu: &Gpu,
        renderer: &Renderer,
        (width, height): (u32, u32),
        seconds: f32,
    ) -> Result<()> {
        let Some(ring) = self.interface.ring() else {
            return Ok(());
        };
        let Some(rect) = self.interface.picture_rect(width, height) else {
            // A window with no room beside the board: nothing to draw, and
            // nothing to wait for.
            self.interface.set_flourish(Some(0.0));
            self.showcase.ready = true;
            return Ok(());
        };
        let size = (rect.w as u32, rect.h as u32);
        if self
            .showcase
            .picture
            .as_ref()
            .is_none_or(|p| p.attachments().size() != size)
        {
            let picture = Offscreen::new(gpu, renderer, size.0, size.1)?;
            self.interface.set_picture(gpu, picture.view(), size);
            self.showcase.picture = Some(picture);
        }
        let front = ring.front as f32 * 90.0;
        if self.showcase.screen == Some(ring.screen) {
            self.showcase.turned = turn(self.showcase.turned, front, seconds);
            self.showcase.clock += seconds;
        } else {
            // Another screen's ring: it comes turned already.
            self.showcase = Showcase {
                picture: self.showcase.picture.take(),
                screen: Some(ring.screen),
                turned: front,
                ..Showcase::default()
            };
        }
        self.read_standers(gpu, renderer, &ring)?;
        self.flourish(&ring);

        let showcase = &mut self.showcase;
        let Some(picture) = &showcase.picture else {
            return Ok(());
        };
        let mut parts: Vec<&GpuPart> = Vec::new();
        for (place, shown) in showcase.places.iter().enumerate() {
            let Some(shown) = shown else {
                continue;
            };
            let Some(model) = shown.model.and_then(|index| self.game.models.get(index)) else {
                continue;
            };
            let at = Mat4::from_translation(spot(place, showcase.turned));
            let chosen = place == ring.front;
            let (motion, time) = playing(model, chosen, showcase.clock, showcase.flourish);
            for (part, palette) in shown.parts.iter().zip(model.palettes(motion, time)) {
                let placed: Vec<Mat4> = palette.iter().map(|m| at * *m).collect();
                renderer.set_palette(gpu, part, &placed);
                parts.push(part);
            }
        }
        let mut scene = Scene::new(camera(size.0 as f32 / size.1 as f32));
        // See-through around the characters: the screen's background shows.
        scene.background = [0.0; 4];
        renderer.draw(gpu, picture.attachments(), picture.view(), &scene, &parts)?;
        showcase.ready = showcase
            .places
            .iter()
            .zip(&ring.places)
            .all(|(shown, who)| shown.as_ref().map(|s| s.who) == *who);
        Ok(())
    }

    /// Reads one of the ring's characters that isn't ready yet, the nearest
    /// first: one a frame, so that the ring goes on turning. Whose files
    /// come late are asked for together, and shown once they are all there.
    fn read_standers(&mut self, gpu: &Gpu, renderer: &Renderer, ring: &Ring) -> Result<()> {
        for place in nearest(ring.front) {
            let (Some(shown), Some(who)) =
                (self.showcase.places.get_mut(place), ring.places.get(place))
            else {
                continue;
            };
            let Some(who) = *who else {
                *shown = None;
                continue;
            };
            if shown.as_ref().is_some_and(|shown| shown.who == who) {
                continue;
            }
            let late = self.game.source.folder.late();
            let model = self.game.model_for(ActorKey::Stander(who));
            let parts = match model {
                Some(index) => instances(
                    gpu,
                    renderer,
                    &mut self.drawn.templates,
                    &self.game.source,
                    &self.game.models,
                    index,
                )?,
                None => Vec::new(),
            };
            if let Some(chosen) = model
                .and_then(|index| self.game.models.get(index))
                .and_then(|model| model.intro.chosen.as_ref())
            {
                self.game
                    .sounds
                    .read_ahead(&self.game.source.files(), chosen);
            }
            if self.game.source.folder.late() == late {
                *shown = Some(Shown { who, model, parts });
                break;
            }
        }
        Ok(())
    }

    /// The flourish of the one in front, as far as the interface says it is,
    /// with its sounds; the interface hears how long it lasts, once the
    /// character is read.
    fn flourish(&mut self, ring: &Ring) {
        let before = std::mem::replace(&mut self.showcase.flourish, ring.chosen);
        let wanted = ring.places.get(ring.front).copied().flatten();
        let front = self.showcase.places.get(ring.front);
        let front = front.and_then(Option::as_ref);
        if front.map(|shown| shown.who) != wanted {
            self.interface.set_flourish(None);
            return;
        }
        let motion = front
            .and_then(|shown| self.game.models.get(shown.model?))
            .and_then(|model| model.intro.chosen.as_ref());
        let lasts = motion.map_or(0.0, |motion| motion.animation.duration + HELD);
        self.interface.set_flourish(Some(lasts));
        if let (Some(motion), Some(now)) = (motion, ring.chosen) {
            // Heard from where it stands, as loud as it is.
            self.game.sounds.listen(Vec3::ZERO, Vec3::X);
            for sound in heard(motion, before, now) {
                self.game
                    .sounds
                    .play_at(&self.game.source.files(), &sound.file, Vec3::ZERO);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actors::IntroMotions;
    use crate::actors::tests::{model, motion};

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.01
    }

    #[test]
    fn the_ring_turns_the_shorter_way() {
        assert_eq!(left(0.0, 90.0), 90.0);
        assert_eq!(left(0.0, 270.0), -90.0, "back from the first to the last");
        assert_eq!(left(270.0, 0.0), 90.0, "on from the last to the first");
        assert_eq!(left(0.0, 180.0), 180.0);
        assert_eq!(left(180.0, 0.0), 180.0);
        // Pressed again on the way: on from where it is.
        assert_eq!(left(45.0, 180.0), 135.0);
        assert_eq!(left(-30.0, 270.0), -60.0);
        assert_eq!(left(630.0, 270.0), 0.0);
    }

    #[test]
    fn the_ring_turns_fast_then_slow_and_the_same_at_any_frame_rate() {
        // A tenth of what is left goes in a sixtieth of a second.
        assert!(near(turn(0.0, 90.0, 1.0 / 60.0), 9.0));
        assert!(near(turn(9.0, 90.0, 1.0 / 60.0), 17.1));
        let after = |frames: u16, seconds: f32| {
            (0..frames).fold(0.0, |at, _| turn(at, 90.0, seconds / f32::from(frames)))
        };
        let (slow, fast) = (after(9, 0.3), after(43, 0.3));
        assert!((slow - fast).abs() < 0.1, "{slow} {fast}");
        assert!((70.0..85.0).contains(&slow), "{slow}");
        // Settled, it is there: not a hair short of it for ever.
        assert_eq!(after(60, 2.0), 90.0);
        assert_eq!(turn(90.0, 90.0, 0.1), 90.0);
        assert_eq!(turn(0.0, 90.0, 0.0), 0.0);
    }

    #[test]
    fn the_one_picked_is_in_front_and_the_next_on_its_right() {
        let at = |place, turned| {
            let p = spot(place, turned);
            assert_eq!(p.z, 0.0);
            [p.x.round() as i32, p.y.round() as i32]
        };
        // The camera is at −Y, +X on its right.
        assert_eq!(at(0, 0.0), [0, -71]);
        assert_eq!(at(1, 0.0), [71, 0]);
        assert_eq!(at(2, 0.0), [0, 71]);
        assert_eq!(at(3, 0.0), [-71, 0]);
        // Turned to the third place.
        assert_eq!(at(2, 180.0), [0, -71]);
        assert_eq!(at(3, 180.0), [71, 0]);
        assert_eq!(nearest(0), [0, 1, 3, 2]);
        assert_eq!(nearest(3), [3, 0, 2, 1]);
    }

    #[test]
    fn the_whole_ring_is_in_the_picture() {
        // The heads and feet of all four, 60 cm wide and 2 m tall, wherever the
        // ring is turned.
        for aspect in [0.4, 0.78, 1.0, 1.6, 2.4] {
            let camera = camera(aspect);
            let view = camera.view_proj(aspect);
            for turned in (0..90).step_by(15) {
                for place in 0..PLACES {
                    for (side, height) in [(-30.0, 0.0), (30.0, 0.0), (-30.0, 200.0), (30.0, 200.0)]
                    {
                        let at = spot(place, turned as f32) + Vec3::new(side, 0.0, height);
                        let seen = view.project_point3(at);
                        assert!(
                            seen.x.abs() < 1.0 && seen.y.abs() < 1.0,
                            "{aspect} {turned} {place}: {seen}"
                        );
                    }
                }
            }
        }
        assert!(
            near(camera(1.6).distance, DISTANCE),
            "no farther than asked"
        );
    }

    #[test]
    fn a_flourish_is_heard_once_at_any_frame_rate() {
        // The male shaman's: its length and when its sounds come, one at the
        // very start as others have, and two at its very end.
        let times = [0.0, 0.429, 0.495, 1.419, 2.0325, 2.033334];
        let mut chosen = motion(2.033334, 1);
        chosen.sounds = times
            .iter()
            .map(|time| MotionSound {
                time: *time,
                file: Vec::new(),
            })
            .collect();
        for rate in 24..=360u16 {
            let mut all = Vec::new();
            let mut before = None;
            for frame in 0..=rate * 3 {
                let now = f32::from(frame) / f32::from(rate);
                all.extend(heard(&chosen, before, now).map(|s| s.time));
                before = Some(now);
            }
            assert_eq!(all, times, "at {rate} frames a second");
        }
    }

    #[test]
    fn a_flourish_is_done_once_and_ends_in_its_last_pose() {
        let ring = ActorModel {
            wait: Some(motion(1.0, 1)),
            intro: IntroMotions {
                chosen: Some(motion(2.0, 2)),
                passed: Some(motion(1.5, 3)),
            },
            ..model()
        };
        let does = |chosen, flourish| {
            let (motion, time) = playing(&ring, chosen, 7.0, flourish);
            (motion.map(|m| m.weight), time)
        };
        assert_eq!(does(true, None), (Some(1), 7.0));
        assert_eq!(does(true, Some(0.0)), (Some(2), 0.0));
        assert_eq!(does(false, Some(0.5)), (Some(3), 0.5));
        assert_eq!(does(true, Some(1.75)), (Some(2), 1.75));
        // Over, not begun again: the pose at the very end is the first one.
        let (which, time) = does(false, Some(1.75));
        assert!(which == Some(3) && (1.49..1.5).contains(&time), "{time}");
        let (which, time) = does(true, Some(60.0));
        assert!(which == Some(2) && (1.99..2.0).contains(&time), "{time}");
        // An asset folder without these motions: they go on standing.
        let plain = ActorModel {
            wait: Some(motion(1.0, 1)),
            ..model()
        };
        let (motion, time) = playing(&plain, true, 7.0, Some(0.5));
        assert_eq!((motion.map(|m| m.weight), time), (Some(1), 7.0));
    }
}
