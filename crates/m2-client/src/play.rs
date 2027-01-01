//! `openm2 play`: the game in a window, from the login screen to playing.
//! The screens (`screens.rs`) show a button per provider of the server's
//! (signing in opens the system's browser), show the account's characters
//! on a ring that turns the chosen one to the front (`play/showcase.rs`),
//! make new ones, and show the loading screen; then `play` draws the map
//! around our character with the characters and monsters near it, follows
//! our character with the camera, and walks it to where the player clicks
//! (`docs/specs/render.md`, "Playing"; `docs/specs/ui.md`, "Play's
//! screens").
//!
//! In the game: left click on the ground walks there, on a monster runs up
//! to it and attacks it (`fight.rs`: the weapon's combo while the button
//! is held), on an item on the ground runs to it and picks it up
//! (`ground.rs`), on anyone else chooses them; Space attacks as long as it
//! is held; right drag turns the camera, the wheel zooms, F switches the
//! fog, Enter opens the chat line, I opens the inventory (`inventory.rs`:
//! click to pick up and put down, right click to use, let go over the world
//! to drop), 1 to 4 and F1 to F4 use the quickslots, M opens the atlas,
//! Escape (with nothing else to close) or the taskbar's gears open the game
//! menu (`menu.rs`: settings, changing character, logging out, quitting),
//! and closing the window logs out. The target window shows the
//! chosen entity, damage rises over heads, items on the ground show their
//! names, a restart window comes up when our character dies, and the
//! minimap shows the map around our character (`minimap.rs`).
//!
//! What it draws and plays comes from an asset folder (`--assets`, or
//! `assets` in `openm2.toml`; `source.rs`, `docs/specs/assets.md`): a
//! game's own world, or a player's client imported by `openm2 assets
//! import`, as the launcher does.
//!
//! In a web page (`run_in_page`) the game plays in the page's canvas, on
//! its one thread, from the Servers board: its files come from the page's
//! store as it reads them, the player's files from the browser's storage,
//! and its sound starts at the player's first click or key. A world the
//! page serves itself is signed in to at once, with a key, as the
//! desktop's Singleplayer does.
//!
//! With `--screenshot` no window opens: it signs in with `--provider` and draws
//! one picture of a screen (`--screen`), for the game after `--stay`
//! seconds in it (and after any `--walk`, with the inventory open for
//! `--inventory`, the atlas for `--atlas`, fighting the nearest monsters for `--fight`, picking up
//! what lies around for `--pick-up`), then logs out. That is how agents
//! and tests look at it.

mod agent;
mod hands;
mod showcase;

use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use clap::{Args, ValueEnum};
use glam::{Mat4, Vec3};
use m2_assets::actor::{ROD, body_shape, weapon_grip};
use m2_assets::folder::InterfaceSound;
use m2_assets::items::{Items, Monsters};
use m2_assets::skills::{Skills, weapon_allows};
use m2_assets::{AssetFolder, AssetStore, LateOnce};
use m2_audio::Audio;
use m2_content::Formula;
use m2_core::{
    CharacterChoice, ChatKind, Command, Emote, Emoting, Entity, EntityEffectKind, EntityKind,
    EntityState, Event, FishingStep, FlightKind, Millis, MoveKind, Point, Refusals, SessionConfig,
    Stage, WORN_FROM, Window, World, skill_motion, skill_of_motion,
};
use m2_formats::RawStr;
use m2_render::renderer::{Attachments, OFFSCREEN_FORMAT};
use m2_render::terrain::TEXTURE_SPAN;
use m2_render::{
    Bounds, Camera, EffectGeometry, Gpu, GpuArea, GpuEffects, GpuOptions, GpuPart, GpuShineMap,
    GpuTexture, Offscreen, Renderer, Scene, World as WorldDraw,
};
use m2_scene::{GpuMap, LoadedMap, MapParts, MapReading};
use m2_ui::Cooldown;
use m2_ui::Label;
use web_time::Instant;
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalPosition;
use winit::event::{ElementState, KeyEvent, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, NamedKey};
use winit::window::{UserAttentionType, WindowId};

use self::agent::Seat;
use self::hands::Hands;
use self::showcase::Showcase;
use crate::actors::{self, ActorModel, FightMotions, FishingMotion, Look, Once, Shining};
use crate::character::Tab;
use crate::cli::{parse_walk, shown};
use crate::clipboard::{Clipboard, Shortcut};
use crate::emotes::emote_motion;
use crate::fight::{self, Body, Fighter, HitSphere, Stance, attack_seed, step_forward};
use crate::glows::{self, UpgradeGlow};
use crate::ground::{self, Gatherer};
use crate::interface::{ScaleArgs, readable, wheel_lines};
use crate::item_sounds;
use crate::map_folder::AssetMap;
use crate::minimap::{MapPictures, MarkKind, MinimapView};
use crate::nametags::{self, NAME_HEIGHT, NAME_LINE, NAME_REACH};
use crate::net::{Asking, Checking, Connection, Pings, Remote, ServerNet, Trust};
use crate::parts::Assets;
use crate::pictures;
use crate::player_file::{DiskFile, PlayerFile, PlayerFiles};
use crate::screens::{Action, PlayInterface, Progress, Screen, Stander};
use crate::server_list::{ServerAction, ServerRow};
use crate::servers::{Check, SavedServer, ServerAddress, ServersFile};
use crate::settings::Settings;
use crate::shop::{self, Talker};
use crate::skills;
use crate::source::{GameEffect, Music, NumberPaths, SkillLookPaths, Source, WorldMap};
use crate::steer::Steering;
use crate::surface::{Opening, Surface};
use crate::walls::{self, Walls};
use crate::world_effects::{Loop, MotionClock, WorldEffects};
use crate::world_sounds::WorldSounds;
use m2_scene::effects::upload_pending;

/// Centimetres a second a warrior's run animation covers (300 cm in 0.667 s):
/// how fast `play` draws an actor without a run motion running.
const RUN_SPEED: u32 = 450;

/// Radians the camera turns per pixel dragged.
/// How far out `play` looks for water to cast at, in centimetres (the
/// original client's 6 m).
const FISHING_REACH: f64 = 600.0;

/// What we are told about what our own open shop keeps us from, as the
/// server says it of the rest.
const OUR_SHOP: &str = "Close your shop first.";

/// How long after we enter the game what appears on the ground lay there
/// already.
const SETTLED: Duration = Duration::from_secs(1);

/// The shortest time between two reel-ins a move or a click sends.
const REEL_GAP: Duration = Duration::from_millis(500);

/// The point `distance` centimetres from `from` the way `angle` degrees
/// points (0 south, 90 east, as moves give them).
fn ahead(from: Point, angle: u16, distance: f64) -> Point {
    let radians = f64::from(angle % 360).to_radians();
    Point::new(
        (f64::from(from.x) + distance * radians.sin()).round() as i32,
        (f64::from(from.y) + distance * radians.cos()).round() as i32,
    )
}

/// The way to cast from `from` facing `facing` (degrees) on a map of
/// `walls`: the first of straight ahead, then 10° to either side in turn
/// up to 180°, whose point [`FISHING_REACH`] out is on water.
fn water_way(walls: &Walls, from: Point, facing: u16) -> Option<u16> {
    (0..=36i32)
        .map(|n| {
            let turn = (n + 1) / 2 * 10;
            if n % 2 == 1 { turn } else { -turn }
        })
        .map(|turn| u16::try_from((i32::from(facing) + turn).rem_euclid(360)).unwrap_or(0))
        .find(|angle| walls.is_water(ahead(from, *angle, FISHING_REACH)))
}

/// Centimetres over its feet a fisher's fish shows when its model gives no
/// height.
const HEAD_HEIGHT: f32 = 180.0;

const TURN: f32 = 0.01;
/// The largest logo file read, in bytes.
pub const MAX_LOGO: u64 = 8 * 1024 * 1024;
/// Pixels the mouse may move between press and release for a click.
const CLICK_SLOP: f64 = 5.0;
/// How far a click looks for the ground, in centimetres.
const REACH: f32 = 100_000.0;
/// The camera looks at this point above the character's feet.
const EYE_HEIGHT: f32 = 120.0;
/// How long a frame takes at least when nobody sees it: a game an agent
/// plays, without a window or with its window covered.
const UNSEEN_FRAME: Duration = Duration::from_millis(33);
/// A window that wasn't asked to redraw for this long is out of sight.
const OUT_OF_SIGHT: Duration = Duration::from_millis(250);
/// `--screenshot` gives up if its screen has not come after this long.
const SCREENSHOT_TIMEOUT: Duration = Duration::from_secs(120);
/// How many times, at most, the client is made while the files its start
/// reads come late: each time reads those the last one asked for.
const STARTUP_TRIES: usize = 64;
/// How far apart a damage number's digits stand, in centimetres, and the
/// most it has, as the original client draws them.
const DIGIT_WIDTH: f32 = 30.0;
const MOST_DIGITS: usize = 8;
/// The size of an entity without a model, for picking and hitting: radius
/// and height in centimetres.
const NO_MODEL_SIZE: (f32, f32) = (40.0, 150.0);
/// A move without a duration farther than this (cm) is a jump, not a run.
const CHASE_LIMIT: f64 = 3_000.0;
/// The least size of an item on the ground for picking it: radius and
/// height in centimetres.
const ITEM_SIZE: (f32, f32) = (25.0, 30.0);
/// Items' names show this far above them, in centimetres; names of items
/// lying together stack this many pixels apart (a line of the skin's
/// text), times the interface's scale.
const ITEM_NAME_HEIGHT: f32 = 15.0;
const ITEM_NAME_LINE: f32 = 15.0;
/// Effects play and show within this many centimetres of the camera's
/// target.
const EFFECT_REACH: f32 = 8_000.0;
/// The weapon's wear position (`inventory.md`, "Worn items").
const WEAPON_POSITION: u16 = 4;
/// Where arrows are worn.
const ARROW_POSITION: u16 = 9;
/// `--skill` waits this long after the walks for the server's skill levels.
const SKILL_WAIT: Duration = Duration::from_secs(2);
/// How far a skill's target may be without a range of its own: a hit's
/// reach, the server's (`world.md`, "Skills"), in centimetres.
const SKILL_REACH: f64 = 500.0;
/// A charging skill (Dash) is used within this of its foe, runs up to one
/// at most this far, and stops this short of it, in centimetres; it gives
/// up after `CHARGE_TIME`.
const CHARGE_NEAR: f64 = 250.0;
const CHARGE_FAR: f64 = 1_500.0;
const CHARGE_STOP: f64 = 150.0;
const CHARGE_TIME: u64 = 3_000;
/// Our mana (`entities.md`, "Points").
const SP_POINT: u8 = 7;
/// Damage's flags (`combat.md`, "Damage").
const POISON_HIT: u8 = 2;
/// The point of what our casting speed takes off cooldowns, in percent
/// (`entities.md`, "Points").
const CASTING_SPEED: u8 = 21;
pub(crate) const DODGED: u8 = 4;
pub(crate) const BLOCKED: u8 = 8;
const CRITICAL: u8 = 32;
pub(crate) const HEAL: u8 = 64;
const BURNING_HIT: u8 = 128;
/// The states drawn on entities with a game effect, the bone each plays on,
/// as the client's scripts attach them (from the feet without one), and
/// whether it turns with it. The stars of a stun don't (openm2): they are
/// made to circle flat over a head, whose bone's axes lie on their side.
const STATE_EFFECTS: [(EntityState, GameEffect, Option<&str>, bool); 4] = [
    (
        EntityState::Poisoned,
        GameEffect::Poisoned,
        Some("Bip01"),
        true,
    ),
    (
        EntityState::Burning,
        GameEffect::Burning,
        Some("Bip01"),
        true,
    ),
    (EntityState::Slowed, GameEffect::Slowed, None, false),
    (
        EntityState::Stunned,
        GameEffect::Stunned,
        Some("Bip01 Head"),
        false,
    ),
];

/// Which screen `--screenshot` draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Shot {
    /// The login screen (no server needed).
    Login,
    /// The account's characters (or making one, on an account without).
    Select,
    /// The game.
    Game,
}

/// `openm2 play`
#[derive(Debug, Args)]
pub struct PlayArgs {
    #[command(flatten)]
    pub(crate) server: crate::cli::ServerArgs,
    /// Sign in at once with the server's provider of this id, in the
    /// system's browser (the login screen has a button per provider);
    /// --screenshot signs in with it (default: the settings file's)
    #[arg(long, value_name = "ID")]
    provider: Option<String>,
    /// Only print where to sign in, without opening the system's browser
    /// (to open it elsewhere, or on a machine without one)
    #[arg(long)]
    pub(crate) no_browser: bool,
    /// The device's key file, for `--provider key` (default:
    /// device-key.pem beside the settings file); made when there is none
    #[arg(long = "device-key", value_name = "FILE")]
    pub(crate) device_key: Option<PathBuf>,
    /// Character slot to play (0-3), without the select screen
    #[arg(long)]
    slot: Option<u8>,
    /// The asset folder to play with (default: the settings file's); `openm2
    /// assets import` makes one of a client
    #[arg(long = "assets", value_name = "DIR")]
    assets_arg: Option<PathBuf>,
    /// The asset folder, once resolved.
    #[arg(skip)]
    assets: Option<PathBuf>,
    /// Load the map's areas within this many metres of the character
    #[arg(long, value_name = "METRES", default_value_t = 400.0)]
    radius: f32,
    /// Camera distance from the character, in metres
    #[arg(long, value_name = "METRES", default_value_t = 15.0)]
    distance: f32,
    /// Camera angle around the character in degrees; 0 looks north
    #[arg(long, default_value_t = 0.0, allow_negative_numbers = true)]
    yaw: f32,
    /// Camera height angle in degrees
    #[arg(long, default_value_t = 35.0, allow_negative_numbers = true)]
    pitch: f32,
    /// Draw the environment's fog
    #[arg(long)]
    fog: bool,
    /// Draw the world only in the game, without the status and chat windows
    #[arg(long)]
    no_interface: bool,
    /// Size of the window (before the display's scaling) or picture,
    /// WIDTHxHEIGHT
    #[arg(long, default_value = "1280x800", value_parser = crate::cli::parse_size)]
    size: (u32, u32),
    #[command(flatten)]
    scale: ScaleArgs,
    /// Use a software adapter (no GPU needed; slower)
    #[arg(long)]
    software: bool,
    /// Write every message to this .m2cap file (tickets and providers' codes
    /// blanked); each later login in the window writes its own file, with
    /// -2, -3, ... after the name
    #[arg(long, value_name = "FILE")]
    pub(crate) capture: Option<PathBuf>,
    /// Play no effects: the maps', the motions', the hits' and the items'
    /// (to compare pictures without them)
    #[arg(long)]
    no_effects: bool,
    /// No sounds and no music, and no audio device opened
    #[arg(long)]
    mute: bool,
    /// Volume of the music for this session, 0 to 1 (default: the player's
    /// settings, else 0.5)
    #[arg(long, value_name = "VOLUME")]
    music_volume: Option<f32>,
    /// Volume of the other sounds for this session, 0 to 1 (default: the
    /// player's settings, else 1)
    #[arg(long, value_name = "VOLUME")]
    sound_volume: Option<f32>,
    /// The player's settings file (volumes, muting, the interface's size),
    /// read at the start and written when they change in the game's
    /// Settings window; without it they last for the session
    #[arg(long, value_name = "FILE", env = crate::settings::ENV)]
    pub(crate) settings: Option<PathBuf>,
    /// The player's servers file, the login screen's Servers board's list
    /// (default: servers.toml beside the settings file; without either,
    /// the list lasts for the session)
    #[arg(long, value_name = "FILE")]
    servers: Option<PathBuf>,
    /// The game's own server's name on the Servers board, once resolved
    /// (`server_name` in the settings file, else its host); none without a
    /// host anywhere.
    #[arg(skip)]
    official: Option<String>,
    /// The game's own logo, the settings file's `logo`.
    #[arg(skip)]
    logo: Option<PathBuf>,
    /// No window: draw one picture of a screen into this PNG, then log out
    #[arg(long, value_name = "FILE")]
    screenshot: Option<PathBuf>,
    /// With --screenshot: which screen to draw
    #[arg(long, value_enum, default_value_t = Shot::Game, requires = "screenshot")]
    screen: Shot,
    /// With --screenshot: seconds to wait on the screen (in the game, after
    /// the walks) before the picture
    #[arg(long, default_value_t = 2.0, requires = "screenshot")]
    stay: f64,
    /// With --screenshot of the game: take the picture this many seconds
    /// after the first damage shown instead (to see hit effects)
    #[arg(long, value_name = "SECONDS", requires = "screenshot", hide = true)]
    after_hit: Option<f64>,
    /// With --screenshot: each file of the asset folder comes late once,
    /// as a web page's do while it reads them; the picture waits for a
    /// frame with none late. For checking that the game waits for them
    #[arg(long, requires = "screenshot", hide = true)]
    late_files: bool,
    /// With --screenshot of the game: open the inventory, to see the items
    /// the server sent
    #[arg(long, requires = "screenshot")]
    inventory: bool,
    /// With --screenshot of the game: open the atlas, the whole map
    #[arg(long, requires = "screenshot")]
    atlas: bool,
    /// With --screenshot of the game: open the character window on its
    /// Skills tab
    #[arg(long, requires = "screenshot", conflicts_with = "character")]
    skills: bool,
    /// With --screenshot of the game: open the character window on its
    /// Character tab, to see the stats the server sent
    #[arg(long, requires = "screenshot")]
    character: bool,
    /// With --screenshot of the game: open Build mode's window on this
    /// list, where the server lets us build its world
    #[arg(long, value_name = "LIST", value_enum, requires = "screenshot")]
    build: Option<crate::build::BuildList>,
    /// With --screenshot of the game: open Build mode's second window on
    /// what an NPC sells, a monster drops or new characters start with:
    /// shop:NPC, drops:MONSTER or start
    #[arg(long, value_name = "WHAT", value_parser = crate::build::economy_of, requires = "screenshot", conflicts_with = "build")]
    economy: Option<m2_core::EconomyOf>,
    /// After entering, walk this many metres east and south: DX,DY
    /// (repeatable; each walk starts where the last one ended)
    #[arg(long, value_name = "DX,DY", value_parser = parse_walk, allow_hyphen_values = true)]
    walk: Vec<(i32, i32)>,
    /// After entering, say this in the chat before walking (repeatable);
    /// slash commands work too, e.g. `/skillgroup 1`
    #[arg(long, value_name = "TEXT")]
    say: Vec<String>,
    /// After entering (and the walks), fight: run up to the nearest monster
    /// and attack it as if the button were held, then the next one
    #[arg(long)]
    fight: bool,
    /// After entering (and the walks and any fight), pick up the items
    /// lying around that are ours to take: run to the nearest and pick it
    /// up, then the next
    #[arg(long)]
    pick_up: bool,
    /// After entering (and the walks, any fight and pick-ups), walk up to
    /// the nearest NPC and talk to it: its shop opens if it has one
    #[arg(long)]
    shop: bool,
    /// After entering (and the walks, any fight, pick-ups and talk), use
    /// this skill once (its number, e.g. 1 for the warrior's Three-Way
    /// Cut), at the nearest monster if there is one
    #[arg(long, value_name = "SKILL")]
    skill: Option<u8>,
    /// An agent plays ([`run_for_agent`]).
    #[arg(skip)]
    pub(crate) agent: bool,
}

/// The map we are on, read around where we stood.
struct PlacedMap {
    entry: WorldMap,
    /// Where we stood when it was read (world centimetres).
    focus: Point,
    loaded: LoadedMap,
}

/// A map being read, over frames while its files come late (a web page's
/// store): the map, then its walls.
struct ReadingMap {
    entry: WorldMap,
    /// Where we stood when its reading began (world centimetres).
    focus: Point,
    map: MapReading,
    /// The map once read, while its walls come late.
    loaded: Option<LoadedMap>,
}

/// Which model an entity is drawn with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum ActorKey {
    /// A player character: class and gender, hair, and the item numbers of
    /// the body armour and the weapon it wears (0 for none).
    Player {
        race: u16,
        hair: u16,
        body: u16,
        weapon: u16,
        /// Riding a mount: the riding motions.
        riding: bool,
    },
    Monster(u16),
    /// A character on the ring of the select and create screens.
    Stander(Stander),
}

impl ActorKey {
    fn of(entity: &Entity) -> Self {
        // A player's shop stands there in its place.
        if let Some(stall) = entity.stall.as_ref().filter(|stall| stall.look != 0) {
            return ActorKey::Monster(stall.look);
        }
        match entity.kind {
            EntityKind::Player if entity.race < 8 => ActorKey::Player {
                race: entity.race,
                hair: entity.parts[3],
                body: entity.parts[0],
                weapon: entity.parts[1],
                riding: entity.mount != 0,
            },
            _ => ActorKey::Monster(entity.race),
        }
    }
}

/// An entity's model on the GPU.
struct DrawnEntity {
    /// What it was drawn as; a new key (other clothes) means a new model.
    key: ActorKey,
    model: Option<usize>,
    parts: Vec<GpuPart>,
    /// Seconds into its standing or running motion.
    clock: f32,
    /// A motion it plays once (an attack, a flinch, its fall), and seconds
    /// into it.
    once: Option<(Once, f32)>,
    /// When its last attack move started (its track's start): each attack
    /// starts its motion once.
    attack_seen: Option<Millis>,
    /// Where it was drawn last (world centimetres), for running to where a
    /// move without a duration put it ([`chase`]).
    shown: Option<(f64, f64)>,
    /// The motion it played last frame and how far into it, for the
    /// effects of its events.
    clock_seen: Option<MotionClock>,
    /// A player hidden from us: not drawn.
    hidden: bool,
    /// A player's mount while it rides (`docs/specs/render.md`, "Riding").
    mount: Option<MountView>,
    /// A fisher's float, on the water: where its fishing
    /// effects play.
    float: Option<Vec3>,
    /// A motion to play once the one playing ends: a bite during the
    /// throw.
    then: Option<Once>,
    /// When the last emote it was shown doing started: each plays once.
    emote_seen: Option<Millis>,
    /// Seconds a hit still shakes it for.
    shaken: f32,
    /// The step forward of its last swing, for another player's.
    step: Option<Step>,
}

/// The step forward another player's swing makes, until the server says
/// where it took it (our own is on our track).
#[derive(Debug, Clone, Copy)]
struct Step {
    /// When the swing began ([`m2_core::Entity::began`]).
    began: Millis,
    /// How far it goes in all, in world centimetres.
    by: (f64, f64),
    /// How long it takes, in seconds.
    lasts: f32,
}

impl Step {
    /// Where it has taken who stood at `from` when the swing began.
    fn at(&self, from: (f64, f64), now: Millis) -> (f64, f64) {
        let since = now.0.saturating_sub(self.began.0) as f64 / 1000.0;
        let part = (since / f64::from(self.lasts.max(0.001))).min(1.0);
        (from.0 + self.by.0 * part, from.1 + self.by.1 * part)
    }
}

/// The mount a player rides, drawn under it.
struct MountView {
    /// The monster it looks like.
    look: u16,
    model: Option<usize>,
    parts: Vec<GpuPart>,
    /// Seconds into its standing or running motion.
    clock: f32,
}

/// An item's model as it lies on the ground.
#[derive(Debug, Clone, Copy, PartialEq)]
struct ItemShape {
    /// Which of the models.
    model: usize,
    /// From the model to the item's spot, before its turn
    /// ([`ground::lying`]).
    lay: Mat4,
    /// Its box lying there.
    bounds: Bounds,
}

/// An item on the ground on the GPU.
struct DrawnItem {
    vnum: u32,
    shape: Option<ItemShape>,
    parts: Vec<GpuPart>,
}

/// What is on the GPU: the map, one copy of each model, and an instance of
/// it per entity and per item on the ground.
#[derive(Default)]
struct Drawn {
    map: Option<GpuMap>,
    templates: Templates,
    entities: BTreeMap<u32, DrawnEntity>,
    ground: BTreeMap<u32, DrawnItem>,
    /// The effects' textures, numbered as the game's effect library
    /// numbers them.
    effect_textures: Vec<GpuTexture>,
    /// This frame's effect triangles.
    effects: Option<GpuEffects>,
}

/// One copy of each model on the GPU, and the shine maps their shining
/// parts reflect (armours', weapons'), read the first time one shines.
#[derive(Default)]
struct Templates {
    models: HashMap<usize, Vec<GpuPart>>,
    shine: Option<[Option<GpuShineMap>; 2]>,
}

/// The walls of the map `entry` names from its attributes (`walls.rs`),
/// or none: then our walks go straight. `None` while one of its files
/// comes late.
fn read_walls(source: &Source, entry: &WorldMap) -> Option<Option<Walls>> {
    let name = readable(entry.name().as_bytes());
    let (Ok(east), Ok(south)) = (i32::try_from(entry.base[0]), i32::try_from(entry.base[1])) else {
        return Some(None);
    };
    let late = source.folder.late();
    let map = AssetMap::open(source.folder.as_ref(), &entry.map);
    let walk = map
        .as_ref()
        .map_err(|error| anyhow::anyhow!("{error:#}"))
        .and_then(walls::asset_walk_map);
    // Its water, where fishing casts.
    let water = match &walk {
        Ok(Some(_)) => map
            .as_ref()
            .ok()
            .and_then(|map| walls::asset_water_map(map).ok().flatten()),
        _ => None,
    };
    if source.folder.late() != late {
        return None;
    }
    Some(match walk {
        Ok(Some(walk)) => {
            say!(
                "walls of {name}: {} of {} × {} squares blocked",
                walk.blocked_squares(),
                walk.width(),
                walk.height()
            );
            Some(Walls::new(walk, Point::new(east, south)).with_water(water))
        }
        Ok(None) => {
            say!("note: {name} has no attributes: walks go straight");
            None
        }
        Err(error) => {
            say!("note: cannot read the walls of {name} ({error:#}): walks go straight");
            None
        }
    })
}

