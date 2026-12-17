//! The picked files, read a block at a time (`import_worker`). In a page,
//! each read of a picked file is a trip to the browser, which costs about
//! as much for a few bytes as for a megabyte, and the import reads its
//! client's archives a file at a time, a header and then the rest. So a
//! read is answered from whole blocks of [`BLOCK`] bytes, a run of missing
//! ones read at once, and kept: the blocks used longest ago are forgotten
//! first, beyond a number of bytes. Plain Rust, tested on any system.

use std::collections::HashMap;
use std::io;
use std::ops::Range;

/// The bytes of a block: the last of a file may be shorter.
pub const BLOCK: u64 = 1 << 20;

/// Blocks of files read so far, by file number and place.
#[derive(Debug)]
pub struct Blocks {
    kept: HashMap<(usize, u64), (Vec<u8>, u64)>,
    bytes: usize,
    /// The most bytes kept.
    most: usize,
    /// Counts the uses, for which was used longest ago.
    uses: u64,
    reads: u64,
}

impl Blocks {
    /// Keeps at most `most` bytes of blocks between reads.
    pub fn new(most: usize) -> Self {
        Self {
            kept: HashMap::new(),
            bytes: 0,
            most,
            uses: 0,
            reads: 0,
        }
    }

    /// Fills `buffer` with the bytes at `offset` of the file `file`, of
    /// `size` bytes, reading the blocks it lacks with `read`, which gives
    /// the bytes of the file in a range. An error if the bytes go past the
    /// file's end, or `read` fails or gives fewer bytes.
    pub fn read_at(
        &mut self,
        file: usize,
        size: u64,
        offset: u64,
        buffer: &mut [u8],
        mut read: impl FnMut(Range<u64>) -> io::Result<Vec<u8>>,
    ) -> io::Result<()> {
        let end = offset
            .checked_add(buffer.len() as u64)
            .filter(|end| *end <= size)
            .ok_or_else(|| io::Error::from(io::ErrorKind::UnexpectedEof))?;
        if buffer.is_empty() {
            return Ok(());
        }
        let (first, last) = (offset / BLOCK, (end - 1) / BLOCK);
        let mut block = first;
        while block <= last {
            self.uses += 1;
            if let Some((bytes, used)) = self.kept.get_mut(&(file, block)) {
                *used = self.uses;
                copy(bytes, block, offset, buffer)?;
                block += 1;
                continue;
            }
            // The run of missing blocks from here, read at once.
            let mut run = block;
            while run < last && !self.kept.contains_key(&(file, run + 1)) {
                run += 1;
            }
            let range = block * BLOCK..size.min((run + 1) * BLOCK);
            let bytes = read(range.clone())?;
            self.reads += 1;
            if bytes.len() as u64 != range.end - range.start {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            for (part, chunk) in (block..=run).zip(bytes.chunks(BLOCK as usize)) {
                copy(chunk, part, offset, buffer)?;
                self.keep(file, part, chunk.to_vec());
            }
            block = run + 1;
        }
        self.forget();
        Ok(())
    }

    /// The reads of the files so far: a run of blocks counts once.
    pub fn reads(&self) -> u64 {
        self.reads
    }

    /// The bytes of blocks kept.
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    fn keep(&mut self, file: usize, block: u64, bytes: Vec<u8>) {
        self.bytes += bytes.len();
        if let Some((old, _)) = self.kept.insert((file, block), (bytes, self.uses)) {
            self.bytes -= old.len();
        }
    }

    /// Forgets the blocks used longest ago while more than the most are
    /// kept.
    fn forget(&mut self) {
        while self.bytes > self.most {
            let oldest = self
                .kept
                .iter()
                .min_by_key(|(_, (_, used))| *used)
                .map(|(key, _)| *key);
            let Some(key) = oldest else {
                return;
            };
            if let Some((bytes, _)) = self.kept.remove(&key) {
                self.bytes -= bytes.len();
            }
        }
    }
}

/// Copies what the block `block` (its bytes `bytes`) holds of the read at
/// `offset` into `buffer`.
fn copy(bytes: &[u8], block: u64, offset: u64, buffer: &mut [u8]) -> io::Result<()> {
    let start = block * BLOCK;
    let from = offset.max(start);
    let to = (offset + buffer.len() as u64).min(start + bytes.len() as u64);
    if from >= to {
        return Ok(());
    }
    let short = || io::Error::from(io::ErrorKind::UnexpectedEof);
    let source = bytes
        .get((from - start) as usize..(to - start) as usize)
        .ok_or_else(short)?;
    buffer
        .get_mut((from - offset) as usize..(to - offset) as usize)
        .ok_or_else(short)?
        .copy_from_slice(source);
    Ok(())
}
