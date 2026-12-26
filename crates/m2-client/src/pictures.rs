//! Pictures of what Build mode's lists show (`docs/specs/ui.md`, "Build
//! mode"): each monster as it stands, drawn small once, then kept while
//! the lists may show it again.
//!
//! - [`Shelf`] knows which monsters have a picture, and makes room for new
//!   ones; no GPU. The Build window holds it.
//! - [`Painter`] draws one. `play` asks it for one a frame, so that the
//!   game goes on smoothly while a page fills; on the desktop a thread
//!   reads their models ahead.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::mpsc;
use std::thread;

use anyhow::{Context, Result};
use glam::{Mat4, Vec3};
use m2_render::{Bounds, Camera, Gpu, Offscreen, Renderer, Scene};
use m2_ui::ImageId;

use crate::actors::{self, ActorModel};
use crate::parts::LoadedPart;
use crate::source::Source;

/// Pictures kept: ten pages of the lists.
const KEPT: usize = 200;
/// How many monsters are asked for at once, while they are read.
const AHEAD: usize = 4;
/// The first picture's number among the interface's images: far from its
/// image files' (from 0) and the other pictures' (from the top down).
const FIRST_IMAGE: u32 = 1 << 31;
/// The camera's turn around what it shows and its height angle, in degrees:
/// from the front, a little to the side, so that what is long shows too.
const YAW: f32 = -35.0;
const PITCH: f32 = 12.0;
/// Room left around the model, as a part of its distance.
const ROOM: f32 = 1.06;

/// A place on the shelf: the monster it shows, and the turn that showed it
/// last.
struct Place {
    look: u32,
    shown: u64,
}

/// Which monsters have a picture.
#[derive(Default)]
pub(crate) struct Shelf {
    /// The pictures' width and height in pixels.
    size: (u32, u32),
    places: Vec<Place>,
    /// Each monster's place; `None` for one that cannot be drawn.
    by_look: BTreeMap<u32, Option<usize>>,
    /// Counts the times the lists were shown.
    turn: u64,
}

impl Shelf {
    /// The lists are shown again: what [`Self::icon`] is asked for from now
    /// on stays longest.
    pub fn turn(&mut self) {
        self.turn += 1;
    }

    /// The pictures are `size` pixels from now on: those of another size
    /// (the interface's scale changed) are drawn again.
    pub fn resize(&mut self, size: (u32, u32)) {
        if self.size != size {
            self.size = size;
            self.places.clear();
            self.by_look.clear();
        }
    }

    /// The image name of monster `look`'s picture, empty for one that
    /// cannot be drawn; `None` while it was not drawn yet.
    pub fn icon(&mut self, look: u32) -> Option<String> {
        let Some(index) = *self.by_look.get(&look)? else {
            return Some(String::new());
        };
        self.places.get_mut(index)?.shown = self.turn;
        Some(name(index))
    }

    /// True while monster `look` was not drawn yet.
    pub fn lacks(&self, look: u32) -> bool {
        !self.by_look.contains_key(&look)
    }

    /// A place for monster `look`'s picture, a new one or that of the
    /// picture shown longest ago: its number among the interface's images
    /// and its name.
    pub fn put(&mut self, look: u32) -> (ImageId, String) {
        let place = Place {
            look,
            shown: self.turn,
        };
        let index = if self.places.len() < KEPT {
            self.places.push(place);
            self.places.len() - 1
        } else {
            let oldest = self
                .places
                .iter()
                .enumerate()
                .min_by_key(|(_, place)| place.shown)
                .map_or(0, |(index, _)| index);
            if let Some(old) = self.places.get_mut(oldest) {
                self.by_look.remove(&old.look);
                *old = place;
            }
            oldest
        };
        self.by_look.insert(look, Some(index));
        (ImageId(FIRST_IMAGE + index as u32), name(index))
    }

    /// Monster `look` cannot be drawn: it is not asked for again.
    pub fn nothing(&mut self, look: u32) {
        self.by_look.insert(look, None);
    }
}

/// The image name of a place's picture.
fn name(index: usize) -> String {
    format!("{}look{index}", m2_ui::PICTURE_PREFIX)
}

/// A monster read for its picture: all that drawing it takes.
struct Posed {
    parts: Vec<LoadedPart>,
    /// Each part's bones, as it stands.
    palettes: Vec<Vec<Mat4>>,
    camera: Camera,
}

/// Reads monster `look` as it stands, for a picture of `aspect`.
fn read(source: &Source, look: u32, aspect: f32) -> Result<Posed> {
    let vnum = u16::try_from(look).context("no monster has a number this high")?;
    let model = actors::load_standing(source, vnum)?;
    let palettes = model.palettes(model.wait.as_ref(), 0.0);
    let camera =
        framing(aspect, |turn| bounds(&model, &palettes, turn)).context("its model is empty")?;
    Ok(Posed {
        parts: model.parts,
        palettes,
        camera,
    })
}