/// Instances of model `index`'s parts, uploading the model the first time:
/// its shining parts (`ActorModel::shine`) shine with the asset folder's
/// shine map. No instances while a shine map comes late (nothing is kept:
/// the caller sees the files' late count move).
fn instances(
    gpu: &Gpu,
    renderer: &Renderer,
    templates: &mut Templates,
    source: &Source,
    models: &[ActorModel],
    index: usize,
) -> Result<Vec<GpuPart>> {
    let shines = models
        .get(index)
        .is_some_and(|m| m.shine.iter().any(Option::is_some));
    if shines && templates.shine.is_none() && !templates.models.contains_key(&index) {
        let late = source.folder.late();
        let read = [Shining::Armour, Shining::Weapon].map(|what| source.shine_map(what));
        if source.folder.late() != late {
            return Ok(Vec::new());
        }
        templates.shine = Some(read.map(|data| {
            renderer
                .upload_shine_map(gpu, &data?)
                .inspect_err(|error| say!("note: a shine map: {error}"))
                .ok()
        }));
    }
    let parts = match templates.models.entry(index) {
        Entry::Occupied(entry) => entry.into_mut(),
        Entry::Vacant(entry) => {
            let model = models.get(index);
            let mut uploaded = model
                .map(|m| {
                    m.parts
                        .iter()
                        .map(|p| renderer.upload(gpu, &p.part, &p.textures))
                        .collect::<Result<Vec<_>, _>>()
                })
                .transpose()?
                .unwrap_or_default();
            let shine = model.map_or(&[][..], |m| &m.shine);
            if shines && let Some(maps) = &templates.shine {
                for (part, shine) in uploaded.iter_mut().zip(shine) {
                    let Some((what, shine)) = *shine else {
                        continue;
                    };
                    let map = match what {
                        Shining::Armour => &maps[0],
                        Shining::Weapon => &maps[1],
                    };
                    if let Some(map) = map {
                        renderer.set_shine(gpu, part, shine, map);
                    }
                }
            }
            entry.insert(uploaded)
        }
    };
    Ok(parts.iter().map(|t| renderer.instance(gpu, t)).collect())
}

/// The game as drawn: the map and the actors, the camera, the scripted
/// walks.
struct Game {
    /// Where the game is read from: an asset folder.
    source: Source,
    /// The maps of the world.
    atlas: Vec<WorldMap>,
    /// The items, for what characters wear and what lies on the ground.
    items: Option<Items>,
    /// The monsters' names and levels, for the names over their heads.
    monsters: Option<Monsters>,
    /// Names show over characters' heads (the player's settings).
    names: bool,
    radius: f32,
    map: Option<PlacedMap>,
    /// The map being read, while its files come late: the one in `map`
    /// is drawn meanwhile.
    reading: Option<ReadingMap>,
    /// Our character, its skills' effects and the game's own effects were
    /// read ([`Self::read_ours`]): the loading screen may end.
    ours_read: bool,
    /// The map whose walls were read last (its map file), and its walls if
    /// it has attribute files: our walks go around them.
    walls: Option<(Vec<u8>, Option<Walls>)>,
    models: Vec<ActorModel>,
    by_key: HashMap<ActorKey, Option<usize>>,
    /// Ground models by path and whether they lie down, read the first
    /// time.
    item_models: HashMap<(String, bool), Option<ItemShape>>,
    camera: Camera,
    fog: bool,
    /// `--walk`, first one last.
    planned: Vec<(i32, i32)>,
    /// `--say`, said once in each game.
    lines: Vec<String>,
    /// Lines still to say.
    says: Vec<String>,
    /// Walks still to do, first one last.
    walks: Vec<(i32, i32)>,
    /// Where the last scripted walk goes.
    walking_to: Option<Point>,
    /// Since when the walks are done and our character stands in the world.
    ready_since: Option<Instant>,
    /// Entities that took damage since the last frame: they flinch.
    hit: Vec<u32>,
    /// Who shot at whom since the last frame, as the server told.
    shots: Vec<(u32, u32)>,
    /// Damage taken since the last frame (vid, amount, flags): its numbers
    /// show.
    numbers_due: Vec<(u32, i32, u8)>,
    /// How damage numbers show, as the source names their files.
    numbers: Option<NumberPaths>,
    /// Which of the effects of a hit on us the next one plays.
    ours_turn: usize,
    /// How the skills on characters look while they are on, by skill
    /// number, as the source names them.
    skill_looks: BTreeMap<u8, SkillLookPaths>,
    /// Our side of fights.
    fighter: Fighter,
    /// `--fight`.
    fight_script: bool,
    /// Our way to an item we were asked to pick up.
    gatherer: Gatherer,
    /// `--pick-up`, and the items it went for.
    pick_up_script: bool,
    tried: BTreeSet<u32>,
    /// Our way to an NPC we were asked to talk to.
    talker: Talker,
    /// `--shop`, and the NPCs it talked to.
    shop_script: bool,
    talked: BTreeSet<u32>,
    /// The NPC whose shop we closed by walking away, until the session
    /// forgets it; the same for a teacher, a storekeeper and a smith's
    /// upgrade offer.
    left_shop: Option<u32>,
    left_storeroom: Option<u32>,
    left_teacher: Option<u32>,
    left_smith: Option<u32>,
    /// Our walks from the movement keys.
    steering: Steering,
    /// The skills: their names, flags and motions.
    skills: Option<Skills>,
    /// `--skill`, until it is used.
    skill_script: Option<u8>,
    /// Until when the motion of the skill we last used plays: no other
    /// skill before.
    skill_until: Option<Millis>,
    /// The cooldown and mana cost formula of each skill, and how far its
    /// target may be (in metres), from the skills file.
    skill_cooldowns: BTreeMap<u8, Formula>,
    skill_costs: BTreeMap<u8, Formula>,
    skill_ranges: BTreeMap<u8, f64>,
    /// A charging skill on its way to its foe.
    charging: Option<Charge>,
    /// Why the last one was not used after all, for the agent that plays:
    /// it takes it.
    uncharged: Option<String>,
    /// When a move or a click last reeled our line in.
    reeled_at: Option<Instant>,
    /// The skills we used that are cooling down: when, and until when.
    cooldowns: BTreeMap<u8, (Millis, Millis)>,
    /// What can be picked and hit this frame: every entity in the scene.
    bodies: Vec<Body>,
    /// What can be picked of the items on the ground this frame.
    item_bodies: Vec<Body>,
    /// Which of the labels shown name items on the ground, to pick them
    /// up by their names.
    named: Named,
    /// Where our character is drawn this frame.
    my_place: Option<Mat4>,
    /// False with `--no-effects`: no effect plays.
    play_effects: bool,
    /// What a hit, a critical hit, an item on the ground and the states
    /// show ([`GameEffect`]), as the source names them.
    game_effects: [Option<Vec<u8>>; GameEffect::ALL.len()],
    /// The glows of upgraded items the asset folder names, lowest level
    /// first.
    upgrade_glows: Vec<UpgradeGlow>,
    /// The flying effect of the experience a kill gave, as the source
    /// names it.
    experience_flight: Option<Vec<u8>>,
    /// The sound of our character drinking a potion, as the source names
    /// it.
    potion_sound: Option<Vec<u8>>,
    /// The interface's sounds, and those of them not read yet.
    interface_sounds: BTreeMap<InterfaceSound, Vec<u8>>,
    unread_sounds: Vec<Vec<u8>>,
    /// Items that landed on the ground since the last frame: what and
    /// where.
    landed: Vec<(u32, Point)>,
    /// When we entered the game: what lies there already makes no sound.
    entered: Option<Instant>,
    /// What happened to entities since the last frame, to show on them.
    shown: Vec<(u32, EntityEffectKind)>,
    /// The fishing steps of players since the last frame.
    fishing_steps: Vec<(u32, FishingStep, Point)>,
    /// Where the pointer is over the world (not the windows), as a spot of
    /// the view (`x`, `y` from -1 to 1, y up) and the view's aspect.
    pointer: Option<(f32, f32, f32)>,
    /// The entity under it: its ring shows.
    hovered: Option<u32>,
    /// The effects playing, and those read from the asset folder.
    effects: WorldEffects,
    /// This frame's effect triangles.
    effect_geometry: EffectGeometry,
    /// Damage taken since the last frame (vid and flags): a hit effect
    /// shows on each.
    hits_shown: Vec<(u32, u8)>,
    /// When the first hit effect showed (`--after-hit`).
    first_hit: Option<Instant>,
    /// What is heard (silent for `--screenshot`).
    sounds: WorldSounds,
    /// The minimap's and the atlas's pictures.
    maps: MapPictures,
}

/// What a Damage shows over the entity it names, as the original client
/// shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Number {
    /// A hit on us that missed.
    OurMiss,
    /// A hit on another that missed.
    TheirMiss,
    /// A hit on us, of this much.
    Ours(u32),
    /// A hit on our target, of this much.
    Target(u32),
}

/// What a Damage of `amount` with `flags` (`combat.md`) shows: a miss on
/// whoever it names, a hit's amount on us (`ours`) or our target
/// (`target`); nothing for a heal, nothing taken, or a hit on another.
/// Critical, piercing, poison and fire show as any hit.
fn number(amount: i32, flags: u8, ours: bool, target: bool) -> Option<Number> {
    if flags & (DODGED | BLOCKED) != 0 {
        return Some(if ours {
            Number::OurMiss
        } else {
            Number::TheirMiss
        });
    }
    let amount = u32::try_from(amount).ok().filter(|_| flags & HEAL == 0)?;
    match (amount > 0, ours, target) {
        (false, _, _) => None,
        (true, true, _) => Some(Number::Ours(amount)),
        (true, false, true) => Some(Number::Target(amount)),
        (true, false, false) => None,
    }
}

/// The digits of `amount`, the last first (536: 6, 3, 5), at most
/// [`MOST_DIGITS`].
fn digits(amount: u32) -> Vec<usize> {
    let mut left = amount;
    let mut digits = Vec::new();
    while left > 0 && digits.len() < MOST_DIGITS {
        digits.push((left % 10) as usize);
        left /= 10;
    }
    digits
}

/// Where a skill goes, once it may be used ([`aim_skill`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Aim {
    /// Used now on this entity (or no one).
    At(Option<u32>),
    /// A charging skill runs up to its foe first, to this point.
    Charge { foe: u32, to: Point },
}

/// Whether character `vid` is another of our party.
fn fellow(world: &World, vid: u32) -> bool {
    let party = world.party.as_ref();
    party.is_some_and(|party| {
        let member = party.member_of(vid);
        member.is_some_and(|(number, _)| number != party.you)
    })
}

/// Who skill of flags `flag` goes on, for our character `me` at `now`
/// (`docs/specs/ui.md`, "Skills"): `foe` (else our target)
/// if it can be fought; for a skill used on oneself (`CAN_USE_FOR_ME`), us;
/// for one for others (`ONLY_FOR_ALLIANCE`), the player we chose, else us.
/// Refused: riding (a job's skills are used on foot), no
/// foe for a skill that needs one, its target farther than `reach`
/// centimetres, a `cost` above our mana. A charging skill
/// (`CHARGE_ATTACK`) on a foe out of reach, within [`CHARGE_FAR`], runs up
/// to [`CHARGE_STOP`] short of it.
fn aim_skill(
    world: &World,
    now: Millis,
    me: &Entity,
    flag: &dyn Fn(&str) -> bool,
    foe: Option<u32>,
    reach: f64,
    cost: Option<i64>,
) -> Result<Aim, String> {
    if me.mount != 0 {
        return Err("Get off your mount to use this skill.".to_owned());
    }
    let foe = foe.or(world.target).filter(|vid| {
        *vid != me.vid && world.entities.get(vid).is_some_and(|e| world.can_fight(e))
    });
    let on_us = flag("CAN_USE_FOR_ME");
    let for_others = flag("ONLY_FOR_ALLIANCE");
    if flag("NEED_TARGET") && !on_us && foe.is_none() {
        return Err("This skill needs a target.".to_owned());
    }
    // The player we chose, for a skill for others: not one we fight, as in
    // the client's rules.
    let friend = world.target.filter(|vid| *vid != me.vid).filter(|vid| {
        world.entities.get(vid).is_some_and(|e| {
            let player = matches!(e.kind, EntityKind::Player | EntityKind::TransformedPlayer);
            player && !e.dead && !world.can_fight(e)
        })
    });
    let aim = if for_others {
        friend
    } else if flag("NEED_TARGET") {
        foe
    } else {
        None
    };
    let here = me.track.point(now);
    if let Some((vid, there)) =
        aim.and_then(|vid| Some((vid, world.entities.get(&vid)?.track.point(now))))
    {
        let distance = here.distance(there);
        if flag("CHARGE_ATTACK") && distance > CHARGE_NEAR.max(reach) && distance <= CHARGE_FAR {
            let short = (distance - CHARGE_STOP) / distance;
            let to = Point::new(
                here.x + (f64::from(there.x - here.x) * short) as i32,
                here.y + (f64::from(there.y - here.y) * short) as i32,
            );
            return Ok(Aim::Charge { foe: vid, to });
        }
        if distance > reach {
            return Err("Too far away.".to_owned());
        }
    }
    // Its mana, as the server works it out with what we know.
    let mana = i64::from(world.points.get(&SP_POINT).copied().unwrap_or(0));
    if cost.is_some_and(|cost| cost > mana) {
        return Err("You do not have enough mana.".to_owned());
    }
    Ok(Aim::At(if for_others {
        Some(friend.unwrap_or(me.vid))
    } else if on_us {
        Some(me.vid)
    } else {
        foe
    }))
}

/// A charging skill on its way to its foe: used once our
/// character is near it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Charge {
    skill: u8,
    foe: u32,
    /// It gives up then.
    until: Millis,
}

impl Charge {
    /// How its run ended: near enough to its foe for the skill to be used,
    /// or why it isn't. None while it runs.
    fn end(&self, world: &World, now: Millis) -> Option<Result<(), String>> {
        let not = |why: &str| Some(Err(why.to_owned()));
        let Some(me) = world.my_entity().filter(|me| !me.dead) else {
            return not("You are dead.");
        };
        let Some(foe) = world.entities.get(&self.foe).filter(|foe| !foe.dead) else {
            return not("The target is dead or gone.");
        };
        if now > self.until {
            return not("The target was not reached in time.");
        }
        let far = me.track.point(now).distance(foe.track.point(now));
        (far <= CHARGE_NEAR).then_some(Ok(()))
    }
}

/// Where an actor is drawn this frame: where the session puts it (`truth`)
/// while it follows its track (`follow`: a timed walk, our own character,
/// the dead), or the first time; else it runs from where it was drawn
/// towards that point, `step` centimetres at most. A jump farther than
/// [`CHASE_LIMIT`] is taken at once. Also says whether it is still running.
fn chase(
    shown: Option<(f64, f64)>,
    truth: (f64, f64),
    follow: bool,
    step: f64,
) -> ((f64, f64), bool) {
    let Some(from) = shown.filter(|_| !follow) else {
        return (truth, false);
    };
    let (dx, dy) = (truth.0 - from.0, truth.1 - from.1);
    let distance = dx.hypot(dy);
    if distance <= step.max(1.0) || distance > CHASE_LIMIT {
        return (truth, false);
    }
    let t = step / distance;
    ((from.0 + dx * t, from.1 + dy * t), true)
}

/// Seconds a hit shakes what it hits for.
const SHAKEN: f32 = 0.1;

/// How far a hit's shaking moves what it hit this frame, up to 9 cm a way,
/// with `left` seconds of it to go: at random by `seed`.
fn shake(left: f32, seed: u64) -> Vec3 {
    if left <= 0.0 {
        return Vec3::ZERO;
    }
    // Each way by its own bits, well mixed.
    let mixed = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let way = |shift: u32| ((mixed >> shift) % 19) as f32 - 9.0;
    Vec3::new(way(16), way(32), way(48))
}

/// Where an actor at `position` facing `angle` (degrees) is drawn.
fn placement(position: Vec3, angle: u16) -> Mat4 {
    Mat4::from_translation(position) * Mat4::from_rotation_z(f32::from(angle).to_radians())
}

/// What a press on the world found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Picked {
    Entity(u32),
    Item(u32),
}

/// The vid of what Build mode shows under the pointer: no server's.
const PREVIEW_VID: u32 = u32::MAX;

/// The monster `look` Build mode shows under the pointer at `at`, facing
/// `angle`. An NPC whatever it is, so nothing aims at it.
pub(crate) fn preview_entity(look: u32, angle: u16, at: Point, now: Millis) -> m2_core::Entity {
    m2_core::Entity {
        vid: PREVIEW_VID,
        kind: m2_core::EntityKind::Npc,
        race: u16::try_from(look).unwrap_or(0),
        track: m2_core::Track::still(at, now),
        angle,
        z: 0,
        action: m2_core::MoveKind::Wait,
        argument: 0,
        move_speed: 100,
        attack_speed: 100,
        state: 0,
        affects: 0,
        parts: [0; 4],
        dead: false,
        health: None,
        info: None,
        mount: 0,
        skills: Vec::new(),
        line: None,
        fall: None,
        attacked: None,
        emote: None,
        stall: None,
    }
}

/// What a press on the world is on, as the original client chooses: an
/// item on the ground under the pointer (`item`), else what the label there
/// names (`named`: an item, or a player by the sign of its shop), else the
/// entity under it. So an item still lying in a dead monster's body, or
/// behind someone, is picked up.
fn picked(
    item: Option<u32>,
    named: Option<Picked>,
    entity: impl FnOnce() -> Option<u32>,
) -> Option<Picked> {
    item.map(Picked::Item)
        .or(named)
        .or_else(|| entity().map(Picked::Entity))
}

/// What the labels over the scene name that a click on them is on: the
/// signs of players' shops by their index, and from `first` on, one for each
/// of `vids` in turn, the items on the ground.
#[derive(Debug, Default)]
struct Named {
    signs: BTreeMap<usize, u32>,
    first: usize,
    vids: Vec<u32>,
}

impl Named {
    /// What the label at `index` names, if a click on it is on that.
    fn at(&self, index: usize) -> Option<Picked> {
        if let Some(player) = self.signs.get(&index) {
            return Some(Picked::Entity(*player));
        }
        let item = self.vids.get(index.checked_sub(self.first)?);
        item.copied().map(Picked::Item)
    }
}

/// An item on the ground at `spot` as something to pick: an upright
/// cylinder around it as it lies, wide enough for a weapon's length and
/// never too small to click.
fn item_body(vid: u32, spot: Vec3, shape: Option<ItemShape>) -> Body {
    let (radius, height) = shape.map_or(ITEM_SIZE, |s| {
        let size = s.bounds.max - s.bounds.min;
        (size.x.max(size.y) * 0.5, s.bounds.max.z)
    });
    Body {
        vid,
        feet: spot,
        radius: radius.max(ITEM_SIZE.0),
        height: height.max(ITEM_SIZE.1),
        spheres: Vec::new(),
        foe: false,
    }
}

/// Whether an entity of `kind` has a body to pick and hit. A warp or a
/// goto has none: it is a point that takes whoever comes near it, drawn as
/// nothing, so a click on it is a click on the ground there and our
/// character walks in (openm2: before, a click there chose it as a target
/// and kept us still).
fn has_body(kind: EntityKind) -> bool {
    !matches!(kind, EntityKind::Warp | EntityKind::Goto)
}

impl Game {
    /// The game read from `source`; notes go to `notes`.
    fn new(args: &PlayArgs, source: Source, notes: &mut Vec<String>) -> Result<Self> {
        let atlas = source.world()?;
        let game_effects = GameEffect::ALL.map(|effect| source.game_effect(effect));
        let experience_flight = source.flight(FlightKind::Experience);
        let potion_sound = source.potion_sound();
        let interface_sounds: BTreeMap<_, _> = source.interface_sounds().into_iter().collect();
        let upgrade_glows = source.upgrade_glows();
        let numbers = source.numbers();
        let skill_looks = match source.skill_looks() {
            Ok(looks) => looks
                .into_iter()
                .filter_map(|(vnum, look)| Some((u8::try_from(vnum).ok()?, look)))
                .collect(),
            Err(error) => {
                notes.push(format!("no skill looks: {error:#}"));
                BTreeMap::new()
            }
        };
        let camera = Camera {
            target: Vec3::ZERO,
            yaw: args.yaw.to_radians(),
            pitch: args.pitch.clamp(-89.9, 89.9).to_radians(),
            distance: args.distance * 100.0,
            fov_y: Camera::FOV_Y,
        };
        let planned: Vec<(i32, i32)> = args.walk.iter().rev().copied().collect();
        if let Some(line) = args.say.iter().find(|line| line.len() > 512) {
            anyhow::bail!(
                "--say: a chat line is at most 512 bytes, not {}",
                line.len()
            );
        }
        let lines = args.say.clone();
        Ok(Self {
            source,
            atlas,
            items: None,
            radius: args.radius * 100.0,
            map: None,
            reading: None,
            ours_read: false,
            walls: None,
            models: Vec::new(),
            by_key: HashMap::new(),
            item_models: HashMap::new(),
            camera,
            fog: args.fog,
            walks: planned.clone(),
            planned,
            says: lines.clone(),
            lines,
            walking_to: None,
            ready_since: None,
            hit: Vec::new(),
            shots: Vec::new(),
            numbers_due: Vec::new(),
            numbers,
            ours_turn: 0,
            skill_looks,
            fighter: Fighter::default(),
            fight_script: args.fight,
            gatherer: Gatherer::default(),
            pick_up_script: args.pick_up,
            tried: BTreeSet::new(),
            talker: Talker::default(),
            shop_script: args.shop,
            talked: BTreeSet::new(),
            left_shop: None,
            left_storeroom: None,
            left_teacher: None,
            left_smith: None,
            steering: Steering::default(),
            skills: None,
            skill_script: args.skill,
            skill_until: None,
            skill_cooldowns: BTreeMap::new(),
            skill_costs: BTreeMap::new(),
            skill_ranges: BTreeMap::new(),
            charging: None,
            uncharged: None,
            reeled_at: None,
            cooldowns: BTreeMap::new(),
            bodies: Vec::new(),
            item_bodies: Vec::new(),
            named: Named::default(),
            my_place: None,
            play_effects: !args.no_effects,
            game_effects,
            experience_flight,
            potion_sound,
            unread_sounds: interface_sounds.values().cloned().collect(),
            interface_sounds,
            landed: Vec::new(),
            entered: None,
            shown: Vec::new(),
            fishing_steps: Vec::new(),
            pointer: None,
            hovered: None,
            upgrade_glows,
            effects: WorldEffects::default(),
            effect_geometry: EffectGeometry::default(),
            hits_shown: Vec::new(),
            first_hit: None,
            sounds: WorldSounds::silent(),
            maps: MapPictures::default(),
            monsters: None,
            names: true,
        })
    }

    /// Notes what the actors react to: who took damage flinches and shows
    /// it. A refused move ends the walk under way: what it went for is not
    /// walked to again from where the server put us (`render.md`, "Walking
    /// around walls").
    fn on_event(&mut self, event: &Event, me: Option<u32>) {
        if let Event::MoveRefused(at) = *event {
            self.walking_to = None;
            self.fighter.refused(at);
            self.gatherer.refused(at);
            self.talker.refused(at);
            self.steering.refused(at);
        }
        // Shown once the world says who shoots.
        if let Event::Shot {
            shooter, target, ..
        } = *event
        {
            self.shots.push((shooter, target));
        }
        if matches!(event, Event::EnteredGame(_)) {
            self.entered = Some(Instant::now());
            self.landed.clear();
        }
        // An item that comes into view lands, but for those that lay there
        // when we came; one we walk up to is too far to be heard.
        if let Event::GroundItemAppeared { vnum, at, .. } = *event
            && self.entered.is_some_and(|at| at.elapsed() > SETTLED)
        {
            self.landed.push((vnum, at));
        }
        // The experience a kill gave flies from the monster's feet to who
        // gained it.
        if let Event::Flight {
            kind: FlightKind::Experience,
            from,
            to,
        } = *event
            && let Some(path) = self.experience_flight.clone()
            && let Some(feet) = self.bodies.iter().find(|b| b.vid == from).map(|b| b.feet)
            && let Some(files) = effect_files(&self.source, self.play_effects)
        {
            self.effects.launch(&files, &path, feet, to);
        }
        // What happened to an entity shows on it in the next frame, where
        // it stands.
        if let Event::EntityEffect { kind, vid } = *event {
            self.shown.push((vid, kind));
        }
        // A fishing step plays its motion in the next frame.
        if let Event::Fishing { vid, step, float } = *event {
            self.fishing_steps.push((vid, step, float));
        }
        // An emote together begins where the server walks us to: what we
        // were after is over.
        if let Event::Emote {
            vid,
            with: Some(other),
            ..
        } = *event
            && (me == Some(vid) || me == Some(other))
        {
            self.stand();
        }
        // A push shows as a hit does, to those who don't hear of its
        // damage too.
        if let Event::Pushed { vid, .. } = *event {
            self.hit.push(vid);
        }
        // Thrown down, a walk of ours is over. At once: a key pressed after
        // it gets us up.
        if let Event::Pushed { vid, thrown: true } = *event
            && me == Some(vid)
        {
            self.steering.thrown();
        }
        if let Event::Damaged { vid, amount, flags } = *event {
            // A heal, a miss and what poison and fire take neither make it
            // flinch nor show a hit.
            if flags & (DODGED | BLOCKED | HEAL | POISON_HIT | BURNING_HIT) == 0 {
                self.hit.push(vid);
                self.hits_shown.push((vid, flags));
            }
            self.numbers_due.push((vid, amount, flags));
        }
    }

    /// Our character leaves what it was after: a fight, a pick-up, a talk,
    /// a charge.
    fn stand(&mut self) {
        self.walking_to = None;
        self.fighter.stop();
        self.gatherer.stop();
        self.talker.stop();
        self.charging = None;
    }

