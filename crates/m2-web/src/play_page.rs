//! The game (`m2_client::play`), read from the browser's import of the
//! player's client and played in the page's canvas `view`, as the
//! launcher's page starts it (`launcher_page`): from the Servers board
//! (Multiplayer, `?play`), with the game's own server first on it at
//! `?play=ADDRESS`, its WebSocket; or in a world the page serves itself
//! (Singleplayer, `hosting`).
//!
//! - Its files come from the import as the page reads them
//!   (`late_store`): the import's index says at once which there are.
//! - The player's settings and servers are kept in the browser's storage
//!   for the page (`localStorage`), as the desktop keeps them in files.
//! - Its sound starts at the player's first click or key, and a sign-in
//!   opens the provider in a window of the page's own (`m2_net::web`).
//! - Its login screen shows the game's own logo when the game's settings
//!   beside the page (`openm2.toml`) name one, as on the desktop; else the
//!   client's.
//!
//! The launcher says how the start goes, then makes way for the game; once
//! the game ends, it hears why.

use std::fmt;
use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};
use m2_client::config::{self, ClientConfig};
use m2_client::play::{MAX_LOGO, Page, page_args, run_in_page};
use m2_client::player_file::{MAX_SIZE, PlayerFile, PlayerFiles};
use wasm_bindgen::JsValue;
use web_sys::{HtmlCanvasElement, MessagePort, Storage, Window};

use crate::late_store::LateStore;
use crate::model::picture_beside;
use crate::page::{fetch, js, now};
use crate::stored;

/// What the game is called once it ended: with why if it failed, none
/// when the player left.
pub(crate) type Ended = Box<dyn FnOnce(Option<anyhow::Error>)>;

/// The game's own server for the Servers board, from its address
/// (`?play=ADDRESS`): its name there, and the address.
pub(crate) fn official(address: String) -> (String, String) {
    (server_name(&address), address)
}

/// Plays the game in `canvas`: from the Servers board, with the game's own
/// server first on it when `official` names one (its name and address), or
/// in the world the page serves itself, `world` (its name, and the port the
/// game reaches it through). `say` hears how the start goes; `ended` hears
/// how the game ended. This returns once the game started.
pub(crate) async fn play(
    window: Window,
    canvas: HtmlCanvasElement,
    official: Option<(String, String)>,
    world: Option<(String, MessagePort)>,
    ended: Ended,
    say: &dyn Fn(&str),
) -> Result<()> {
    say("looking at this browser's import of your client");
    let started = now(&window);
    let import = stored::current().await?;
    let listed = now(&window);
    log(&format!(
        "the import's {} files found in {:.1} s",
        import.len(),
        (listed - started) / 1000.0
    ));
    say("reading the game's files");
    let store = LateStore::new(import);
    let player = PlayerFiles {
        settings: Some(Box::new(BrowserFile::SETTINGS)),
        servers: Some(Box::new(BrowserFile::SERVERS)),
    };
    // An agent plays only in the page's own worlds.
    let agent = world.is_some().then(crate::agent::requests).flatten();
    let ended: Ended = Box::new(move |error| {
        crate::agent::over("the game ended");
        ended(error);
    });
    let page = Page {
        canvas,
        ended,
        world,
        agent,
        logo: logo(&window).await,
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
    Ok(())
}

/// The game's own logo for its login screen, a PNG's bytes: the one the
/// game's settings beside the page name (`openm2.toml`'s `logo`, a `.png`
/// file there), as the settings file beside the program does on the
/// desktop. None without them, or when they can't be read (said on the
/// console): the client's logo shows.
async fn logo(window: &Window) -> Option<Vec<u8>> {
    match read_logo(window).await {
        Ok(logo) => logo,
        Err(error) => {
            log(&format!("the game's logo: {error:#}; the client's shows"));
            None
        }
    }
}

/// Only the settings' `logo` counts in a page: its server is the address's
/// (`?play=ADDRESS`), and its files are the browser's import.
async fn read_logo(window: &Window) -> Result<Option<Vec<u8>>> {
    let name = config::FILE_NAME;
    let Some(bytes) = fetch(window, name, config::MAX_SIZE as usize).await? else {
        return Ok(None);
    };
    let text = String::from_utf8(bytes).with_context(|| format!("{name} is not UTF-8"))?;
    let settings = ClientConfig::parse(&text, Path::new("")).with_context(|| name.to_owned())?;
    let Some(logo) = settings.logo else {
        return Ok(None);
    };
    let logo = logo.to_str().unwrap_or_default();
    let logo = picture_beside(logo).map_err(|why| anyhow!("{name}'s logo: {why}"))?;
    let png = fetch(window, logo, MAX_LOGO as usize)
        .await?
        .with_context(|| format!("{logo} is not beside the page"))?;
    Ok(Some(png))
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
