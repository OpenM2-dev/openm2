//! Guilds' marks: the pictures a player picks one from, files in a folder
//! of their own beside the settings file (`docs/specs/ui.md`, "The guild"),
//! made as small as a mark; and the marks of the guilds we know as pictures
//! the interface draws.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use m2_core::{GUILD_MARK, KnownGuild};
use m2_formats::{RgbaImage, jpeg, tga};
use m2_ui::{ImageId, Rect, Sprite, Ui};

/// The folder's name, beside the settings file.
pub(crate) const FOLDER: &str = "marks";
/// The most pictures listed, and the largest read, in bytes and in pixels.
const MOST_FILES: usize = 1_000;
const MAX_BYTES: u64 = 4 * 1024 * 1024;
const MAX_PIXELS: u64 = 4_096 * 4_096;
/// The endings of the pictures listed.
const ENDINGS: [&str; 4] = ["png", "jpg", "jpeg", "tga"];

/// The marks' numbers among the interface's images: a guild's from here on,
/// far from the others' (from 0, from the top down and from half way).
const FIRST_IMAGE: u32 = 1 << 30;

/// The folder a player's pictures for marks are in; none in a page.
#[derive(Debug, Clone, Default)]
pub(crate) struct MarkFolder(pub Option<PathBuf>);

impl MarkFolder {
    /// The pictures in it, by name; the folder is made when there is none,
    /// for the player to put some into.
    pub fn list(&self) -> Result<Vec<String>> {
        let Some(folder) = &self.0 else {
            return Ok(Vec::new());
        };
        std::fs::create_dir_all(folder).with_context(|| format!("making {}", folder.display()))?;
        let entries =
            std::fs::read_dir(folder).with_context(|| format!("reading {}", folder.display()))?;
        let mut names: Vec<String> = entries
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .filter(|name| {
                let ending = name.rsplit_once('.').map(|(_, ending)| ending);
                ending.is_some_and(|e| ENDINGS.iter().any(|known| e.eq_ignore_ascii_case(known)))
            })
            .take(MOST_FILES)
            .collect();
        names.sort_by_cached_key(|name| in_order(name));
        Ok(names)
    }

    /// The picture `name` of it as a mark's bytes.
    pub fn read(&self, name: &str) -> Result<Vec<u8>> {
        use std::io::Read as _;
        let folder = self.0.as_ref().context("there is no folder of marks")?;
        let path = folder.join(name);
        let file = std::fs::File::open(&path).context("reading it")?;
        let mut bytes = Vec::new();
        file.take(MAX_BYTES + 1)
            .read_to_end(&mut bytes)
            .context("reading it")?;
        if bytes.len() as u64 > MAX_BYTES {
            bail!("it is larger than {} MiB", MAX_BYTES / 1024 / 1024);
        }
        Ok(mark(&picture(&bytes)?))
    }
}

/// A name's letters with its numbers as numbers: `2.jpg` comes before
/// `10.jpg`.
fn in_order(name: &str) -> Vec<(u64, String)> {
    let mut parts: Vec<(u64, String)> = Vec::new();
    let mut rest = name;
    while !rest.is_empty() {
        let digits = rest
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(rest.len());
        let (number, after) = rest.split_at(digits);
        let letters = after
            .find(|c: char| c.is_ascii_digit())
            .unwrap_or(after.len());
        let (word, after) = after.split_at(letters);
        parts.push((number.parse().unwrap_or(u64::MAX), word.to_lowercase()));
        rest = after;
    }
    parts
}