    /// Plays what the interface sounded like, and reads one of its sounds
    /// not read yet: from a page's store they would come too late for the
    /// first click.
    fn interface_sounds(&mut self, heard: &[InterfaceSound]) {
        let files = self.source.files();
        for path in heard
            .iter()
            .filter_map(|sound| self.interface_sounds.get(sound))
        {
            let _ = self.sounds.play(&files, path);
        }
        if let Some(path) = self.unread_sounds.pop()
            && !self.sounds.read(&files, &path)
        {
            self.unread_sounds.insert(0, path);
        }
    }

    /// Forgets the world after a logout; the models stay read.
    fn reset(&mut self) {
        self.map = None;
        self.reading = None;
        self.ours_read = false;
        self.effects.clear();
        self.sounds.clear();
        self.maps.clear();
        self.hits_shown.clear();
        self.shown.clear();
        self.walks.clone_from(&self.planned);
        self.says.clone_from(&self.lines);
        self.walking_to = None;
        self.ready_since = None;
        self.hit.clear();
        self.shots.clear();
        self.numbers_due.clear();
        self.fighter = Fighter::default();
        self.gatherer = Gatherer::default();
        self.tried.clear();
        self.talker = Talker::default();
        self.talked.clear();
        self.left_shop = None;
        self.left_storeroom = None;
        self.left_teacher = None;
        self.left_smith = None;
        self.steering = Steering::default();
        self.skill_until = None;
        self.cooldowns.clear();
        self.bodies.clear();
        self.item_bodies.clear();
        self.named = Named::default();
        self.my_place = None;
    }

    /// Whether our character now stands off the map that was read: a warp
    /// took it to another. The loading screen shows before
    /// that map is read, as after entering.
    fn left_map(&self, world: &World, now: Millis) -> bool {
        let (Some(map), Some(me)) = (&self.map, world.my_entity()) else {
            return false;
        };
        let here = me.track.point(now);
        let inside = u32::try_from(here.x)
            .is_ok_and(|x| u32::try_from(here.y).is_ok_and(|y| map.entry.contains(x, y)));
        !inside
    }

    /// Reads the map under `here` if it is not the one loaded, or if we went
    /// far from where it was read: over frames while its files come late,
    /// the map read before staying meanwhile. True when a new map was read.
    fn ensure_map(&mut self, here: Point) -> Result<bool> {
        let on = |entry: &WorldMap| {
            u32::try_from(here.x)
                .is_ok_and(|x| u32::try_from(here.y).is_ok_and(|y| entry.contains(x, y)))
        };
        // A warp away while a map was read: it is not needed any more.
        if self.reading.as_ref().is_some_and(|r| !on(&r.entry)) {
            self.reading = None;
        }
        if self.reading.is_none() {
            if let Some(map) = &self.map
                && on(&map.entry)
                && f64::from(self.radius) * 0.5 > map.focus.distance(here)
            {
                return Ok(false);
            }
            self.reading = Some(self.start_map(here)?);
        }
        let Some(reading) = self.reading.as_mut() else {
            return Ok(false);
        };
        if reading.loaded.is_none() {
            let read = reading
                .map
                .advance(self.source.folder.as_ref(), &mut self.effects.library)
                .with_context(|| format!("reading {}", reading.entry.name()));
            let loaded = match read {
                Ok(Some(loaded)) => loaded,
                Ok(None) => return Ok(false),
                Err(error) => {
                    self.reading = None;
                    return Err(error);
                }
            };
            for note in &loaded.notes {
                say!("note: {note}");
            }
            say!(
                "floors: {} triangles of {} objects",
                loaded.floors.len(),
                loaded.floored
            );
            reading.loaded = Some(loaded);
        }
        let folder = reading.entry.map.as_bytes().to_vec();
        if self.walls.as_ref().is_none_or(|(read, _)| *read != folder) {
            let Some(walls) = read_walls(&self.source, &reading.entry) else {
                return Ok(false);
            };
            self.walls = Some((folder, walls));
        }
        let Some(ReadingMap {
            entry,
            focus,
            loaded: Some(loaded),
            ..
        }) = self.reading.take()
        else {
            return Ok(false);
        };
        self.effects.set_map(&loaded.effects);
        self.sounds
            .set_map(crate::world_sounds::sound_spots(&loaded.sounds));
        self.map = Some(PlacedMap {
            entry,
            focus,
            loaded,
        });
        Ok(true)
    }

    /// Starts reading the map under `here`, around it.
    fn start_map(&self, here: Point) -> Result<ReadingMap> {
        let (Ok(x), Ok(y)) = (u32::try_from(here.x), u32::try_from(here.y)) else {
            bail!("no map of the world holds ({}, {})", here.x, here.y);
        };
        let entry = self
            .atlas
            .iter()
            .find(|e| e.contains(x, y))
            .cloned()
            .with_context(|| format!("no map of the world holds ({x}, {y})"))?;
        let local = ((x - entry.base[0]) as f32, (y - entry.base[1]) as f32);
        say!(
            "loading {} around ({:.0} m, {:.0} m)",
            entry.name(),
            local.0 / 100.0,
            local.1 / 100.0
        );
        let parts = MapParts {
            focus: Some(local),
            radius: Some(self.radius),
            objects: true,
            effects: self.play_effects,
        };
        Ok(ReadingMap {
            map: MapReading::new(&entry.map, parts),
            entry,
            focus: here,
            loaded: None,
        })
    }

    /// The walls of the map we are on, if it has any.
    fn walls(&self) -> Option<&Walls> {
        self.walls.as_ref().and_then(|(_, walls)| walls.as_ref())
    }

    /// Whether our character holds a fishing pole.
    fn holds_pole(&self, world: &World) -> bool {
        world
            .items
            .get(&(Window::Inventory, WORN_FROM + WEAPON_POSITION))
            .and_then(|item| self.items.as_ref()?.get(item.vnum))
            .is_some_and(|info| info.record.kind == ROD)
    }

    /// The way to cast from `from` facing `facing` (degrees): the first of
    /// straight ahead, then 10° to either side in turn up to 180°, whose
    /// point [`FISHING_REACH`] out is on water.
    fn cast_angle(&self, from: Point, facing: u16) -> Option<u16> {
        water_way(self.walls()?, from, facing)
    }

    /// Reads what our character shows from its first frame, before the
    /// loading screen ends: its model (and its mount's), its skills'
    /// effects and the game's own effects (a hit's, a potion's, a new
    /// level's). True once none of their files came late. A store whose
    /// files are there reads them at once; from a web page's import they
    /// come a level of files a frame, and our character showed seconds
    /// after its name, its effects missing their first plays.
    fn read_ours(&mut self, me: &Entity) -> bool {
        let late = self.source.folder.late();
        let model = self.model_for(ActorKey::of(me));
        if me.mount != 0 {
            self.model_for(ActorKey::Monster(me.mount));
        }
        if let Some(files) = effect_files(&self.source, self.play_effects) {
            if let Some(model) = model.and_then(|index| self.models.get(index)) {
                for skill in &model.fight.skills {
                    self.effects.read_ahead(&files, &skill.motion);
                }
            }
            for path in self.game_effects.iter().flatten() {
                if !self.effects.library.has_effect(path) {
                    self.effects.library.get(&files, path);
                }
            }
        }
        self.source.folder.late() == late
    }

    /// Reads the motions of the emotes done now that weren't read yet, for
    /// the models of who does them. One whose file comes late is read again
    /// the next time.
    fn read_emotes(&mut self, drawn: &Drawn, world: &World, now: Millis) {
        for (vid, entity) in &world.entities {
            // Only where one was told: most entities do none.
            let Some(emoting) = entity.emote.and_then(|_| world.emoting(*vid, now)) else {
                continue;
            };
            let index = drawn.entities.get(vid).and_then(|view| view.model);
            let Some((index, model)) = index.and_then(|i| Some((i, self.models.get(i)?))) else {
                continue;
            };
            let name = motion_of(&emoting, world);
            if model.fight.emote_for(&name).is_some() {
                continue;
            }
            let late = self.source.folder.late();
            let motion = actors::load_emote(&self.source, entity.race, model, &name);
            if self.source.folder.late() == late
                && let Some(model) = self.models.get_mut(index)
            {
                model.fight.emotes.push((name, motion));
            }
        }
    }

    /// The model for a key, read the first time it is needed; none while
    /// one of its files comes late (then it is read again the next time,
    /// and the files' late count moved).
    fn model_for(&mut self, key: ActorKey) -> Option<usize> {
        if let Some(index) = self.by_key.get(&key) {
            return *index;
        }
        let late = self.source.folder.late();
        let loaded = match key {
            ActorKey::Player {
                race,
                hair,
                body,
                weapon,
                riding,
            } => actors::load_player(
                &self.source,
                race,
                hair,
                &Look {
                    riding,
                    ..self.look(body, weapon)
                },
                self.skills.as_ref(),
            ),
            ActorKey::Monster(vnum) => actors::load_monster(&self.source, vnum),
            ActorKey::Stander(Stander { race, hair, body }) => actors::load_player(
                &self.source,
                race,
                hair,
                &Look {
                    ring: true,
                    ..self.look(body, 0)
                },
                None,
            ),
        };
        if self.source.folder.late() != late {
            return None;
        }
        let index = match loaded {
            Ok(model) => {
                for note in &model.notes {
                    say!("note: {key:?}: {note}");
                }
                self.models.push(model);
                Some(self.models.len() - 1)
            }
            Err(error) => {
                say!("note: {key:?} is not drawn: {error:#}");
                None
            }
        };
        self.by_key.insert(key, index);
        index
    }

    /// How item `vnum` lies on the ground: its model, read the first time;
    /// none while one of its files comes late, as for [`Self::model_for`].
    fn item_shape(&mut self, vnum: u32) -> Option<ItemShape> {
        let key = ground::ground_model(self.items.as_ref(), vnum);
        if let Some(shape) = self.item_models.get(&key) {
            return *shape;
        }
        if key.0.is_empty() {
            self.item_models.insert(key, None);
            return None;
        }
        let late = self.source.folder.late();
        let loaded = actors::load_item(&self.source.files(), &key.0);
        if self.source.folder.late() != late {
            return None;
        }
        let shape = match loaded {
            Ok(model) => {
                for note in &model.notes {
                    say!("note: {}: {note}", key.0);
                }
                let bounds = model.bounds;
                self.models.push(model);
                let model = self.models.len() - 1;
                bounds.map(|bounds| {
                    let (lay, bounds) = ground::lying(bounds, key.1);
                    ItemShape { model, lay, bounds }
                })
            }
            Err(error) => {
                say!("note: item {vnum} is not drawn: {error:#}");
                None
            }
        };
        self.item_models.insert(key, shape);
        shape
    }

    /// How a body armour and a weapon (item numbers, 0 for none) show,
    /// by the item table and the item list.
    fn look(&self, body: u16, weapon: u16) -> Look {
        let item = |vnum: u16| {
            (vnum != 0)
                .then_some(self.items.as_ref())
                .flatten()
                .and_then(|items| items.get(u32::from(vnum)))
        };
        let shine = |vnum: u16| {
            item(vnum).map_or(0.0, |info| f32::from(info.record.specular.min(100)) / 100.0)
        };
        Look {
            shape: item(body).and_then(|info| body_shape(&info.record)),
            weapon: item(weapon).and_then(|info| {
                let grip = weapon_grip(&info.record)?;
                let model = info.model.as_ref()?;
                Some((model.escape_ascii().to_string(), grip))
            }),
            riding: false,
            ring: false,
            shine: [shine(body), shine(weapon)],
        }
    }

    /// A fishing float at world `point` on the map we are on: on the
    /// water's surface there, else the ground.
    fn float_scene(&self, point: Point) -> Option<Vec3> {
        let map = self.map.as_ref()?;
        let sx = (f64::from(point.x) - f64::from(map.entry.base[0])) as f32;
        let sy = -(f64::from(point.y) - f64::from(map.entry.base[1])) as f32;
        let z = map
            .loaded
            .water_at(sx, sy)
            .or_else(|| map.loaded.ground_at(sx, sy))
            .unwrap_or(0.0);
        Some(Vec3::new(sx, sy, z))
    }

    /// A world position (centimetres) on the map we are on, with the
    /// ground's height: the terrain's, or a building's floor over it.
    fn to_scene(&self, x: f64, y: f64) -> Option<Vec3> {
        let map = self.map.as_ref()?;
        let sx = (x - f64::from(map.entry.base[0])) as f32;
        let sy = -(y - f64::from(map.entry.base[1])) as f32;
        let z = map.loaded.ground_at(sx, sy).unwrap_or(0.0);
        Some(Vec3::new(sx, sy, z))
    }

    /// The world position of a point of the scene.
    fn to_world(&self, p: Vec3) -> Option<Point> {
        let map = self.map.as_ref()?;
        let x = f64::from(map.entry.base[0]) + f64::from(p.x);
        let y = f64::from(map.entry.base[1]) - f64::from(p.y);
        Some(Point::new(x.round() as i32, y.round() as i32))
    }

    /// What the minimap shows now: our map position and facing, the
    /// camera, the others alive where they are drawn, and our target.
    fn minimap_view(&self, drawn: &Drawn, world: &World, now: Millis) -> Option<MinimapView> {
        let map = self.map.as_ref()?;
        let me = world.my_entity()?;
        let base = (f64::from(map.entry.base[0]), f64::from(map.entry.base[1]));
        let local = |(x, y): (f64, f64)| (x - base.0, y - base.1);
        let at = |entity: &Entity| {
            let shown = drawn.entities.get(&entity.vid).and_then(|v| v.shown);
            local(shown.unwrap_or_else(|| entity.track.at(now)))
        };
        let marks = world
            .entities
            .values()
            .filter(|e| e.vid != me.vid && !e.dead && !e.shows(EntityState::Hidden))
            .filter_map(|e| {
                let kind = MarkKind::of(e.kind)?;
                let fellow = fellow(world, e.vid);
                Some((at(e), if fellow { MarkKind::Fellow } else { kind }))
            })
            .collect();
        let target = world
            .target
            .filter(|vid| *vid != me.vid)
            .and_then(|vid| world.entities.get(&vid))
            .map(at);
        Some(MinimapView {
            centre: local(me.track.at(now)),
            facing: me.angle,
            camera_yaw: self.camera.yaw,
            marks,
            target,
            blink: now.0 / 500 % 2 == 1,
        })
    }

    /// Brings the map and the actors up to date with the world at `now`,
    /// `seconds` after the last time. False while there is nothing to draw.
    fn update(
        &mut self,
        gpu: &Gpu,
        renderer: &Renderer,
        drawn: &mut Drawn,
        world: &World,
        now: Millis,
        seconds: f32,
    ) -> Result<bool> {
        let Some(me) = world.my_entity() else {
            return Ok(false);
        };
        // A monster's shot is told before its motion shoots, a player's as
        // it does.
        for (shooter, target) in std::mem::take(&mut self.shots) {
            match world.entities.get(&shooter).map(|entity| entity.kind) {
                Some(EntityKind::Player | EntityKind::TransformedPlayer) => {
                    self.effects.shot(shooter, target);
                }
                _ => self.effects.aim(shooter, target),
            }
        }
        self.hovered = self
            .pointer
            .and_then(|(x, y, aspect)| self.entity_at(me.vid, aspect, x, y));
        if self.ensure_map(me.track.point(now))? {
            let map = self.map.as_ref().map(|m| &m.loaded);
            if let Some(map) = map {
                drawn.map = Some(GpuMap::upload(gpu, renderer, map, TEXTURE_SPAN)?);
            }
        }
        if self.map.is_none() {
            // Its files come late: the loading screen stays.
            return Ok(false);
        }
        if !self.ours_read {
            if !self.read_ours(me) {
                // Their files come late: the loading screen stays.
                return Ok(false);
            }
            self.ours_read = true;
        }
        drawn
            .entities
            .retain(|vid, _| world.entities.contains_key(vid));
        for (vid, entity) in &world.entities {
            let key = ActorKey::of(entity);
            let look = (entity.mount != 0).then_some(entity.mount);
            let (clock, once, attack_seen, shown, clock_seen, emote_seen) = match drawn
                .entities
                .get(vid)
            {
                Some(view) if view.key == key && view.mount.as_ref().map(|m| m.look) == look => {
                    continue;
                }
                // Other clothes: the motions go on.
                Some(view) => {
                    let (once, emote_seen) = in_other_clothes(view.once, view.emote_seen);
                    (
                        view.clock,
                        once,
                        view.attack_seen,
                        view.shown,
                        view.clock_seen,
                        emote_seen,
                    )
                }
                // Met dead: already lying.
                None => (
                    0.0,
                    entity.dead.then_some((Once::Dead, f32::INFINITY)),
                    None,
                    None,
                    None,
                    None,
                ),
            };
            let late = self.source.folder.late();
            let model = self.model_for(key);
            let parts = match model {
                Some(index) => instances(
                    gpu,
                    renderer,
                    &mut drawn.templates,
                    &self.source,
                    &self.models,
                    index,
                )?,
                None => Vec::new(),
            };
            let mount = match look {
                Some(look) => {
                    let model = self.model_for(ActorKey::Monster(look));
                    let parts = match model {
                        Some(index) => instances(
                            gpu,
                            renderer,
                            &mut drawn.templates,
                            &self.source,
                            &self.models,
                            index,
                        )?,
                        None => Vec::new(),
                    };
                    Some(MountView {
                        look,
                        model,
                        parts,
                        clock,
                    })
                }
                None => None,
            };
            if self.source.folder.late() != late {
                // A file came late: drawn from a later frame, in the clothes
                // it had until then.
                continue;
            }
            drawn.entities.insert(
                *vid,
                DrawnEntity {
                    key,
                    model,
                    parts,
                    clock,
                    once,
                    attack_seen,
                    shown,
                    clock_seen,
                    mount,
                    hidden: false,
                    float: None,
                    then: None,
                    emote_seen,
                    shaken: 0.0,
                    step: None,
                },
            );
        }
        let hit = std::mem::take(&mut self.hit);
        let shown = std::mem::take(&mut self.shown);
        let fishing_steps = std::mem::take(&mut self.fishing_steps);
        self.read_emotes(drawn, world, now);
        // How high our character sits on a mount, for the camera.
        let mut my_seat = 0.0;
        for (vid, view) in &mut drawn.entities {
            let (Some(entity), Some(model)) = (
                world.entities.get(vid),
                view.model.and_then(|i| self.models.get(i)),
            ) else {
                continue;
            };
            // A move the server timed is followed; one without a time is
            // run to at the actor's run speed.
            let timed = entity.track.is_moving(now);
            let mine = world.me.as_ref().is_some_and(|me| me.vid == *vid);
            // Another player hidden (Stealth) isn't drawn: neither it nor
            // its effects.
            let hidden = !mine && entity.shows(EntityState::Hidden);
            view.hidden = hidden;
            let pace = f32::from(entity.move_speed.max(1)) / 100.0;
            let run = model.run.as_ref().and_then(|m| m.speed);
            let speed = run.unwrap_or(RUN_SPEED as f32) * pace;
            // Build mode's model under the pointer stays under it.
            let follow = timed || mine || entity.dead || *vid == PREVIEW_VID;
            let step = f64::from(speed * seconds);
            // Another player's swing carries it forward from there.
            view.step = view.step.filter(|step| step.began == entity.began());
            let truth = entity.track.at(now);
            let truth = view.step.map_or(truth, |step| step.at(truth, now));
            let ((x, y), chasing) = chase(view.shown, truth, follow, step);
            view.shown = Some((x, y));
            let Some(position) = self.to_scene(x, y) else {
                continue;
            };
            // Pushed, it slides, and doesn't walk.
            let moving = entity.track.is_walking(now) || chasing;
            if hit.contains(vid) && entity.kind != EntityKind::Building {
                view.shaken = SHAKEN;
            }
            let position = position + shake(view.shaken, u64::from(*vid) ^ now.0);
            view.shaken = (view.shaken - seconds).max(0.0);
            let seed = attack_seed(*vid, entity.began());
            // A skill plays at the grade we have it; others' at normal
            // grade (the move does not say theirs).
            let skill = match entity.action {
                MoveKind::Skill(number) => {
                    let grade = world
                        .me
                        .as_ref()
                        .filter(|_| mine)
                        .and_then(|me| skill_of_motion(me.class, number))
                        .and_then(|skill| world.skills.get(&skill))
                        .map_or(0, |skill| skill.grade);
                    Some((number, grade))
                }
                _ => None,
            };
            let acting = matches!(
                entity.action,
                MoveKind::Attack | MoveKind::Combo | MoveKind::Skill(_)
            );
            view.once = next_once(
                view.once,
                &model.fight,
                OnceInput {
                    dead: entity.dead,
                    moving,
                    attack: acting && view.attack_seen != Some(entity.began()),
                    step: (entity.action == MoveKind::Combo).then_some(entity.argument),
                    numbered: (entity.action == MoveKind::Attack).then_some(entity.argument),
                    fall: entity.lying(now).map(|fall| {
                        let since = now.0.saturating_sub(fall.since.0) as f32 / 1000.0;
                        (fall.behind, since)
                    }),
                    skill,
                    since: now.0.saturating_sub(entity.began().0) as f32 / 1000.0
                        * attack_rate(entity.kind, entity.attack_speed),
                    hit: hit.contains(vid),
                    attack_seed: seed,
                    flinch_seed: seed ^ now.0,
                },
            );
            // A player's swing on foot carries it forward.
            let swings = matches!(entity.action, MoveKind::Attack | MoveKind::Combo)
                && entity.kind == EntityKind::Player
                && entity.mount == 0;
            if swings
                && !mine
                && view.attack_seen != Some(entity.began())
                && let Some((once, _)) = view.once
                && let Some(motion) = model.fight.get(once).filter(|_| once.is_attack())
            {
                let forward = motion.forward();
                let rival = world.duels_with(*vid).then_some(me.vid);
                let far = step_forward(
                    &self.bodies,
                    (*vid, rival),
                    (position, entity.angle),
                    forward,
                );
                let (east, south) = f64::from(entity.angle).to_radians().sin_cos();
                view.step = (far > 0.0).then(|| Step {
                    began: entity.began(),
                    by: (east * f64::from(far), south * f64::from(far)),
                    lasts: motion.animation.duration * far / forward,
                });
            }
            if acting {
                view.attack_seen = Some(entity.began());
            }
            // Each fishing step plays its motion once, the float where the
            // server put it; a bite during the throw waits for its end.
            let mut bitten = false;
            for (_, step, float) in fishing_steps.iter().filter(|(on, _, _)| on == vid) {
                view.float = self.float_scene(*float);
                let motion = match step {
                    FishingStep::Cast => FishingMotion::Throw,
                    FishingStep::Bite => FishingMotion::React,
                    FishingStep::Caught => FishingMotion::Catch,
                    FishingStep::Lost => FishingMotion::Fail,
                    FishingStep::ReeledIn => FishingMotion::Cancel,
                };
                bitten |= *step == FishingStep::Bite;
                if model.fight.fishing.get(motion).is_none() {
                    continue;
                }
                let throwing = matches!(view.once, Some((Once::Fishing(FishingMotion::Throw), _)));
                if *step == FishingStep::Bite && throwing {
                    view.then = Some(Once::Fishing(motion));
                } else {
                    view.once = Some((Once::Fishing(motion), 0.0));
                    view.then = None;
                }
            }
            let emoting = world.emoting(*vid, now);
            let emote =
                emoting.filter(|emoting| !moving && view.emote_seen != Some(emoting.starts));
            let read = emote.and_then(|emoting| {
                let once = model.fight.emote_for(&motion_of(&emoting, world))?;
                Some((once, emoting.starts))
            });
            if let Some((_, starts)) = read {
                view.emote_seen = Some(starts);
                view.then = None;
            }
            view.once = next_emote(view.once, emoting.is_some(), read, now);
            let once = view.once.and_then(|(once, time)| {
                let motion = model.fight.get(once)?;
                Some((once, motion, time))
            });
            let (motion, time, key) = match once {
                Some((once, motion, time)) => {
                    // Played out: back to standing (who lies stays down),
                    // or to the motion waiting for its end.
                    let rate = match once {
                        Once::Attack(_) => attack_rate(entity.kind, entity.attack_speed),
                        _ => 1.0,
                    };
                    let time = time + seconds * rate;
                    let length = motion.animation.duration;
                    let stays = matches!(once, Once::Dead | Once::Thrown(_));
                    view.once = (stays || time < length).then_some((once, time));
                    if view.once.is_none() {
                        view.once = view.then.take().map(|then| (then, 0.0));
                    }
                    // Just before the end: the pose would loop round at it.
                    (
                        Some(motion),
                        time.min((length - 0.001).max(0.0)),
                        once_key(once),
                    )
                }
                None => {
                    let running = moving && model.run.is_some();
                    // With a line out, the fishing wait.
                    let fishing = entity
                        .line
                        .and(model.fight.fishing.wait.as_ref())
                        .filter(|_| !moving);
                    let motion = if running {
                        model.run.as_ref()
                    } else {
                        fishing.or(model.wait.as_ref())
                    };
                    // Run as fast as the entity moves, so the feet keep up.
                    let rate = match (moving, motion.and_then(|m| m.speed)) {
                        (true, _) if chasing => pace.clamp(0.25, 4.0),
                        (true, Some(speed)) => {
                            let track = &entity.track;
                            let moved = track.from.distance(track.to) as f32;
                            let per_second = moved / (track.duration.max(1) as f32 / 1000.0);
                            (per_second / speed).clamp(0.25, 4.0)
                        }
                        _ => 1.0,
                    };
                    view.clock += seconds * rate;
                    (motion, view.clock, u32::from(running))
                }
            };
            let mut place = placement(position, entity.angle);
            let mut time = time;
            // Riding: the mount under it, the rider at its seat, the
            // rider's standing and running in step with the mount's.
            let mount = view.mount.as_mut().and_then(|mount| {
                let mount_model = mount.model.and_then(|i| self.models.get(i))?;
                Some((mount, mount_model))
            });
            if let Some((mount, mount_model)) = mount {
                let running = moving && mount_model.run.is_some();
                let mount_motion = if running {
                    mount_model.run.as_ref()
                } else {
                    mount_model.wait.as_ref()
                };
                let rate = match (moving, mount_motion.and_then(|m| m.speed)) {
                    (true, _) if chasing => pace.clamp(0.25, 4.0),
                    (true, Some(speed)) => {
                        let track = &entity.track;
                        let moved = track.from.distance(track.to) as f32;
                        let per_second = moved / (track.duration.max(1) as f32 / 1000.0);
                        (per_second / speed).clamp(0.25, 4.0)
                    }
                    _ => 1.0,
                };
                mount.clock += seconds * rate;
                if let Some(pose) = mount_model.pose(mount_motion, mount.clock) {
                    for (part, palette) in mount.parts.iter().zip(mount_model.palettes_of(&pose)) {
                        let placed: Vec<Mat4> = palette.iter().map(|m| place * *m).collect();
                        renderer.set_palette(gpu, part, &placed);
                    }
                    let seat = actors::seat(mount_model, &pose);
                    place *= Mat4::from_translation(seat);
                    if mine {
                        my_seat = seat.z;
                    }
                }
                let mount_length = mount_motion.map_or(0.0, |m| m.animation.duration);
                let rider_length = motion.map_or(0.0, |m| m.animation.duration);
                if once.is_none() && mount_length > 0.0 {
                    time = mount.clock.rem_euclid(mount_length) / mount_length * rider_length;
                }
            }
            let pose = model.pose(motion, time);
            if let Some(pose) = &pose {
                for (part, palette) in view.parts.iter().zip(model.palettes_of(pose)) {
                    let placed: Vec<Mat4> = palette.iter().map(|m| place * *m).collect();
                    renderer.set_palette(gpu, part, &placed);
                }
            }
            let now_clock = MotionClock { key, time };
            if hidden {
                self.effects.forget(*vid);
            } else if let Some(files) = effect_files(&self.source, self.play_effects) {
                self.effects.actor(
                    &files,
                    *vid,
                    place,
                    pose.as_ref(),
                    &model.attached,
                    model.smoke.as_ref().map(|smoke| (smoke, entity.health)),
                    motion,
                    view.clock_seen,
                    now_clock,
                    view.float,
                );
                // The loops of the states it shows, and the glows of the
                // upgraded items a player wears.
                let mut loops: Vec<Loop> = STATE_EFFECTS
                    .iter()
                    .filter(|(state, ..)| entity.shows(*state))
                    .filter_map(|(_, effect, bone, turns)| {
                        let path = self.game_effects.get(*effect as usize).cloned()??;
                        Some(Loop {
                            path,
                            bone: bone.map(RawStr::from),
                            turns: *turns,
                        })
                    })
                    .collect();
                // The skills on a player, while they are on, as the
                // original client attaches them: some only
                // while it moves, the weapon's another with a two-handed
                // one.
                let two_handed = match (view.key, self.items.as_ref()) {
                    (ActorKey::Player { weapon, .. }, Some(items)) => {
                        glows::two_handed(items, u32::from(weapon))
                    }
                    _ => false,
                };
                // A shop standing in its place shows none of them.
                let skills = entity.skills.iter().filter(|_| entity.stall.is_none());
                loops.extend(skills.filter_map(|skill| {
                    let look = self.skill_looks.get(skill)?;
                    if look.moving && !moving {
                        return None;
                    }
                    let path = look.two_handed.as_ref().filter(|_| two_handed);
                    Some(Loop {
                        path: path.unwrap_or(&look.effect).clone(),
                        bone: look.bone.clone(),
                        turns: look.bone.is_some(),
                    })
                }));
                // The rings at the feet of the living entity under the
                // pointer and of our target, as the original client
                // attaches them.
                let rings = [
                    (self.hovered, GameEffect::Hovered),
                    (world.target, GameEffect::Targeted),
                ];
                loops.extend(
                    rings
                        .iter()
                        .filter(|(on, _)| !entity.dead && *on == Some(*vid))
                        .filter_map(|(_, ring)| self.game_effects.get(*ring as usize).cloned())
                        .flatten()
                        .map(Loop::at_feet),
                );
                if let (ActorKey::Player { body, weapon, .. }, Some(items)) =
                    (view.key, self.items.as_ref())
                {
                    let held: Vec<_> = model.held.iter().flatten().cloned().collect();
                    loops.extend(glows::worn(
                        &self.upgrade_glows,
                        items,
                        u32::from(body),
                        u32::from(weapon),
                        &held,
                    ));
                }
                self.effects
                    .loops(&files, *vid, place, pose.as_ref(), &loops);
                // What happened to it plays on it once, moving with it, as
                // the original client attaches its effects.
                for (_, kind) in shown.iter().filter(|(on, _)| on == vid) {
                    let effect = match kind {
                        EntityEffectKind::HealthPotion => GameEffect::HealthPotion,
                        EntityEffectKind::ManaPotion => GameEffect::ManaPotion,
                        EntityEffectKind::LevelUp => GameEffect::LevelUp,
                    };
                    if let Some(path) = self.game_effects.get(effect as usize).cloned().flatten() {
                        self.effects.once(&files, *vid, place, &path);
                    }
                }
                // A fish over the head of a fisher a fish bit, as the
                // original client shows it.
                let fish = self
                    .game_effects
                    .get(GameEffect::FishBite as usize)
                    .cloned()
                    .flatten();
                if let (true, Some(path)) = (bitten, fish) {
                    let head = model.bounds.map_or(HEAD_HEIGHT, |b| b.max.z);
                    self.effects.once_over(&files, *vid, place, &path, head);
                }
            }
            if let Some(motion) = motion {
                self.sounds.motion(
                    &self.source.files(),
                    motion,
                    position,
                    view.clock_seen,
                    now_clock,
                );
            }
            // Our own potions are heard, once a drink, as the original
            // client plays its sound for its own character only.
            let drank = shown.iter().any(|(on, kind)| {
                on == vid
                    && matches!(
                        kind,
                        EntityEffectKind::HealthPotion | EntityEffectKind::ManaPotion
                    )
            });
            if mine
                && drank
                && let Some(sound) = &self.potion_sound
            {
                self.sounds.play_at(&self.source.files(), sound, position);
            }
            view.clock_seen = Some(now_clock);
        }
        let me_vid = me.vid;
        self.bodies = world
            .entities
            .values()
            .filter(|entity| entity.vid == me_vid || !entity.shows(EntityState::Hidden))
            .filter_map(|entity| {
                let view = drawn.entities.get(&entity.vid);
                let at = view.and_then(|v| v.shown);
                self.body(world, entity, at.unwrap_or_else(|| entity.track.at(now)))
            })
            .collect();
        self.update_ground(gpu, renderer, drawn, world)?;
        let (x, y) = me.track.at(now);
        let position = self.to_scene(x, y);
        self.my_place = position.map(|p| placement(p, me.angle));
        if let Some(position) = position {
            self.camera.target = position + Vec3::Z * (EYE_HEIGHT + my_seat);
            self.sounds.listen(position, self.camera.view().right);
        }
        for (vnum, at) in std::mem::take(&mut self.landed) {
            let sound = self
                .items
                .as_ref()
                .map(|items| item_sounds::put_down(items, vnum))
                .and_then(|sound| self.interface_sounds.get(&sound));
            let spot = self.to_scene(f64::from(at.x), f64::from(at.y));
            if let (Some(sound), Some(spot)) = (sound, spot) {
                self.sounds.play_at(&self.source.files(), sound, spot);
            }
        }
        self.show_hits();
        self.show_numbers(world);
        // What monsters shot flies to where hits show: 60% of the target's
        // height up (`show_hits`).
        if let Some(files) = effect_files(&self.source, self.play_effects) {
            let targets: Vec<(u32, Vec3)> = self
                .bodies
                .iter()
                .map(|b| (b.vid, b.feet + Vec3::Z * (b.height * 0.6)))
                .collect();
            self.effects.fly(&files, seconds, &targets);
            let feet = |vid| self.bodies.iter().find(|b| b.vid == vid).map(|b| b.feet);
            self.effects.strike(&files, &feet);
        }
        let target = self.camera.target;
        let alive: Vec<u32> = drawn.entities.keys().copied().collect();
        self.effects.advance(seconds, target, EFFECT_REACH, &alive);
        if let Some(files) = effect_files(&self.source, self.play_effects) {
            for (effect, at) in self.effects.take_started() {
                self.sounds.effect(&files, &effect, at);
            }
        }
        self.sounds.advance(&self.source.files(), seconds);
        self.effect_geometry.clear();
        self.effects.draw(
            &self.camera.view(),
            target,
            EFFECT_REACH,
            &mut self.effect_geometry,
        );
        drawn.effects = Some(renderer.upload_effects(gpu, &self.effect_geometry)?);
        Ok(true)
    }

