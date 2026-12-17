//! A world list's rules, the same for the launcher's local saves
//! (m2-launcher's `saves`, folders of `saves/`) and a page's worlds (m2-web's
//! `worlds`, kept in the browser's storage): the names a world can have,
//! what its row says beside its name, and the list's order. Plain Rust, so
//! a world named on one is a name the other takes.

/// The most characters of a world's name.
pub const MAX_NAME: usize = 32;

/// The names Windows keeps for devices, in any case and in any folder:
/// refused everywhere, so a world's name is one Windows takes.
const DEVICE_NAMES: [&str; 4] = ["con", "prn", "aux", "nul"];
/// Seconds in a day.
const DAY: i64 = 86_400;

/// The name a player typed for a new world, trimmed, if a world can have
/// it: 1 to 32 letters, digits, spaces, `-` and `_`, not a name Windows
/// keeps for a device, and none of `others` in any case. Else why not, for
/// the player.
pub fn check_name(typed: &str, others: &[&str]) -> Result<String, String> {
    let name = typed.trim();
    if name.is_empty() {
        return Err("Type a name for the new world".to_owned());
    }
    if name.chars().count() > MAX_NAME {
        return Err(format!("A world's name has at most {MAX_NAME} characters"));
    }
    if !name
        .chars()
        .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'))
    {
        return Err("A world's name has only letters, digits, spaces, - and _".to_owned());
    }
    if is_device_name(name) {
        return Err(format!("Windows keeps the name {name} for itself"));
    }
    let lower = name.to_lowercase();
    if let Some(other) = others.iter().find(|other| other.to_lowercase() == lower) {
        return Err(format!("There is a world named {other} already"));
    }
    Ok(name.to_owned())
}

/// True if `name` is one a world can have, as it is: a folder whose name
/// isn't is no world.
pub fn is_name(name: &str) -> bool {
    check_name(name, &[]).as_deref() == Ok(name)
}

/// True for CON, PRN, AUX, NUL, and COM and LPT with a digit (superscripts
/// too), in any case.
fn is_device_name(name: &str) -> bool {
    let lower = name.to_lowercase();
    if DEVICE_NAMES.contains(&lower.as_str()) {
        return true;
    }
    let numbered = |prefix: &str| {
        lower.strip_prefix(prefix).is_some_and(|rest| {
            let mut chars = rest.chars();
            matches!(
                (chars.next(), chars.next()),
                (Some('0'..='9' | '¹' | '²' | '³'), None)
            )
        })
    };
    numbered("com") || numbered("lpt")
}

/// What a world's row says beside its name: `new` before its first game,
/// else the day it was last played. `played` is when its world last
/// changed, in seconds since 1970.
pub fn detail(played: Option<i64>) -> String {
    match played {
        None => "new".to_owned(),
        Some(seconds) => format!("last played {}", date(seconds)),
    }
}

/// Puts worlds in the list's order: the last played first, then those
/// never played, by name in any case. `key` gives a world's name and when
/// it was last played, in seconds since 1970.
pub fn sort<T>(worlds: &mut [T], key: impl Fn(&T) -> (&str, Option<i64>)) {
    worlds.sort_by(|a, b| {
        let ((a_name, a_played), (b_name, b_played)) = (key(a), key(b));
        b_played
            .cmp(&a_played)
            .then_with(|| a_name.to_lowercase().cmp(&b_name.to_lowercase()))
    });
}

/// The day of a time in seconds since 1970, `YYYY-MM-DD` in UTC.
fn date(seconds: i64) -> String {
    let days = seconds.div_euclid(DAY);
    // Days since 1970 to a civil date (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_worlds_name() {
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
        assert_eq!(ok("console"), Ok("console".to_owned()));
        assert_eq!(ok(""), Err("Type a name for the new world".to_owned()));
        assert_eq!(
            check_name("mine", &["Other", "Mine"]),
            Err("There is a world named Mine already".to_owned())
        );
    }

    #[test]
    fn only_a_name_as_it_is_names_a_world() {
        assert!(is_name("My world"));
        assert!(!is_name(" My world"), "not trimmed");
        assert!(!is_name("a.b"));
        assert!(!is_name(""));
    }

    #[test]
    fn the_last_played_come_first_then_the_new_by_name() {
        let mut worlds = [
            ("Zeta", None),
            ("old", Some(1)),
            ("alpha", None),
            ("Recent", Some(2)),
        ];
        sort(&mut worlds, |&(name, played)| (name, played));
        let names: Vec<&str> = worlds.iter().map(|(name, _)| *name).collect();
        assert_eq!(names, ["Recent", "old", "alpha", "Zeta"]);
    }

    #[test]
    fn a_rows_detail_is_its_day_in_utc() {
        assert_eq!(detail(None), "new");
        assert_eq!(detail(Some(1_795_000_000)), "last played 2026-11-18");
        assert_eq!(detail(Some(0)), "last played 1970-01-01");
        // The last second of a leap day, and the first of the next.
        assert_eq!(detail(Some(951_868_799)), "last played 2000-02-29");
        assert_eq!(detail(Some(951_868_800)), "last played 2000-03-01");
        assert_eq!(detail(Some(-1)), "last played 1969-12-31");
    }
}
