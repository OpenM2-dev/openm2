//! The picked files read a block at a time: the bytes asked for, whole
//! blocks read once, a run of them at once, the oldest forgotten.

use std::cell::RefCell;
use std::io;
use std::ops::Range;

use m2_web::blocks::{BLOCK, Blocks};

/// A file of `size` bytes, each the low byte of its place; and the ranges
/// read from it.
struct File {
    size: u64,
    reads: RefCell<Vec<Range<u64>>>,
}

impl File {
    fn new(size: u64) -> Self {
        Self {
            size,
            reads: RefCell::default(),
        }
    }

    fn read(&self, range: Range<u64>) -> io::Result<Vec<u8>> {
        self.reads.borrow_mut().push(range.clone());
        Ok(range.map(|at| at as u8).collect())
    }

    fn at(&self, blocks: &mut Blocks, offset: u64, len: usize) -> io::Result<Vec<u8>> {
        let mut buffer = vec![0; len];
        blocks.read_at(0, self.size, offset, &mut buffer, |range| self.read(range))?;
        Ok(buffer)
    }

    fn reads(&self) -> Vec<Range<u64>> {
        self.reads.take()
    }
}

fn expected(offset: u64, len: usize) -> Vec<u8> {
    (offset..offset + len as u64).map(|at| at as u8).collect()
}

#[test]
fn a_header_then_the_rest_is_one_read() {
    let file = File::new(3 * BLOCK + BLOCK / 2);
    let mut blocks = Blocks::new(64 << 20);
    assert_eq!(file.at(&mut blocks, 1000, 16).unwrap(), expected(1000, 16));
    assert_eq!(
        file.at(&mut blocks, 1000, 5000).unwrap(),
        expected(1000, 5000)
    );
    assert_eq!(file.reads(), vec![0..BLOCK]);
    assert_eq!(blocks.reads(), 1);
}

#[test]
fn a_run_of_missing_blocks_is_read_at_once() {
    let file = File::new(3 * BLOCK + BLOCK / 2);
    let mut blocks = Blocks::new(64 << 20);
    // The second block, then all of the file: the first block and the
    // last two are read, each run at once, the last block short.
    file.at(&mut blocks, BLOCK + 10, 10).unwrap();
    let whole = file
        .at(&mut blocks, 0, (3 * BLOCK + BLOCK / 2) as usize)
        .unwrap();
    assert_eq!(whole, expected(0, whole.len()));
    assert_eq!(
        file.reads(),
        vec![BLOCK..2 * BLOCK, 0..BLOCK, 2 * BLOCK..3 * BLOCK + BLOCK / 2]
    );
    assert_eq!(blocks.bytes() as u64, 3 * BLOCK + BLOCK / 2);
}

#[test]
fn a_read_across_two_blocks() {
    let file = File::new(2 * BLOCK);
    let mut blocks = Blocks::new(64 << 20);
    let at = BLOCK - 5;
    assert_eq!(file.at(&mut blocks, at, 10).unwrap(), expected(at, 10));
    assert_eq!(file.reads(), vec![0..2 * BLOCK]);
}

#[test]
fn the_blocks_used_longest_ago_are_forgotten() {
    let file = File::new(4 * BLOCK);
    let mut blocks = Blocks::new(2 * BLOCK as usize);
    for block in 0..3 {
        file.at(&mut blocks, block * BLOCK, 1).unwrap();
    }
    assert_eq!(blocks.bytes() as u64, 2 * BLOCK);
    file.reads();
    // The second and third are kept; the first is read again.
    file.at(&mut blocks, 2 * BLOCK + 7, 1).unwrap();
    file.at(&mut blocks, BLOCK + 7, 1).unwrap();
    assert!(file.reads().is_empty());
    file.at(&mut blocks, 7, 1).unwrap();
    assert_eq!(file.reads(), vec![0..BLOCK]);
}

#[test]
fn files_have_blocks_of_their_own() {
    let file = File::new(BLOCK);
    let mut blocks = Blocks::new(64 << 20);
    let mut buffer = [0; 4];
    blocks
        .read_at(0, BLOCK, 0, &mut buffer, |range| file.read(range))
        .unwrap();
    blocks
        .read_at(1, BLOCK, 0, &mut buffer, |range| file.read(range))
        .unwrap();
    assert_eq!(file.reads(), vec![0..BLOCK, 0..BLOCK]);
}

#[test]
fn nothing_past_the_end_and_no_short_reads() {
    let file = File::new(100);
    let mut blocks = Blocks::new(64 << 20);
    let error = file.at(&mut blocks, 90, 11).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::UnexpectedEof);
    assert!(file.reads().is_empty(), "nothing is read past the end");
    assert!(file.at(&mut blocks, 100, 0).unwrap().is_empty());

    let mut buffer = [0; 10];
    let short = blocks.read_at(1, 100, 0, &mut buffer, |_| Ok(vec![0; 50]));
    assert_eq!(short.unwrap_err().kind(), io::ErrorKind::UnexpectedEof);
    let failed = blocks.read_at(1, 100, 0, &mut buffer, |_| {
        Err(io::Error::other("the browser said no"))
    });
    assert_eq!(failed.unwrap_err().to_string(), "the browser said no");
}
