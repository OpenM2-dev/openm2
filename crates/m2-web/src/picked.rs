//! The files of a folder the player picked in the page (`<input
//! webkitdirectory>`), by the paths the disk would give them: the picked
//! folder's name, then the path in it (`client/pack/x.eix`), as the
//! browser gives each file's `webkitRelativePath`. Names are found in any
//! case, as on Windows, where clients come from. Plain Rust, tested on any
//! system; the page's reading of the files themselves is in `import_worker`.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

/// A picked folder's files, each with what reads it (`F`).
#[derive(Debug)]
pub struct Picked<F> {
    /// The picked folder, as its files' paths begin.
    root: Option<PathBuf>,
    /// The files, by their paths in lower case.
    files: BTreeMap<String, F>,
    /// What each folder holds, files and folders, by its path in lower
    /// case: their paths as the browser gave them, by theirs in lower case.
    folders: BTreeMap<String, BTreeMap<String, PathBuf>>,
}

impl<F> Picked<F> {
    /// The files `(path, what reads it)` of a picked folder, paths with `/`
    /// between folders. The first of two paths alike but for case wins,
    /// and paths that aren't plain (`..`, empty names) are left out.
    pub fn new(files: impl IntoIterator<Item = (String, F)>) -> Self {
        let mut picked = Self {
            root: None,
            files: BTreeMap::new(),
            folders: BTreeMap::new(),
        };
        for (path, file) in files {
            let parts: Vec<&str> = path.split('/').collect();
            if parts.len() < 2
                || parts
                    .iter()
                    .any(|p| p.is_empty() || *p == "." || *p == "..")
            {
                continue;
            }
            let full: PathBuf = parts.iter().collect();
            let name = key(&full);
            if picked.files.contains_key(&name) {
                continue;
            }
            if picked.root.is_none() {
                picked.root = parts.first().map(PathBuf::from);
            }
            // Each folder on the way holds the next part.
            let mut folder = PathBuf::new();
            for part in &parts {
                let child = folder.join(part);
                if folder.as_os_str().is_empty() {
                    folder = child;
                    continue;
                }
                picked
                    .folders
                    .entry(key(&folder))
                    .or_default()
                    .entry(key(&child))
                    .or_insert_with(|| child.clone());
                folder = child;
            }
            picked.files.insert(name, file);
        }
        picked
    }

    /// The picked folder, as its files' paths begin; none if it held no
    /// file.
    pub fn root(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    /// What reads the file at `path`, in any case.
    pub fn get(&self, path: &Path) -> Option<&F> {
        self.files.get(&key(path))
    }

    /// True if `path` is a file.
    pub fn is_file(&self, path: &Path) -> bool {
        self.files.contains_key(&key(path))
    }

    /// What the folder `dir` holds, files and folders, by their paths;
    /// none if it is no folder.
    pub fn list(&self, dir: &Path) -> Option<Vec<PathBuf>> {
        self.folders
            .get(&key(dir))
            .map(|held| held.values().cloned().collect())
    }

    /// Every file, with what reads it.
    pub fn files(&self) -> impl Iterator<Item = &F> {
        self.files.values()
    }
}

/// A path's parts in lower case, with `/` between them.
fn key(path: &Path) -> String {
    let parts: Vec<String> = path
        .components()
        .filter_map(|part| match part {
            Component::Normal(name) => Some(name.to_string_lossy().to_lowercase()),
            _ => None,
        })
        .collect();
    parts.join("/")
}