/// The picture in these bytes: a PNG, a JPEG or a TGA.
fn picture(bytes: &[u8]) -> Result<RgbaImage> {
    let small = |width: u32, height: u32| {
        if u64::from(width) * u64::from(height) > MAX_PIXELS {
            bail!("it is {width} × {height} pixels: too large");
        }
        Ok(())
    };
    if bytes.starts_with(b"\x89PNG") {
        // Its size is the first thing in it.
        let size = |at| {
            bytes
                .get(at..at + 4)?
                .try_into()
                .ok()
                .map(u32::from_be_bytes)
        };
        small(size(16).context("no PNG")?, size(20).context("no PNG")?)?;
        return Ok(m2_render::png::decode_any(bytes)?.0);
    }
    if bytes.starts_with(&[0xff, 0xd8]) {
        let jpeg = jpeg::Jpeg::parse(bytes)?;
        small(u32::from(jpeg.width), u32::from(jpeg.height))?;
        return Ok(jpeg.decode()?);
    }
    let tga = tga::Tga::parse(bytes).context("no PNG, JPG or TGA")?;
    small(u32::from(tga.width), u32::from(tga.height))?;
    Ok(tga.decode()?)
}

/// A picture as a mark's bytes: as it is when it is as large as one, else
/// fitted in with its sides kept, what is left over see-through.
fn mark(image: &RgbaImage) -> Vec<u8> {
    let (width, height) = GUILD_MARK;
    let (from_w, from_h) = (image.width().max(1), image.height().max(1));
    let scale = f64::max(
        f64::from(from_w) / f64::from(width),
        f64::from(from_h) / f64::from(height),
    );
    // Where the mark's corner is in the picture, when that is centred.
    let left = (f64::from(from_w) - scale * f64::from(width)) / 2.0;
    let top = (f64::from(from_h) - scale * f64::from(height)) / 2.0;
    (0..height)
        .flat_map(|y| (0..width).map(move |x| (x, y)))
        .flat_map(|(x, y)| {
            let (x, y) = (f64::from(x), f64::from(y));
            average(
                image,
                (left + x * scale, left + (x + 1.0) * scale),
                (top + y * scale, top + (y + 1.0) * scale),
            )
        })
        .collect()
}

/// The colour of the part of `image` between these points, across and down:
/// each pixel by how much of it is there and how opaque it is.
fn average(image: &RgbaImage, across: (f64, f64), down: (f64, f64)) -> [u8; 4] {
    let covered = |at: u32, (from, to): (f64, f64)| {
        let at = f64::from(at);
        (to.min(at + 1.0) - from.max(at)).max(0.0)
    };
    let range = |(from, to): (f64, f64), most: u32| {
        let from = (from.floor().max(0.0) as u32).min(most);
        from..(to.ceil().max(0.0) as u32).min(most)
    };
    let (mut sums, mut opaque) = ([0.0; 3], 0.0);
    for y in range(down, image.height()) {
        for x in range(across, image.width()) {
            let Some([r, g, b, a]) = image.pixel(x, y) else {
                continue;
            };
            let weight = covered(x, across) * covered(y, down) * f64::from(a) / 255.0;
            opaque += weight;
            for (sum, colour) in sums.iter_mut().zip([r, g, b]) {
                *sum += weight * f64::from(colour);
            }
        }
    }
    if opaque <= 0.0 {
        return [0; 4];
    }
    let whole = (across.1 - across.0) * (down.1 - down.0);
    let [r, g, b] = sums.map(|sum| (sum / opaque).round() as u8);
    [r, g, b, (opaque / whole * 255.0).round() as u8]
}

/// The picture of guild `id`'s mark among the interface's.
pub(crate) fn picture_name(id: u32) -> String {
    format!("@mark{id}")
}

/// The marks as pictures: those to upload before the interface is drawn.
#[derive(Default)]
pub(crate) struct MarkPictures {
    /// The mark each guild's picture shows, and its place among the images.
    shown: BTreeMap<u32, (Arc<[u8]>, u32)>,
    /// The marks of the windows, by their pictures' names, likewise.
    windows: BTreeMap<&'static str, (Arc<[u8]>, u32)>,
    /// How many places were given.
    places: u32,
    waiting: BTreeMap<u32, Arc<[u8]>>,
}

