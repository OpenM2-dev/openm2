//! Accounts and characters in one file of a save's folder
//! (`docs/specs/server/storage.md`, "In a save folder"): the store in
//! memory's data and rules, written whole to `world.json` after every
//! change, so a save needs no database. For a server on the player's own
//! machine; one server holds a save at a time (`world.lock`).
//!
//! A write goes to `world.json.tmp`, is synced to the disk, then renamed
//! over `world.json`, so the file is always one whole save or the one
//! before. A write that fails changes nothing: the request answers an
//! error, and what is in memory stays what is on disk.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use m2_server_core::{
    AccountId, Character, CreateRefusal, Economy, Placement, StoreAnswer, StoreError, StoreRequest,
    StoredGuild,
};
use thiserror::Error;

use super::memory::MemoryData;
use super::world::{FORMAT, LOCK_FILE, MAX_SIZE, ParseError, TEMP_FILE, WORLD_FILE, parse};

/// Why a save's folder could not be opened.
#[derive(Debug, Error)]
pub enum SaveError {
    /// The folder or a file in it could not be read or made.
    #[error("the save {}: {source}", path.display())]
    Io {
        /// What.
        path: PathBuf,
        /// What happened.
        source: io::Error,
    },
    /// Another server runs on it.
    #[error("another openm2-server holds the save {}", path.display())]
    Held {
        /// Its folder.
        path: PathBuf,
    },
    /// Its file is larger than any save.
    #[error("the save {} is larger than 64 MiB", path.display())]
    TooLarge {
        /// The file.
        path: PathBuf,
    },
    /// Its file was written by a newer server.
    #[error("the save {} has format {format}, newer than this openm2-server's {FORMAT}", path.display())]
    Newer {
        /// The file.
        path: PathBuf,
        /// Its format.
        format: u32,
    },
    /// Its file is not a save, or breaks a rule.
    #[error("the save {} is damaged: {why}", path.display())]
    Damaged {
        /// The file.
        path: PathBuf,
        /// What is wrong.
        why: String,
    },
}

/// Accounts and characters in a save's folder.
#[derive(Debug, Clone)]
pub struct FileStore {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Inner {
    folder: PathBuf,
    /// What is on disk, and so what is answered from.
    data: tokio::sync::Mutex<MemoryData>,
    /// Held while the store lives: another server can't take the save.
    _lock: File,
}

impl FileStore {
    /// Opens the save in `folder`, making the folder if there is none:
    /// takes its lock, then reads `world.json` (an empty world without
    /// one).
    pub fn open(folder: &Path) -> Result<Self, SaveError> {
        let io = |path: &Path| {
            let path = path.to_owned();
            move |source| SaveError::Io { path, source }
        };
        fs::create_dir_all(folder).map_err(io(folder))?;
        let lock_path = folder.join(LOCK_FILE);
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(&lock_path)
            .map_err(io(&lock_path))?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(fs::TryLockError::WouldBlock) => {
                return Err(SaveError::Held {
                    path: folder.to_owned(),
                });
            }
            Err(fs::TryLockError::Error(source)) => {
                return Err(SaveError::Io {
                    path: lock_path,
                    source,
                });
            }
        }
        // A write that never finished: the file before it still stands.
        let temp = folder.join(TEMP_FILE);
        match fs::remove_file(&temp) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(source) => return Err(SaveError::Io { path: temp, source }),
        }
        let data = read(&folder.join(WORLD_FILE))?;
        Ok(Self {
            inner: Arc::new(Inner {
                folder: folder.to_owned(),
                data: tokio::sync::Mutex::new(data),
                _lock: lock,
            }),
        })
    }

    /// The folder it keeps.
    pub fn folder(&self) -> &Path {
        &self.inner.folder
    }

    /// The characters stored, with their accounts' numbers (for tests).
    pub async fn characters(&self) -> Vec<(AccountId, Character)> {
        self.inner
            .data
            .lock()
            .await
            .characters
            .values()
            .map(|(account, character)| (AccountId(*account), character.clone()))
            .collect()
    }

    /// The world's placements (Build mode), as the save keeps them, by
    /// number: the server starts with them.
    pub async fn placements(&self) -> Vec<Placement> {
        self.inner.data.lock().await.placements()
    }

    /// The world's own economy (Build mode), as the save keeps it.
    pub async fn economy(&self) -> Economy {
        self.inner.data.lock().await.economy()
    }

    /// The world's guilds, as the save keeps them, by number.
    pub async fn guilds(&self) -> Vec<StoredGuild> {
        self.inner.data.lock().await.guilds()
    }

    /// Carries out one request, in turn with the others: a change is
    /// written to disk before it is answered, and kept only when the write
    /// worked.
    pub(super) async fn handle(&self, request: StoreRequest) -> StoreAnswer {
        let mut data = self.inner.data.lock().await;
        let kind = Kind::of(&request);
        let mut next = data.clone();
        let answer = next.apply(request);
        if next == *data {
            return answer;
        }
        let failed = |error: &dyn std::fmt::Display| {
            tracing::error!(target: "m2_server", "the save {} could not be written: {error}", self.inner.folder.display());
            kind.failed(format!("the save could not be written: {error}"))
        };
        let bytes = match super::world::to_bytes(&next) {
            Ok(bytes) => bytes,
            Err(error) => return failed(&error),
        };
        let folder = self.inner.folder.clone();
        match tokio::task::spawn_blocking(move || write(&folder, &bytes)).await {
            Ok(Ok(())) => {
                *data = next;
                answer
            }
            Ok(Err(error)) => failed(&error),
            Err(error) => failed(&error),
        }
    }
}

