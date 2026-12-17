//! The page's Singleplayer worlds (`?singleplayer`), in plain Rust, tested
//! on any system: a world's name, its row and the list's order, by the
//! launcher's rules for a world list (`m2_launcher_ui::worlds`), the same
//! as for its local saves; and its `save.toml`, which tells a world's
//! folder from any other and names the key the world is played with. The
//! browser's storage holds each world in a folder of [`WORLDS`], named as
//! the world: `save.toml`, and `world.json` once it was played
//! (`docs/specs/server/storage.md`, "In a page").
//!
//! `save.toml` is two lines the page writes, and reads back no other:
//!
//! ```text
//! format = 1
//! owner = "ed25519:000102…1f"
//! ```

use std::fmt::Write as _;

use m2_launcher_ui::worlds;
pub use m2_launcher_ui::worlds::{MAX_NAME, check_name, is_name};

/// The folder of the worlds in the browser's storage.
pub const WORLDS: &str = "worlds";
/// The page's file in a world's folder.
pub const SAVE_FILE: &str = "save.toml";

/// `save.toml`'s format.
const FORMAT: u32 = 1;
/// The prefix of a written key, as `m2_protocol::key_sign_in` writes one.
const KEY_PREFIX: &str = "ed25519:";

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
    /// When its world last changed, in milliseconds since 1970 (as the
    /// browser says it); none before its first game.
    pub played: Option<f64>,
}

impl Listed {
    /// What its row says beside its name.
    pub fn detail(&self) -> String {
        worlds::detail(self.played_seconds())
    }

    /// When its world last changed, in whole seconds since 1970.
    fn played_seconds(&self) -> Option<i64> {
        self.played
            .map(|milliseconds| (milliseconds / 1_000.0).floor() as i64)
    }
}

/// Puts worlds in the list's order: the last played first, then those
/// never played, by name in any case.
pub fn sort(listed: &mut [Listed]) {
    worlds::sort(listed, |world| {
        (world.name.as_str(), world.played_seconds())
    });
}
