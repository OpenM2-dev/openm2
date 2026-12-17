//! Where the client folder's files are read from: the disk ([`Disk`]), or
//! another place holding the same files, such as the files a web page was
//! given. The archives, `locale.cfg` and the music are read through a
//! [`ClientFiles`], by the paths the disk would give them
//! (`client/pack/x.eix`), so messages name them the same way everywhere.

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

use crate::error::AssetError;

/// A client folder's files, by the paths the disk would give them. Several
/// threads may read at once.
pub trait ClientFiles: Send + Sync {
    /// What the folder `dir` holds, files and folders, by their paths; an
    /// error when `dir` is no folder.
    fn list(&self, dir: &Path) -> io::Result<Vec<PathBuf>>;

    /// True if `path` is a file.
    fn is_file(&self, path: &Path) -> bool;

    /// The file at `path`, open to read anywhere in it.
    fn open(&self, path: &Path) -> io::Result<Box<dyn ClientFile>>;
}

/// An open file of the client.
pub trait ClientFile: Send + Sync {
    /// Its size in bytes.
    fn size(&self) -> u64;

    /// Fills `buffer` from `offset`; an error if the file ends first.
    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> io::Result<()>;
}

/// The client folder on disk.
#[derive(Debug, Clone, Copy, Default)]
pub struct Disk;

impl ClientFiles for Disk {
    fn list(&self, dir: &Path) -> io::Result<Vec<PathBuf>> {
        Ok(std::fs::read_dir(dir)?
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .collect())
    }

    fn is_file(&self, path: &Path) -> bool {
        path.is_file()
    }

    fn open(&self, path: &Path) -> io::Result<Box<dyn ClientFile>> {
        let file = File::open(path)?;
        let size = file.metadata()?.len();
        Ok(Box::new(DiskFile { file, size }))
    }
}

/// A file of the client on disk, read with positional reads, so several
/// threads can read it at once.
struct DiskFile {
    file: File,
    size: u64,
}

impl ClientFile for DiskFile {
    fn size(&self) -> u64 {
        self.size
    }

    fn read_at(&self, offset: u64, buffer: &mut [u8]) -> io::Result<()> {
        read_at(&self.file, offset, buffer)
    }
}

/// Reads the whole file at `path`, refusing files over `limit` bytes.
pub fn read_file(files: &dyn ClientFiles, path: &Path, limit: u64) -> Result<Vec<u8>, AssetError> {
    let file = files.open(path).map_err(AssetError::io(path))?;
    let size = file.size();
    if size > limit {
        return Err(AssetError::TooLarge {
            path: path.to_owned(),
            size,
            limit,
        });
    }
    let mut bytes = vec![0u8; size as usize];
    file.read_at(0, &mut bytes).map_err(AssetError::io(path))?;
    Ok(bytes)
}

/// Fills `buffer` from `offset` without moving a shared file cursor.
#[cfg(unix)]
fn read_at(file: &File, offset: u64, buffer: &mut [u8]) -> io::Result<()> {
    use std::os::unix::fs::FileExt;
    file.read_exact_at(buffer, offset)
}

/// Fills `buffer` from `offset` without moving a shared file cursor.
#[cfg(windows)]
fn read_at(file: &File, offset: u64, buffer: &mut [u8]) -> io::Result<()> {
    use std::os::windows::fs::FileExt;
    let mut done = 0;
    while let Some(rest) = buffer.get_mut(done..).filter(|rest| !rest.is_empty()) {
        let n = file.seek_read(rest, offset + done as u64)?;
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        done += n;
    }
    Ok(())
}

/// Fallback for other targets: a cloned handle and a seek.
#[cfg(not(any(unix, windows)))]
fn read_at(file: &File, offset: u64, buffer: &mut [u8]) -> io::Result<()> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = file.try_clone()?;
    file.seek(SeekFrom::Start(offset))?;
    file.read_exact(buffer)
}
