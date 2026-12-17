//! Local saves (`docs/specs/update.md`, "Local saves"): worlds on the
//! player's own machine, each a folder of `saves/` in the install folder.
//! The version's `openm2-server serve --save` keeps the world there
//! (`world.json`, its key in `tls/`); the launcher's own `save.toml` tells
//! a save's folder from any other. Updates never touch them and channels
//! never carry them. A save's name, its row and the list's order follow a
//! world list's rules (`m2_launcher_ui::worlds`), as a page's worlds do.

use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use m2_launcher_ui::worlds;
use serde::Deserialize;

use crate::settings::read_small;

/// The folder of the saves, in the install folder.
pub const SAVES: &str = "saves";
/// The launcher's file in a save's folder.
pub const SAVE_FILE: &str = "save.toml";
/// What the save's server wrote the last time it ran.
pub const SERVER_LOG: &str = "server.log";

/// `save.toml`'s format.
const FORMAT: u32 = 1;
/// The server's files in a save's folder (`docs/specs/server/storage.md`,
/// "In a save folder"): the launcher only reads when the world last
/// changed, and takes the lock before deleting it.
const WORLD_FILE: &str = "world.json";
const LOCK_FILE: &str = "world.lock";
/// What a save's folder is renamed to while it is deleted: a name with a
/// dot is no save's, so it is out of the list at once, whole.
const DELETING: &str = ".deleting";
/// The most entries of `saves/` looked at.
const MAX_ENTRIES: usize = 4_096;

/// A local save.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Save {
    /// Its name: its folder's.
    pub name: String,
    /// Its folder.
    pub folder: PathBuf,
    /// When its world last changed; none before its first game.
    pub played: Option<SystemTime>,
}

impl Save {
    /// What its row says beside its name.
    pub fn detail(&self) -> String {
        worlds::detail(self.played_seconds())
    }

    /// When its world last changed, in seconds since 1970.
    fn played_seconds(&self) -> Option<i64> {
        self.played.map(|played| {
            let seconds = played
                .duration_since(UNIX_EPOCH)
                .map_or(0, |since| since.as_secs());
            i64::try_from(seconds).unwrap_or(i64::MAX)
        })
    }
}

/// `save.toml`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SaveFile {
    format: u32,
}

/// The saves in `root`'s `saves/`, in the list's order: the last played
/// first, then those never played, by name. A folder without a
/// `save.toml` that reads, or whose name a save can't have, is no save.
pub fn list(root: &Path) -> Result<Vec<Save>> {
    let folder = root.join(SAVES);
    let entries = match fs::read_dir(&folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error).with_context(|| format!("reading {}", folder.display())),
    };
    let mut saves = Vec::new();
    for entry in entries.take(MAX_ENTRIES) {
        let entry = entry.with_context(|| format!("reading {}", folder.display()))?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        let path = entry.path();
        if !path.is_dir() || !worlds::is_name(&name) {
            continue;
        }
        let made = read_small(&path.join(SAVE_FILE))
            .ok()
            .flatten()
            .and_then(|text| toml::from_str::<SaveFile>(&text).ok())
            .is_some_and(|file| file.format == FORMAT);
        if !made {
            continue;
        }
        let played = fs::metadata(path.join(WORLD_FILE))
            .and_then(|metadata| metadata.modified())
            .ok();
        saves.push(Save {
            name,
            folder: path,
            played,
        });
    }
    worlds::sort(&mut saves, |save| {
        (save.name.as_str(), save.played_seconds())
    });
    Ok(saves)
}

/// Makes a new save named `typed` in `root`'s `saves/`: its folder and its
/// `save.toml`. The server makes its world the first time it runs on it.
pub fn create(root: &Path, typed: &str) -> Result<Save> {
    let saves = list(root)?;
    let others: Vec<&str> = saves.iter().map(|save| save.name.as_str()).collect();
    let name = match worlds::check_name(typed, &others) {
        Ok(name) => name,
        Err(why) => bail!("{why}"),
    };
    let parent = root.join(SAVES);
    fs::create_dir_all(&parent).with_context(|| format!("making {}", parent.display()))?;
    let folder = parent.join(&name);
    match fs::create_dir(&folder) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            bail!(
                "There is a folder named {name} in {} already",
                parent.display()
            );
        }
        Err(error) => {
            return Err(error).with_context(|| format!("making {}", folder.display()));
        }
    }
    let file = folder.join(SAVE_FILE);
    fs::write(&file, format!("format = {FORMAT}\n"))
        .with_context(|| format!("writing {}", file.display()))?;
    Ok(Save {
        name,
        folder,
        played: None,
    })
}

/// Deletes the save `name` in `root`'s `saves/`, one the list shows: its
/// folder, with its world and everything else in it. Not while a server
/// holds it (`world.lock`): the launcher takes the lock, and holds it until
/// the folder is renamed out of the list, so no server takes the save in
/// between (on Windows it lets go first, as a folder with a file of it open
/// can't be renamed there: a server that takes it meanwhile makes the
/// rename fail). So the save is there whole or gone: what can't be renamed
/// (a file of it open) is left as it was. Should deleting the renamed
/// folder fail, the save is out of the list, and deleting `name` again
/// finishes it.
pub fn remove(root: &Path, name: &str) -> Result<()> {
    let parent = root.join(SAVES);
    let gone = parent.join(format!("{name}{DELETING}"));
    if list(root)?.iter().any(|save| save.name == name) {
        let folder = parent.join(name);
        let Some(lock) = take_lock(&folder)? else {
            bail!("an openm2-server is playing it: close that game first");
        };
        if gone.exists() {
            // An earlier save of that name, not quite deleted.
            fs::remove_dir_all(&gone).with_context(|| format!("deleting {}", gone.display()))?;
        }
        if cfg!(windows) {
            drop(lock);
        }
        fs::rename(&folder, &gone).with_context(|| format!("moving {}", folder.display()))?;
    } else if !worlds::is_name(name) || !gone.is_dir() {
        bail!("There is no world named {name}");
    }
    fs::remove_dir_all(&gone).with_context(|| format!("deleting {}", gone.display()))
}