/// What a request was, for the answer when its change could not be kept.
#[derive(Debug, Clone, Copy)]
enum Kind {
    Login,
    Load,
    Create,
    Save,
    Friendship,
    Guilds,
    Placements,
    Economy,
}

impl Kind {
    fn of(request: &StoreRequest) -> Self {
        match request {
            StoreRequest::IdentityLogin { .. } => Kind::Login,
            StoreRequest::LoadCharacters { .. } => Kind::Load,
            StoreRequest::CreateCharacter { .. } => Kind::Create,
            StoreRequest::SaveCharacter { .. } | StoreRequest::SaveTogether { .. } => Kind::Save,
            StoreRequest::AddFriendship { .. } | StoreRequest::RemoveFriendship { .. } => {
                Kind::Friendship
            }
            StoreRequest::SaveGuilds { .. } => Kind::Guilds,
            StoreRequest::SavePlacements { .. } => Kind::Placements,
            StoreRequest::SaveEconomy { .. } => Kind::Economy,
        }
    }

    /// The answer when the change could not be written.
    fn failed(self, why: String) -> StoreAnswer {
        match self {
            Kind::Login => StoreAnswer::LoginChecked(Err(StoreError(why))),
            Kind::Load => StoreAnswer::Characters(Err(StoreError(why))),
            Kind::Create => StoreAnswer::CharacterCreated(Err(CreateRefusal::Unavailable)),
            Kind::Save => StoreAnswer::Saved(Err(StoreError(why))),
            Kind::Friendship => StoreAnswer::FriendshipWritten(Err(StoreError(why))),
            Kind::Guilds => StoreAnswer::GuildsSaved(Err(StoreError(why))),
            Kind::Placements => StoreAnswer::PlacementsSaved(Err(StoreError(why))),
            Kind::Economy => StoreAnswer::EconomySaved(Err(StoreError(why))),
        }
    }
}

/// Writes `bytes` as the save in `folder`: the temporary file, synced,
/// renamed over the save.
fn write(folder: &Path, bytes: &[u8]) -> io::Result<()> {
    let temp = folder.join(TEMP_FILE);
    let path = folder.join(WORLD_FILE);
    let mut file = File::create(&temp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    rename(&temp, &path)?;
    #[cfg(unix)]
    File::open(folder)?.sync_all()?;
    Ok(())
}

/// Renames `from` over `to`. On Windows a program that has `to` open for a
/// moment (a virus scanner, an indexer) makes it fail: it is tried a few
/// times.
fn rename(from: &Path, to: &Path) -> io::Result<()> {
    let mut tries = 0;
    loop {
        match fs::rename(from, to) {
            Err(error)
                if cfg!(windows)
                    && tries < 10
                    && error.kind() == io::ErrorKind::PermissionDenied =>
            {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            other => return other,
        }
    }
}

/// The save in `path`; an empty world when there is no file.
fn read(path: &Path) -> Result<MemoryData, SaveError> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(MemoryData::default()),
        Err(source) => {
            return Err(SaveError::Io {
                path: path.to_owned(),
                source,
            });
        }
    };
    let mut bytes = Vec::new();
    file.take(MAX_SIZE + 1)
        .read_to_end(&mut bytes)
        .map_err(|source| SaveError::Io {
            path: path.to_owned(),
            source,
        })?;
    if bytes.len() as u64 > MAX_SIZE {
        return Err(SaveError::TooLarge {
            path: path.to_owned(),
        });
    }
    parse(&bytes).map_err(|error| match error {
        ParseError::Newer(format) => SaveError::Newer {
            path: path.to_owned(),
            format,
        },
        ParseError::Damaged(why) => SaveError::Damaged {
            path: path.to_owned(),
            why,
        },
    })
}
