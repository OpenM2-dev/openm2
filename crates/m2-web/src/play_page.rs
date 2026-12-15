//! `?play`: the game (`m2_client::play`), read from the browser's import
//! of the player's client and played in the page's canvas, from the
//! Servers board; `?play=ADDRESS` puts the game's own server, its
//! WebSocket, first on it.
//!
//! - Its files come from the import as the page reads them
//!   (`late_store`): the import's files are listed first, so the game
//!   knows at once which there are.
//! - The player's settings and servers are kept in the browser's storage
//!   for the page (`localStorage`), as the desktop keeps them in files.
//! - Its sound starts at the player's first click or key, and a sign-in
//!   opens the provider in a window of the page's own (`m2_net::web`).
//!
//! The status line says how the start goes, then makes way for the game;
//! once the game ends, it says why.

use std::fmt;

use anyhow::{Context, Result, bail};
use m2_client::play::{Page, page_args, run_in_page};
use m2_client::player_file::{MAX_SIZE, PlayerFile, PlayerFiles};
use wasm_bindgen::JsValue;
use web_sys::{HtmlCanvasElement, Storage, Window};

use crate::late_store::LateStore;
use crate::page::{js, now, status};
use crate::stored::{self, Reader};

/// Plays the game in `canvas`, with the game's own server at `server`
/// when given.
pub(crate) async fn show(
    window: Window,
    canvas: HtmlCanvasElement,
    server: Option<String>,
) -> Result<()> {
    status("Starting the game: looking at this browser's import of your client…");
    let folder = stored::current().await?;
    let started = now(&window);
    status("Starting the game: listing your client's files…");
    let files = stored::list(&folder).await?;
    let listed = now(&window);
    log(&format!(
        "{} files listed in {:.1} s",
        files.len(),
        (listed - started) / 1000.0
    ));
    status("Starting the game: reading its files…");
    let store = LateStore::new(Reader::new(folder), files);
    let official = server.map(|address| (server_name(&address), address));
    let player = PlayerFiles {
        settings: Some(Box::new(BrowserFile::SETTINGS)),
        servers: Some(Box::new(BrowserFile::SERVERS)),
    };
    let page = Page {
        canvas,
        ended: Box::new(|error| match error {
            Some(error) => status(&format!("The game stopped: {error:#}")),
            None => status("You left the game. Reload the page to play again."),
        }),
    };
    run_in_page(
        page_args(official)?,
        &|| Box::new(store.clone()),
        || store.settled(),
        player,
        page,
    )
    .await?;
    log(&format!(
        "the game started in {:.1} s",
        (now(&window) - listed) / 1000.0
    ));
    status("");
    Ok(())
}

/// The game's own server's name on the Servers board: its address without
/// the scheme.
fn server_name(address: &str) -> String {
    let name = address
        .strip_prefix("wss://")
        .or_else(|| address.strip_prefix("ws://"))
        .unwrap_or(address);
    name.trim_end_matches('/').to_owned()
}

/// One of the player's files, kept in the browser's storage for the page
/// (`localStorage`) under its key.
struct BrowserFile(&'static str);

impl BrowserFile {
    const SETTINGS: Self = Self("openm2/settings.toml");
    const SERVERS: Self = Self("openm2/servers.toml");
}

impl fmt::Display for BrowserFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "this browser's {}", self.0)
    }
}

impl PlayerFile for BrowserFile {
    /// One larger than the desktop's largest is refused.
    fn read(&self) -> Result<Option<String>> {
        let text = storage()?.get_item(self.0).map_err(js)?;
        if text
            .as_ref()
            .is_some_and(|text| text.len() as u64 > MAX_SIZE)
        {
            bail!("it is larger than {} KiB", MAX_SIZE / 1024);
        }
        Ok(text)
    }

    fn write(&self, text: &str) -> Result<()> {
        storage()?.set_item(self.0, text).map_err(js)
    }
}

/// The browser's storage for the page.
fn storage() -> Result<Storage> {
    web_sys::window()
        .context("no window")?
        .local_storage()
        .map_err(js)?
        .context("this browser keeps nothing for the page")
}

fn log(text: &str) {
    web_sys::console::log_1(&JsValue::from_str(text));
}
