//! What a page keeps of the files it read.

use m2_web::kept::Kept;

/// Under its most it keeps every file; over it, it forgets the files used
/// longest ago, a use counting as much as a read.
#[test]
fn the_files_used_longest_ago_go_first() {
    let mut kept = Kept::new(10, 100.0);
    kept.keep("a".to_owned(), vec![1; 4], 0.0);
    kept.keep("b".to_owned(), vec![2; 4], 1.0);
    assert_eq!(kept.bytes(), 8);
    assert_eq!(kept.get("a", 200.0), Some(vec![1; 4]));
    kept.keep("c".to_owned(), vec![3; 4], 300.0);
    assert_eq!(kept.get("b", 300.0), None);
    assert_eq!(kept.get("a", 300.0), Some(vec![1; 4]));
    assert_eq!(kept.get("c", 300.0), Some(vec![3; 4]));
    assert_eq!(kept.bytes(), 8);
}

/// A file read or used lately stays over the most, so that what needs
/// many files at once gets them all; a file kept again replaces itself.
#[test]
fn fresh_files_stay_over_the_most() {
    let mut kept = Kept::new(10, 100.0);
    kept.keep("a".to_owned(), vec![1; 8], 0.0);
    kept.keep("b".to_owned(), vec![2; 8], 50.0);
    assert_eq!(kept.bytes(), 16);
    assert!(kept.get("a", 60.0).is_some() && kept.get("b", 60.0).is_some());
    kept.keep("b".to_owned(), vec![2; 2], 100.0);
    assert_eq!(kept.bytes(), 10);
    assert_eq!(kept.get("a", 150.0), Some(vec![1; 8]));
    assert_eq!(kept.get("b", 200.0), Some(vec![2; 2]));
    kept.keep("c".to_owned(), vec![3; 1], 300.0);
    assert_eq!(kept.get("a", 300.0), None);
    assert_eq!(kept.bytes(), 3);
}
