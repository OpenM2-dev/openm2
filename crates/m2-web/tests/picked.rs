//! A picked folder's files, found as the import asks for them: by the paths
//! the disk would give them, in any case.

use std::path::{Path, PathBuf};

use m2_web::picked::Picked;

fn picked() -> Picked<u32> {
    Picked::new([
        ("Client/pack/Index".to_owned(), 1),
        ("Client/pack/ETC.eix".to_owned(), 2),
        ("Client/pack/ETC.EPK".to_owned(), 3),
        ("Client/BGM/login_window.mp3".to_owned(), 4),
        ("Client/locale.cfg".to_owned(), 5),
        // The same file again, in another case: the first stays.
        ("Client/LOCALE.CFG".to_owned(), 6),
        // Not plain paths: left out.
        ("Client/../keys.toml".to_owned(), 7),
        ("Client//x".to_owned(), 8),
        ("lonely".to_owned(), 9),
    ])
}

fn path(text: &str) -> PathBuf {
    text.split('/').collect()
}

#[test]
fn files_are_found_in_any_case_under_the_picked_folder() {
    let picked = picked();
    assert_eq!(picked.root(), Some(Path::new("Client")));
    assert_eq!(picked.get(&path("Client/pack/etc.eix")), Some(&2));
    assert_eq!(picked.get(&path("client/PACK/etc.epk")), Some(&3));
    assert_eq!(picked.get(&path("Client/locale.cfg")), Some(&5));
    assert!(picked.is_file(&path("Client/bgm/LOGIN_WINDOW.MP3")));
    assert!(!picked.is_file(&path("Client/pack")), "a folder is no file");
    assert!(!picked.is_file(&path("keys.toml")));
    assert_eq!(picked.files().count(), 5);
}

#[test]
fn folders_list_what_they_hold_as_the_browser_named_it() {
    let picked = picked();
    let mut pack = picked.list(&path("client/pack")).unwrap();
    pack.sort();
    assert_eq!(
        pack,
        [
            path("Client/pack/ETC.EPK"),
            path("Client/pack/ETC.eix"),
            path("Client/pack/Index")
        ]
    );
    let mut root = picked.list(Path::new("Client")).unwrap();
    root.sort();
    assert_eq!(
        root,
        [
            path("Client/BGM"),
            path("Client/locale.cfg"),
            path("Client/pack")
        ]
    );
    assert_eq!(
        picked.list(&path("Client/pack/Index")),
        None,
        "a file is no folder"
    );
    assert_eq!(picked.list(&path("Client/nothing")), None);
}

#[test]
fn a_folder_with_no_files_has_no_root() {
    let picked: Picked<u32> = Picked::new([("lonely".to_owned(), 1)]);
    assert_eq!(picked.root(), None);
    assert_eq!(picked.list(Path::new("")), None);
}