/// Takes the lock of the save in `folder` (`world.lock`, made as the server
/// makes it when the save was never played), held while the file is open;
/// `None` while a server holds it.
fn take_lock(folder: &Path) -> Result<Option<fs::File>> {
    let path = folder.join(LOCK_FILE);
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .with_context(|| format!("opening {}", path.display()))?;
    match lock.try_lock() {
        Ok(()) => Ok(Some(lock)),
        Err(fs::TryLockError::WouldBlock) => Ok(None),
        Err(fs::TryLockError::Error(error)) => {
            Err(error).with_context(|| format!("locking {}", path.display()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "openm2-launcher-saves-{name}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn saves_are_made_and_listed_the_last_played_first() {
        let root = root("list");
        assert!(list(&root).unwrap().is_empty(), "no saves/ yet");
        let first = create(&root, "Zeta").unwrap();
        assert_eq!(first.name, "Zeta");
        assert_eq!(first.folder, root.join(SAVES).join("Zeta"));
        assert_eq!(
            fs::read_to_string(first.folder.join(SAVE_FILE)).unwrap(),
            "format = 1\n"
        );
        create(&root, "  alpha ").unwrap();
        let played = create(&root, "Middle").unwrap();
        fs::write(played.folder.join(WORLD_FILE), "{}").unwrap();
        // Not saves: a file, a folder without save.toml, one whose
        // save.toml is another format's, one being deleted.
        fs::write(root.join(SAVES).join("notes"), "").unwrap();
        fs::create_dir_all(root.join(SAVES).join("other")).unwrap();
        fs::create_dir_all(root.join(SAVES).join("newer")).unwrap();
        fs::write(
            root.join(SAVES).join("newer").join(SAVE_FILE),
            "format = 2\n",
        )
        .unwrap();
        let deleting = root.join(SAVES).join("Old.deleting");
        fs::create_dir_all(&deleting).unwrap();
        fs::write(deleting.join(SAVE_FILE), "format = 1\n").unwrap();

        let saves = list(&root).unwrap();
        let names: Vec<&str> = saves.iter().map(|save| save.name.as_str()).collect();
        assert_eq!(names, ["Middle", "alpha", "Zeta"]);
        assert!(
            saves[0].detail().starts_with("last played 20"),
            "{}",
            saves[0].detail()
        );
        assert_eq!(saves[1].detail(), "new");

        let error = create(&root, "ZETA").unwrap_err();
        assert_eq!(error.to_string(), "There is a world named Zeta already");
        let error = create(&root, "other").unwrap_err();
        assert!(
            error
                .to_string()
                .starts_with("There is a folder named other in "),
            "{error}"
        );
        assert!(create(&root, "a/b").is_err());
        assert!(create(&root, "CON").is_err());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_save_is_deleted_whole_and_only_a_listed_one() {
        let root = root("remove");
        let save = create(&root, "Lume").unwrap();
        fs::create_dir_all(save.folder.join("tls")).unwrap();
        fs::write(save.folder.join("tls").join("key.pem"), "key").unwrap();
        fs::write(save.folder.join(WORLD_FILE), "{}").unwrap();
        create(&root, "Kept").unwrap();
        // Not saves the list shows: none of them is deleted.
        fs::create_dir_all(root.join(SAVES).join("other")).unwrap();
        for name in ["other", "Nobody", "..", "lume", ""] {
            let error = remove(&root, name).unwrap_err();
            assert_eq!(
                error.to_string(),
                format!("There is no world named {name}"),
                "{name:?}"
            );
        }
        assert!(root.join(SAVES).join("other").is_dir());

        // While a server holds it, it stays.
        let lock = fs::File::create(save.folder.join(LOCK_FILE)).unwrap();
        lock.try_lock().unwrap();
        let error = remove(&root, "Lume").unwrap_err();
        assert!(
            error.to_string().contains("close that game first"),
            "{error}"
        );
        assert!(save.folder.join(WORLD_FILE).is_file());
        drop(lock);

        remove(&root, "Lume").unwrap();
        assert!(!save.folder.exists());
        assert!(!root.join(SAVES).join("Lume.deleting").exists());
        let names: Vec<String> = list(&root)
            .unwrap()
            .into_iter()
            .map(|save| save.name)
            .collect();
        assert_eq!(names, ["Kept"]);

        // A delete that stopped part-way is finished by deleting it again,
        // and doesn't stand in the way of a new one.
        let left = root.join(SAVES).join("Kept.deleting");
        fs::create_dir_all(left.join("tls")).unwrap();
        remove(&root, "Kept").unwrap();
        assert!(!left.exists() && list(&root).unwrap().is_empty());
        fs::create_dir_all(&left).unwrap();
        remove(&root, "Kept").unwrap();
        assert!(!left.exists());
        assert_eq!(
            remove(&root, "Kept").unwrap_err().to_string(),
            "There is no world named Kept"
        );
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_rows_date() {
        let save = Save {
            name: "x".to_owned(),
            folder: PathBuf::new(),
            played: Some(UNIX_EPOCH + std::time::Duration::from_secs(1_795_000_000)),
        };
        assert_eq!(save.detail(), "last played 2026-11-18");
        let new = Save {
            played: None,
            ..save
        };
        assert_eq!(new.detail(), "new");
    }
}
