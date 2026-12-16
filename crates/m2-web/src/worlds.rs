//! The page's Singleplayer worlds (`?singleplayer`), in plain Rust, tested
//! on any system: a world's name, by the desktop's rules for a local save's
//! (`m2_launcher::saves`); its `save.toml`, which tells a world's folder
//! from any other and names the key the world is played with; and the order
//! the page lists them in. The browser's storage holds each world in a
//! folder of [`WORLDS`], named as the world: `save.toml`, and `world.json`
//! once it was played (`docs/specs/server/storage.md`, "In a page").
//!
//! `save.toml` is two lines the page writes, and reads back no other:
//!
//! ```text
//! format = 1
//! owner = "ed25519:000102…1f"
//! ```

use std::fmt::Write as _;

/// The folder of the worlds in the browser's storage.
pub const WORLDS: &str = "worlds";
/// The page's file in a world's folder.
pub const SAVE_FILE: &str = "save.toml";
/// The most characters of a world's name.
pub const MAX_NAME: usize = 32;

/// `save.toml`'s format.
const FORMAT: u32 = 1;
/// The prefix of a written key, as `m2_protocol::key_sign_in` writes one.
const KEY_PREFIX: &str = "ed25519:";
/// The names Windows keeps for devices, in any case: refused here too, so
/// a world's name is one the desktop takes.
const DEVICE_NAMES: [&str; 4] = ["con", "prn", "aux", "nul"];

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

/// True if `name` is one a world can have, as it is: a folder's name in
/// [`WORLDS`] that isn't is no world.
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

/// A world's `save.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveFile {
    /// The key the world is played with, its owner's: 32 random bytes the
    /// page drew when it made the world. The page's game signs in with it
    /// unsigned, and the world takes it as its game master
    /// (`m2_server::page`).
    pub owner: [u8; 32],
}

impl SaveFile {
    /// The file as the page writes it.
    pub fn text(&self) -> String {
        let mut key = String::from(KEY_PREFIX);
        for byte in self.owner {
            let _ = write!(key, "{byte:02x}");
        }
        format!("format = {FORMAT}\nowner = \"{key}\"\n")
    }

    /// Reads a `save.toml` the page wrote; why not, if it isn't one.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut format = None;
        let mut owner = None;
        for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
            let (key, value) = line
                .split_once('=')
                .ok_or_else(|| format!("`{line}` doesn't read"))?;
            let (key, value) = (key.trim(), value.trim());
            let slot = match key {
                "format" => &mut format,
                "owner" => &mut owner,
                _ => return Err(format!("it has `{key}`, which a world's file hasn't")),
            };
            if slot.replace(value).is_some() {
                return Err(format!("it has `{key}` twice"));
            }
        }
        let format = format.ok_or("it has no format")?;
        if format != FORMAT.to_string() {
            return Err(format!(
                "it has format {format}, not this openm2's {FORMAT}"
            ));
        }
        let owner = owner.ok_or("it names no owner")?;
        let owner = owner
            .strip_prefix('"')
            .and_then(|owner| owner.strip_suffix('"'))
            .and_then(|owner| owner.strip_prefix(KEY_PREFIX))
            .and_then(parse_hex32)
            .ok_or("its owner is not ed25519: and 64 hex digits, in quotes")?;
        Ok(Self { owner })
    }
}

/// 64 hex digits, in either case, as 32 bytes.
fn parse_hex32(hex: &str) -> Option<[u8; 32]> {
    let (pairs, rest) = hex.as_bytes().as_chunks::<2>();
    if pairs.len() != 32 || !rest.is_empty() {
        return None;
    }
    let mut bytes = [0u8; 32];
    for (byte, pair) in bytes.iter_mut().zip(pairs) {
        let text = std::str::from_utf8(pair).ok()?;
        *byte = u8::from_str_radix(text, 16).ok()?;
    }
    Some(bytes)
}

/// A world the browser holds, as the page lists it.
#[derive(Debug, Clone, PartialEq)]
pub struct Listed {
    /// Its name: its folder's.
    pub name: String,
    /// When its world last changed, in milliseconds since 1970; none
    /// before its first game.
    pub played: Option<f64>,
}

impl Listed {
    /// What its row says beside its name.
    pub fn detail(&self) -> String {
        match self.played {
            None => "new".to_owned(),
            Some(played) => format!("last played {}", date(played)),
        }
    }
}

/// Puts worlds in the list's order: the last played first, then those
/// never played, by name in any case.
pub fn sort(worlds: &mut [Listed]) {
    worlds.sort_by(|a, b| {
        let played = |world: &Listed| world.played.unwrap_or(f64::NEG_INFINITY);
        played(b)
            .total_cmp(&played(a))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
}

/// The day of a time in milliseconds since 1970, `YYYY-MM-DD` in UTC.
fn date(milliseconds: f64) -> String {
    let days = (milliseconds / 86_400_000.0).floor() as i64;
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