/// Reads monsters on a thread of its own, from its own store of the asset
/// folder: the game's frames wait for none of it. Dropping it ends the
/// thread.
struct Reader {
    ask: mpsc::Sender<(u32, f32)>,
    read: mpsc::Receiver<(u32, Result<Posed>)>,
    /// Asked for and not read yet.
    asked: BTreeSet<u32>,
}

impl Reader {
    /// A reader of the asset folder at `root`; `None` where no thread
    /// starts.
    fn new(root: &Path) -> Option<Self> {
        let (ask, asked) = mpsc::channel::<(u32, f32)>();
        let (done, read_so_far) = mpsc::channel();
        let root = root.to_owned();
        thread::Builder::new()
            .name("pictures".to_owned())
            .spawn(move || {
                let Ok(source) = Source::open(&root) else {
                    return;
                };
                for (look, aspect) in asked {
                    if done.send((look, read(&source, look, aspect))).is_err() {
                        return;
                    }
                }
            })
            .ok()?;
        Some(Self {
            ask,
            read: read_so_far,
            asked: BTreeSet::new(),
        })
    }

    /// Asks for the first of `looks`, a few at a time (a page turned away
    /// from is not read whole), and takes one that was read. An error once
    /// the thread ended.
    fn next(&mut self, looks: &[u32], aspect: f32) -> Result<Option<(u32, Result<Posed>)>> {
        for look in looks {
            if self.asked.len() >= AHEAD {
                break;
            }
            if self.asked.insert(*look) {
                self.ask
                    .send((*look, aspect))
                    .context("the pictures' thread ended")?;
            }
        }
        match self.read.try_recv() {
            Ok((look, posed)) => {
                self.asked.remove(&look);
                Ok(Some((look, posed)))
            }
            Err(mpsc::TryRecvError::Empty) => Ok(None),
            Err(error) => Err(error).context("the pictures' thread ended"),
        }
    }
}

/// Draws the pictures, all in one target of their size.
pub(crate) struct Painter {
    target: Option<Offscreen>,
    reader: Option<Reader>,
    /// Without a reader: how many reads found a file that comes late.
    late: usize,
}

impl Painter {
    /// A painter whose monsters are read from the asset folder at `root` on
    /// a thread of its own; without one (a page's files come late, and it
    /// has no threads), as each is drawn.
    pub fn new(root: Option<&Path>) -> Self {
        Self {
            target: None,
            reader: root.and_then(Reader::new),
            late: 0,
        }
    }

    /// Draws one of the monsters `looks` (one a call, so that the game goes
    /// on smoothly while a page fills) as it stands, in a picture of `size`
    /// pixels, see-through around it: which monster, and its picture, or
    /// none if it cannot be drawn (a note says why). `None` while none was
    /// read yet. Nothing of its model is kept.
    pub fn draw(
        &mut self,
        gpu: &Gpu,
        renderer: &Renderer,
        source: &Source,
        looks: &[u32],
        size: (u32, u32),
    ) -> Result<Option<(u32, Option<wgpu::TextureView>)>> {
        let aspect = size.0 as f32 / size.1.max(1) as f32;
        let next = match &mut self.reader {
            Some(reader) => match reader.next(looks, aspect) {
                Ok(next) => next,
                Err(error) => {
                    say!("note: {error:#}: pictures are read as they are drawn");
                    self.reader = None;
                    None
                }
            },
            None => self.read_now(source, looks, aspect),
        };
        let Some((look, posed)) = next else {
            return Ok(None);
        };
        let drawn = match posed {
            Ok(posed) => self.paint(gpu, renderer, &posed, size),
            Err(error) => Err(error),
        };
        let view = drawn
            .inspect_err(|error| say!("note: no picture of monster {look}: {error:#}"))
            .ok();
        Ok(Some((look, view)))
    }

    /// Reads one of the first few `looks` at once; `None` while one of its
    /// files comes late: the next call tries the next one, so that the
    /// files of several come meanwhile, and a call reads one at most.
    fn read_now(
        &mut self,
        source: &Source,
        looks: &[u32],
        aspect: f32,
    ) -> Option<(u32, Result<Posed>)> {
        let tried = self.late.checked_rem(looks.len().min(AHEAD))?;
        let look = *looks.get(tried)?;
        let late = source.folder.late();
        let posed = read(source, look, aspect);
        if source.folder.late() != late {
            self.late = self.late.wrapping_add(1);
            return None;
        }
        Some((look, posed))
    }

    fn paint(
        &mut self,
        gpu: &Gpu,
        renderer: &Renderer,
        posed: &Posed,
        size: (u32, u32),
    ) -> Result<wgpu::TextureView> {
        let target = match &mut self.target {
            Some(target) if target.attachments().size() == size => target,
            target => target.insert(Offscreen::new(gpu, renderer, size.0, size.1)?),
        };
        let mut parts = Vec::new();
        for (part, palette) in posed.parts.iter().zip(&posed.palettes) {
            let part = renderer.upload(gpu, &part.part, &part.textures)?;
            renderer.set_palette(gpu, &part, palette);
            parts.push(part);
        }
        let mut scene = Scene::new(posed.camera);
        scene.background = [0.0; 4];
        let parts: Vec<_> = parts.iter().collect();
        renderer.draw(gpu, target.attachments(), target.view(), &scene, &parts)?;
        Ok(target.copied(gpu)?)
    }
}