    /// A hit effect on each entity that took damage since the last frame
    /// (not on a miss): the effect's own centre at its body's surface on
    /// the side of the one who hit (us, or for hits on us the camera), 60%
    /// of its height up, turned so what flies off flies away from them
    /// (openm2's choice).
    fn show_hits(&mut self) {
        let mine = self.my_place.map(|m| m.w_axis.truncate());
        for (vid, flags) in std::mem::take(&mut self.hits_shown) {
            if flags & (DODGED | BLOCKED) != 0 {
                continue;
            }
            let Some(body) = self.bodies.iter().find(|b| b.vid == vid) else {
                continue;
            };
            let ours = mine.is_some_and(|m| m.distance(body.feet) < 1.0);
            let from = match mine.filter(|_| !ours) {
                Some(me) => me,
                None => self.camera.eye(),
            };
            let away = (body.feet - from) * Vec3::new(1.0, 1.0, 0.0);
            let away = away.try_normalize().unwrap_or(Vec3::Y);
            let centre = body.feet + Vec3::Z * (body.height * 0.6) - away * body.radius;
            // The effect's −Y along `away`.
            let turn = Mat4::from_rotation_z(away.y.atan2(away.x) + std::f32::consts::FRAC_PI_2);
            let effect = if flags & CRITICAL != 0 {
                GameEffect::Critical
            } else {
                GameEffect::Hit
            };
            let effect = self.game_effects.get(effect as usize).cloned().flatten();
            if let (Some(files), Some(effect)) =
                (effect_files(&self.source, self.play_effects), effect)
            {
                self.effects.play_centred(&files, &effect, centre, turn);
            }
            self.sounds.hit(&self.source.files(), centre);
            self.first_hit.get_or_insert_with(Instant::now);
        }
    }

    /// The numbers of the damage taken since the last frame, as the
    /// original client draws them: a hit's amount over the
    /// head of us or of our target, an effect a digit played once with that
    /// digit's picture, the digits side by side along the screen, the last
    /// over the head; a miss over whoever it names. Each is turned to the
    /// camera, as the original turns them.
    fn show_numbers(&mut self, world: &World) {
        let due = std::mem::take(&mut self.numbers_due);
        let (Some(numbers), Some(files)) = (
            self.numbers.as_ref(),
            effect_files(&self.source, self.play_effects),
        ) else {
            return;
        };
        let me = world.me.as_ref().map(|me| me.vid);
        let right = self.camera.view().right;
        // Facing the camera: x along the screen to the right, y away from
        // the camera, z up.
        let away = Vec3::Z.cross(right);
        let place = |at: Vec3| {
            Mat4::from_cols(
                right.extend(0.0),
                away.extend(0.0),
                Vec3::Z.extend(0.0),
                at.extend(1.0),
            )
        };
        for (vid, amount, flags) in due {
            let Some(body) = self.bodies.iter().find(|b| b.vid == vid) else {
                continue;
            };
            let head = body.feet + Vec3::Z * body.height;
            let ours = Some(vid) == me;
            let (effect, pictures, amount) =
                match number(amount, flags, ours, world.target == Some(vid)) {
                    None => continue,
                    Some(miss @ (Number::OurMiss | Number::TheirMiss)) => {
                        let effect = if miss == Number::OurMiss {
                            &numbers.miss
                        } else {
                            &numbers.target_miss
                        };
                        if let Some(effect) = effect {
                            self.effects.play_placed(&files, effect, place(head));
                        }
                        continue;
                    }
                    Some(Number::Ours(amount)) => {
                        let Some(effect) =
                            numbers.ours.get(self.ours_turn % numbers.ours.len().max(1))
                        else {
                            continue;
                        };
                        self.ours_turn = self.ours_turn.wrapping_add(1);
                        (effect, &numbers.ours_digits, amount)
                    }
                    Some(Number::Target(amount)) => {
                        let Some(effect) = &numbers.target else {
                            continue;
                        };
                        (effect, &numbers.target_digits, amount)
                    }
                };
            for (place_value, digit) in digits(amount).into_iter().enumerate() {
                let Some(picture) = pictures.get(digit) else {
                    continue;
                };
                let at = head - right * (DIGIT_WIDTH * place_value as f32);
                self.effects
                    .play_retextured(&files, effect, picture, place(at));
            }
        }
    }

    /// An entity as something to pick and hit: where it is drawn (`x`, `y`
    /// in world centimetres), and its model's size and collision spheres
    /// when standing, turned as it faces. None for what has no body
    /// ([`has_body`]).
    fn body(&self, world: &World, entity: &Entity, (x, y): (f64, f64)) -> Option<Body> {
        if !has_body(entity.kind) {
            return None;
        }
        let feet = self.to_scene(x, y)?;
        let model = self
            .by_key
            .get(&ActorKey::of(entity))
            .copied()
            .flatten()
            .and_then(|index| self.models.get(index));
        let (radius, height) = model.and_then(|m| m.bounds).map_or(NO_MODEL_SIZE, |b| {
            let size = b.max - b.min;
            ((size.x + size.y) * 0.25, b.max.z)
        });
        let place = placement(feet, entity.angle);
        let spheres = model.map_or_else(Vec::new, |m| {
            m.spheres
                .iter()
                .map(|s| HitSphere {
                    centre: place.transform_point3(s.centre),
                    radius: s.radius,
                })
                .collect()
        });
        Some(Body {
            vid: entity.vid,
            feet,
            radius: radius.max(20.0),
            height: height.max(50.0),
            spheres,
            foe: world.can_fight(entity),
        })
    }

    /// Brings the items on the ground up to date: a model for each new one,
    /// lying on its spot and turned its way; and what can be picked of them.
    fn update_ground(
        &mut self,
        gpu: &Gpu,
        renderer: &Renderer,
        drawn: &mut Drawn,
        world: &World,
    ) -> Result<()> {
        drawn.ground.retain(|vid, view| {
            world
                .ground
                .get(vid)
                .is_some_and(|item| item.vnum == view.vnum)
        });
        for (vid, item) in &world.ground {
            if drawn.ground.contains_key(vid) {
                continue;
            }
            let late = self.source.folder.late();
            let shape = self.item_shape(item.vnum);
            let parts = match shape {
                Some(shape) => instances(
                    gpu,
                    renderer,
                    &mut drawn.templates,
                    &self.source,
                    &self.models,
                    shape.model,
                )?,
                None => Vec::new(),
            };
            if self.source.folder.late() != late {
                continue;
            }
            let vnum = item.vnum;
            drawn.ground.insert(*vid, DrawnItem { vnum, shape, parts });
        }
        let mut bodies = Vec::new();
        let mut spots = Vec::new();
        for (vid, view) in &drawn.ground {
            let Some(item) = world.ground.get(vid) else {
                continue;
            };
            let Some(spot) = self.to_scene(f64::from(item.at.x), f64::from(item.at.y)) else {
                continue;
            };
            bodies.push(item_body(*vid, spot, view.shape));
            spots.push((*vid, spot));
            let (Some(shape), Some(model)) = (
                view.shape,
                view.shape.and_then(|s| self.models.get(s.model)),
            ) else {
                continue;
            };
            let place = Mat4::from_translation(spot)
                * Mat4::from_rotation_z(ground::turn(*vid))
                * shape.lay;
            for (part, palette) in view.parts.iter().zip(model.palettes(None, 0.0)) {
                let placed: Vec<Mat4> = palette.iter().map(|m| place * *m).collect();
                renderer.set_palette(gpu, part, &placed);
            }
        }
        self.item_bodies = bodies;
        if let Some(files) = effect_files(&self.source, self.play_effects) {
            let effect = self
                .game_effects
                .get(GameEffect::Item as usize)
                .and_then(Option::as_deref);
            self.effects.items(&files, effect, &spots);
        }
        Ok(())
    }

    /// A frame of picking up: `--pick-up` goes for the nearest item ours to
    /// take once the says, walks and fights are done; the walks and the
    /// pick-ups go to the session.
    fn gather(&mut self, world: &World, now: Millis, remote: &Remote) {
        let Some(me) = world.my_entity() else {
            return;
        };
        if self.pick_up_script
            && self.ready_since.is_some()
            && !me.dead
            && self.fighter.foe().is_none()
            && self.gatherer.item().is_none()
            && let Some(vid) = ground::nearest_item(world, me.track.point(now), &self.tried)
        {
            println!("picking up vid {vid}");
            self.tried.insert(vid);
            self.gatherer.go_for(vid);
        }
        let walls = self.walls.as_ref().and_then(|(_, walls)| walls.as_ref());
        for command in self.gatherer.frame(world, now, walls) {
            remote.send(command);
        }
    }

    /// A frame of talking: `--shop` goes to the nearest NPC once the says,
    /// walks, fights and pick-ups are done; the walk and the talk go to the
    /// session. Walking away from an open shop closes it.
    fn talk(&mut self, world: &World, now: Millis, remote: &Remote) {
        let Some(me) = world.my_entity() else {
            return;
        };
        if self.shop_script
            && self.ready_since.is_some()
            && !me.dead
            && self.fighter.foe().is_none()
            && self.gatherer.item().is_none()
            && self.talker.npc().is_none()
            && world.shop.is_none()
            && self.talked.is_empty()
            && let Some(vid) = shop::nearest_npc(world, me.track.point(now), now, &self.talked)
        {
            println!("talking to vid {vid}");
            self.talked.insert(vid);
            self.talker.go_to(vid);
        }
        let walls = self.walls.as_ref().and_then(|(_, walls)| walls.as_ref());
        for command in self.talker.frame(world, now, walls) {
            remote.send(command);
        }
        let open = world.shop.as_ref().map(|shop| shop.vid);
        if open.is_none() {
            self.left_shop = None;
        }
        if open.is_some() && open != self.left_shop && shop::walked_away(world, now) {
            self.left_shop = open;
            remote.send(Command::CloseShop);
        }
        let keeper = world.storeroom.map(|room| room.vid);
        if keeper.is_none() {
            self.left_storeroom = None;
        }
        if let Some(vid) = keeper
            && keeper != self.left_storeroom
            && shop::walked_away_from(world, now, vid)
        {
            self.left_storeroom = keeper;
            remote.send(Command::CloseStoreroom);
        }
        let teacher = world.teacher.map(|teacher| teacher.vid);
        if teacher.is_none() {
            self.left_teacher = None;
        }
        if let Some(vid) = teacher
            && teacher != self.left_teacher
            && shop::walked_away_from(world, now, vid)
        {
            self.left_teacher = teacher;
            remote.send(Command::CloseTeacher);
        }
        let smith = world.upgrade.as_ref().and_then(|offer| offer.smith);
        if smith.is_none() {
            self.left_smith = None;
        }
        if let Some(vid) = smith
            && smith != self.left_smith
            && shop::walked_away_from(world, now, vid)
        {
            self.left_smith = smith;
            remote.send(Command::CloseUpgrade);
        }
    }

    /// A frame of walking with the movement keys (`steer.rs`): they lead
    /// our character when nothing else does (a fight, a pick-up, a talk, a
    /// skill's motion, the scripted walks).
    fn steer(&mut self, world: &World, now: Millis, remote: &Remote) {
        let none = FightMotions::default();
        let fight = world
            .my_entity()
            .and_then(|me| self.by_key.get(&ActorKey::of(me)).copied().flatten())
            .and_then(|index| self.models.get(index))
            .map_or(&none, |model| &model.fight);
        let others = self.fighter.leads(fight, now)
            || self.gatherer.item().is_some()
            || self.talker.npc().is_some()
            || self.skill_until.is_some_and(|until| now < until)
            || self.ready_since.is_none();
        let walls = self.walls.as_ref().and_then(|(_, walls)| walls.as_ref());
        for command in self
            .steering
            .frame(world, now, self.camera.yaw, walls, others)
        {
            remote.send(command);
        }
    }

    /// What using skill `skill` asks of the session (`docs/specs/ui.md`,
    /// "Skills"): its motion, facing `foe` (else our target) if it can be
    /// fought, or the player it goes on; nothing while our character is
    /// dead or the motion of the skill used last still plays. Else why it
    /// cannot be used: not learned, the wrong weapon or none, no foe for a
    /// skill that needs one, its target too far, not enough mana. A skill used on oneself (`CAN_USE_FOR_ME`) is used on our
    /// character, one for others (`ONLY_FOR_ALLIANCE`) on the player we
    /// chose, else on us. A charging skill (`CHARGE_ATTACK`) on a foe out
    /// of reach but within [`CHARGE_FAR`] runs up to it first: the walk is
    /// asked for, and [`Game::charge`] uses the skill there.
    fn use_skill(
        &mut self,
        world: &World,
        now: Millis,
        skill: u8,
        foe: Option<u32>,
    ) -> Result<Option<Command>, String> {
        if world.keeps_stall() {
            return Err(OUR_SHOP.to_owned());
        }
        // Dead, on the ground or stunned we use none, and none cools down.
        let able =
            |me: &&Entity| !me.dead && me.lying(now).is_none() && !me.shows(EntityState::Stunned);
        let Some(me) = world.my_entity().filter(able) else {
            return Ok(None);
        };
        let (grade, level) = match world.skills.get(&skill) {
            Some(known) if known.level > 0 => (known.grade, known.level),
            _ => return Err("You have not learned this skill yet.".to_owned()),
        };
        if let Some((_, until)) = self.cooldowns.get(&skill).filter(|(_, until)| now < *until) {
            let seconds = until.since(now).div_ceil(1_000);
            return Err(format!("The skill is ready again in {seconds} s."));
        }
        if self.skill_until.is_some_and(|until| now < until) {
            return Ok(None);
        }
        if self.holds_pole(world) {
            return Err("Not with a fishing pole in hand.".to_owned());
        }
        let line = self.skills.as_ref().and_then(|s| s.get(u32::from(skill)));
        let weapon = world
            .items
            .get(&(Window::Inventory, WORN_FROM + WEAPON_POSITION))
            .and_then(|item| self.items.as_ref()?.get(item.vnum))
            .and_then(|info| weapon_grip(&info.record).map(|_| info.record.subtype));
        if let Some(line) = line
            && !weapon_allows(line, weapon)
        {
            return Err(match weapon {
                None => "This skill needs a weapon.",
                Some(_) => "This skill cannot be used with this weapon.",
            }
            .to_owned());
        }
        let flag = |flag: &str| line.is_some_and(|line| line.has_flag(flag));
        let reach = self
            .skill_ranges
            .get(&skill)
            .map_or(0.0, |metres| metres * 100.0)
            .max(SKILL_REACH);
        let cost = self
            .skill_costs
            .get(&skill)
            .map(|cost| skills::work_out(cost, world, level));
        let here = me.track.point(now);
        let target = match aim_skill(world, now, me, &flag, foe, reach, cost)? {
            Aim::At(target) => target,
            Aim::Charge { foe, to } => {
                let path = walls::path(self.walls(), here, to);
                if path.is_empty() {
                    return Err("Too far away.".to_owned());
                }
                self.charging = Some(Charge {
                    skill,
                    foe,
                    until: now.plus(CHARGE_TIME),
                });
                return Ok(Some(Command::MoveTo { path }));
            }
        };
        let motion = skill_motion(skill)
            .zip(self.my_model(me))
            .and_then(|(number, model)| {
                let once = model.fight.skill_for(number, grade)?;
                model.fight.get(once)
            });
        // Who it flies at, for one that lands from afar: its target, else
        // (one that needs none) the nearest in front of us. One that bursts
        // around us is the server's to land.
        let lands = flag("ATTACK_SKILL")
            && !flag("STANDING_SKILL")
            && motion.is_some_and(|motion| motion.shot.is_some());
        let near = |vid: &u32| {
            let there = world.entities.get(vid).map(|them| them.track.point(now));
            *vid != me.vid && there.is_some_and(|there| here.distance(there) <= reach)
        };
        let at = target.filter(|_| lands).filter(near).or_else(|| {
            let wanted = lands && !flag("NEED_TARGET");
            wanted
                .then(|| fight::ahead(world, (here, me.angle), reach, now))
                .and_then(|found| found.first().copied())
        });
        let aim = match at {
            Some(vid) if flag("FAN_RANGE") => fight::fan(world, here, vid, reach, now),
            at => at.into_iter().collect(),
        };
        let angle = at
            .or(target)
            .filter(|vid| *vid != me.vid)
            .and_then(|vid| world.entities.get(&vid))
            .map_or(me.angle, |them| here.angle_to(them.track.point(now)));
        // Not again until its motion played out.
        let length = motion.map_or(0.0, |motion| motion.animation.duration);
        self.skill_until = Some(now.plus((f64::from(length) * 1000.0) as u64));
        self.fighter.used_skill(now, aim);
        self.start_cooldown(world, now, skill, level);
        self.charging = None;
        Ok(Some(Command::UseSkill {
            skill,
            angle,
            target,
            motion: None,
            to: None,
        }))
    }