impl MarkPictures {
    /// Has a picture for the mark of each of `guilds`, as it is now.
    pub fn follow(&mut self, ui: &mut Ui, guilds: &BTreeMap<u32, KnownGuild>) {
        for (id, guild) in guilds {
            let Some(mark) = &guild.mark else {
                continue;
            };
            let before = self.shown.get(id);
            if before.is_some_and(|(shown, _)| Arc::ptr_eq(shown, mark)) {
                continue;
            }
            let place = before.map_or(self.places, |(_, place)| *place);
            self.show(ui, &picture_name(*id), mark, place);
            self.shown.insert(*id, (Arc::clone(mark), place));
        }
    }

    /// Has picture `name`, a window's, show `mark`.
    pub fn set(&mut self, ui: &mut Ui, name: &'static str, mark: &Arc<[u8]>) {
        let before = self.windows.get(name);
        if before.is_some_and(|(shown, _)| Arc::ptr_eq(shown, mark)) {
            return;
        }
        let place = before.map_or(self.places, |(_, place)| *place);
        self.show(ui, name, mark, place);
        self.windows.insert(name, (Arc::clone(mark), place));
    }

    fn show(&mut self, ui: &mut Ui, name: &str, mark: &Arc<[u8]>, place: u32) {
        self.places = self.places.max(place + 1);
        let sprite = Sprite {
            image: ImageId(FIRST_IMAGE + place),
            uv: Rect::new(0.0, 0.0, 1.0, 1.0),
            size: (GUILD_MARK.0 as f32, GUILD_MARK.1 as f32),
        };
        ui.set_sprite(name, sprite);
        self.waiting.insert(place, Arc::clone(mark));
    }

    /// Has all of them uploaded again: the interface is drawn by another
    /// GPU than before.
    pub fn again(&mut self) {
        let all = self.shown.values().chain(self.windows.values());
        self.waiting = all
            .map(|(mark, place)| (*place, Arc::clone(mark)))
            .collect();
    }

