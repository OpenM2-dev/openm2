//! A model's file named by the page, its box, and the addresses the page
//! fetches the asset folder's files from; and the launcher's picture
//! beside the page. The model's file itself is read with
//! `m2_scene::ModelFile`.

use m2_assets::folder::resolve;
use m2_render::{Bounds, Part, Pose};

/// Where the page finds the asset folder: `assets/` beside it.
pub const ASSETS: &str = "assets/";

/// The path the page's `?model=` names, as a path in the asset folder:
/// from its root, with or without a leading `/`. Refused when it would
/// leave the folder.
pub fn model_path(requested: &str) -> Result<String, String> {
    resolve("", requested)
}

/// The box around parts in their rest poses; `None` without vertices.
pub fn rest_bounds<'a>(parts: impl IntoIterator<Item = &'a Part>) -> Option<Bounds> {
    parts
        .into_iter()
        .filter_map(|part| part.bounds(&Pose::rest(&part.skeleton).palette(&part.skeleton)))
        .reduce(Bounds::union)
}

/// The longest name of a picture beside the page.
const MAX_PICTURE_NAME: usize = 64;

/// A picture that a settings file beside the page names, checked (the
/// launcher's in `window.toml`, the game's logo in `openm2.toml`): a
/// `.png` file beside the page, its plain name of letters, digits, `-`,
/// `_` and `.`, in no folder; else why not.
pub fn picture_beside(name: &str) -> Result<&str, String> {
    let plain = name.len() <= MAX_PICTURE_NAME
        && !name.starts_with('.')
        && name.to_ascii_lowercase().ends_with(".png")
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'));
    if plain {
        Ok(name)
    } else {
        Err(format!(
            "a .png file's plain name beside the page, not `{name}`"
        ))
    }
}

/// The address of a file of the asset folder, relative to the page: each
/// name percent-encoded (asset paths have spaces, `ymir work/…`).
pub fn asset_url(path: &str) -> String {
    let mut url = String::from(ASSETS);
    for (i, name) in path.split('/').enumerate() {
        if i > 0 {
            url.push('/');
        }
        for byte in name.bytes() {
            if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
                url.push(char::from(byte));
            } else {
                url.push_str(&format!("%{byte:02X}"));
            }
        }
    }
    url
}