    /// A frame of a charging skill on its way: once our
    /// character is within [`CHARGE_NEAR`] of its foe, the skill is used;
    /// a foe gone or dead, our death or [`CHARGE_TIME`] passing ends it.
    pub(crate) fn charge(&mut self, world: &World, now: Millis, remote: &Remote) {
        let Some(charge) = self.charging else {
            return;
        };
        let Some(end) = charge.end(world, now) else {
            return;
        };
        self.charging = None;
        let used = end.and_then(|()| {
            let command = self
                .use_skill(world, now, charge.skill, Some(charge.foe))?
                .ok_or("The last skill still plays.")?;
            if remote.send(command) {
                Ok(())
            } else {
                Err("No session runs.".to_owned())
            }
        });
        if let Err(why) = used {
            say!("skill {} not used: {why}", charge.skill);
            self.uncharged = Some(why);
        }
    }

    /// Starts skill `skill`'s cooldown, at `level`: its formula in the
    /// client's skill table, worked out with openm2's skill power and our
    /// points, as the server does (`docs/specs/ui.md`, "Skills"). No
    /// formula, no cooldown.
    fn start_cooldown(&mut self, world: &World, now: Millis, skill: u8, level: u8) {
        let Some(formula) = self.skill_cooldowns.get(&skill) else {
            return;
        };
        let seconds = skills::work_out(formula, world, level);
        if let Ok(seconds) = u64::try_from(seconds)
            && seconds > 0
        {
            // Shorter by our casting speed, as the server says it.
            let casting = world.points.get(&CASTING_SPEED).copied().unwrap_or(0);
            let left = u64::from(100_u32.saturating_sub(casting));
            self.cooldowns
                .insert(skill, (now, now.plus(seconds.saturating_mul(10 * left))));
        }
    }

    /// The cooldowns under way at `now`, as the icons show them; those
    /// over are forgotten.
    fn cooldowns_at(&mut self, now: Millis) -> BTreeMap<u8, Cooldown> {
        self.cooldowns.retain(|_, (_, until)| now < *until);
        self.cooldowns
            .iter()
            .map(|(skill, (from, until))| {
                let left = until.since(now);
                let whole = until.since(*from).max(1);
                let cooldown = Cooldown {
                    left: u16::try_from(left * 1_000 / whole).unwrap_or(1_000),
                    seconds: u32::try_from(left.div_ceil(1_000)).unwrap_or(u32::MAX),
                };
                (*skill, cooldown)
            })
            .collect()
    }

    /// Our character's model, if it was read.
    fn my_model(&self, me: &Entity) -> Option<&ActorModel> {
        self.by_key
            .get(&ActorKey::of(me))
            .copied()
            .flatten()
            .and_then(|index| self.models.get(index))
    }

    /// A frame of `--skill`: once the says, walks, fights, pick-ups and
    /// talks are done and the server told our skills, uses the skill at
    /// the nearest monster, once. Why it could not is printed.
    fn skill_script(&mut self, world: &World, now: Millis, remote: &Remote) {
        let Some(skill) = self.skill_script else {
            return;
        };
        let Some(me) = world.my_entity() else {
            return;
        };
        let Some(ready) = self.ready_since else {
            return;
        };
        if me.dead
            || self.fighter.foe().is_some()
            || self.gatherer.item().is_some()
            || self.talker.npc().is_some()
            || (world.skills.is_empty() && ready.elapsed() < SKILL_WAIT)
        {
            return;
        }
        self.skill_script = None;
        let foe = fight::nearest_foe(world, me.track.point(now), now, me.vid);
        if let Some(vid) = foe
            && world.target != Some(vid)
        {
            remote.send(Command::Target { vid });
        }
        match self.use_skill(world, now, skill, foe) {
            Ok(Some(command)) => {
                println!("using skill {skill}");
                remote.send(command);
            }
            Ok(None) => println!("skill {skill} not used"),
            Err(why) => println!("skill {skill} not used: {why}"),
        }
    }

    /// A frame of our fighting: `--fight` goes for the nearest monster once
    /// the says and walks are done; the swings and hits go to the session.
    /// Returns why our bow doesn't shoot, once each time it doesn't.
    fn fight(&mut self, world: &World, now: Millis, remote: &Remote) -> Option<&'static str> {
        let (Some(me), Some(place)) = (world.my_entity(), self.my_place) else {
            return None;
        };
        let model = self
            .by_key
            .get(&ActorKey::of(me))
            .copied()
            .flatten()
            .and_then(|index| self.models.get(index))?;
        if self.fight_script
            && self.ready_since.is_some()
            && !me.dead
            && self.fighter.foe().is_none()
            && self.gatherer.item().is_none()
            && let Some(vid) = fight::nearest_foe(world, me.track.point(now), now, me.vid)
        {
            println!("fighting vid {vid}");
            self.fighter.press_on(vid);
        }
        let stance = Stance {
            fight: &model.fight,
            place,
            bodies: &self.bodies,
            now,
            walls: self.walls.as_ref().and_then(|(_, walls)| walls.as_ref()),
            arrows: world
                .items
                .contains_key(&(Window::Inventory, WORN_FROM + ARROW_POSITION)),
        };
        for command in self.fighter.frame(world, &stance) {
            remote.send(command);
        }
        for target in self.fighter.take_shots() {
            self.effects.shot(me.vid, target);
        }
        self.fighter.take_refusal()
    }

    /// What a press at a spot of the view (`x`, `y` from −1 to 1, y up)
    /// is on (`picked`): an item on the ground under it, what the label there
    /// names (`named`), or an entity under it but `me`: our own character,
    /// or nobody while our shop stands in its place.
    fn picked_at(
        &self,
        me: u32,
        aspect: f32,
        (x, y): (f32, f32),
        named: Option<Picked>,
    ) -> Option<Picked> {
        let (origin, direction) = self.camera.ray(aspect, x, y);
        let item = fight::pick(&self.item_bodies, origin, direction, me).map(|(_, vid)| vid);
        picked(item, named, || self.entity_at(me, aspect, x, y))
    }

    /// The nearest entity under a spot of the view (`x`, `y` from −1 to 1,
    /// y up) but our own character.
    fn entity_at(&self, me: u32, aspect: f32, x: f32, y: f32) -> Option<u32> {
        let (origin, direction) = self.camera.ray(aspect, x, y);
        fight::pick(&self.bodies, origin, direction, me).map(|(_, vid)| vid)
    }

    /// The names over characters' heads (`nametags.rs`) with a game
    /// master's mark, the names over the items on the ground and the damage
    /// numbers over heads, for a view of `width` × `height` with the
    /// interface at `scale`, at `now` (the marks fade); the signs of players'
    /// shops, over their names; and what of them can be clicked.
    fn labels(
        &self,
        world: &World,
        (width, height): (u32, u32),
        scale: f32,
        now: Millis,
    ) -> (Vec<Label>, Named) {
        let size = (width as f32, height.max(1) as f32);
        let view_proj = self.camera.view_proj(size.0 / size.1);
        let screen = |point: Vec3| projected(view_proj, point, size);
        // Items lying together: their names over the tallest, stacked.
        let spots: Vec<Vec3> = self.item_bodies.iter().map(|b| b.feet).collect();
        let stacks = ground::stacked(&spots);
        let mut tops = vec![0.0f32; spots.len()];
        for (body, (first, _)) in self.item_bodies.iter().zip(&stacks) {
            if let Some(top) = tops.get_mut(*first) {
                *top = top.max(body.height);
            }
        }
        let (vids, names): (Vec<u32>, Vec<Label>) = self
            .item_bodies
            .iter()
            .zip(&stacks)
            .filter_map(|(body, &(first, line))| {
                let item = world.ground.get(&body.vid)?;
                let feet = self.item_bodies.get(first)?.feet;
                let top = tops.get(first)?;
                let (x, y) = screen(feet + Vec3::Z * (top + ITEM_NAME_HEIGHT))?;
                let label = Label {
                    at: (x, y - line as f32 * ITEM_NAME_LINE * scale),
                    text: ground::item_name(self.items.as_ref(), item.vnum),
                    colour: ground::name_colour(item, world),
                    size: 0.0,
                    lead: None,
                    image: None,
                    icon: None,
                    board: None,
                };
                Some((body.vid, label))
            })
            .unzip();
        let me = world.me.as_ref().map(|me| me.vid);
        // Names over the characters near ours, the farthest first so that
        // nearer ones are drawn over them.
        let here = me
            .and_then(|vid| self.bodies.iter().find(|b| b.vid == vid))
            .map_or(self.camera.target, |b| b.feet);
        let mut tagged: Vec<_> = self
            .bodies
            .iter()
            .filter(|_| self.names)
            .filter_map(|body| {
                let distance = here.distance(body.feet);
                if distance > NAME_REACH {
                    return None;
                }
                let entity = world.entities.get(&body.vid)?;
                let mut tag = nametags::name_tag(entity, self.monsters.as_ref())?;
                if world.duels_with(body.vid) {
                    tag.colour = nametags::RIVAL;
                } else if fellow(world, body.vid) {
                    tag.colour = nametags::FELLOW;
                }
                Some((distance, body, tag))
            })
            .collect();
        tagged.sort_by(|a, b| b.0.total_cmp(&a.0));
        // The signs too, whether names show or not: a shop is found by its.
        let mut signs: Vec<_> = self
            .bodies
            .iter()
            .filter_map(|body| {
                let distance = here.distance(body.feet);
                let entity = world.entities.get(&body.vid)?;
                let sign = entity.stall.as_ref()?;
                let at = screen(body.feet + Vec3::Z * (body.height + NAME_HEIGHT))?;
                let marked = self.names
                    && nametags::name_tag(entity, self.monsters.as_ref())
                        .is_some_and(|tag| tag.master);
                let guild = self.names && nametags::guild(world, body.vid, at).is_some();
                let line = nametags::sign_line(marked, guild) * scale;
                let label = nametags::sign((at.0, at.1 - line), &sign.name);
                (distance <= NAME_REACH).then_some((distance, body.vid, label))
            })
            .collect();
        signs.sort_by(|a, b| b.0.total_cmp(&a.0));
        let tags = tagged.into_iter().flat_map(|(_, body, tag)| {
            let Some(at) = screen(body.feet + Vec3::Z * (body.height + NAME_HEIGHT)) else {
                return Vec::new();
            };
            let guild = nametags::guild(world, body.vid, (at.0, at.1 - NAME_LINE * scale));
            let line = if guild.is_some() { 2.0 } else { 1.0 };
            let mark = tag
                .master
                .then(|| nametags::mark((at.0, at.1 - line * NAME_LINE * scale), now.0));
            let name = Label {
                at,
                lead: tag.lead(),
                text: tag.name,
                colour: tag.colour,
                size: 0.0,
                image: None,
                icon: None,
                board: None,
            };
            std::iter::once(name).chain(guild).chain(mark).collect()
        });
        let mut labels: Vec<Label> = tags.collect();
        let mut named = Named {
            vids,
            ..Named::default()
        };
        for (_, vid, label) in signs {
            named.signs.insert(labels.len(), vid);
            labels.push(label);
        }
        named.first = labels.len();
        labels.extend(names);
        (labels, named)
    }

    /// Says the `--say` lines once in the world, then starts the next
    /// scripted walk once the last one ended; notes when the walks are done
    /// (from then on, fighting may move us).
    fn walk(&mut self, world: &World, now: Millis, remote: &Remote) {
        // Our spawn ends a walk: the first waits for it.
        let Some(me) = world.my_entity().filter(|_| world.placed) else {
            return;
        };
        for text in self.says.drain(..) {
            remote.send(Command::Chat {
                kind: ChatKind::Talk,
                text,
            });
        }
        let idle = !me.track.is_walking(now) && self.walking_to.is_none_or(|to| me.track.to == to);
        if self.ready_since.is_some() || !idle || self.map.is_none() {
            return;
        }
        let Some((dx, dy)) = self.walks.pop() else {
            self.ready_since.get_or_insert_with(Instant::now);
            return;
        };
        let from = me.track.point(now);
        let to = Point::new(
            from.x.saturating_add(dx.saturating_mul(100)),
            from.y.saturating_add(dy.saturating_mul(100)),
        );
        let speed = world.run_speed;
        let path = walls::path(self.walls(), from, to);
        let Some(&end) = path.last() else {
            println!(
                "not walking from ({}, {}) to ({}, {}): walls all round",
                from.x, from.y, to.x, to.y
            );
            return;
        };
        let short = if end == to {
            String::new()
        } else {
            format!(", as near to ({}, {}) as the walls let us", to.x, to.y)
        };
        println!(
            "walking from ({}, {}) to ({}, {}) at {speed} cm/s, {} leg{}{short}",
            from.x,
            from.y,
            end.x,
            end.y,
            path.len(),
            if path.len() == 1 { "" } else { "s" }
        );
        self.walking_to = Some(end);
        self.ready_since = None;
        remote.send(Command::MoveTo { path });
    }

    /// The point on the ground under a spot of the view (`x`, `y` from −1
    /// to 1, y up).
    fn ground_at(&self, aspect: f32, x: f32, y: f32) -> Option<Point> {
        let map = self.map.as_ref()?;
        let (origin, direction) = self.camera.ray(aspect, x, y);
        let hit = map.loaded.pick(origin, direction, REACH)?;
        self.to_world(hit)
    }

    /// Where a point of the scene is in a view of this size, in pixels, if
    /// in front of the camera.
    fn on_screen(&self, point: Vec3, size: (f32, f32)) -> Option<(f32, f32)> {
        projected(self.camera.view_proj(size.0 / size.1), point, size)
    }

    fn scene(&self) -> Option<Scene> {
        let map = self.map.as_ref()?;
        Some(m2_scene::scene(&map.loaded, self.camera, self.fog))
    }

    /// A line for the window title in the game.
    fn status(&self, world: &World, now: Millis) -> Option<String> {
        let (me, map) = (world.me.as_ref()?, self.map.as_ref()?);
        let here = world
            .my_entity()
            .map(|e| e.track.point(now))
            .unwrap_or_default();
        Some(format!(
            "{} on {} ({:.0} m, {:.0} m), {} around",
            shown(&me.name),
            map.entry.name(),
            (f64::from(here.x) - f64::from(map.entry.base[0])) / 100.0,
            (f64::from(here.y) - f64::from(map.entry.base[1])) / 100.0,
            world.entities.len().saturating_sub(1)
        ))
    }
}

/// Where a point of the scene is in a view of `w` × `h` pixels drawn
/// through `view_proj`, if in front of the camera.
fn projected(view_proj: Mat4, point: Vec3, (w, h): (f32, f32)) -> Option<(f32, f32)> {
    let clip = view_proj * point.extend(1.0);
    if clip.w <= 0.0 {
        return None;
    }
    let ndc = clip.truncate() / clip.w;
    Some(((ndc.x + 1.0) * 0.5 * w, (1.0 - ndc.y) * 0.5 * h))
}

/// How fast an entity's single attacks play: a monster's at its attack
/// speed, which the server times its bites by.
fn attack_rate(kind: EntityKind, speed: u8) -> f32 {
    match (kind, speed) {
        (EntityKind::Monster, speed) if speed > 0 => f32::from(speed) / 100.0,
        _ => 1.0,
    }
}

/// The motion of the emote `emoting` for who does it.
fn motion_of(emoting: &Emoting, world: &World) -> String {
    let partner = emoting.with.and_then(|other| world.entities.get(&other));
    let race = partner.map_or(0, |partner| partner.race);
    emote_motion(emoting.emote, emoting.asked, race)
}

/// What starts or ends an entity's one-shot motion this frame.
#[derive(Debug, Clone, Copy)]
struct OnceInput {
    /// It is dead.
    dead: bool,
    /// It walks.
    moving: bool,
    /// An attack move came that has not played yet.
    attack: bool,
    /// The attack's combo step, from 1, for a combo move.
    step: Option<u8>,
    /// Which of its single attacks a monster makes, from 1; 0 for any.
    numbered: Option<u8>,
    /// It lies, thrown down from behind or from the front, for so many
    /// seconds.
    fall: Option<(bool, f32)>,
    /// For a skill move: its skill motion number and the grade to play.
    skill: Option<(u8, u8)>,
    /// Seconds into its motion since the attack move started: it starts
    /// that far in (an attack made long before we saw it is over at once).
    since: f32,
    /// It took damage.
    hit: bool,
    /// For picking an attack among its variants ([`attack_seed`]: the same
    /// for the picture and our hits).
    attack_seed: u64,
    /// For picking a flinch.
    flinch_seed: u64,
}

/// What an entity in other clothes goes on playing, `once` until then, and
/// the emote it was shown doing: an emote's motions are its model's own, so
/// one that still plays is looked up again, to go on where it is.
fn in_other_clothes(
    once: Option<(Once, f32)>,
    emote_seen: Option<Millis>,
) -> (Option<(Once, f32)>, Option<Millis>) {
    match once {
        Some((Once::Emote(_), _)) => (None, None),
        _ => (once, emote_seen),
    }
}

/// The one-shot motion an entity plays from now, `current` until then: an
/// emote that ended (it does no `emoting` any more) stops, and one that
/// begins (`begins`: its motion, if the actor has one, and when it started)
/// takes the place of what played, as far in as it is old.
fn next_emote(
    current: Option<(Once, f32)>,
    emoting: bool,
    begins: Option<(Option<Once>, Millis)>,
    now: Millis,
) -> Option<(Once, f32)> {
    if let Some((Some(once), starts)) = begins {
        return Some((once, now.0.saturating_sub(starts.0) as f32 / 1000.0));
    }
    current.filter(|(once, _)| emoting || !matches!(once, Once::Emote(_)))
}

/// The one-shot motion an entity plays from now (`docs/specs/render.md`,
/// "Playing"):
/// - dead, it falls once and stays down, one thrown down as it lies; back
///   alive, it stands again;
/// - thrown down, it falls and lies until it may get up, then gets up;
/// - a new attack or skill move starts the attack's or the skill's motion,
///   as far in as the move is old;
/// - damage makes it flinch, unless it is attacking;
/// - walking ends any of them.
fn next_once(
    current: Option<(Once, f32)>,
    fight: &FightMotions,
    input: OnceInput,
) -> Option<(Once, f32)> {
    let thrown = input.fall.and_then(|(behind, since)| {
        let once = fight.thrown_for(behind)?;
        Some(match current {
            Some((Once::Thrown(_), _)) => current?,
            _ => (once, since),
        })
    });
    if input.dead {
        return match current {
            Some((Once::Dead | Once::Thrown(_), _)) => current,
            _ => thrown.or_else(|| fight.dead.as_ref().map(|_| (Once::Dead, 0.0))),
        };
    }
    if thrown.is_some() {
        return thrown;
    }
    let current = match current {
        Some((Once::Thrown(behind), _)) => fight.rising_for(behind).map(|once| (once, 0.0)),
        _ => current,
    };
    let current = current.filter(|(once, _)| *once != Once::Dead && !input.moving);
    if input.attack {
        let once = match input.skill {
            Some((number, grade)) => fight.skill_for(number, grade),
            None => input
                .numbered
                .and_then(|number| fight.attack_numbered(number))
                .or_else(|| fight.attack_for(input.step, input.attack_seed)),
        };
        return once.map(|once| (once, input.since)).or(current);
    }
    let attacking = current.is_some_and(|(once, _)| once.is_attack());
    if input.hit && !attacking && !input.moving {
        return fight
            .damage_for(input.flinch_seed)
            .map(|once| (once, 0.0))
            .or(current);
    }
    current
}

/// Everything drawn this frame but the map's objects (the map draws them):
/// its areas, the characters and the items on the ground.
fn draw_lists(drawn: &Drawn) -> (Vec<&GpuArea>, Vec<&GpuPart>) {
    let areas = drawn
        .map
        .as_ref()
        .map(|m| m.areas.iter().collect())
        .unwrap_or_default();
    let mut parts: Vec<&GpuPart> = drawn
        .entities
        .values()
        .filter(|e| !e.hidden)
        .flat_map(|e| {
            e.parts
                .iter()
                .chain(e.mount.iter().flat_map(|mount| mount.parts.iter()))
        })
        .collect();
    parts.extend(drawn.ground.values().flat_map(|i| i.parts.iter()));
    (areas, parts)
}

/// What a frame came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FrameEnd {
    Continue,
    Quit,
}

/// What the window and `--screenshot` both run: the session, the screens,
/// the world and the ring of characters, a frame at a time.
struct Client<'a> {
    args: &'a PlayArgs,
    game: Game,
    interface: PlayInterface,
    connection: Option<Connection>,
    drawn: Drawn,
    showcase: Showcase,
    /// Draws the pictures of Build mode's lists.
    pictures: pictures::Painter,
    /// The loading screen was drawn once the game began: the map loads next.
    loading_drawn: bool,
    /// Since when the select (or create) screen is up.
    choosing_since: Option<Instant>,
    /// Why the last session ended, if it failed.
    last_failure: Option<String>,
    /// Logins so far.
    logins: u32,
    /// A line for the window title.
    title: String,
    /// The server's providers, once it says.
    providers: Option<Asking>,
    /// The last frame waited for the browser of a sign-in.
    signing_in: bool,
    /// The browser came back (or the sign-in ended): the window comes to
    /// the front at the next frame.
    come_back: bool,
    /// The player's settings, as the Settings window shows them, and their
    /// file.
    settings: Settings,
    settings_file: Option<Box<dyn PlayerFile>>,
    /// The display's scale factor, once the window is open.
    display: Option<f64>,
    /// Since when the settings changed without being written.
    unsaved: Option<Instant>,
    /// The game's own server, the Servers board's first row, if there is
    /// one: its name and where it is.
    official: Option<(String, ServerAddress)>,
    /// The player's servers, the board's other rows, and their file.
    book: ServersFile,
    book_file: Option<Box<dyn PlayerFile>>,
    /// The server joined: the one a sign-in goes to.
    server: Option<ServerNet>,
    /// How the board's servers answer, asked last.
    pings: Option<Pings>,
    /// The check of a server being joined.
    checking: Option<Checking>,
    /// The player's pointer and keys.
    hands: Hands,
    /// The size of the view last drawn, in pixels.
    view: (u32, u32),
    /// The agent that plays, if one does.
    agent: Option<Seat>,
    /// This frame is a picture an agent asked for: nothing of the agent
    /// shows in it.
    pictured: bool,
}

/// The skills' cooldown and mana cost formulas and their targets' ranges
/// (metres), by skill (`docs/specs/ui.md`, "Skills").
type SkillNumbers = (
    BTreeMap<u8, Formula>,
    BTreeMap<u8, Formula>,
    BTreeMap<u8, f64>,
);

/// [`SkillNumbers`] from the source's skills file.
fn load_skill_numbers(source: &Source) -> Result<SkillNumbers> {
    let (numbers, from) = source.skill_numbers()?;
    let formulas = |list: &[(u32, String)]| -> BTreeMap<u8, Formula> {
        list.iter()
            .filter_map(|(vnum, text)| {
                let skill = u8::try_from(*vnum).ok()?;
                let formula = Formula::parse(text).ok()?;
                Some((skill, formula))
            })
            .collect()
    };
    let cooldowns = formulas(&numbers.cooldowns);
    let costs = formulas(&numbers.costs);
    let ranges = numbers
        .ranges
        .iter()
        .filter_map(|(vnum, metres)| Some((u8::try_from(*vnum).ok()?, *metres)))
        .collect();
    say!("skill cooldowns: {} from {from}", cooldowns.len());
    say!("skill mana costs: {} from {from}", costs.len());
    Ok((cooldowns, costs, ranges))
}

/// The files effects are read from, the asset folder's, unless effects are
/// off (`--no-effects`).
fn effect_files(source: &Source, on: bool) -> Option<Assets<'_>> {
    on.then(|| source.files())
}

impl<'a> Client<'a> {
    /// The client, its game read from the asset folder `store` keeps (each
    /// call a store of the same files: a clone of one), made again while a
    /// file it reads comes late; the player's own files from `player`. A
    /// store whose files are there makes it at once.
    fn new(
        args: &'a PlayArgs,
        store: &dyn Fn() -> Box<dyn AssetStore>,
        player: PlayerFiles,
    ) -> Result<Self> {
        let files = store();
        for _ in 0..STARTUP_TRIES {
            let late = files.late();
            if let Some(made) = Self::made(args, store(), &player, late, files.as_ref()) {
                return made.map(|client| client.keeping(player));
            }
        }
        bail!("the asset folder's files kept coming late")
    }

    /// As [`Client::new`], in a page, which can't wait for a file: after a
    /// try whose files came late, it awaits `settled`, the store's reads
    /// of them.
    #[cfg(target_arch = "wasm32")]
    async fn new_in_page<S: Future<Output = ()>>(
        args: &'a PlayArgs,
        store: &dyn Fn() -> Box<dyn AssetStore>,
        settled: impl Fn() -> S,
        player: PlayerFiles,
    ) -> Result<Self> {
        let files = store();
        for _ in 0..STARTUP_TRIES {
            let late = files.late();
            if let Some(made) = Self::made(args, store(), &player, late, files.as_ref()) {
                return made.map(|client| client.keeping(player));
            }
            settled().await;
        }
        bail!("the asset folder's files kept coming late")
    }

    /// The client read from `store`, with the player's files read, its
    /// notes said; none when a file came late after `files` counted
    /// `late`.
    fn made(
        args: &'a PlayArgs,
        store: Box<dyn AssetStore>,
        player: &PlayerFiles,
        late: u64,
        files: &dyn AssetStore,
    ) -> Option<Result<Self>> {
        let mut notes = Vec::new();
        let made = Self::read(args, store, player, &mut notes);
        if files.late() != late {
            return None;
        }
        for note in notes {
            say!("note: {note}");
        }
        Some(made)
    }

    /// The client, keeping the player's files: it writes them when the
    /// player changes what they hold.
    fn keeping(mut self, player: PlayerFiles) -> Self {
        self.settings_file = player.settings;
        self.book_file = player.servers;
        self
    }