/// The box a model's parts fill, posed by `palettes`, then turned by
/// `turn`.
fn bounds(model: &ActorModel, palettes: &[Vec<Mat4>], turn: Mat4) -> Option<Bounds> {
    model
        .parts
        .iter()
        .zip(palettes)
        .filter_map(|(part, palette)| {
            let turned: Vec<Mat4> = palette.iter().map(|bone| turn * *bone).collect();
            part.part.bounds(&turned)
        })
        .reduce(Bounds::union)
}

/// The camera that has a model in the middle of a picture of `aspect`, as
/// near as all of it fits. `bounds` gives the model's box once turned: the
/// one along the picture's own axes is tighter than one along the
/// world's, so that the model fills the picture.
fn framing(aspect: f32, bounds: impl Fn(Mat4) -> Option<Bounds>) -> Option<Camera> {
    let camera = Camera {
        target: Vec3::ZERO,
        yaw: YAW.to_radians(),
        pitch: PITCH.to_radians(),
        distance: 1.0,
        fov_y: Camera::FOV_Y,
    };
    let view = camera.view();
    // From the world to the picture: right, up and towards the camera.
    let turn = Mat4::from_cols(
        view.right.extend(0.0),
        view.up.extend(0.0),
        view.eye.extend(0.0),
        Vec3::ZERO.extend(1.0),
    )
    .transpose();
    let bounds = bounds(turn)?;
    let half = (bounds.max - bounds.min) * 0.5;
    let tan_y = (camera.fov_y * 0.5).tan();
    let tan_x = tan_y * aspect.max(0.01);
    let away = (half.x / tan_x).max(half.y / tan_y);
    Some(Camera {
        target: turn.transpose().transform_vector3(bounds.center()),
        distance: ((half.z + away) * ROOM).max(1.0),
        ..camera
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_model_fills_its_picture_and_stays_inside() {
        // Long, tall and flat ones, off the origin.
        for size in [
            [30.0, 200.0, 90.0],
            [40.0, 30.0, 190.0],
            [200.0, 200.0, 5.0],
        ] {
            let corners: Vec<Vec3> = (0..8)
                .map(|n| {
                    let side = |bit: usize| if n & (1 << bit) == 0 { -0.5 } else { 0.5 };
                    Vec3::new(side(0) * size[0], side(1) * size[1], side(2) * size[2])
                        + Vec3::new(500.0, -300.0, 100.0)
                })
                .collect();
            let turned = |turn: Mat4| {
                corners
                    .iter()
                    .map(|corner| turn.transform_point3(*corner))
                    .map(|p| Bounds { min: p, max: p })
                    .reduce(Bounds::union)
            };
            let aspect = 51.0 / 53.0;
            let camera = framing(aspect, turned).unwrap();
            let seen = camera.view_proj(aspect);
            let reach = corners
                .iter()
                .map(|corner| seen.project_point3(*corner))
                .map(|p| p.x.abs().max(p.y.abs()))
                .fold(0.0, f32::max);
            assert!((0.75..1.0).contains(&reach), "{size:?} reaches {reach}");
        }
        assert!(framing(1.0, |_| None).is_none(), "nothing to draw");
    }

    #[test]
    fn a_picture_is_drawn_once_and_kept_under_its_name() {
        let mut shelf = Shelf::default();
        shelf.resize((50, 50));
        assert!(shelf.lacks(101));
        assert_eq!(shelf.icon(101), None, "not drawn yet");
        assert_eq!(shelf.put(101), (ImageId(FIRST_IMAGE), "@look0".to_owned()));
        assert!(!shelf.lacks(101));
        assert_eq!(shelf.icon(101).as_deref(), Some("@look0"));
        shelf.nothing(102);
        assert!(!shelf.lacks(102), "not asked for again");
        assert_eq!(shelf.icon(102).as_deref(), Some(""));
        // The same size keeps them; another draws them again.
        shelf.resize((50, 50));
        assert!(!shelf.lacks(101));
        shelf.resize((60, 60));
        assert!(shelf.lacks(101) && shelf.lacks(102));
    }

    #[test]
    fn a_full_shelf_gives_the_place_shown_longest_ago() {
        let mut shelf = Shelf::default();
        for look in 0..KEPT as u32 {
            shelf.put(look);
        }
        shelf.turn();
        // All but monster 7 are shown again.
        for look in (0..KEPT as u32).filter(|look| *look != 7) {
            shelf.icon(look);
        }
        assert_eq!(shelf.put(9_000).1, "@look7");
        assert!(shelf.lacks(7));
        assert_eq!(shelf.places.len(), KEPT);
        assert_eq!(shelf.icon(6).as_deref(), Some("@look6"));
    }
}
