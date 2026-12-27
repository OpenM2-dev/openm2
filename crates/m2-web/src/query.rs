//! What the page's address asks for: `?model=PATH`, `?map=NAME` with where
//! to look from, in the words and units of `openm2 view map`, read from
//! the served asset folder or, with `imported=1`, the browser's import of
//! the player's client; `?server=ADDRESS`; `?import`, which imports it
//! (with `helpers=N`, that many helpers convert it);
//! `?play`, the game read from that import, with the game's own server
//! at `?play=ADDRESS`; or `?singleplayer`, worlds of the player's own served
//! by the page on that import, one played with `?singleplayer=NAME`. With
//! `agent`, an agent may play such a world (`docs/specs/agent.md`).

use m2_assets::folder::resolve;
use m2_scene::{MapParts, Viewpoint};

use crate::model::model_path;

/// What the page shows.
#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    /// A model: a `.glb` file's path in the asset folder.
    Model(String),
    /// A map.
    Map(MapRequest),
    /// A server, asked how to sign in and signed in to: its WebSocket's
    /// address, as given (the page checks it, `m2_net::web::WebAddress`).
    Server(String),
    /// The player's own client imported into the browser's storage: by
    /// this many helpers (`helpers=N`, none below 2), else as many as the
    /// computer can spare.
    Import(Option<usize>),
    /// The game, read from that import, from the Servers board: with the
    /// game's own server, its first row, at this WebSocket's address, as
    /// given (the game checks it).
    Play(Option<String>),
    /// Worlds of the player's own, served by the page itself on that
    /// import: their list, or the world of this name played, as given (the
    /// page checks it against the worlds it holds).
    Singleplayer(Option<String>),
}

/// A map to show, and how.
#[derive(Debug, Clone, PartialEq)]
pub struct MapRequest {
    /// A folder of the asset folder holding its `map.toml`, or a map
    /// file's path.
    pub name: String,
    /// What of it to read.
    pub parts: MapParts,
    /// Where the camera starts.
    pub viewpoint: Viewpoint,
    /// The environment's fog.
    pub fog: bool,
}

/// What the query asks for, `param` giving each parameter's value by
/// name; `None` when it names no model, map, server, import, game or
/// Singleplayer.
///
/// A map takes `at=X,Y` (metres east and south of its top left corner),
/// `above`, `distance` and `radius` (metres), `yaw` and `pitch` (degrees),
/// `objects=0` for the ground alone, `effects=0` for no effects and
/// `fog=1`.
pub fn request(param: impl Fn(&str) -> Option<String>) -> Result<Option<Request>, String> {
    if let Some(model) = param("model") {
        let path = model_path(&model).map_err(|why| format!("?model={why}"))?;
        return Ok(Some(Request::Model(path)));
    }
    if let Some(server) = param("play") {
        let server = server.trim();
        return Ok(Some(Request::Play(
            (!server.is_empty()).then(|| server.to_owned()),
        )));
    }
    if let Some(server) = param("server") {
        return Ok(Some(Request::Server(server)));
    }
    if let Some(world) = param("singleplayer") {
        let world = world.trim();
        return Ok(Some(Request::Singleplayer(
            (!world.is_empty()).then(|| world.to_owned()),
        )));
    }
    if param("import").is_some() {
        let helpers = param("helpers")
            .map(|text| {
                text.trim()
                    .parse::<usize>()
                    .ok()
                    .filter(|helpers| *helpers <= MOST_HELPERS)
                    .ok_or_else(|| {
                        format!("?helpers=`{text}` is not a number from 0 to {MOST_HELPERS}")
                    })
            })
            .transpose()?;
        return Ok(Some(Request::Import(helpers)));
    }
    let Some(map) = param("map") else {
        return Ok(None);
    };
    // A folder may end in `/`, as `view map` takes it.
    let name = resolve("", map.trim_end_matches('/')).map_err(|why| format!("?map={why}"))?;
    let number = |name: &str| -> Result<Option<f32>, String> {
        param(name)
            .map(|text| parse_number(&text).map_err(|why| format!("?{name}={why}")))
            .transpose()
    };
    let at = param("at")
        .map(|text| parse_point(&text).map_err(|why| format!("?at={why}")))
        .transpose()?;
    let defaults = Viewpoint::default();
    let viewpoint = Viewpoint {
        at,
        above: number("above")?.unwrap_or(defaults.above),
        distance: number("distance")?,
        yaw: number("yaw")?.unwrap_or(defaults.yaw),
        pitch: number("pitch")?.unwrap_or(defaults.pitch),
    };
    let to_cm = |metres: f32| metres * 100.0;
    let parts = MapParts {
        focus: at.map(|(x, y)| (to_cm(x), to_cm(y))),
        radius: number("radius")?.map(to_cm),
        objects: param("objects").is_none_or(|v| v != "0"),
        effects: param("effects").is_none_or(|v| v != "0"),
    };
    Ok(Some(Request::Map(MapRequest {
        name,
        parts,
        viewpoint,
        fog: param("fog").is_some_and(|v| v != "0"),
    })))
}

/// The most helpers `?import&helpers=N` asks for.
pub const MOST_HELPERS: usize = 64;

/// True if a model or map is read from the browser's import (`imported=1`)
/// rather than the served asset folder.
pub fn imported(param: impl Fn(&str) -> Option<String>) -> bool {
    param("imported").is_some_and(|v| v != "0")
}

/// True if an agent plays the page's game (`agent`, `agent=0` for not).
pub fn agent(param: impl Fn(&str) -> Option<String>) -> bool {
    param("agent").is_some_and(|v| v != "0")
}

/// The query that plays the world `name` (encoded for an address), with an
/// agent if one plays on the page that asks.
pub fn world_again(name: &str, agent: bool) -> String {
    let agent = if agent { "&agent" } else { "" };
    format!("?singleplayer={name}{agent}")
}

/// True if a page from `host` (an address's name, without its port) is
/// served from this machine.
pub fn this_machine(host: &str) -> bool {
    matches!(host, "127.0.0.1" | "localhost" | "[::1]")
}

/// A finite number.
fn parse_number(text: &str) -> Result<f32, String> {
    text.trim()
        .parse::<f32>()
        .ok()
        .filter(|n| n.is_finite())
        .ok_or_else(|| format!("`{text}` is not a number"))
}

/// `X,Y`.
fn parse_point(text: &str) -> Result<(f32, f32), String> {
    let (x, y) = text
        .split_once(',')
        .ok_or_else(|| format!("`{text}` is not X,Y"))?;
    Ok((parse_number(x)?, parse_number(y)?))
}