    /// The client, its game read from `store` and the player's settings
    /// and servers from `player`, without keeping their files; notes go to
    /// `notes`.
    fn read(
        args: &'a PlayArgs,
        store: Box<dyn AssetStore>,
        player: &PlayerFiles,
        notes: &mut Vec<String>,
    ) -> Result<Self> {
        // A page's store has no folder on disk.
        let source = Source::from_store(store).with_context(|| match &args.assets {
            Some(root) => format!("reading the asset folder {}", root.display()),
            None => "reading the asset folder".to_owned(),
        })?;
        let mut game = Game::new(args, source, notes)?;
        let mut interface = PlayInterface::new(game.source.skin()?, !args.no_interface)?;
        if let Some(path) = &args.logo {
            match read_logo(path) {
                Ok(logo) => interface.set_logo(logo),
                Err(error) => notes.push(format!("the client's logo shows: {error:#}")),
            }
        }
        let settings = player_settings(args, player.settings.as_deref());
        interface.set_settings(settings);
        if let Some(path) = &args.settings {
            interface.set_mark_folder(path.with_file_name(crate::marks::FOLDER));
        }
        interface.set_emotes(&game.source.emote_icons());
        interface
            .ui
            .set_scale(args.scale.scale(None) * settings.interface);
        match game.source.items() {
            Ok(items) => {
                game.items = Some(items.clone());
                if !args.no_interface {
                    interface.set_items(items);
                }
            }
            Err(error) => notes.push(format!(
                "items: {error:#}; worn items are not drawn, items on the ground show as bags, the inventory shows no names or icons"
            )),
        }
        match game.source.skills() {
            Ok(skills) => {
                if !args.no_interface {
                    interface.set_skills(skills.clone());
                }
                game.skills = Some(skills);
            }
            Err(error) => notes.push(format!(
                "skills: {error:#}; characters play no skill motions, the skills window shows numbers"
            )),
        }
        match load_skill_numbers(&game.source) {
            Ok((cooldowns, costs, ranges)) => {
                if !args.no_interface {
                    interface.set_skill_costs(costs.clone());
                }
                game.skill_cooldowns = cooldowns;
                game.skill_costs = costs;
                game.skill_ranges = ranges;
            }
            Err(error) => notes.push(format!(
                "skill table: {error:#}; skills show no cooldown and cost no mana here"
            )),
        }
        let monsters = game.source.monsters();
        game.monsters = Some(monsters.clone());
        if !args.no_interface {
            interface.set_monsters(monsters);
        }
        game.names = settings.names;
        let official = match args.official.clone() {
            Some(name) => Some((name, args.server.address().map_err(anyhow::Error::msg)?)),
            None => None,
        };
        let book = player
            .servers
            .as_deref()
            .map(ServersFile::load)
            .unwrap_or_default();
        Ok(Self {
            args,
            game,
            interface,
            connection: None,
            drawn: Drawn::default(),
            showcase: Showcase::default(),
            // Files made to come late are read as a page's.
            pictures: pictures::Painter::new(args.assets.as_deref().filter(|_| !args.late_files)),
            loading_drawn: false,
            choosing_since: None,
            last_failure: None,
            logins: 0,
            title: String::new(),
            providers: None,
            signing_in: false,
            come_back: false,
            settings,
            settings_file: None,
            display: None,
            unsaved: None,
            official,
            book,
            book_file: None,
            server: None,
            pings: None,
            checking: None,
            hands: Hands::default(),
            view: (0, 0),
            agent: None,
            pictured: false,
        })
    }

    /// The interface's scale: the display's (or `--ui-scale`) times the
    /// player's interface size.
    fn apply_scale(&mut self) {
        let scale = self.args.scale.scale(self.display) * self.settings.interface;
        self.interface.ui.set_scale(scale);
    }

    /// The player changed the settings in the game: they apply at once and
    /// are written to the player's file soon ([`Client::save_settings`]).
    fn change_settings(&mut self, settings: Settings) {
        if settings.refusals != self.settings.refusals
            && self.in_game()
            && let Some(connection) = &self.connection
        {
            let refusals = Command::SetRefusals(settings.refusals);
            connection.remote.send(refusals);
        }
        self.settings = settings;
        self.game.sounds.set_volumes(settings.volumes());
        self.game.names = settings.names;
        self.apply_scale();
        self.unsaved.get_or_insert_with(Instant::now);
    }

    /// Writes changed settings to the player's file, if there is one: half
    /// a second after they changed (a slider dragged writes it a few times,
    /// not every frame), or at once with `now`.
    fn save_settings(&mut self, now: bool) {
        let Some(since) = self.unsaved else {
            return;
        };
        if !now && since.elapsed() < SAVE_SETTINGS_AFTER {
            return;
        }
        self.unsaved = None;
        if let Some(file) = &self.settings_file
            && let Err(error) = self.settings.write(file.as_ref())
        {
            say!("note: the settings were not saved: {error:#}");
        }
    }

    /// Loads the interface's art and pipeline for targets of `format`.
    fn attach(&mut self, gpu: &Gpu, format: wgpu::TextureFormat) -> Result<()> {
        let filter = self.args.scale.filter();
        self.interface
            .attach(gpu, format, &self.game.source.files(), filter)
    }

    /// Starts a session, unless one runs.
    fn connect(&mut self, mut config: SessionConfig, character: CharacterChoice) {
        if self.connection.is_some() {
            return;
        }
        config.character = character;
        self.reset_world();
        self.last_failure = None;
        let Some(net) = self.server.clone() else {
            self.interface.fail("Join a server first.");
            return;
        };
        self.logins += 1;
        match Connection::start(self.args, net, config, self.logins) {
            Ok(connection) => self.connection = Some(connection),
            Err(error) => {
                let text = format!("{error:#}");
                say!("error: {text}");
                self.interface.fail(&text);
                self.last_failure = Some(text);
            }
        }
    }

    /// The character choice of a login from the window: `--slot`, else the
    /// select screen.
    fn choice(&self) -> CharacterChoice {
        self.args
            .slot
            .map_or(CharacterChoice::Ask, CharacterChoice::Slot)
    }

    /// The Servers board's rows: the game's own server, then the player's.
    fn server_rows(&self) -> Vec<ServerRow> {
        let official = self.official.iter().map(|(name, address)| ServerRow {
            name: name.clone(),
            address: address.clone(),
            official: true,
        });
        let saved = self.book.servers.iter().map(|server| ServerRow {
            name: server.name.clone(),
            address: server.address.clone(),
            official: false,
        });
        official.chain(saved).collect()
    }

    /// The index in the player's file of the board's row `at`; none for
    /// the game's own server.
    fn saved_index(&self, at: usize) -> Option<usize> {
        match self.official {
            Some(_) => at.checked_sub(1),
            None => Some(at),
        }
    }

    /// Writes the board's rows, picking `picked` (else the one joined
    /// last, else the first), and asks every server how it answers.
    fn show_servers(&mut self, picked: Option<usize>) {
        let rows = self.server_rows();
        let last = self.book.last.as_deref();
        let picked = picked
            .or_else(|| {
                rows.iter()
                    .position(|row| Some(row.address.place().as_str()) == last)
            })
            .or_else(|| (!rows.is_empty()).then_some(0));
        self.interface.set_server_rows(rows, picked);
        self.ping_servers();
    }

    /// Asks every server of the board how it answers, a few at once, the
    /// answers coming as they come; those of an earlier round are dropped.
    fn ping_servers(&mut self) {
        self.interface.servers_asking();
        let rows = self
            .server_rows()
            .into_iter()
            .map(|row| row.address)
            .enumerate()
            .collect();
        self.pings = Some(Pings::start(rows));
    }

    /// The board's answers: how its servers answered, and what joining one
    /// found.
    fn follow_servers(&mut self) {
        if let Some(pings) = &mut self.pings {
            for (at, reach) in pings.poll() {
                self.interface.set_server_state(at, &reach.text());
            }
        }
        let Some(found) = self.checking.as_mut().and_then(Checking::poll) else {
            return;
        };
        self.checking = None;
        self.interface.set_checking(false);
        let (at, check) = found;
        let name = self
            .interface
            .server_row(at)
            .map(|row| crate::interface::printable(&row.name))
            .unwrap_or_default();
        match check {
            Check::Trusted(trust) => self.enter_server(at, trust),
            Check::Ask(key) => {
                self.interface.server_status("");
                self.interface.ask_trust(at, key);
            }
            Check::KeyChanged(why) => {
                say!("note: {name}: {why}");
                self.interface.server_status(&format!(
                    "The key of {name} changed. If its owner says so, remove it and add it again."
                ));
            }
            Check::Failed(why) => self
                .interface
                .server_status(&crate::screens::sentence(&why)),
        }
    }

    /// What the Servers board asked for.
    fn server_action(&mut self, action: ServerAction) {
        match action {
            ServerAction::Join(at) => self.join(at),
            ServerAction::Save { at, name, address } => {
                let server = SavedServer { name, address };
                let saved = match at {
                    // A change: only of one of the player's servers.
                    Some(at) => {
                        let Some(index) = self.saved_index(at) else {
                            return;
                        };
                        let Some(old) = self.book.servers.get_mut(index) else {
                            return;
                        };
                        *old = server;
                        index
                    }
                    None if self.book.servers.len() >= crate::servers::MAX_SERVERS => {
                        self.interface.server_status(&format!(
                            "The list holds at most {} servers.",
                            crate::servers::MAX_SERVERS
                        ));
                        return;
                    }
                    None => {
                        self.book.servers.push(server);
                        self.book.servers.len() - 1
                    }
                };
                self.save_servers();
                let row = saved + usize::from(self.official.is_some());
                self.show_servers(Some(row));
            }
            ServerAction::Remove(at) => {
                if let Some(index) = self.saved_index(at)
                    && index < self.book.servers.len()
                {
                    self.book.servers.remove(index);
                    self.save_servers();
                    self.show_servers(None);
                }
            }
            ServerAction::Refresh => self.ping_servers(),
            ServerAction::Trust { at, key, yes } => {
                if !yes {
                    return;
                }
                let Some(index) = self.saved_index(at) else {
                    return;
                };
                if let Some(server) = self.book.servers.get_mut(index) {
                    server.address.set_key(Some(key));
                    let trust = server.address.trust();
                    self.save_servers();
                    self.show_servers(Some(at));
                    self.enter_server(at, trust);
                }
            }
            ServerAction::Quit => {}
        }
    }

    /// Joins the board's row `at`: checks its server first, without
    /// waiting (`follow_servers` carries on).
    fn join(&mut self, at: usize) {
        if self.checking.is_some() {
            return;
        }
        let Some(row) = self.interface.server_row(at).cloned() else {
            return;
        };
        if self.agent.is_some() && !row.address.on_this_machine() {
            self.interface
                .server_status("An agent plays only on servers of this machine.");
            return;
        }
        self.interface.server_status(&format!(
            "Reaching {}...",
            crate::interface::printable(&row.name)
        ));
        self.interface.set_checking(true);
        // The game's own server is never asked about a new key: it is
        // trusted as its settings say, or not at all.
        let may_ask = !row.official;
        match Checking::start(at, row.address, may_ask) {
            Ok(checking) => self.checking = Some(checking),
            Err(error) => {
                self.interface.set_checking(false);
                self.interface
                    .server_status(&format!("Cannot reach the server: {error}."));
            }
        }
    }

    /// The board's row `at` is the server to sign in to, trusted by
    /// `trust`: its Sign in board, and its providers asked for.
    fn enter_server(&mut self, at: usize, trust: Trust) {
        let Some(row) = self.interface.server_row(at).cloned() else {
            return;
        };
        let net = self.net_of(&row.address, trust);
        self.providers = Some(Asking::start(&net));
        self.server = Some(net);
        let place = row.address.place();
        // A world of the page's own is the page's to open, not the file's.
        if !row.address.is_local() {
            self.book.last = Some(place.clone());
            self.save_servers();
        }
        self.interface.join_server(&row.name, &place);
        self.interface.ask_providers();
    }

    /// Where to connect for a server at `address` trusted by `trust`, with
    /// what the provider shows at a sign-in (the settings file's).
    fn net_of(&self, address: &ServerAddress, trust: Trust) -> ServerNet {
        let mut net = address.net_config(trust);
        net.sign_in_prompt = self.args.server.sign_in_prompt;
        net
    }

    /// Writes the player's servers file, if there is one.
    fn save_servers(&mut self) {
        if let Some(file) = &self.book_file
            && let Err(error) = self.book.write(file.as_ref())
        {
            say!("note: the servers were not saved: {error:#}");
        }
    }

    /// The game's own server is the one to sign in to, as its settings
    /// trust it (`--provider` and `--screenshot`, which skip the board).
    fn enter_official(&mut self) -> Result<()> {
        let Some((name, address)) = self.official.clone() else {
            bail!(
                "--provider and --screenshot sign in to the game's server: give --host, or `host` in the settings file (openm2.toml)"
            );
        };
        let net = self.net_of(&address, address.trust());
        self.server = Some(net);
        self.interface.join_server(&name, &address.place());
        Ok(())
    }

    /// Plays the world the page serves under `name`, reached through
    /// `port`: the Servers board's first row, signed in to at once with a
    /// key, as `--provider key` does for the desktop's Singleplayer. The
    /// login screen asks it how to sign in too, for after a logout.
    #[cfg(target_arch = "wasm32")]
    fn play_local(&mut self, name: &str, port: m2_net::web::LocalPort) -> Result<()> {
        self.official = Some((name.to_owned(), ServerAddress::local(name, port)));
        self.enter_official()?;
        self.connect(SessionConfig::device_key(), self.choice());
        if let Some(net) = &self.server {
            self.providers = Some(Asking::start(net));
        }
        Ok(())
    }

    /// Logs out (if still in) and shows why the session failed, if it did.
    fn end_session(&mut self) {
        if let Some(mut connection) = self.connection.take()
            && let Some(text) = connection.finish()
        {
            say!("error: {text}");
            self.interface.fail(&text);
            self.last_failure = Some(text);
        }
        self.reset_world();
    }

    /// Draws the picture of Build mode's button, and what its window shows
    /// and has no picture of yet, for a `width` × `height` screen: one picture a frame, so that the game
    /// goes on smoothly while a page fills.
    fn draw_build_pictures(
        &mut self,
        gpu: &Gpu,
        renderer: &Renderer,
        (width, height): (u32, u32),
    ) -> Result<()> {
        self.interface.draw_build_button(gpu)?;
        let Some((size, looks)) = self.interface.build_looks(width, height) else {
            return Ok(());
        };
        let source = &self.game.source;
        let drawn = self.pictures.draw(gpu, renderer, source, &looks, size)?;
        if let Some((look, view)) = drawn {
            self.interface
                .set_build_picture(gpu, look, view.as_ref(), size);
        }
        Ok(())
    }

    /// The session's world now, and the time, handing on the events the
    /// snapshot took.
    fn world_now(&mut self) -> Option<(World, Millis)> {
        let snapshot = self.connection.as_ref()?.snapshot().ok()?;
        let me = snapshot.world.my_entity().map(|me| me.vid);
        self.on_events(&snapshot.events, me);
        Some((snapshot.world, snapshot.now))
    }

    /// Hands on the events of a snapshot: each comes once, to whoever took
    /// it. `me` is our character's vid.
    fn on_events(&mut self, events: &[Event], me: Option<u32>) {
        for event in events {
            self.interface.on_event(event);
            self.game.on_event(event, me);
            // A new game refuses nothing until we say so.
            if let (Event::EnteredGame(_), Some(connection)) = (event, &self.connection)
                && self.settings.refusals != Refusals::default()
            {
                let refusals = self.settings.refusals;
                connection.remote.send(Command::SetRefusals(refusals));
            }
            if *event == Event::LeftGame {
                // Changing character: the next one's map comes as after a
                // login.
                self.reset_world();
            }
        }
    }

    /// Draws the minimap and, while it is open, the atlas, for a `width` ×
    /// `height` screen, when what they show changed.
    fn update_maps(
        &mut self,
        gpu: &Gpu,
        world: &World,
        now: Millis,
        (width, height): (u32, u32),
    ) -> Result<()> {
        let Some(map) = &self.game.map else {
            return Ok(());
        };
        let folder = map.entry.map.as_bytes().to_vec();
        let name = readable(map.entry.name().as_bytes());
        let areas = map.entry.size;
        let base = (f64::from(map.entry.base[0]), f64::from(map.entry.base[1]));
        let scale = self.interface.ui.scale();
        if let Some(rect) = self.interface.minimap_rect(width, height)
            && let Some(view) = self.game.minimap_view(&self.drawn, world, now)
            && let Some(image) = self.game.maps.minimap(
                &self.game.source.files(),
                self.interface.ui.skins(),
                &folder,
                areas,
                &view,
                rect.w.round() as u32,
                self.interface.minimap_zoom(),
                scale,
            )
        {
            self.interface.set_minimap(gpu, &image)?;
        }
        if let Some(rect) = self.interface.atlas_rect(width, height) {
            let me = world.my_entity().map(|me| {
                let (x, y) = me.track.at(now);
                ((x - base.0, y - base.1), me.angle)
            });
            let side = f64::from(map.entry.area);
            let map_cm = (f64::from(areas[0]) * side, f64::from(areas[1]) * side);
            let size = (rect.w.round() as u32, rect.h.round() as u32);
            if let Some(image) = self.game.maps.atlas(
                &self.game.source,
                self.interface.ui.skins(),
                &folder,
                map_cm,
                me,
                size,
                scale,
            ) {
                self.interface.set_atlas(gpu, &image, &name)?;
            }
        }
        Ok(())
    }

    /// Does `emote`: one for two with the player we have chosen, who is
    /// asked first.
    fn do_emote(&mut self, emote: Emote, world: &World) {
        let me = world.me.as_ref().map(|me| me.vid);
        let chosen = world.target.filter(|vid| {
            let player = |entity: &Entity| {
                matches!(
                    entity.kind,
                    EntityKind::Player | EntityKind::TransformedPlayer
                )
            };
            Some(*vid) != me && world.entities.get(vid).is_some_and(player)
        });
        if emote.together() && chosen.is_none() {
            self.interface.notice("Choose another player first.");
            return;
        }
        if !emote.together() {
            self.game.stand();
        }
        if let Some(connection) = &self.connection {
            let vid = chosen.filter(|_| emote.together());
            connection.remote.send(Command::Emote { emote, vid });
        }
    }

    fn reset_world(&mut self) {
        self.game.reset();
        self.drawn.map = None;
        self.drawn.entities.clear();
        self.drawn.ground.clear();
        self.loading_drawn = false;
    }

    /// One frame: follows the session, carries out what the player asked
    /// for, and draws into `view`.
    fn frame(
        &mut self,
        gpu: &Gpu,
        renderer: &Renderer,
        attachments: &Attachments,
        view: &wgpu::TextureView,
        seconds: f32,
    ) -> Result<FrameEnd> {
        let size = attachments.size();
        self.view = size;
        self.game.pointer = self.pointer();
        let snapshot = self
            .connection
            .as_ref()
            .map(Connection::snapshot)
            .transpose()?;
        let (mut world, now, stage) = match snapshot {
            Some(snapshot) => {
                let me = snapshot.world.my_entity().map(|me| me.vid);
                self.on_events(&snapshot.events, me);
                if snapshot.finished {
                    // The session ended on its own: an error, or the server
                    // let us go.
                    self.end_session();
                    (World::default(), Millis(0), None)
                } else {
                    (snapshot.world, snapshot.now, Some(snapshot.stage))
                }
            }
            None => (World::default(), Millis(0), None),
        };

        // Taken to another map (a warp): its map loads as after entering.
        if stage == Some(Stage::InGame) && self.game.left_map(&world, now) {
            self.game.map = None;
            self.drawn.map = None;
            self.loading_drawn = false;
        }
        // Build mode placing, moving or laying something: its model under
        // the pointer, on the ground, as if it were in the world drawn.
        if stage == Some(Stage::InGame)
            && let Some(aim) = self.interface.build_aim()
            && let Some((x, y, aspect)) = self.game.pointer
            && let Some(at) = self.game.ground_at(aspect, x, y)
        {
            match aim {
                crate::build::BuildAim::Monster(look, angle) => {
                    let entity = preview_entity(look, angle, at, now);
                    world.entities.insert(PREVIEW_VID, entity);
                }
                crate::build::BuildAim::Item(vnum) => {
                    let owner = None;
                    let item = m2_core::GroundItem { vnum, at, owner };
                    world.ground.insert(PREVIEW_VID, item);
                }
            }
        }
        // A shop the asset folder has no model of: its owner shows itself.
        for entity in world.entities.values_mut() {
            if let Some(stall) = &mut entity.stall
                && self.game.by_key.get(&ActorKey::Monster(stall.look)) == Some(&None)
            {
                stall.look = 0;
            }
        }
        // Our own shop open, we go nowhere: what we were at is over, but a
        // look at that shop.
        let me = world.me.as_ref().map(|me| me.vid);
        if world.keeps_stall() && self.game.talker.npc() != me {
            self.game.stand();
        }
        // In the game, the map loads once the loading screen was drawn.
        let mut ready = false;
        if stage == Some(Stage::InGame) && (self.game.map.is_some() || self.loading_drawn) {
            ready = self
                .game
                .update(gpu, renderer, &mut self.drawn, &world, now, seconds)?;
            if ready && let Some(connection) = &self.connection {
                self.game.walk(&world, now, &connection.remote);
                if let Some(why) = self.game.fight(&world, now, &connection.remote) {
                    self.interface.notice(why);
                }
                self.game.charge(&world, now, &connection.remote);
                self.game.gather(&world, now, &connection.remote);
                self.game.talk(&world, now, &connection.remote);
                self.game.skill_script(&world, now, &connection.remote);
                self.game.steer(&world, now, &connection.remote);
            }
        }
        let progress = match stage {
            None | Some(Stage::LoggedOut | Stage::Failed) => Progress::Offline,
            Some(Stage::Idle | Stage::Auth) => Progress::Connecting,
            // A device's key signs at once: no browser to wait for.
            Some(Stage::SigningIn) if self.connection.as_ref().is_some_and(|c| c.key) => {
                Progress::Connecting
            }
            Some(Stage::SigningIn) => Progress::SigningIn,
            Some(Stage::Joining) if world.selected.is_none() => Progress::Connecting,
            Some(Stage::Joining) => Progress::Loading(0.25),
            Some(Stage::Selecting) => Progress::Choosing,
            Some(Stage::Creating) => Progress::Creating,
            Some(Stage::Loading) => Progress::Loading(0.5),
            Some(Stage::InGame) if ready => Progress::Playing,
            Some(Stage::InGame) => Progress::Loading(0.8),
            Some(Stage::Leaving) => Progress::Leaving,
        };
        let signing_in = progress == Progress::SigningIn;
        self.come_back |= self.signing_in && !signing_in;
        self.signing_in = signing_in;
        self.interface.set_cooldowns(self.game.cooldowns_at(now));
        self.interface.set_time(now);
        self.interface.advance(seconds);
        self.interface.follow(progress, &world);
        self.follow_servers();
        if let Some(providers) = &mut self.providers
            && let Some(result) = providers.poll()
        {
            match result {
                Ok(list) => self.interface.set_providers(list),
                // A sign-in under way says how it went itself.
                Err(why) if self.connection.is_none() => self.interface.fail(&why),
                Err(_) => {}
            }
            self.providers = None;
        }
        let (labels, named) = if ready {
            self.game
                .labels(&world, size, self.interface.ui.scale(), now)
        } else {
            Default::default()
        };
        self.game.named = named;
        self.interface.set_labels(labels);

        for action in self.interface.take_actions() {
            match action {
                Action::LogIn(config) => self.connect(config, self.choice()),
                Action::Command(command) => {
                    if let Some(connection) = &self.connection {
                        connection.remote.send(command);
                    }
                }
                Action::UseSkill(skill) => {
                    if let Some(connection) = &self.connection {
                        match self.game.use_skill(&world, now, skill, None) {
                            Ok(Some(command)) => {
                                connection.remote.send(command);
                            }
                            Ok(None) => {}
                            Err(why) => self.interface.notice(&why),
                        }
                    }
                }
                Action::Emote(emote) => self.do_emote(emote, &world),
                Action::ToggleRide => {
                    if let Some(connection) = &self.connection {
                        let ride = !world.riding();
                        connection.remote.send(Command::Ride { ride });
                    }
                }
                Action::Back => self.end_session(),
                Action::Servers(action) => self.server_action(action),
                Action::ToServers => {
                    self.providers = None;
                    self.server = None;
                    self.show_servers(None);
                }
                Action::Quit => return Ok(FrameEnd::Quit),
                Action::Settings(settings) => self.change_settings(settings),
                Action::GiveBack => self.agent_given(),
            }
        }

        let sounds = self.interface.take_sounds();
        self.game.interface_sounds(&sounds);

        let screen = self.interface.screen();
        let music = match screen {
            Screen::Login => Some(Music::Login),
            Screen::Select | Screen::Create => Some(Music::Select),
            Screen::Game => Some(Music::Game),
            // Between the select screen and the game, what played goes on.
            Screen::Loading => None,
        };
        if let Some(music) = music {
            self.game.sounds.music(&self.game.source, Some(music));
        }
        if ready && screen == Screen::Game {
            self.update_maps(gpu, &world, now, size)?;
            self.draw_build_pictures(gpu, renderer, size)?;
        }
        if ready {
            // The effects' textures read this frame, uploaded before the
            // frame draws: an effect read just now shows its own pictures,
            // not white.
            upload_pending(
                gpu,
                renderer,
                &mut self.game.effects.library,
                &mut self.drawn.effect_textures,
            )?;
            // What their files lacked, said once.
            for note in self.game.effects.library.notes.drain(..) {
                say!("note: an effect: {note}");
            }
        }
        match (screen, self.game.scene(), &self.drawn.map) {
            (Screen::Game, Some(scene), Some(map)) if ready => {
                let (areas, parts) = draw_lists(&self.drawn);
                let world = WorldDraw {
                    effects: self.drawn.effects.as_ref(),
                    effect_textures: &self.drawn.effect_textures,
                    // The clouds drift on the session's clock.
                    seconds: (now.0 as f64 / 1000.0) as f32,
                    ..map.world(&areas, &parts)
                };
                renderer.draw_world(gpu, attachments, view, &scene, &world)?;
            }
            _ => {
                if matches!(screen, Screen::Select | Screen::Create) {
                    self.draw_showcase(gpu, renderer, size, seconds)?;
                }
                // Behind the screens' own background.
                renderer.draw(gpu, attachments, view, &Scene::new(self.game.camera), &[])?;
            }
        }
        self.show_agent(!self.pictured);
        self.interface
            .draw(gpu, &self.game.source.files(), view, size)?;

        // Not while the character chosen does its flourish: the map's
        // loading would hold it up.
        if stage == Some(Stage::InGame) && screen == Screen::Loading {
            self.loading_drawn = true;
        }
        if matches!(screen, Screen::Select | Screen::Create) {
            self.choosing_since.get_or_insert_with(Instant::now);
        } else {
            self.choosing_since = None;
        }
        self.save_settings(false);
        self.title = match screen {
            Screen::Game => self
                .game
                .status(&world, now)
                .unwrap_or_else(|| "in game".to_owned()),
            Screen::Login => "sign in".to_owned(),
            Screen::Select => "choosing a character".to_owned(),
            Screen::Create => "making a character".to_owned(),
            Screen::Loading => "loading".to_owned(),
        };
        Ok(FrameEnd::Continue)
    }
}

