//! The page's Singleplayer worlds: their names, their `save.toml` and the
//! list's order.

use m2_web::worlds::{Listed, MAX_NAME, SaveFile, check_name, is_name, sort};

#[test]
fn a_worlds_name_follows_the_desktops_rules() {
    let ok = |typed: &str| check_name(typed, &[]);
    assert_eq!(ok("  My world "), Ok("My world".to_owned()));
    assert_eq!(ok("Lume-2_b"), Ok("Lume-2_b".to_owned()));
    assert_eq!(ok("Ținutul Nordului"), Ok("Ținutul Nordului".to_owned()));
    assert_eq!(ok(&"x".repeat(MAX_NAME)), Ok("x".repeat(MAX_NAME)));
    for bad in [
        "",
        "   ",
        "a/b",
        "a\\b",
        ".",
        "..",
        "my.world",
        "a:b",
        "tab\there",
        "quote\"",
        "CON",
        "nul",
        "Com1",
        "LPT9",
        "com²",
    ] {
        assert!(ok(bad).is_err(), "{bad:?}");
    }
    assert!(ok(&"x".repeat(MAX_NAME + 1)).is_err());
    assert_eq!(ok("COM10"), Ok("COM10".to_owned()));
    assert_eq!(
        check_name("mine", &["Other", "Mine"]),
        Err("There is a world named Mine already".to_owned())
    );
    assert_eq!(ok(""), Err("Type a name for the new world".to_owned()));
}

#[test]
fn only_a_name_as_it_is_names_a_world() {
    assert!(is_name("My world"));
    assert!(!is_name(" My world"), "not trimmed");
    assert!(!is_name("a.b"));
    assert!(!is_name(""));
}

const OWNER: &str = "ed25519:000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";

fn counting() -> SaveFile {
    let mut owner = [0u8; 32];
    for (i, byte) in owner.iter_mut().enumerate() {
        *byte = i as u8;
    }
    SaveFile { owner }
}

#[test]
fn save_toml_names_the_owner_as_keys_are_written() {
    let text = counting().text();
    assert_eq!(text, format!("format = 1\nowner = \"{OWNER}\"\n"));
    assert_eq!(SaveFile::parse(&text), Ok(counting()));
    // Its spacing and the digits' case don't matter.
    let loose = format!(
        "\n  owner=\"{}\"  \r\nformat =1\n",
        OWNER.to_uppercase().replace("ED25519", "ed25519")
    );
    assert_eq!(SaveFile::parse(&loose), Ok(counting()));
}

#[test]
fn any_other_save_toml_is_no_worlds() {
    let owner = format!("owner = \"{OWNER}\"");
    for bad in [
        String::new(),
        "format = 1\n".to_owned(),
        owner.clone(),
        format!("format = 2\n{owner}\n"),
        format!("format = 1\n{owner}\n{owner}\n"),
        format!("format = 1\n{owner}\nname = \"x\"\n"),
        format!("format = 1\nowner = {OWNER}\n"),
        format!("format = 1\nowner = \"{}\"\n", &OWNER[..OWNER.len() - 1]),
        format!("format = 1\nowner = \"{}0\"\n", OWNER),
        format!(
            "format = 1\nowner = \"{}\"\n",
            OWNER.replace("ed25519:", "x25519:")
        ),
        format!("format = 1\nowner = \"{}\"\n", OWNER.replace("1f", "1g")),
        "format = 1\njust words\n".to_owned(),
    ] {
        assert!(SaveFile::parse(&bad).is_err(), "{bad:?}");
    }
}

#[test]
fn the_last_played_come_first_then_the_new_by_name() {
    let world = |name: &str, played: Option<f64>| Listed {
        name: name.to_owned(),
        played,
    };
    let mut worlds = vec![
        world("Zeta", None),
        world("old", Some(1_000.0)),
        world("alpha", None),
        world("Recent", Some(2_000.0)),
    ];
    sort(&mut worlds);
    let names: Vec<&str> = worlds.iter().map(|w| w.name.as_str()).collect();
    assert_eq!(names, ["Recent", "old", "alpha", "Zeta"]);
}

#[test]
fn a_rows_detail_is_its_day_in_utc() {
    let played = |milliseconds: f64| Listed {
        name: "x".to_owned(),
        played: Some(milliseconds),
    };
    assert_eq!(
        played(1_795_000_000_000.0).detail(),
        "last played 2026-11-18"
    );
    assert_eq!(played(0.0).detail(), "last played 1970-01-01");
    // The last millisecond of a leap day, and the first of the next.
    assert_eq!(played(951_868_799_999.0).detail(), "last played 2000-02-29");
    assert_eq!(played(951_868_800_000.0).detail(), "last played 2000-03-01");
    let new = Listed {
        name: "x".to_owned(),
        played: None,
    };
    assert_eq!(new.detail(), "new");
}
