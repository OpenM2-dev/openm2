//! The browser's import kept in bundles (`import_worker`, `stored`). The
//! browser's storage takes a few milliseconds to make a file, however
//! small, about as long as to write megabytes into one. So the import's
//! files go back to back into bundles of about [`BUNDLE`] bytes,
//! `bundle-0`, `bundle-1` and on, in the order the import writes them. An
//! index, written last, says where each file is: its bundle, offset and
//! size, by its path in the asset folder. Plain Rust, tested on any
//! system.
//!
//! The index is text, one line per file, sorted by path:
//!
//! ```text
//! openm2 import index 1
//! 0 0 1834 actors/warrior.toml
//! 3 917 20480 maps/village/area.png
//! 2 files
//! ```
//!
//! An index cut short doesn't read: it ends with its number of files and
//! a line break.

use std::collections::HashMap;
use std::collections::hash_map::Entry;

use m2_assets::folder::check_path;

/// The bytes at which a bundle is full: it ends with the file that reaches
/// them.
pub const BUNDLE: usize = 16 << 20;

/// The index's name in the import's folder.
pub const INDEX: &str = "index";

/// The index's first line: its format.
const FORMAT: &str = "openm2 import index 1";

/// The name of bundle `number` in the import's folder.
pub fn bundle_name(number: u32) -> String {
    format!("bundle-{number}")
}

/// Where a file is: its bundle, and the place of its bytes there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Place {
    /// The bundle's number.
    pub bundle: u32,
    /// Where the file's bytes start in the bundle.
    pub offset: u64,
    /// How many bytes the file has.
    pub size: u64,
}

/// Where each file of an import is, by its path.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Index {
    places: HashMap<String, Place>,
}

impl Index {
    /// Where the file at `path` is; none if the import has no such file.
    pub fn get(&self, path: &str) -> Option<Place> {
        self.places.get(path).copied()
    }

    /// The paths of the files it lists, in no order.
    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.places.keys().map(String::as_str)
    }

    /// How many files it lists.
    pub fn len(&self) -> usize {
        self.places.len()
    }

    /// True if it lists no file.
    pub fn is_empty(&self) -> bool {
        self.places.is_empty()
    }

    /// The index as the import keeps it.
    pub fn text(&self) -> String {
        let mut files: Vec<(&String, &Place)> = self.places.iter().collect();
        files.sort_unstable_by_key(|(path, _)| *path);
        let mut text = format!("{FORMAT}\n");
        for (path, place) in files {
            let Place {
                bundle,
                offset,
                size,
            } = place;
            text.push_str(&format!("{bundle} {offset} {size} {path}\n"));
        }
        text.push_str(&format!("{} files\n", self.places.len()));
        text
    }

    /// Reads an index the import kept; why not, if it doesn't read.
    pub fn parse(text: &str) -> Result<Self, String> {
        let cut = "it is cut short";
        let body = text.strip_suffix('\n').ok_or(cut)?;
        let (lines, last) = body.rsplit_once('\n').ok_or(cut)?;
        let count: usize = last
            .strip_suffix(" files")
            .and_then(|count| count.parse().ok())
            .ok_or(cut)?;
        let mut lines = lines.split('\n');
        if lines.next() != Some(FORMAT) {
            return Err(format!("it doesn't start with `{FORMAT}`"));
        }
        let mut places = HashMap::with_capacity(count);
        for line in lines {
            let (place, path) = parse_line(line).ok_or_else(|| format!("`{line}` doesn't read"))?;
            check_path(path).map_err(|why| format!("{path}: {why}"))?;
            if places.insert(path.to_owned(), place).is_some() {
                return Err(format!("{path} is in it twice"));
            }
        }
        if places.len() != count {
            return Err(format!("it lists {} files, not {count}", places.len()));
        }
        Ok(Self { places })
    }
}

/// A file's line of the index: where it is, and its path.
fn parse_line(line: &str) -> Option<(Place, &str)> {
    let mut parts = line.splitn(4, ' ');
    let bundle = parts.next()?.parse().ok()?;
    let offset: u64 = parts.next()?.parse().ok()?;
    let size = parts.next()?.parse().ok()?;
    let path = parts.next()?;
    offset.checked_add(size)?;
    Some((
        Place {
            bundle,
            offset,
            size,
        },
        path,
    ))
}

/// Puts files into bundles in the order they come, and makes their index.
#[derive(Debug)]
pub struct Bundler {
    /// The bytes at which a bundle is full.
    full: usize,
    /// The bundle being filled: its number, bytes, and how many files.
    number: u32,
    bundle: Vec<u8>,
    files: usize,
    index: Index,
}

impl Bundler {
    /// Bundles full at `full` bytes ([`BUNDLE`] for the import).
    pub fn new(full: usize) -> Self {
        Self {
            full,
            number: 0,
            bundle: Vec::new(),
            files: 0,
            index: Index::default(),
        }
    }

    /// Adds the file at `path` to the bundle being filled; that bundle, with
    /// its number, if the file filled it. A path added before is refused.
    pub fn add(&mut self, path: &str, bytes: &[u8]) -> Result<Option<(u32, Vec<u8>)>, String> {
        match self.index.places.entry(path.to_owned()) {
            Entry::Occupied(_) => return Err("it exists already".to_owned()),
            Entry::Vacant(place) => place.insert(Place {
                bundle: self.number,
                offset: self.bundle.len() as u64,
                size: bytes.len() as u64,
            }),
        };
        self.bundle.extend_from_slice(bytes);
        self.files += 1;
        Ok((self.bundle.len() >= self.full).then(|| self.take()))
    }

    /// The last bundle, if any file is in it, and the index of every file.
    pub fn finish(mut self) -> (Option<(u32, Vec<u8>)>, Index) {
        let last = (self.files > 0).then(|| self.take());
        (last, self.index)
    }

    /// The bundle being filled, with its number; the next is begun.
    fn take(&mut self) -> (u32, Vec<u8>) {
        let number = self.number;
        self.number += 1;
        self.files = 0;
        (number, std::mem::take(&mut self.bundle))
    }
}