/// The game's own logo: a PNG of at most [`MAX_LOGO`] bytes.
fn read_logo(path: &Path) -> Result<m2_formats::RgbaImage> {
    let read = || -> Result<_> {
        let size = std::fs::metadata(path)?.len();
        if size > MAX_LOGO {
            bail!("more than {MAX_LOGO} bytes");
        }
        logo_from(&std::fs::read(path)?)
    };
    read().with_context(|| format!("the logo {}", path.display()))
}

/// The game's own logo from its PNG's bytes, at most [`MAX_LOGO`].
fn logo_from(png: &[u8]) -> Result<m2_formats::RgbaImage> {
    if png.len() as u64 > MAX_LOGO {
        bail!("more than {MAX_LOGO} bytes");
    }
    let (image, _) = m2_render::png::decode_any(png)?;
    Ok(image)
}

/// How long changed settings wait before they are written.
const SAVE_SETTINGS_AFTER: Duration = Duration::from_millis(500);

/// Fills in what the flags leave to the settings file, and checks the
/// rest.
fn resolve(args: &mut PlayArgs) -> Result<()> {
    let (config, named) = args.server.resolve_for_list()?;
    if named {
        args.official = Some(
            config
                .server_name
                .clone()
                .unwrap_or_else(|| args.server.host.clone()),
        );
    }
    args.assets = args.assets_arg.clone().or(config.assets);
    args.logo = config.logo;
    if args.assets.is_none() {
        bail!(
            "which asset folder? Give --assets, or `assets` in the settings file (openm2.toml); `openm2 assets import` makes one of your client"
        );
    }
    args.provider = args.provider.take().or(config.provider);
    if !(args.radius > 0.0 && args.radius.is_finite()) {
        bail!("--radius must be more than 0 metres");
    }
    if !(args.stay.is_finite() && args.stay >= 0.0) {
        bail!("--stay must be a number of seconds, 0 or more");
    }
    Ok(())
}

/// Runs `play`.
pub fn run(mut args: PlayArgs) -> Result<ExitCode> {
    resolve(&mut args)?;
    let folder = AssetFolder::new(args.assets.clone().context("no asset folder")?);
    let late = LateOnce::new(folder.clone());
    let player = PlayerFiles {
        settings: args.settings.clone().map(on_disk),
        servers: crate::servers::file_path(args.servers.as_deref(), args.settings.as_deref())
            .map(on_disk),
    };
    let mut client = if args.late_files {
        Client::new(&args, &|| Box::new(late.clone()), player)?
    } else {
        Client::new(&args, &|| Box::new(folder.clone()), player)?
    };
    let options = GpuOptions {
        software: args.software,
        ..GpuOptions::default()
    };
    let result = match &args.screenshot {
        Some(out) => screenshot(&mut client, options, out),
        None => window(&mut client, options),
    };
    client.save_settings(true);
    client.end_session();
    result?;
    match (&args.screenshot, client.last_failure) {
        (Some(_), Some(error)) => {
            say!("error: {error}");
            Ok(ExitCode::FAILURE)
        }
        _ => Ok(ExitCode::SUCCESS),
    }
}

/// Signs in with `--provider` for `--screenshot`, in the system's browser.
fn screenshot_login(client: &mut Client<'_>, character: CharacterChoice) -> Result<()> {
    let Some(provider) = &client.args.provider else {
        bail!("--screenshot needs --provider to sign in");
    };
    let config = SessionConfig::provider(provider).context("--provider")?;
    client.enter_official()?;
    client.connect(config, character);
    if let Some(error) = &client.last_failure {
        bail!("{error}");
    }
    Ok(())
}

/// Plays without a window until the picture is taken. The GPU comes first:
/// without one, nothing signs in.
fn screenshot(client: &mut Client<'_>, options: GpuOptions, out: &Path) -> Result<()> {
    let args = client.args;
    let gpu = Gpu::headless(options)?;
    let renderer = Renderer::new(&gpu, OFFSCREEN_FORMAT, gpu.sample_count(OFFSCREEN_FORMAT))?;
    match args.screen {
        Shot::Login => client.show_servers(None),
        Shot::Select => screenshot_login(client, CharacterChoice::Ask)?,
        Shot::Game => {
            let character = args
                .slot
                .map_or(CharacterChoice::First, CharacterChoice::Slot);
            screenshot_login(client, character)?;
        }
    }
    client.attach(&gpu, OFFSCREEN_FORMAT)?;
    let (width, height) = args.size;
    let target = Offscreen::new(&gpu, &renderer, width, height)?;
    let stay = Duration::from_secs_f64(args.stay);
    let started = Instant::now();
    let mut last = Instant::now();
    loop {
        if args.inventory && client.interface.screen() == Screen::Game {
            client.interface.open_inventory();
        }
        if args.atlas && client.interface.screen() == Screen::Game {
            client.interface.open_atlas();
        }
        if args.skills && client.interface.screen() == Screen::Game {
            client.interface.open_character(Tab::Skills);
        }
        if args.character && client.interface.screen() == Screen::Game {
            client.interface.open_character(Tab::Status);
        }
        if let Some(list) = args.build {
            client.interface.open_build(list);
        }
        if let Some(of) = args.economy {
            client.interface.open_economy(of);
        }
        let seconds = last.elapsed().as_secs_f32();
        last = Instant::now();
        let late = client.game.source.folder.late();
        // Build mode's window shows a picture the frame after it is drawn.
        let pictured = client.interface.build_looks(width, height).is_none();
        // Asked for before the game is entered, it opens once it is.
        let asked = args.build.is_some() || args.economy.is_some();
        let opened = !asked || client.interface.build_ready(args.economy.is_some());
        client.frame(
            &gpu,
            &renderer,
            target.attachments(),
            target.view(),
            seconds,
        )?;
        // A frame that met a file not read yet drew without it.
        let whole = client.game.source.folder.late() == late && pictured && opened;
        if args.screen != Shot::Login && client.connection.is_none() {
            bail!(
                "no picture: {}",
                client
                    .last_failure
                    .clone()
                    .unwrap_or_else(|| "the session ended".to_owned())
            );
        }
        let screen = client.interface.screen();
        let done = match args.screen {
            Shot::Login => true,
            Shot::Select => {
                client.showcase.ready
                    && client
                        .choosing_since
                        .is_some_and(|since| since.elapsed() >= stay)
            }
            Shot::Game => {
                let waited = match args.after_hit {
                    Some(after) => client
                        .game
                        .first_hit
                        .is_some_and(|hit| hit.elapsed().as_secs_f64() >= after),
                    None => client
                        .game
                        .ready_since
                        .is_some_and(|since| since.elapsed() >= stay),
                };
                screen == Screen::Game && waited
            }
        } && whole;
        if done {
            let image = target.read(&gpu)?;
            std::fs::write(out, m2_render::png::encode(&image)?)
                .with_context(|| format!("writing {}", out.display()))?;
            println!(
                "wrote {} ({width}×{height}: {}) with {}",
                out.display(),
                client.title,
                gpu.adapter_name()
            );
            return Ok(());
        }
        if started.elapsed() > SCREENSHOT_TIMEOUT {
            bail!(
                "no picture after {} s: the screen is {}",
                SCREENSHOT_TIMEOUT.as_secs(),
                client.title
            );
        }
        thread::sleep(Duration::from_millis(20));
    }
}

/// One of the player's files, on disk.
fn on_disk(path: PathBuf) -> Box<dyn PlayerFile> {
    Box::new(DiskFile(path))
}

/// The player's settings: their file's (`--settings`), with the volumes
/// the flags give for this session.
fn player_settings(args: &PlayArgs, file: Option<&dyn PlayerFile>) -> Settings {
    let mut settings = file.map(Settings::load).unwrap_or_default();
    let volume = |flag: Option<f32>, or: f32| {
        flag.filter(|v| v.is_finite())
            .map_or(or, |v| v.clamp(0.0, 1.0))
    };
    settings.music = volume(args.music_volume, settings.music);
    settings.sounds = volume(args.sound_volume, settings.sounds);
    settings
}

/// The window's audio: the system's audio device, at the player's volumes
/// (none while muted, the device open all the same so the Settings window
/// can unmute); none with `--mute` or without a device.
fn open_audio(args: &PlayArgs, settings: Settings) -> Option<Audio> {
    if args.mute {
        return None;
    }
    let volumes = settings.volumes();
    match Audio::open(volumes) {
        Ok(audio) => {
            say!(
                "sound: music at {:.2}, sounds at {:.2}",
                volumes.music,
                volumes.sounds
            );
            Some(audio)
        }
        Err(error) => {
            say!("note: {error}; playing without sound");
            None
        }
    }
}

/// Plays in a window until it is closed.
fn window(client: &mut Client<'_>, options: GpuOptions) -> Result<()> {
    let audio = open_audio(client.args, client.settings);
    client.game.sounds = match audio {
        Some(audio) => WorldSounds::new(Some(audio), client.game.source.hit_sounds()),
        None => WorldSounds::silent(),
    };
    // With a provider given, sign in at once. Either way the login screen
    // asks the server which providers it has: their buttons start a sign-in
    // over (its browser closed) or again (cancelled, or failed).
    if let Some(provider) = &client.args.provider {
        client.enter_official()?;
        match SessionConfig::provider(provider) {
            Ok(config) => client.connect(config, client.choice()),
            Err(error) => client.interface.fail(&error.to_string()),
        }
        if let Some(net) = &client.server {
            client.providers = Some(Asking::start(net));
        }
    } else {
        client.show_servers(None);
    }
    let mut app = PlayWindow::new(client, options);
    let event_loop = EventLoop::new().context("opening a window")?;
    event_loop.run_app(&mut app).context("running the window")?;
    match app.error {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

/// The program's windows, one game's after another: a program has one
/// event loop, made for the first.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
pub struct Windows(Option<EventLoop<()>>);

#[cfg(not(target_arch = "wasm32"))]
impl Windows {
    fn event_loop(&mut self) -> Result<&mut EventLoop<()>> {
        if self.0.is_none() {
            self.0 = Some(EventLoop::new().context("opening a window")?);
        }
        self.0.as_mut().context("no event loop")
    }
}

/// `play`'s settings from its flags, as the command line gives them.
pub fn args_from(flags: &[std::ffi::OsString]) -> Result<PlayArgs> {
    use clap::FromArgMatches as _;
    let command = PlayArgs::augment_args(clap::Command::new("play"));
    let words = std::iter::once("play".into()).chain(flags.iter().cloned());
    let matches = command.try_get_matches_from(words)?;
    Ok(PlayArgs::from_arg_matches(&matches)?)
}

/// `play` for an agent (`docs/specs/agent.md`): signed in at once with the
/// device's key to the game's own server, with `character` (made first if
/// the account lacks it), or to the select screen without one; in a window
/// of `windows`, where the player sees the agent play and may take over, or
/// without a window. Returns once the game ended: the agent asked for it,
/// or the player closed it.
#[cfg(not(target_arch = "wasm32"))]
pub fn run_for_agent(
    mut args: PlayArgs,
    character: Option<m2_core::NewCharacter>,
    windows: Option<&mut Windows>,
    requests: crate::agent::Requests,
) -> Result<()> {
    resolve(&mut args)?;
    args.agent = true;
    let folder = AssetFolder::new(args.assets.clone().context("no asset folder")?);
    let player = PlayerFiles {
        settings: args.settings.clone().map(on_disk),
        servers: None,
    };
    let mut client = Client::new(&args, &|| Box::new(folder.clone()), player)?;
    client.agent = Some(Seat::new(requests, windows.is_some()));
    let options = GpuOptions {
        software: args.software,
        ..GpuOptions::default()
    };
    client.enter_official()?;
    let character = character.map_or(CharacterChoice::Ask, CharacterChoice::Create);
    client.connect(SessionConfig::device_key(), character);
    if let Some(net) = &client.server {
        client.providers = Some(Asking::start(net));
    }
    let result = match windows {
        Some(windows) => show(&mut client, options, windows),
        None => unseen(&mut client, options),
    };
    client.save_settings(true);
    client.end_session();
    client.agent_ended(&match &result {
        Ok(()) => "the game was closed: `start` begins another".to_owned(),
        Err(error) => format!("the game failed: {error:#}"),
    });
    result
}

/// A game an agent plays, in a window.
#[cfg(not(target_arch = "wasm32"))]
fn show(client: &mut Client<'_>, options: GpuOptions, windows: &mut Windows) -> Result<()> {
    use winit::platform::run_on_demand::EventLoopExtRunOnDemand as _;
    if let Some(audio) = open_audio(client.args, client.settings) {
        client.game.sounds = WorldSounds::new(Some(audio), client.game.source.hit_sounds());
    }
    let mut app = PlayWindow::new(client, options);
    let ran = windows.event_loop()?.run_app_on_demand(&mut app);
    if let Some(surface) = &app.surface {
        // The window goes with the next one's events: out of sight now.
        surface.window.set_visible(false);
    }
    ran.context("running the window")?;
    app.error.map_or(Ok(()), Err)
}

/// A game an agent plays, without a window.
#[cfg(not(target_arch = "wasm32"))]
fn unseen(client: &mut Client<'_>, options: GpuOptions) -> Result<()> {
    let gpu = Gpu::headless(options)?;
    let renderer = Renderer::new(&gpu, OFFSCREEN_FORMAT, gpu.sample_count(OFFSCREEN_FORMAT))?;
    client.attach(&gpu, OFFSCREEN_FORMAT)?;
    let (width, height) = client.args.size;
    let target = Offscreen::new(&gpu, &renderer, width, height)?;
    let mut last = Instant::now();
    loop {
        if client.agent_turn() {
            return Ok(());
        }
        let seconds = last.elapsed().as_secs_f32().min(0.25);
        last = Instant::now();
        let end = client.frame(
            &gpu,
            &renderer,
            target.attachments(),
            target.view(),
            seconds,
        )?;
        if end == FrameEnd::Quit {
            return Ok(());
        }
        client.agent_picture(&gpu, &renderer, (width, height));
        thread::sleep(UNSEEN_FRAME.saturating_sub(last.elapsed()));
    }
}

/// What a web page gives `play`: the canvas it plays in, and what the
/// page does once the game ends.
#[cfg(target_arch = "wasm32")]
pub struct Page {
    /// The canvas the game draws in, and takes the keys and the pointer
    /// of.
    pub canvas: web_sys::HtmlCanvasElement,
    /// Called once, when the game ended: with why if it failed, none when
    /// the player quit.
    pub ended: Box<dyn FnOnce(Option<anyhow::Error>)>,
    /// A world the page serves itself: its name, and the port it is reached
    /// through (`m2_net::web::WebAddress::local`). The game signs in to it
    /// at once. Without one it starts at the Servers board.
    pub world: Option<(String, m2_net::web::LocalPort)>,
    /// The game's own logo, a PNG of at most [`MAX_LOGO`] bytes that the
    /// login screen shows in place of the client's, as the settings file's
    /// `logo` on the desktop. One that doesn't read is noted, and the
    /// client's shows.
    pub logo: Option<Vec<u8>>,
    /// What an agent that plays asks (`crate::agent`); none without one.
    pub agent: Option<crate::agent::Requests>,
}

/// `play` in a web page, from the Servers board or in the page's own
/// world: the game read from the asset folder `store` keeps, as
/// [`Client::new_in_page`] does (`settled` is the store's reads of the
/// files that came late), the player's files from `player`. It plays on the
/// page's one thread, in the page's event loop, for as long as the page is
/// open; this returns once it started. Its sound starts at the player's
/// first click or key, as browsers want.
#[cfg(target_arch = "wasm32")]
pub async fn run_in_page<S: Future<Output = ()>>(
    mut args: PlayArgs,
    store: &dyn Fn() -> Box<dyn AssetStore>,
    settled: impl Fn() -> S,
    player: PlayerFiles,
    mut page: Page,
) -> Result<()> {
    use winit::platform::web::EventLoopExtWebSys as _;
    let agent = page.agent.take();
    args.agent = agent.is_some();
    // The page's event loop wants a window that lives as long as it does:
    // the page's.
    let args: &'static PlayArgs = Box::leak(Box::new(args));
    let client = Client::new_in_page(args, store, settled, player).await?;
    let client: &'static mut Client<'static> = Box::leak(Box::new(client));
    client.agent = agent.map(|requests| Seat::new(requests, true));
    client.game.sounds = WorldSounds::new(None, client.game.source.hit_sounds());
    if let Some(png) = page.logo.take() {
        match logo_from(&png) {
            Ok(logo) => client.interface.set_logo(logo),
            Err(error) => say!("note: the client's logo shows: the page's logo: {error:#}"),
        }
    }
    match page.world.take() {
        Some((name, port)) => client.play_local(&name, port)?,
        None => client.show_servers(None),
    }
    let mut app = PlayWindow::new(client, GpuOptions::default());
    app.audio_waits = !args.mute;
    app.clipboard = Box::new(crate::clipboard::PageClipboard::listening(&page.canvas));
    app.page = Some(page);
    EventLoop::new()
        .context("starting the game in the page")?
        .spawn_app(app);
    Ok(())
}

/// `play`'s settings for a web page: its defaults, with the game's own
/// server, the Servers board's first row, at `official`: its name and its
/// WebSocket (`wss://HOST[:PORT]`).
#[cfg(target_arch = "wasm32")]
pub fn page_args(official: Option<(String, String)>) -> Result<PlayArgs> {
    let mut args = args_from(&[])?;
    if let Some((name, address)) = official {
        args.server.host = address;
        args.official = Some(name);
    }
    Ok(args)
}

/// The window the game plays in, or the page's canvas.
struct PlayWindow<'c, 'a> {
    size: (u32, u32),
    options: GpuOptions,
    client: &'c mut Client<'a>,
    surface: Option<Surface>,
    /// The window, until its GPU comes (in a browser, later).
    opening: Option<Opening>,
    title: String,
    clipboard: Box<dyn Clipboard>,
    last_frame: Option<Instant>,
    /// When the window last showed a frame.
    seen: Option<Instant>,
    error: Option<anyhow::Error>,
    /// The audio opens at the player's first click or key, as a browser
    /// lets a page start its sound.
    audio_waits: bool,
    /// The page played in.
    #[cfg(target_arch = "wasm32")]
    page: Option<Page>,
    /// Where the player's pointer is, while an agent moves the game's.
    cursor: Option<PhysicalPosition<f64>>,
    /// What a game an agent plays draws into while its window is out of
    /// sight.
    hidden: Option<Offscreen>,
}

impl<'c, 'a> PlayWindow<'c, 'a> {
    /// The window `client` plays in, before it opens.
    fn new(client: &'c mut Client<'a>, options: GpuOptions) -> Self {
        Self {
            size: client.args.size,
            options,
            client,
            surface: None,
            opening: None,
            title: String::new(),
            clipboard: crate::clipboard::clipboard(),
            last_frame: None,
            seen: None,
            error: None,
            audio_waits: false,
            #[cfg(target_arch = "wasm32")]
            page: None,
            cursor: None,
            hidden: None,
        }
    }
}

impl PlayWindow<'_, '_> {
    /// The player clicked or pressed a key: the audio opens if it waits
    /// for that.
    fn first_press(&mut self) {
        if !std::mem::take(&mut self.audio_waits) {
            return;
        }
        if let Some(audio) = open_audio(self.client.args, self.client.settings) {
            self.client.game.sounds.start(audio);
        }
    }

    fn redraw(&mut self, event_loop: &ActiveEventLoop) -> Result<()> {
        let now = Instant::now();
        let seconds = self
            .last_frame
            .map_or(0.0, |last| now.duration_since(last).as_secs_f32().min(0.25));
        self.clipboard.arrived(&mut self.client.interface.ui);
        let Some(surface) = &mut self.surface else {
            return Ok(());
        };
        let Some((frame, view)) = surface.frame()? else {
            return Ok(());
        };
        self.last_frame = Some(now);
        self.seen = Some(now);
        if self.client.agent_turn() {
            event_loop.exit();
            return Ok(());
        }
        let end = self.client.frame(
            &surface.gpu,
            &surface.renderer,
            &surface.attachments,
            &view,
            seconds,
        )?;
        surface.present(frame);
        self.client
            .agent_picture(&surface.gpu, &surface.renderer, surface.attachments.size());
        if std::mem::take(&mut self.client.come_back) {
            // Back from the browser: to the front, or (when the system
            // keeps the browser in front) a flash in the taskbar.
            surface.window.set_minimized(false);
            surface.window.focus_window();
            surface
                .window
                .request_user_attention(Some(UserAttentionType::Informational));
        }
        let by = if self.client.agent.is_some() {
            " (an agent plays)"
        } else {
            ""
        };
        let title = format!("openm2{by}: {}", self.client.title);
        if title != self.title {
            surface.window.set_title(&title);
            self.title = title;
        }
        if end == FrameEnd::Quit {
            event_loop.exit();
        }
        Ok(())
    }

    /// A frame of a game an agent plays while its window is out of sight
    /// (covered, minimised, in another tab): systems stop asking such a
    /// window to redraw, and the game goes on all the same.
    fn frame_unseen(&mut self, event_loop: &ActiveEventLoop) -> Result<()> {
        let Some(surface) = &self.surface else {
            return Ok(());
        };
        let now = Instant::now();
        let seconds = self
            .last_frame
            .map_or(0.0, |last| now.duration_since(last).as_secs_f32().min(0.25));
        self.last_frame = Some(now);
        if self.client.agent_turn() {
            event_loop.exit();
            return Ok(());
        }
        let (gpu, renderer) = (&surface.gpu, &surface.renderer);
        let (width, height) = surface.attachments.size();
        let target = match self.hidden.take() {
            Some(target) if target.attachments().size() == (width, height) => target,
            _ => Offscreen::new(gpu, renderer, width, height)?,
        };
        let end = self
            .client
            .frame(gpu, renderer, target.attachments(), target.view(), seconds)?;
        self.hidden = Some(target);
        self.client.agent_picture(gpu, renderer, (width, height));
        if end == FrameEnd::Quit {
            event_loop.exit();
        }
        Ok(())
    }

    /// What the player does in the window while an agent has the game: a
    /// click or a key takes the game over, and does nothing else; the wheel
    /// looks closer; the pointer is only followed. True if `event` was one
    /// of these.
    fn watched(&mut self, event: &WindowEvent) -> bool {
        match event {
            WindowEvent::CursorMoved { position, .. } => self.cursor = Some(*position),
            WindowEvent::KeyboardInput { event, .. } => {
                let held = matches!(
                    event.logical_key,
                    Key::Named(
                        NamedKey::Shift
                            | NamedKey::Control
                            | NamedKey::Alt
                            | NamedKey::AltGraph
                            | NamedKey::Super
                    )
                );
                if event.state == ElementState::Pressed && !held {
                    self.take_over();
                }
            }
            WindowEvent::MouseInput { state, .. } => {
                if *state == ElementState::Pressed {
                    self.take_over();
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let lines = self.lines(*delta);
                self.client.zoom(lines);
            }
            WindowEvent::ModifiersChanged(_)
            | WindowEvent::Focused(false)
            | WindowEvent::CursorLeft { .. } => {}
            _ => return false,
        }
        true
    }

    /// The player takes the game over from the agent.
    fn take_over(&mut self) {
        self.first_press();
        self.client.agent_taken();
        if let Some(at) = self.cursor {
            self.client.pointer_moved(at);
        }
    }

    /// The wheel's turn in lines.
    fn lines(&self, delta: MouseScrollDelta) -> f32 {
        match delta {
            MouseScrollDelta::LineDelta(_, y) => y,
            MouseScrollDelta::PixelDelta(p) => wheel_lines(p.y, self.client.interface.ui.scale()),
        }
    }

    fn fail(&mut self, event_loop: &ActiveEventLoop, error: anyhow::Error) {
        self.error = Some(error);
        event_loop.exit();
    }

    /// Takes the window's surface once its GPU came, with the interface
    /// ready to draw into it.
    fn opened(&mut self, event_loop: &ActiveEventLoop) {
        let Some(came) = self.opening.as_mut().and_then(Opening::take) else {
            return;
        };
        self.opening = None;
        let attached = came.and_then(|surface| {
            self.client.display = Some(surface.window.scale_factor());
            self.client.apply_scale();
            self.client
                .attach(&surface.gpu, surface.renderer.format())?;
            Ok(surface)
        });
        match attached {
            Ok(surface) => {
                surface.window.request_redraw();
                self.surface = Some(surface);
            }
            Err(error) => self.fail(event_loop, error),
        }
    }
}

impl ApplicationHandler for PlayWindow<'_, '_> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.surface.is_some() || self.opening.is_some() {
            return;
        }
        #[cfg(target_arch = "wasm32")]
        let started = match &self.page {
            Some(page) => Surface::start_in_canvas(event_loop, page.canvas.clone(), self.options),
            None => Surface::start(event_loop, "openm2", self.size, self.options),
        };
        #[cfg(not(target_arch = "wasm32"))]
        let started = if self.client.agent.is_some() {
            Surface::start_aside(event_loop, "openm2", self.size, self.options)
        } else {
            Surface::start(event_loop, "openm2", self.size, self.options)
        };
        match started {
            Ok(opening) => {
                self.opening = Some(opening);
                self.opened(event_loop);
            }
            Err(error) => self.fail(event_loop, error),
        }
    }

    /// In a page, the game ended: the settings are written, the session
    /// logs out, and the page hears why.
    #[cfg(target_arch = "wasm32")]
    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        let Some(page) = self.page.take() else {
            return;
        };
        self.client.save_settings(true);
        self.client.end_session();
        self.client.agent_ended("the game ended");
        (page.ended)(self.error.take());
    }

    /// A game an agent plays goes on while its window is out of sight.
    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.client.agent.is_none() || self.surface.is_none() {
            return;
        }
        let long = |since: Option<Instant>, most| since.is_none_or(|at| at.elapsed() >= most);
        if long(self.seen, OUT_OF_SIGHT)
            && long(self.last_frame, UNSEEN_FRAME)
            && let Err(error) = self.frame_unseen(event_loop)
        {
            self.fail(event_loop, error);
            return;
        }
        event_loop.set_control_flow(ControlFlow::WaitUntil(Instant::now() + UNSEEN_FRAME));
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        if self.client.agent_plays() && self.watched(&event) {
            return;
        }
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                if let Some(surface) = &mut self.surface {
                    surface.resize(size);
                }
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.client.display = Some(scale_factor);
                self.client.apply_scale();
            }
            WindowEvent::RedrawRequested => {
                // The GPU came: the window asked to redraw.
                self.opened(event_loop);
                if let Err(error) = self.redraw(event_loop) {
                    self.fail(event_loop, error);
                    return;
                }
                if let Some(surface) = &self.surface {
                    surface.window.request_redraw();
                }
            }
            WindowEvent::ModifiersChanged(modifiers) => self.client.modifiers(modifiers.state()),
            WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        logical_key,
                        physical_key,
                        text,
                        state: ElementState::Pressed,
                        repeat,
                        ..
                    },
                ..
            } => {
                // Enter still held down since it chose a character is no
                // press of its own.
                if !repeat {
                    self.client.interface.hurry();
                }
                // Browsers don't count Escape as the player's start.
                if logical_key != Key::Named(NamedKey::Escape) {
                    self.first_press();
                }
                // A field's paste and copy.
                if self.client.interface.ui.focused().is_some()
                    && let Some(shortcut) =
                        Shortcut::of(&logical_key, physical_key, self.client.hands.held)
                {
                    if let Some(note) = self
                        .clipboard
                        .apply(shortcut, &mut self.client.interface.ui)
                    {
                        say!("note: {note}");
                    }
                    return;
                }
                if self
                    .client
                    .key_down(&logical_key, physical_key, text.as_deref())
                {
                    event_loop.exit();
                }
            }
            WindowEvent::KeyboardInput {
                event:
                    KeyEvent {
                        logical_key,
                        state: ElementState::Released,
                        ..
                    },
                ..
            } => self.client.key_up(&logical_key),
            // Keys and buttons let go of elsewhere.
            WindowEvent::Focused(false) => self.client.let_go(),
            WindowEvent::MouseInput { state, button, .. } => {
                if state == ElementState::Pressed {
                    self.first_press();
                }
                self.client.mouse_input(button, state);
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor = Some(position);
                self.client.pointer_moved(position);
            }
            WindowEvent::CursorLeft { .. } => self.client.interface.ui.pointer_left(),
            WindowEvent::MouseWheel { delta, .. } => {
                let lines = self.lines(delta);
                self.client.wheel(lines);
            }
            _ => {}
        }
    }
}