    /// The pictures to upload since the last call.
    pub fn take(&mut self) -> Vec<(ImageId, RgbaImage)> {
        std::mem::take(&mut self.waiting)
            .into_iter()
            .filter_map(|(place, mark)| {
                let (width, height) = GUILD_MARK;
                let image = RgbaImage::from_pixels(width, height, mark.to_vec())?;
                Some((ImageId(FIRST_IMAGE + place), image))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use m2_core::is_mark;
    use m2_ui::{Fonts, Skins};

    use super::*;

    fn image(width: u32, height: u32, pixel: impl Fn(u32, u32) -> [u8; 4]) -> RgbaImage {
        let pixels = (0..height)
            .flat_map(|y| (0..width).map(move |x| (x, y)))
            .flat_map(|(x, y)| pixel(x, y))
            .collect();
        RgbaImage::from_pixels(width, height, pixels).unwrap()
    }

    fn at(mark: &[u8], x: usize, y: usize) -> [u8; 4] {
        let at = (y * 16 + x) * 4;
        mark[at..at + 4].try_into().unwrap()
    }

    #[test]
    fn a_picture_as_large_as_a_mark_stays_as_it_is() {
        let pixel = |x: u32, y: u32| [x as u8 * 9, y as u8 * 20, 77, 255];
        let picture = image(16, 12, pixel);
        assert_eq!(mark(&picture), picture.pixels());
        // See-through ones are so, whatever colour they had.
        let holes = image(16, 12, |x, _| [200, 100, 50, if x < 8 { 0 } else { 255 }]);
        let made = mark(&holes);
        assert_eq!(
            (at(&made, 0, 0), at(&made, 8, 0)),
            ([0; 4], [200, 100, 50, 255])
        );
    }

    #[test]
    fn others_are_fitted_in() {
        // Four times as large, in four by four blocks of two colours.
        let blocks = image(64, 48, |x, _| {
            if x / 4 % 2 == 0 {
                [255, 0, 0, 255]
            } else {
                [0, 0, 255, 255]
            }
        });
        let made = mark(&blocks);
        assert!(is_mark(&made));
        assert_eq!(at(&made, 0, 5), [255, 0, 0, 255]);
        assert_eq!(at(&made, 1, 5), [0, 0, 255, 255]);
        // A square one keeps its sides: 12 of the 16 across, in the middle.
        let square = mark(&image(100, 100, |_, _| [9, 8, 7, 255]));
        assert_eq!((at(&square, 1, 0), at(&square, 14, 11)), ([0; 4], [0; 4]));
        assert_eq!(
            (at(&square, 2, 0), at(&square, 13, 11)),
            ([9, 8, 7, 255], [9, 8, 7, 255])
        );
        // Smaller ones are drawn larger, a single pixel too.
        let one = mark(&image(1, 1, |_, _| [1, 2, 3, 255]));
        assert_eq!(at(&one, 8, 6), [1, 2, 3, 255]);
        // Half of it covered is half as opaque, in the same colour.
        let faint = mark(&image(32, 24, |x, _| {
            [40, 50, 60, if x % 2 == 0 { 255 } else { 0 }]
        }));
        assert_eq!(at(&faint, 3, 3), [40, 50, 60, 128]);
    }

    #[test]
    fn the_folders_pictures_are_listed_and_read() {
        let dir = std::env::temp_dir().join(format!("openm2-marks-{}", std::process::id()));
        let folder = MarkFolder(Some(dir.join("new").join(FOLDER)));
        assert_eq!(folder.list().unwrap(), Vec::<String>::new());
        let path = |name: &str| folder.0.as_ref().unwrap().join(name);
        let red = image(16, 12, |_, _| [200, 10, 10, 255]);
        std::fs::write(path("2.png"), m2_render::png::encode(&red).unwrap()).unwrap();
        for name in ["10.JPG", "b.tga", "notes.txt", "B2.jpeg", "png"] {
            std::fs::write(path(name), b"no picture").unwrap();
        }
        let listed = ["2.png", "10.JPG", "B2.jpeg", "b.tga"];
        assert_eq!(folder.list().unwrap(), listed);
        assert_eq!(folder.read("2.png").unwrap(), red.pixels());
        for name in ["10.JPG", "b.tga", "none.png"] {
            assert!(folder.read(name).is_err(), "{name}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
        // In a page there is no folder.
        assert!(MarkFolder::default().list().unwrap().is_empty());
        assert!(MarkFolder::default().read("2.png").is_err());
    }

    #[test]
    fn each_mark_is_uploaded_once() {
        let skins = Skins::parse(crate::interface::SKIN).unwrap();
        let mut ui = Ui::new(skins, Fonts::empty());
        let mut pictures = MarkPictures::default();
        let known = |byte: u8| KnownGuild {
            name: "G".to_owned(),
            mark: Some(vec![byte; 768].into()),
        };
        let mut guilds = BTreeMap::from([(7, known(1)), (9, known(2))]);
        guilds.insert(
            8,
            KnownGuild {
                name: "H".to_owned(),
                mark: None,
            },
        );
        pictures.follow(&mut ui, &guilds);
        pictures.set(&mut ui, "@guild_mark", guilds[&7].mark.as_ref().unwrap());
        let ids = |taken: Vec<(ImageId, RgbaImage)>| -> Vec<u32> {
            taken.iter().map(|(id, _)| id.0 - FIRST_IMAGE).collect()
        };
        assert_eq!(ids(pictures.take()), [0, 1, 2]);
        // The same marks again, of a copy of the world: nothing.
        pictures.follow(&mut ui, &guilds.clone());
        pictures.set(&mut ui, "@guild_mark", guilds[&7].mark.as_ref().unwrap());
        assert!(pictures.take().is_empty());
        // Another one goes where the old one was.
        guilds.insert(9, known(3));
        pictures.follow(&mut ui, &guilds);
        let taken = pictures.take();
        assert_eq!(taken[0].1.pixels()[0], 3);
        assert_eq!(ids(taken), [1]);
        // All of them, as they are now, for another GPU.
        pictures.again();
        let taken = pictures.take();
        assert_eq!(taken[1].1.pixels()[0], 3);
        assert_eq!(ids(taken), [0, 1, 2]);
    }
}
