//! The browser's import in bundles: the files back to back in the order
//! they come, a bundle full at its size, and an index that says where each
//! is, which doesn't read when it is cut short.

use m2_web::bundles::{Bundler, Index, Place, bundle_name};

/// A file's bytes, back from the bundles by its place in the index.
fn read<'a>(bundles: &'a [(u32, Vec<u8>)], index: &Index, path: &str) -> Option<&'a [u8]> {
    let Place {
        bundle,
        offset,
        size,
    } = index.get(path)?;
    let (_, bytes) = bundles.iter().find(|(number, _)| *number == bundle)?;
    bytes.get(offset as usize..(offset + size) as usize)
}

/// Three files of 4 bytes and an empty one, in bundles full at 6 bytes.
fn bundled() -> (Vec<(u32, Vec<u8>)>, Index) {
    let mut bundler = Bundler::new(6);
    let mut bundles = Vec::new();
    assert_eq!(bundler.add("a.toml", b"aaaa"), Ok(None));
    bundles.extend(bundler.add("b/c.png", b"bbbb").expect("added"));
    bundles.extend(bundler.add("b/d.glb", b"dddd").expect("added"));
    bundles.extend(bundler.add("e", b"").expect("added"));
    let (last, index) = bundler.finish();
    bundles.extend(last);
    (bundles, index)
}

/// A bundle ends with the file that fills it; the last holds what is left,
/// an empty file too; each file reads back from its place.
#[test]
fn files_go_back_to_back_until_a_bundle_is_full() {
    let (bundles, index) = bundled();
    assert_eq!(
        bundles,
        vec![(0, b"aaaabbbb".to_vec()), (1, b"dddd".to_vec())]
    );
    assert_eq!(index.len(), 4);
    let mut paths: Vec<&str> = index.paths().collect();
    paths.sort_unstable();
    assert_eq!(paths, ["a.toml", "b/c.png", "b/d.glb", "e"]);
    assert_eq!(
        index.get("b/c.png"),
        Some(Place {
            bundle: 0,
            offset: 4,
            size: 4
        })
    );
    assert_eq!(read(&bundles, &index, "a.toml"), Some(&b"aaaa"[..]));
    assert_eq!(read(&bundles, &index, "b/c.png"), Some(&b"bbbb"[..]));
    assert_eq!(read(&bundles, &index, "b/d.glb"), Some(&b"dddd"[..]));
    assert_eq!(read(&bundles, &index, "e"), Some(&b""[..]));
    assert_eq!(index.get("b"), None);
    assert_eq!(bundle_name(1), "bundle-1");
}

/// A path the import wrote before is refused, as a fresh folder on disk
/// would; nothing comes of an import that wrote nothing.
#[test]
fn a_path_is_written_once_and_nothing_makes_no_bundle() {
    let mut bundler = Bundler::new(6);
    assert_eq!(bundler.add("a", b"1"), Ok(None));
    assert_eq!(bundler.add("a", b"2"), Err("it exists already".to_owned()));
    let (last, index) = Bundler::new(6).finish();
    assert_eq!(last, None);
    assert!(index.is_empty());
    assert_eq!(Index::parse(&index.text()), Ok(index));
}

/// The index is a line per file, sorted by path, and reads back the same.
#[test]
fn the_index_reads_back() {
    let (_, index) = bundled();
    let text = index.text();
    assert_eq!(
        text,
        "openm2 import index 1\n\
         0 0 4 a.toml\n\
         0 4 4 b/c.png\n\
         1 0 4 b/d.glb\n\
         1 4 0 e\n\
         4 files\n"
    );
    assert_eq!(Index::parse(&text), Ok(index));
    // A name may hold spaces.
    let spaced = Index::parse("openm2 import index 1\n0 0 1 a b/c d\n1 files\n").expect("read");
    assert_eq!(spaced.get("a b/c d").map(|place| place.size), Some(1));
}

/// An index cut anywhere doesn't read, nor does one with another format,
/// a line that doesn't read, a path an asset folder may not have, a path
/// twice, or another number of files.
#[test]
fn an_index_cut_short_or_wrong_does_not_read() {
    let text = bundled().1.text();
    for end in 0..text.len() {
        let cut = text.get(..end).expect("ASCII");
        assert!(Index::parse(cut).is_err(), "{cut:?}");
    }
    for wrong in [
        "openm2 import index 2\n0 files\n",
        "openm2 import index 1\n0 0 a\n1 files\n",
        "openm2 import index 1\n0 x 1 a\n1 files\n",
        "openm2 import index 1\n0 18446744073709551615 1 a\n1 files\n",
        "openm2 import index 1\n0 0 1 ../a\n1 files\n",
        "openm2 import index 1\n0 0 1 a\n0 1 1 a\n2 files\n",
        "openm2 import index 1\n0 0 1 a\n2 files\n",
        "openm2 import index 1\n0 0 1 a\n1 files\n\n",
    ] {
        assert!(Index::parse(wrong).is_err(), "{wrong:?}");
    }
}