/// What tells an actor's once-played motions apart, for the effects of
/// their events ([`MotionClock`]); standing is 0 and running 1.
fn once_key(once: Once) -> u32 {
    let index = |n: usize| u32::try_from(n).unwrap_or(0xff).min(0xff);
    match once {
        Once::Combo(n) => 0x100 + index(n),
        Once::Attack(n) => 0x200 + index(n),
        Once::Damage(n) => 0x300 + index(n),
        Once::Dead => 0x400,
        Once::Skill(n) => 0x500 + index(n),
        Once::Fishing(motion) => 0x600 + motion as u32,
        Once::Emote(n) => 0x900 + index(n),
        Once::Thrown(behind) => 0x700 + u32::from(behind),
        Once::Rising(behind) => 0x800 + u32::from(behind),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actors::tests::motion;

    fn fight() -> FightMotions {
        FightMotions {
            combo: vec![motion(1.0, 1), motion(1.0, 1)],
            attack: vec![motion(1.0, 1)],
            damage: vec![motion(0.5, 1)],
            dead: Some(motion(2.0, 1)),
            ..FightMotions::default()
        }
    }

    fn input() -> OnceInput {
        OnceInput {
            dead: false,
            moving: false,
            attack: false,
            step: None,
            skill: None,
            since: 0.0,
            hit: false,
            numbered: None,
            fall: None,
            attack_seed: 0,
            flinch_seed: 0,
        }
    }

    #[test]
    fn an_emote_plays_from_its_start_until_it_ends() {
        let mut fight = fight();
        assert_eq!(fight.emote_for("clap"), None, "not read yet");
        fight.emotes.push(("clap".to_owned(), Some(motion(2.0, 1))));
        fight.emotes.push(("joy".to_owned(), None));
        let clap = fight.emote_for("clap").unwrap();
        assert_eq!(clap, Some(Once::Emote(0)));
        assert!(fight.get(Once::Emote(0)).is_some());
        assert_eq!(fight.emote_for("joy"), Some(None), "it has none");
        // It takes the place of a flinch, as far in as it is old.
        let now = Millis(1_500);
        let flinch = Some((Once::Damage(0), 0.1));
        let begins = |once| Some((once, Millis(1_000)));
        let playing = next_emote(flinch, true, begins(clap), now);
        assert_eq!(playing, Some((Once::Emote(0), 0.5)));
        assert_eq!(next_emote(flinch, true, begins(None), now), flinch);
        // It plays on while it is done, a hit makes who does it flinch, and
        // it stops when something else is done.
        assert_eq!(next_emote(playing, true, None, now), playing);
        let hit = OnceInput {
            hit: true,
            ..input()
        };
        assert_eq!(
            next_once(playing, &fight, hit),
            Some((Once::Damage(0), 0.0))
        );
        assert_eq!(next_emote(playing, false, None, now), None);
        // In other clothes it is looked up again, and goes on where it is;
        // one played out isn't, and what else plays goes on.
        let seen = Some(Millis(1_000));
        assert_eq!(in_other_clothes(playing, seen), (None, None));
        assert_eq!(in_other_clothes(None, seen), (None, seen));
        assert_eq!(in_other_clothes(flinch, seen), (flinch, seen));
        assert_eq!(next_emote(flinch, false, None, now), flinch);
        let walks = OnceInput {
            moving: true,
            ..input()
        };
        assert_eq!(next_once(playing, &fight, walks), None);
    }

    #[test]
    fn a_press_is_on_an_item_before_anyone_and_on_an_items_name() {
        let nobody = || None;
        let monster = || Some(7);
        // The item under the pointer, even in a body (a dead monster's,
        // whose drops lie at its feet), or behind someone.
        assert_eq!(picked(Some(500), None, monster), Some(Picked::Item(500)));
        let named = |vid| Some(Picked::Item(vid));
        assert_eq!(
            picked(Some(500), named(501), nobody),
            Some(Picked::Item(500))
        );
        // Else the item whose name is there, or the player whose shop's sign.
        assert_eq!(picked(None, named(501), monster), Some(Picked::Item(501)));
        let sign = Some(Picked::Entity(9));
        assert_eq!(picked(None, sign, monster), sign);
        assert_eq!(picked(None, None, monster), Some(Picked::Entity(7)));
        assert_eq!(picked(None, None, nobody), None);
        // The labels: two names over heads, a shop's sign, then three items'
        // names, then damage.
        let names = Named {
            signs: BTreeMap::from([(2, 9)]),
            first: 3,
            vids: vec![500, 501, 502],
        };
        assert_eq!(names.at(0), None);
        assert_eq!(names.at(2), Some(Picked::Entity(9)));
        assert_eq!(names.at(3), Some(Picked::Item(500)));
        assert_eq!(names.at(5), Some(Picked::Item(502)));
        assert_eq!(names.at(6), None);
        assert_eq!(Named::default().at(0), None);
    }

    #[test]
    fn jumps_without_a_time_are_run_and_timed_walks_followed() {
        // A monster the server put 3 m east at once: drawn running there,
        // 4.5 m a second, so 45 cm in a tenth of a second.
        let (at, running) = chase(Some((0.0, 0.0)), (300.0, 0.0), false, 45.0);
        assert_eq!((at, running), ((45.0, 0.0), true));
        // Arriving, it stands on the point.
        assert_eq!(
            chase(Some((290.0, 0.0)), (300.0, 0.0), false, 45.0),
            ((300.0, 0.0), false)
        );
        // Met for the first time, on a timed walk, or very far: where the
        // session says.
        for (shown, follow, truth) in [
            (None, false, (300.0, 0.0)),
            (Some((0.0, 0.0)), true, (300.0, 0.0)),
            (Some((0.0, 0.0)), false, (5_000.0, 0.0)),
        ] {
            assert_eq!(chase(shown, truth, follow, 45.0), (truth, false));
        }
    }

    #[test]
    fn a_click_on_a_warp_walks_to_it() {
        assert!(!has_body(EntityKind::Warp));
        assert!(!has_body(EntityKind::Goto));
        for kind in [
            EntityKind::Monster,
            EntityKind::Npc,
            EntityKind::MetinStone,
            EntityKind::Door,
            EntityKind::Player,
            EntityKind::Horse,
        ] {
            assert!(has_body(kind), "{kind:?}");
        }
    }

    /// Us at the origin, a wolf 4 m east, Bob 9 m north, a wolf 12 m
    /// west; Bob chosen, with 100 mana.
    fn around() -> World {
        let at = |vid: u32, kind: EntityKind, x: i32, y: i32| Entity {
            vid,
            kind,
            race: 0,
            track: m2_core::Track::still(Point::new(x, y), Millis(0)),
            angle: 0,
            z: 0,
            action: MoveKind::Wait,
            argument: 0,
            move_speed: 100,
            attack_speed: 100,
            state: 0,
            affects: 0,
            parts: [0; 4],
            dead: false,
            health: None,
            info: None,
            mount: 0,
            skills: Vec::new(),
            line: None,
            fall: None,
            attacked: None,
            emote: None,
            stall: None,
        };
        let mut world = World::default();
        for entity in [
            at(1, EntityKind::Player, 0, 0),
            at(2, EntityKind::Monster, 400, 0),
            at(3, EntityKind::Player, 0, 900),
            at(4, EntityKind::Monster, -1_200, 0),
        ] {
            world.entities.insert(entity.vid, entity);
        }
        world.target = Some(3);
        world.points.insert(SP_POINT, 100);
        world
    }

    #[test]
    fn a_skill_aims_at_a_foe_a_friend_or_us_within_reach() {
        let world = around();
        let me = world.entities[&1].clone();
        let now = Millis(0);
        let flags = |words: &'static [&'static str]| move |flag: &str| words.contains(&flag);
        let attack = flags(&["ATTACK_SKILL", "NEED_TARGET"]);
        let support = flags(&["CAN_USE_FOR_ME", "NEED_TARGET", "ONLY_FOR_ALLIANCE"]);
        // An attack on the wolf within 5 m; on one 12 m off, too far; with
        // no foe chosen (Bob is no foe), it needs one.
        let aim = |flag: &dyn Fn(&str) -> bool, foe, reach, cost| {
            aim_skill(&world, now, &me, flag, foe, reach, cost)
        };
        assert_eq!(aim(&attack, Some(2), 500.0, None), Ok(Aim::At(Some(2))));
        assert_eq!(
            aim(&attack, Some(4), 500.0, None),
            Err("Too far away.".to_owned())
        );
        assert_eq!(
            aim(&attack, None, 500.0, None),
            Err("This skill needs a target.".to_owned())
        );
        // A support skill goes to Bob, chosen, within its 10 m; out of a
        // 5 m reach, too far.
        assert_eq!(aim(&support, None, 1_000.0, None), Ok(Aim::At(Some(3))));
        assert_eq!(
            aim(&support, None, 500.0, None),
            Err("Too far away.".to_owned())
        );
        // Mana: 100 pays 100, not 101.
        assert_eq!(
            aim(&support, None, 1_000.0, Some(100)),
            Ok(Aim::At(Some(3)))
        );
        assert_eq!(
            aim(&support, None, 1_000.0, Some(101)),
            Err("You do not have enough mana.".to_owned())
        );
        // A charge at the far wolf runs up to 1.5 m short of it.
        let charge = flags(&["ATTACK_SKILL", "NEED_TARGET", "CHARGE_ATTACK"]);
        assert_eq!(
            aim(&charge, Some(4), 500.0, None),
            Ok(Aim::Charge {
                foe: 4,
                to: Point::new(-1_050, 0)
            })
        );
        assert_eq!(aim(&charge, Some(2), 500.0, None), Ok(Aim::At(Some(2))));
        // Without Bob chosen, a support skill is ours.
        let mut alone = world.clone();
        alone.target = None;
        assert_eq!(
            aim_skill(&alone, now, &me, &support, None, 1_000.0, None),
            Ok(Aim::At(Some(1)))
        );
        // With Bob for a rival in a duel, he is one to attack, and the skill
        // for others is ours again.
        let mut duelling = world.clone();
        let fight = m2_core::Duel {
            name: "Bob".to_owned(),
            stage: m2_core::DuelStage::Fight,
        };
        duelling.duels.insert(3, fight);
        let aim_at_bob =
            |flag: &dyn Fn(&str) -> bool| aim_skill(&duelling, now, &me, flag, None, 1_000.0, None);
        assert_eq!(aim_at_bob(&attack), Ok(Aim::At(Some(3))));
        assert_eq!(aim_at_bob(&support), Ok(Aim::At(Some(1))));
        // Riding, none: not even a charge's run.
        let mut riding = me.clone();
        riding.mount = 1201;
        for flag in [&attack as &dyn Fn(&str) -> bool, &support, &charge] {
            assert_eq!(
                aim_skill(&world, now, &riding, flag, Some(4), 1_000.0, None),
                Err("Get off your mount to use this skill.".to_owned())
            );
        }
    }

    #[test]
    fn a_charge_ends_near_its_foe_or_says_why_not() {
        let mut world = around();
        let charge = |foe| Charge {
            skill: 5,
            foe,
            until: Millis(3_000),
        };
        let not = |why: &str| Some(Err(why.to_owned()));
        world.me = Some(m2_core::Me {
            vid: 1,
            name: "Ann".to_owned(),
            class: 0,
            empire: m2_core::Empire::Shinsoo,
            position: (0, 0, 0),
        });
        // The far wolf is 12 m off, the near one within 5 m.
        assert_eq!(charge(4).end(&world, Millis(3_000)), None);
        let late = charge(4).end(&world, Millis(3_001));
        assert_eq!(late, not("The target was not reached in time."));
        let there = world.entities[&2].track.point(Millis(0));
        let beside = Point::new(there.x + CHARGE_NEAR as i32, there.y);
        world.entities.get_mut(&1).unwrap().track = m2_core::Track::still(beside, Millis(0));
        assert_eq!(charge(2).end(&world, Millis(0)), Some(Ok(())));
        world.entities.get_mut(&2).unwrap().dead = true;
        for foe in [2, 77] {
            let gone = charge(foe).end(&world, Millis(0));
            assert_eq!(gone, not("The target is dead or gone."));
        }
        world.entities.get_mut(&1).unwrap().dead = true;
        assert_eq!(charge(4).end(&world, Millis(0)), not("You are dead."));
    }

    #[test]
    fn damage_shows_on_us_and_our_target_as_the_original() {
        // Hits on us and on our target show their amount, whatever they
        // were: critical, poison, fire.
        assert_eq!(number(536, 1, false, true), Some(Number::Target(536)));
        assert_eq!(number(60, 1, true, false), Some(Number::Ours(60)));
        assert_eq!(number(900, 1 | 32, false, true), Some(Number::Target(900)));
        assert_eq!(number(12, 2, false, true), Some(Number::Target(12)));
        assert_eq!(number(40, 128, true, false), Some(Number::Ours(40)));
        // A hit on another, a heal and nothing taken show nothing.
        assert_eq!(number(536, 1, false, false), None);
        assert_eq!(number(300, 64, true, false), None);
        assert_eq!(number(0, 1, true, false), None);
        // A dodge or a block is a miss, on us or on whoever it names.
        assert_eq!(number(0, 4, true, false), Some(Number::OurMiss));
        assert_eq!(number(0, 8, true, false), Some(Number::OurMiss));
        assert_eq!(number(0, 4, false, false), Some(Number::TheirMiss));
        // Its digits, the last first, eight at most.
        assert_eq!(digits(536), [6, 3, 5]);
        assert_eq!(digits(7), [7]);
        assert_eq!(digits(1_000), [0, 0, 0, 1]);
        assert_eq!(digits(1_234_567_890).len(), MOST_DIGITS);
    }

    #[test]
    fn a_players_shop_is_drawn_in_its_place() {
        let mut entity = preview_entity(0, 0, Point::new(0, 0), Millis(0));
        entity.kind = EntityKind::Player;
        let itself = ActorKey::of(&entity);
        assert!(matches!(itself, ActorKey::Player { .. }), "{itself:?}");
        let sign = |look| {
            Some(m2_core::StallSign {
                look,
                name: "Blades".to_owned(),
            })
        };
        entity.stall = sign(30_000);
        assert_eq!(ActorKey::of(&entity), ActorKey::Monster(30_000));
        // One whose look the asset folder has no model of.
        entity.stall = sign(0);
        assert_eq!(ActorKey::of(&entity), itself);
    }

    #[test]
    fn a_cast_looks_for_water_ahead_then_to_either_side() {
        // A pond 6 m east of the map's corner, a metre wide, 2 to 4 m
        // south of it: water 6 m out east of a point 3 m south.
        let mut walk = m2_content::WalkMap::open(20, 20).unwrap();
        walk.set_blocked(19, 19, true);
        let mut water = m2_content::WalkMap::open(20, 20).unwrap();
        for y in 2..=4 {
            water.set_blocked(6, y, true);
        }
        let base = Point::new(1_000, 2_000);
        let walls = Walls::new(walk, base).with_water(Some(water));
        let here = Point::new(1_050, 2_350);
        // Facing east (90): straight ahead.
        assert_eq!(water_way(&walls, here, 90), Some(90));
        // Facing south-east (45): 10° to the left after none to the right.
        assert_eq!(water_way(&walls, here, 45), Some(85));
        // Facing west: the long way round, 170° to one side reaching it
        // first.
        assert_eq!(water_way(&walls, here, 270), Some(80));
        // No water anywhere 6 m out.
        assert_eq!(water_way(&walls, Point::new(1_050, 3_850), 90), None);
        assert_eq!(ahead(Point::new(0, 0), 0, 600.0), Point::new(0, 600));
        assert_eq!(ahead(Point::new(0, 0), 90, 600.0), Point::new(600, 0));
    }

    #[test]
    fn attacks_flinches_and_falls_start_and_end() {
        let fight = fight();
        let combo = OnceInput {
            attack: true,
            step: Some(2),
            ..input()
        };
        let swinging = Some((Once::Combo(1), 0.0));
        assert_eq!(next_once(None, &fight, combo), swinging);
        // Seen late: as far in as the move is old.
        let late = OnceInput {
            since: 0.25,
            ..combo
        };
        assert_eq!(next_once(None, &fight, late), Some((Once::Combo(1), 0.25)));
        // A swing goes on; a hit does not stop it.
        let later = Some((Once::Combo(1), 0.4));
        assert_eq!(next_once(later, &fight, input()), later);
        let hit = OnceInput {
            hit: true,
            ..input()
        };
        assert_eq!(next_once(later, &fight, hit), later);
        // Standing, a hit makes it flinch; a new attack cuts the flinch.
        let flinch = Some((Once::Damage(0), 0.0));
        assert_eq!(next_once(None, &fight, hit), flinch);
        let attack = OnceInput {
            attack: true,
            ..input()
        };
        assert_eq!(
            next_once(Some((Once::Damage(0), 0.2)), &fight, attack),
            Some((Once::Attack(0), 0.0))
        );
        // Walking ends it.
        let moving = OnceInput {
            moving: true,
            ..input()
        };
        assert_eq!(next_once(later, &fight, moving), None);
        // Dead: it falls once and stays down, until it is alive again.
        let dead = OnceInput {
            dead: true,
            ..input()
        };
        assert_eq!(next_once(later, &fight, dead), Some((Once::Dead, 0.0)));
        let lying = Some((Once::Dead, 5.0));
        assert_eq!(next_once(lying, &fight, dead), lying);
        assert_eq!(next_once(lying, &fight, input()), None);
        // A monster's attack by its number, one it doesn't have by chance.
        for (numbered, plays) in [(1, 0), (2, 1), (0, 0), (9, 0)] {
            let two = FightMotions {
                attack: vec![motion(1.0, 1), motion(1.0, 0)],
                ..FightMotions::default()
            };
            let bite = OnceInput {
                numbered: Some(numbered),
                ..attack
            };
            let playing = Some((Once::Attack(plays), 0.0));
            assert_eq!(next_once(None, &two, bite), playing, "{numbered}");
        }
        // Without the motions, nothing plays.
        let none = FightMotions::default();
        assert_eq!(next_once(None, &none, dead), None);
        assert_eq!(next_once(None, &none, combo), None);
    }

    #[test]
    fn monsters_attack_at_their_attack_speed() {
        for (kind, speed, rate) in [
            (EntityKind::Monster, 100, 1.0),
            (EntityKind::Monster, 250, 2.5),
            (EntityKind::Monster, 60, 0.6),
            (EntityKind::Monster, 0, 1.0),
            (EntityKind::Player, 250, 1.0),
        ] {
            assert_eq!(attack_rate(kind, speed), rate, "{kind:?} at {speed}");
        }
    }

    #[test]
    fn who_is_thrown_down_lies_then_gets_up() {
        let fight = FightMotions {
            thrown: [Some(motion(1.2, 1)), None],
            rising: [Some(motion(1.3, 1)), None],
            ..fight()
        };
        let down = OnceInput {
            fall: Some((false, 0.1)),
            hit: true,
            attack: true,
            ..input()
        };
        // Whatever it did, and whatever hits it.
        let thrown = Some((Once::Thrown(false), 0.1));
        assert_eq!(next_once(Some((Once::Combo(1), 0.4)), &fight, down), thrown);
        let later = Some((Once::Thrown(false), 0.9));
        assert_eq!(next_once(later, &fight, down), later);
        // From behind, with only the front's motion.
        let behind = OnceInput {
            fall: Some((true, 0.0)),
            ..input()
        };
        let front = Some((Once::Thrown(false), 0.0));
        assert_eq!(next_once(None, &fight, behind), front);
        // Its time over, it gets up; walking or attacking cuts that short.
        let rising = Some((Once::Rising(false), 0.0));
        assert_eq!(next_once(later, &fight, input()), rising);
        let moving = OnceInput {
            moving: true,
            ..input()
        };
        assert_eq!(next_once(later, &fight, moving), None);
        let attack = OnceInput {
            attack: true,
            ..input()
        };
        let swing = Some((Once::Attack(0), 0.0));
        assert_eq!(next_once(rising, &fight, attack), swing);
        // Killed by the blow, or lying: it stays as it fell. Killed getting
        // up, it falls dead.
        let killed = OnceInput { dead: true, ..down };
        let dead = OnceInput {
            dead: true,
            ..input()
        };
        assert_eq!(next_once(None, &fight, killed), thrown);
        assert_eq!(next_once(later, &fight, dead), later);
        assert_eq!(next_once(rising, &fight, dead), Some((Once::Dead, 0.0)));
        // One without the motions flinches.
        let plain = FightMotions {
            damage: vec![motion(0.5, 1)],
            ..FightMotions::default()
        };
        let hit = OnceInput {
            attack: false,
            ..down
        };
        let flinch = Some((Once::Damage(0), 0.0));
        assert_eq!(next_once(None, &plain, hit), flinch);
    }

    #[test]
    fn another_players_swing_carries_it_forward_as_it_plays() {
        let step = Step {
            began: Millis(1_000),
            by: (100.0, -20.0),
            lasts: 0.5,
        };
        let at = |now| step.at((10.0, 10.0), Millis(now));
        assert_eq!(at(1_000), (10.0, 10.0));
        assert_eq!(at(1_250), (60.0, 0.0));
        assert_eq!(at(1_500), (110.0, -10.0));
        assert_eq!(at(9_000), (110.0, -10.0), "it stays there");
    }

    #[test]
    fn a_hit_shakes_what_it_hits_for_a_moment() {
        assert_eq!(shake(0.0, 7), Vec3::ZERO);
        let ways: Vec<Vec3> = (0..200).map(|seed| shake(0.05, seed)).collect();
        assert!(ways.iter().all(|by| by.abs().max_element() <= 9.0));
        assert!(ways.iter().any(|by| by.x > 5.0) && ways.iter().any(|by| by.x < -5.0));
        assert!(ways.iter().any(|by| by.z > 5.0) && ways.iter().any(|by| by.z < -5.0));
    }
}
