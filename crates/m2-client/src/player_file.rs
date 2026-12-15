//! The player's own files, kept between games: their settings
//! (`settings.rs`) and their servers (`servers.rs`). The game reads and
//! writes each through a [`PlayerFile`], wherever it is kept: the
//! desktop's client keeps it on disk ([`DiskFile`]), and a web page can
//! keep it in the browser's storage.

use std::fmt;
use std::fs::File;
use std::io::Read as _;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};

/// The largest player's file read, in bytes, wherever it is kept.
pub const MAX_SIZE: u64 = 64 * 1024;

/// One of the player's files: a short text, kept between games. Shown, it
/// says where it is kept.
pub trait PlayerFile: fmt::Display {
    /// Its text; none when there is none yet.
    fn read(&self) -> Result<Option<String>>;

    /// Keeps `text` as its text, in place of what was there.
    fn write(&self, text: &str) -> Result<()>;
}

/// The player's files a game keeps; without one, what it would keep lasts
/// for the game.
#[derive(Default)]
pub struct PlayerFiles {
    /// Their settings.
    pub settings: Option<Box<dyn PlayerFile>>,
    /// Their servers, the Servers board's list.
    pub servers: Option<Box<dyn PlayerFile>>,
}

/// A file on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiskFile(pub PathBuf);

impl fmt::Display for DiskFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.display().fmt(f)
    }
}

impl PlayerFile for DiskFile {
    /// A file larger than 64 KiB is refused.
    fn read(&self) -> Result<Option<String>> {
        let file = match File::open(&self.0) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error).context("reading it"),
        };
        let mut text = String::new();
        file.take(MAX_SIZE + 1)
            .read_to_string(&mut text)
            .context("reading it")?;
        if text.len() as u64 > MAX_SIZE {
            bail!("it is larger than {} KiB", MAX_SIZE / 1024);
        }
        Ok(Some(text))
    }

    /// Through a file beside it (`.part` added to its name) renamed into
    /// place, making its folder if need be.
    fn write(&self, text: &str) -> Result<()> {
        let path = &self.0;
        if let Some(folder) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(folder)
                .with_context(|| format!("making {}", folder.display()))?;
        }
        let mut part = path.clone().into_os_string();
        part.push(".part");
        let part = PathBuf::from(part);
        std::fs::write(&part, text).with_context(|| format!("writing {}", part.display()))?;
        std::fs::rename(&part, path).with_context(|| format!("writing {}", path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_none_until_written_then_read_back_and_kept_small() {
        let dir = std::env::temp_dir().join(format!("openm2-player-file-{}", std::process::id()));
        let file = DiskFile(dir.join("new").join("settings.toml"));
        assert_eq!(file.read().unwrap(), None);
        file.write("format = 1\n").unwrap();
        assert_eq!(file.read().unwrap().as_deref(), Some("format = 1\n"));
        assert!(!dir.join("new").join("settings.toml.part").exists());
        file.write(&"#".repeat(MAX_SIZE as usize + 1)).unwrap();
        let error = file.read().unwrap_err().to_string();
        assert!(error.contains("larger than 64 KiB"), "{error}");
        assert_eq!(file.to_string(), file.0.display().to_string());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
