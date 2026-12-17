//! The files a page keeps of those it read, for the game to ask for again
//! (`late_store`): the files used last first, up to a number of bytes,
//! except that a file read or used lately stays whatever the bytes, so
//! that what needs many files at once gets them all.

use std::collections::HashMap;

/// Files kept, by path, each with when it was read or used last.
#[derive(Debug)]
pub struct Kept {
    files: HashMap<String, (Vec<u8>, f64)>,
    bytes: usize,
    /// The most bytes kept, beyond the fresh files.
    most: usize,
    /// How long a file read or used stays, whatever the bytes.
    fresh: f64,
}

impl Kept {
    /// Keeps at most `most` bytes, beyond the files read or used in the
    /// last `fresh` (in the clock's units: a page's are milliseconds).
    pub fn new(most: usize, fresh: f64) -> Self {
        Self {
            files: HashMap::new(),
            bytes: 0,
            most,
            fresh,
        }
    }

    /// The file at `path`, used at `now`; none if it is not kept.
    pub fn get(&mut self, path: &str, now: f64) -> Option<Vec<u8>> {
        let (bytes, used) = self.files.get_mut(path)?;
        *used = now;
        Some(bytes.clone())
    }

    /// Keeps `bytes`, read at `now`, as the file at `path`; then forgets
    /// the files used longest ago, none of them fresh, while it keeps more
    /// than its most.
    pub fn keep(&mut self, path: String, bytes: Vec<u8>, now: f64) {
        self.bytes += bytes.len();
        if let Some((old, _)) = self.files.insert(path, (bytes, now)) {
            self.bytes -= old.len();
        }
        while self.bytes > self.most {
            let oldest = self
                .files
                .iter()
                .map(|(path, (_, used))| (path, *used))
                .min_by(|a, b| a.1.total_cmp(&b.1));
            let Some((path, used)) = oldest else {
                return;
            };
            if now - used < self.fresh {
                return;
            }
            let path = path.clone();
            if let Some((bytes, _)) = self.files.remove(&path) {
                self.bytes -= bytes.len();
            }
        }
    }

    /// The bytes kept.
    pub fn bytes(&self) -> usize {
        self.bytes
    }
}
