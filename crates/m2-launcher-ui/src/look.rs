//! A game's look for the launcher, as it writes it (`docs/specs/update.md`):
//! `launcher.toml`'s `[window]`, or a version's `window.toml` with
//! `format` and the same keys. Its name, its picture (a PNG file beside
//! the file) and its two colours; where it names none, the launcher's own.

use anyhow::{Result, bail};
use serde::Deserialize;

/// A colour: red, green, blue.
pub type Rgb = [u8; 3];

/// The look a version brings in its folder, signed with its other files:
/// `format` and the keys of `launcher.toml`'s `[window]`.
pub const VERSION_WINDOW: &str = "window.toml";

/// The largest picture read, in bytes.
pub const MAX_PICTURE: u64 = 8 * 1024 * 1024;

/// The longest name, in characters.
pub const MAX_WINDOW_NAME: usize = 64;

/// The format of `window.toml` this build reads.
const FORMAT: u32 = 1;

/// A game's look, checked: its name, its picture's path (a `.png` file,
/// beside the file that names it; where it may be is the reader's to
/// check) and its colours.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WindowLook {
    /// The game's name: the window's title, and the large text at its top
    /// without a picture.
    pub name: Option<String>,
    /// A PNG file shown across the window's top.
    pub picture: Option<String>,
    /// The colour of the gauge and of the main button.
    pub accent: Option<Rgb>,
    /// The colour behind everything.
    pub background: Option<Rgb>,
}

/// `launcher.toml`'s `[window]`, as written.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WindowTable {
    name: Option<String>,
    picture: Option<String>,
    accent: Option<String>,
    background: Option<String>,
}

/// A version's `window.toml`, as written.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct VersionWindowFile {
    format: u32,
    name: Option<String>,
    picture: Option<String>,
    accent: Option<String>,
    background: Option<String>,
}

impl WindowLook {
    /// Parses a version's `window.toml`.
    pub fn parse_version(text: &str) -> Result<Self> {
        let file: VersionWindowFile = toml::from_str(text)?;
        if file.format != FORMAT {
            bail!(
                "format {} is not one this build reads (it reads {FORMAT})",
                file.format
            );
        }
        Self::checked(WindowTable {
            name: file.name,
            picture: file.picture,
            accent: file.accent,
            background: file.background,
        })
    }

    /// Checks `launcher.toml`'s `[window]`.
    pub fn checked(table: WindowTable) -> Result<Self> {
        let name = table
            .name
            .map(|name| {
                let count = name.chars().count();
                if name.trim().is_empty()
                    || count > MAX_WINDOW_NAME
                    || name.chars().any(char::is_control)
                {
                    bail!(
                        "`window.name` is 1 to {MAX_WINDOW_NAME} characters, not all spaces, and no control characters"
                    );
                }
                Ok(name)
            })
            .transpose()?;
        let picture = table
            .picture
            .map(|text| {
                if !text.to_ascii_lowercase().ends_with(".png") {
                    bail!("`window.picture` names a .png file");
                }
                Ok(text)
            })
            .transpose()?;
        Ok(Self {
            name,
            picture,
            accent: colour("window.accent", table.accent.as_deref())?,
            background: colour("window.background", table.background.as_deref())?,
        })
    }
}

/// A colour written `#rrggbb`.
fn colour(key: &str, text: Option<&str>) -> Result<Option<Rgb>> {
    let Some(text) = text else {
        return Ok(None);
    };
    let wrong = || anyhow::anyhow!("`{key}` is a colour written #rrggbb, not `{text}`");
    let hex = text.strip_prefix('#').ok_or_else(wrong)?;
    if hex.len() != 6 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(wrong());
    }
    let channel = |at: usize| {
        hex.get(at..at + 2)
            .and_then(|pair| u8::from_str_radix(pair, 16).ok())
            .ok_or_else(wrong)
    };
    Ok(Some([channel(0)?, channel(2)?, channel(4)?]))
}
