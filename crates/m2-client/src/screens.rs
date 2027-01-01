//! The screens of `openm2 play` (`docs/specs/ui.md`, "Play's screens"):
//! signing in, picking or making a character, loading, and the game. Which
//! windows each one shows, what the session's state writes into them, and
//! what the player's clicks and keys ask for ([`Action`]). Nothing here
//! touches the network or the GPU's models: `play` carries the actions out
//! and draws the ring of characters ([`Ring`], `play/showcase.rs`). The game's inventory and quickslots
//! are in `inventory.rs`, the shop in `shop.rs`, the skills window in
//! `skills.rs`; the minimap's and the atlas's pictures are drawn by
//! `minimap.rs` and handed in here.

use std::collections::BTreeMap;

use m2_assets::folder::InterfaceSound;
use m2_assets::items::{Items, Monsters};
use m2_assets::skills::Skills;
use m2_content::Formula;
use m2_core::{
    CharacterClass, CharacterSummary, ChatKind, Command, Emote, Empire, Event, LoginRefusal,
    Millis, NewCharacter, Refusal, SessionConfig, SessionError, SignInProvider, Window, World,
};
use m2_formats::RgbaImage;
use m2_render::{Gpu, UiFilter};
use m2_ui::{Cooldown, ImageId, Label, Length, PointerButton, Rect, Skins, Sprite, Ui, UiEvent};

use crate::affects::AffectsBar;
use crate::amount::{AmountWindow, Counted};
use crate::bonuses::BonusWindow;
use crate::build::{self, BuildAim, BuildList, BuildWindow};
use crate::build_button;
use crate::character::{CharacterWindow, Tab};
use crate::choose_skill::SkillChoiceWindow;
use crate::duel::duel_line;
use crate::emotes::{EmoteWindow, emote_line};
use crate::guild::{GuildWindow, guild_line};
use crate::interface::{
    AGENT, AMOUNT, BONUSES, BUILD, CHARACTER as CHARACTER_WINDOW, CHOOSE_SKILL, EMOTES, GAME,
    GUILD as GUILD_WINDOW, GpuInterface, Hud, INTRO, INVENTORY, LOGIN, MENU, MESSENGER,
    PARTY as PARTY_WINDOW, SELECT, SERVERS, SHOP, SOCKETS, STABLE, STALL, STOREROOM, TEACHER,
    TRADING, UPGRADE, WHISPER, chat_colour, ids, new_ui, printable, ui_key,
};
use crate::inventory::{Carried, Inventory, Spot};
use crate::marks::{MarkFolder, MarkPictures};
use crate::menu::GameMenu;
use crate::messenger::{FriendAction, FriendsWindow, friend_line};
use crate::minimap::{START_ZOOM, ZOOMS};
use crate::parts::Files;
use crate::party::{PartyWindow, party_line};
use crate::server_list::{ServerAction, ServerList, ServerRow};
use crate::settings::Settings;
use crate::shop::ShopWindow;
use crate::skills::SkillWindow;
use crate::sockets::SocketWindow;
use crate::stable::StableWindow;
use crate::stall::{MOST_PRICE, StallWindow};
use crate::storeroom::StoreroomWindow;
use crate::target::TargetButtons;
use crate::teacher::TeacherWindow;
use crate::trading::{TradingWindow, trade_line};
use crate::upgrade::UpgradeWindow;
use crate::whisper::{ChatWhisper, WhisperWindows, parse_whisper, refusal};

/// The number the picture of the ring of characters has among the
/// interface's images.
const PICTURE: ImageId = ImageId(u32::MAX);
/// The picture's name in `select.ron`.
const CHARACTER: &str = "@character";
/// The minimap's picture: its number and its name in `game.ron`.
const MINIMAP_PICTURE: ImageId = ImageId(u32::MAX - 1);
const MINIMAP: &str = "@minimap";
/// The atlas's picture.
const ATLAS_PICTURE: ImageId = ImageId(u32::MAX - 2);
const ATLAS: &str = "@atlas";
/// The game's own logo on the login screen: its number, its name in
/// `login.ron`, and the room it is fitted into there.
const LOGO_PICTURE: ImageId = ImageId(u32::MAX - 3);
const LOGO: &str = "@logo";
const LOGO_ROOM: (f32, f32) = (560.0, 170.0);

/// A press this soon after the flourish began, in seconds, is still the one
/// that began it (a double click): it doesn't cut it short.
const FLOURISH_KEPT: f32 = 0.3;

/// Classes on the create screen, with their male and female values.
const CLASSES: [(&str, CharacterClass, CharacterClass); 4] = [
    (
        "Warrior",
        CharacterClass::WarriorMale,
        CharacterClass::WarriorFemale,
    ),
    (
        "Ninja",
        CharacterClass::NinjaMale,
        CharacterClass::NinjaFemale,
    ),
    ("Sura", CharacterClass::SuraMale, CharacterClass::SuraFemale),
    (
        "Shaman",
        CharacterClass::ShamanMale,
        CharacterClass::ShamanFemale,
    ),
];

/// The login board's height without provider buttons (its title, status
/// line and Quit), and what each button adds (`login.ron`): Quit sits 12 px
/// under the last one.
const LOGIN_BOARD_EMPTY: f32 = 115.0;
const LOGIN_BUTTON_STEP: f32 = 31.0;

/// Empires on the create screen, with the flag each shows.
const EMPIRES: [(&str, Empire, &str); 3] = [
    ("Shinsoo", Empire::Shinsoo, ids::FLAG_SHINSOO),
    ("Chunjo", Empire::Chunjo, ids::FLAG_CHUNJO),
    ("Jinno", Empire::Jinno, ids::FLAG_JINNO),
];

/// A screen: which windows are shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub(crate) enum Screen {
    /// The Servers board, then a button per provider of the server
    /// joined.
    Login,
    /// The account's characters.
    Select,
    /// Making a character.
    Create,
    /// Between picking a character and the game.
    Loading,
    /// Status and chat over the world.
    Game,
}

impl Screen {
    /// The windows it shows.
    fn windows(self) -> &'static [&'static str] {
        match self {
            // The Sign in board takes the Servers board's place once a
            // server is joined (`PlayInterface::show_login_board`).
            Screen::Login => &[ids::INTRO, ids::LOGO, ids::SERVERS, ids::SERVER],
            Screen::Select => &[ids::INTRO, ids::PLACE, ids::MODEL, ids::SELECT, ids::INFO],
            Screen::Create => &[
                ids::INTRO,
                ids::PLACE,
                ids::MODEL,
                ids::CREATE_TURN,
                ids::CREATE,
            ],
            Screen::Loading => &[ids::INTRO, ids::LOADING],
            Screen::Game => &[
                ids::CHAT,
                ids::TASKBAR,
                ids::MINIMAP,
                ids::WHISPERS,
                ids::AFFECTS,
            ],
        }
    }
}

/// Shows `screen`'s windows and hides the others'. Without `game_windows`
/// the game screen shows none (`--no-interface`).
pub(crate) fn show_screen(ui: &mut Ui, screen: Screen, game_windows: bool) {
    let all = [
        Screen::Login,
        Screen::Select,
        Screen::Create,
        Screen::Loading,
        Screen::Game,
    ];
    // The inventory and the atlas open on request, the question how many
    // from the inventory and the shop, the target and restart
    // windows when there is a target or we died, the drop question when an
    // item is let go of over the world, the minimap's open button when it
    // was closed, the shop and its question when an NPC's shop opens, the
    // character window on request, the menu and its Settings window by
    // Escape, in the game.
    for window in all.iter().flat_map(|s| s.windows()).chain(&[
        ids::LOGIN,
        ids::SERVER_EDIT,
        ids::SERVER_QUESTION,
        ids::INVENTORY,
        ids::AMOUNT,
        ids::TARGET,
        ids::RESTART,
        ids::DROP,
        ids::ATLAS,
        ids::MINIMAP_CLOSED,
        ids::SHOP,
        ids::TRADE,
        ids::STALL_NAME,
        ids::STALL,
        ids::STOREROOM,
        ids::CHARACTER,
        ids::MENU,
        ids::SETTINGS,
        ids::WHISPER,
        ids::MESSENGER,
        ids::FRIEND_QUESTION,
        ids::GUILD,
        ids::GUILD_NAME_WINDOW,
        ids::GUILD_QUESTION,
        ids::GUILD_MARKS,
        ids::PARTY,
        ids::PARTY_QUESTION,
        ids::TRADING,
        ids::TRADING_QUESTION,
        ids::BUILD,
        ids::BUILD_LIST,
    ]) {
        ui.set_visible(window, false);
    }
    if screen != Screen::Game || game_windows {
        for window in screen.windows() {
            ui.set_visible(window, true);
        }
    }
}

/// The interface with every screen's layouts, the skin `skins` and the
/// system's fonts (else openm2's own).
pub(crate) fn play_ui(skins: Skins) -> anyhow::Result<Ui> {
    new_ui(
        skins,
        &[
            INTRO,
            LOGIN,
            SERVERS,
            SELECT,
            GAME,
            INVENTORY,
            AMOUNT,
            SHOP,
            STALL,
            STOREROOM,
            TEACHER,
            CHOOSE_SKILL,
            STABLE,
            UPGRADE,
            SOCKETS,
            BONUSES,
            CHARACTER_WINDOW,
            MENU,
            WHISPER,
            MESSENGER,
            GUILD_WINDOW,
            PARTY_WINDOW,
            TRADING,
            EMOTES,
            BUILD,
            AGENT,
        ],
    )
}

/// Where the session is, as the screens see it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Progress {
    /// No session: the login screen.
    Offline,
    /// Signing in, before the character list.
    Connecting,
    /// Waiting for the player to sign in at the provider, in the browser.
    SigningIn,
    /// The character list is here.
    Choosing,
    /// The server is making a character.
    Creating,
    /// A character is picked; how far along loading is, from 0 to 1.
    Loading(f32),
    /// In the game, with the world drawn.
    Playing,
    /// Leaving the game for the character list (Change character).
    Leaving,
}

/// What the player asked for.
#[derive(Debug)]
pub(crate) enum Action {
    /// Sign in with this provider (the character choice still to set).
    LogIn(SessionConfig),
    /// Something for the session: pick, make, chat.
    Command(Command),
    /// Use this skill: `play` faces it at the target and checks the weapon.
    UseSkill(u8),
    /// Do this emote: `play` does one for two with the player we have
    /// chosen.
    Emote(Emote),
    /// Get on our mount, or off it (R): `play` knows which.
    ToggleRide,
    /// Log out, back to the login screen.
    Back,
    /// Something for the Servers board's list: join, add, change, remove.
    Servers(ServerAction),
    /// Back from a server's Sign in board to the Servers board.
    ToServers,
    /// Close the window.
    Quit,
    /// The player changed the settings: apply and keep them.
    Settings(Settings),
    /// The player gives the game back to the agent that plays it.
    GiveBack,
}

/// The create screen's choices, as indexes into [`CLASSES`] and
/// [`EMPIRES`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Choice {
    class: usize,
    female: bool,
    empire: usize,
}

impl Choice {
    fn class(self) -> CharacterClass {
        let (_, male, female) = CLASSES.get(self.class).copied().unwrap_or((
            "",
            CharacterClass::WarriorMale,
            CharacterClass::WarriorFemale,
        ));
        if self.female { female } else { male }
    }

    fn empire(self) -> Empire {
        EMPIRES.get(self.empire).map_or(Empire::Shinsoo, |e| e.1)
    }
}

/// Places on the ring of characters: an account's four slots, or the four
/// classes.
pub(crate) const PLACES: usize = 4;

/// Someone standing on the ring of characters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Stander {
    /// Class and gender.
    pub race: u16,
    pub hair: u16,
    /// The body armour's item number, 0 for none.
    pub body: u16,
}

/// The ring of characters the select and create screens show
/// (`docs/specs/ui.md`, "Play's screens").
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Ring {
    /// The screen that shows it.
    pub screen: Screen,
    /// Who stands at each place, in order around it.
    pub places: [Option<Stander>; PLACES],
    /// The place turned to the front.
    pub front: usize,
    /// The one in front was chosen (Play, Create): how many seconds into its
    /// flourish it is.
    pub chosen: Option<f32>,
}

/// The flourish of the character the player chose (Play, Create), which
/// keeps its screen up until it is over.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Flourish {
    /// Seconds into it; it begins once the character is read.
    since: f32,
    /// Seconds since the player chose.
    waited: f32,
    /// The player pressed on: it holds nothing up any more.
    hurried: bool,
}

/// A class's job as a word: `Warrior`, `Ninja`, `Sura` or `Shaman`.
pub(crate) fn job_name(class: u16) -> &'static str {
    CLASSES[usize::from(class % 4)].0
}

/// A class value as words.
pub(crate) fn class_name(class: u8) -> &'static str {
    match class {
        0 => "Warrior (male)",
        1 => "Ninja (female)",
        2 => "Sura (male)",
        3 => "Shaman (female)",
        4 => "Warrior (female)",
        5 => "Ninja (male)",
        6 => "Sura (female)",
        7 => "Shaman (male)",
        _ => "unknown",
    }
}

fn empire_name(empire: Option<Empire>) -> String {
    match empire {
        Some(Empire::Shinsoo) => "Shinsoo".to_owned(),
        Some(Empire::Chunjo) => "Chunjo".to_owned(),
        Some(Empire::Jinno) => "Jinno".to_owned(),
        Some(Empire::Other(value)) => format!("empire {value}"),
        None => String::new(),
    }
}

/// A message for the screen: the first letter capitalised, a full stop at
/// the end.
pub(crate) fn sentence(text: &str) -> String {
    let mut chars = text.chars();
    let mut out: String = chars
        .next()
        .map(|c| c.to_uppercase().chain(chars).collect())
        .unwrap_or_default();
    if !out.is_empty() && !out.ends_with('.') {
        out.push('.');
    }
    out
}

/// Why a session stopped, for the login screen (`session.md`).
pub(crate) fn failure_text(error: &SessionError) -> String {
    match error {
        SessionError::LoginRejected { reason, .. } => match reason {
            LoginRefusal::InGame => "The account is in the game already.".to_owned(),
            LoginRefusal::Full => "The server is full. Try again later.".to_owned(),
            LoginRefusal::TooManyTries => {
                "Too many failed logins. Try again in a minute.".to_owned()
            }
            LoginRefusal::BadTicket => "The login expired. Sign in again.".to_owned(),
            LoginRefusal::ProviderRefused => "The provider did not sign you in.".to_owned(),
            LoginRefusal::ProviderUnavailable => {
                "The server could not reach the provider. Try again later.".to_owned()
            }
            LoginRefusal::KeyRefused => "The server did not accept this computer's key.".to_owned(),
            LoginRefusal::Other(reason) => {
                format!("The server refused the login (reason {reason}).")
            }
        },
        SessionError::Refused { refusal, text, .. } => {
            let why = match refusal {
                Refusal::Version { .. } => {
                    "The server speaks another version of openm2.".to_owned()
                }
                Refusal::Full => "The server is full. Try again later.".to_owned(),
                Refusal::TooManyConnections => {
                    "Too many connections from this computer.".to_owned()
                }
                Refusal::Other(reason) => format!("The server refused to talk (reason {reason})."),
            };
            if text.is_empty() {
                why
            } else {
                format!("{why} {}", sentence(&printable(text)))
            }
        }
        other => sentence(&other.to_string()),
    }
}

/// The interface of `play`: every screen's windows, filled from the
/// session, and drawing.
pub(crate) struct PlayInterface {
    /// The interface (pointer input goes to it directly).
    pub ui: Ui,
    gpu: Option<GpuInterface>,
    hud: Hud,
    inventory: Inventory,
    amount: AmountWindow,
    shop: ShopWindow,
    /// A shop of our own being set up.
    stall: StallWindow,
    teacher: TeacherWindow,
    skill_choice: SkillChoiceWindow,
    stable: StableWindow,
    storeroom: StoreroomWindow,
    upgrade: UpgradeWindow,
    sockets: SocketWindow,
    bonuses: BonusWindow,
    whispers: WhisperWindows,
    friends: FriendsWindow,
    guild: GuildWindow,
    /// The marks of guilds, for their window and over players' heads.
    marks: MarkPictures,
    party: PartyWindow,
    trading: TradingWindow,
    emotes: EmoteWindow,
    target: TargetButtons,
    build: BuildWindow,
    character: CharacterWindow,
    skills: SkillWindow,
    affects: AffectsBar,
    menu: GameMenu,
    screen: Screen,
    game_windows: bool,
    /// The character list, as last seen.
    characters: Vec<CharacterSummary>,
    /// Whether a new character picks its empire: the server said none (an
    /// account without characters, or a game master's).
    picks_empire: bool,
    empire: Option<Empire>,
    /// The character shown on the select screen, as an index into
    /// `characters`.
    shown: usize,
    /// A character to show once it is listed (just made, or just left).
    show_slot: Option<u8>,
    /// The slot of the character in the game, for the select screen after
    /// changing character.
    played: Option<u8>,
    /// Leaving the game: the select screen says so until the list comes.
    leaving: bool,
    choice: Choice,
    /// A login, pick or creation is under way: their buttons do nothing.
    busy: bool,
    /// The flourish under way, if the player chose the character in front.
    flourish: Option<Flourish>,
    /// How long the flourish of the character in front lasts, in seconds, as
    /// `play` says: 0 for one without, `None` while it is still being read.
    flourish_lasts: Option<f32>,
    /// The name of the character the server made while its flourish goes on.
    made: Option<String>,
    /// The providers the server offers, one per button.
    providers: Vec<SignInProvider>,
    /// The login screen says it is asking the server for its providers.
    asking: bool,
    /// The Servers board.
    servers: ServerList,
    /// The login screen shows the Servers board, not a server's Sign in.
    picking: bool,
    /// The minimap's zoom step, an index into [`ZOOMS`].
    minimap_zoom: usize,
    /// The game's own logo, shown in place of the client's.
    logo: Option<RgbaImage>,
    /// The size in pixels Build mode's button was drawn at; 0 before.
    build_button: u32,
    /// Shift is held: a click on a stack or a good asks how many.
    shift: bool,
    /// What the interface sounded like, not taken yet.
    sounds: Vec<InterfaceSound>,
    actions: Vec<Action>,
}

impl PlayInterface {
    /// Every screen's layout with the skin `skins`; the login screen shown;
    /// nothing on the GPU yet. Without `game_windows` the game shows no
    /// windows (`--no-interface`).
    pub fn new(skins: Skins, game_windows: bool) -> anyhow::Result<Self> {
        Ok(Self::with_ui(play_ui(skins)?, game_windows))
    }

    fn with_ui(ui: Ui, game_windows: bool) -> Self {
        let mut interface = Self {
            ui,
            gpu: None,
            hud: Hud::default(),
            inventory: Inventory::new(),
            amount: AmountWindow::default(),
            shop: ShopWindow::new(),
            stall: StallWindow::new(),
            teacher: TeacherWindow::new(),
            skill_choice: SkillChoiceWindow::new(),
            stable: StableWindow::new(),
            storeroom: StoreroomWindow::default(),
            upgrade: UpgradeWindow::new(),
            sockets: SocketWindow::new(),
            bonuses: BonusWindow::new(),
            whispers: WhisperWindows::new(),
            friends: FriendsWindow::new(),
            guild: GuildWindow::new(),
            marks: MarkPictures::default(),
            party: PartyWindow::new(),
            trading: TradingWindow::new(),
            emotes: EmoteWindow::default(),
            target: TargetButtons::default(),
            build: BuildWindow::new(),
            character: CharacterWindow::new(),
            skills: SkillWindow::new(),
            affects: AffectsBar::new(),
            menu: GameMenu::new(),
            screen: Screen::Game,
            game_windows,
            characters: Vec::new(),
            picks_empire: true,
            empire: None,
            shown: 0,
            show_slot: None,
            played: None,
            leaving: false,
            choice: Choice::default(),
            busy: false,
            flourish: None,
            flourish_lasts: Some(0.0),
            made: None,
            providers: Vec::new(),
            asking: false,
            servers: ServerList::new(),
            picking: true,
            minimap_zoom: START_ZOOM,
            logo: None,
            build_button: 0,
            shift: false,
            sounds: Vec::new(),
            actions: Vec::new(),
        };
        interface.set_emotes(&BTreeMap::new());
        interface.go(Screen::Login);
        interface.fit_login_board(0);
        interface
    }

    /// Loads the skin's art from `files` and the pipeline for targets of
    /// `format`.
    pub fn attach(
        &mut self,
        gpu: &Gpu,
        format: wgpu::TextureFormat,
        files: &dyn Files,
        filter: UiFilter,
    ) -> anyhow::Result<()> {
        let mut interface = GpuInterface::new(gpu, format, &mut self.ui, Some(files), filter)?;
        if let Some(logo) = &self.logo {
            interface.set_image(gpu, LOGO_PICTURE, logo)?;
        }
        self.gpu = Some(interface);
        self.marks.again();
        self.build_button = 0;
        Ok(())
    }

    /// Shows `logo`, the game's own (the settings file's `logo`), on the
    /// login screen in place of the client's: as large as fits the
    /// client's logo's room, its sides kept, centred there. Before
    /// [`Self::attach`], which uploads it.
    pub fn set_logo(&mut self, logo: RgbaImage) {
        let (w, h) = (logo.width() as f32, logo.height() as f32);
        let fit = (LOGO_ROOM.0 / w).min(LOGO_ROOM.1 / h);
        let size = ((w * fit).round().max(1.0), (h * fit).round().max(1.0));
        self.ui
            .set_size(ids::LOGO_OWN, (Length::Px(size.0), Length::Px(size.1)));
        self.ui.set_visible(ids::LOGO_OWN, true);
        self.ui.set_visible(ids::LOGO_CLIENT, false);
        self.ui.set_sprite(
            LOGO,
            Sprite {
                image: LOGO_PICTURE,
                uv: Rect::new(0.0, 0.0, 1.0, 1.0),
                size: (w, h),
            },
        );
        self.logo = Some(logo);
    }

    /// The screen shown.
    pub fn screen(&self) -> Screen {
        self.screen
    }

    /// The asset folder's items (names, sizes, icons, prices) for the
    /// inventory and the shop.
    pub fn set_items(&mut self, items: Items) {
        self.shop.set_items(items.clone());
        self.stall.set_items(items.clone());
        self.trading.set_items(items.clone());
        self.stable.set_items(items.clone());
        self.upgrade.set_items(items.clone());
        self.sockets.set_items(items.clone());
        self.bonuses.set_items(items.clone());
        self.affects.set_items(items.clone());
        self.build.set_items(&items);
        self.inventory.set_items(items);
    }

    /// The asset folder's skills (names, icons) for the skills window and
    /// the quickslots.
    pub fn set_skills(&mut self, skills: Skills) {
        self.teacher.set_skills(skills.clone());
        self.skill_choice.set_skills(skills.clone());
        self.affects.set_skills(skills.clone());
        self.skills.set_skills(skills);
    }

    /// The asset folder's pictures of the emotes, for the Emotes tab and
    /// the quickslots.
    pub fn set_emotes(&mut self, icons: &BTreeMap<Emote, String>) {
        self.emotes = EmoteWindow::new(icons);
        self.inventory.set_emotes(self.emotes.shown());
    }

    /// The player's settings, for the Settings window.
    pub fn set_settings(&mut self, settings: Settings) {
        self.menu.set_settings(&mut self.ui, settings);
    }

    /// The skills' mana cost formulas, for the Skills tab's tooltips.
    pub fn set_skill_costs(&mut self, costs: BTreeMap<u8, Formula>) {
        self.skills.set_costs(costs);
    }

    /// The skills cooling down, for their icons on the quickslots and in
    /// the skills window.
    pub fn set_cooldowns(&mut self, cooldowns: BTreeMap<u8, Cooldown>) {
        self.inventory.set_cooldowns(cooldowns.clone());
        self.skills.set_cooldowns(cooldowns);
    }

    /// The time, for the taskbar's animations.
    pub fn set_time(&mut self, now: Millis) {
        self.hud.now = now;
    }

    /// A line of ours in the chat (why a skill cannot be used), in the
    /// colour of the server's information.
    pub fn notice(&mut self, text: &str) {
        self.ui
            .push_line(ids::CHAT_LOG, text, chat_colour(ChatKind::Info));
    }

    /// The asset folder's monster names for the target window.
    pub fn set_monsters(&mut self, monsters: Monsters) {
        self.build.set_monsters(monsters.clone());
        self.hud.monsters = Some(monsters);
    }

    /// What follows the pointer over the ground while a click there places
    /// or moves something (Build mode).
    pub fn build_aim(&self) -> Option<BuildAim> {
        if self.screen != Screen::Game || !self.game_windows {
            return None;
        }
        self.build.aim(&self.ui)
    }

    /// A click on the ground at `at` while placing or moving: what to send.
    pub fn build_clicked_ground(&mut self, at: m2_core::Point) -> Option<Command> {
        self.build.clicked_ground(&self.ui, at)
    }

    /// A right click over the world: placing or moving stops. True if it
    /// did.
    pub fn build_secondary(&mut self) -> bool {
        self.screen == Screen::Game && self.build.secondary()
    }

    /// Opens Build mode's window on `list`, once the server lets us build
    /// (`play --screenshot --build`).
    pub fn open_build(&mut self, list: BuildList) {
        if self.screen == Screen::Game && self.game_windows {
            self.build.open(&mut self.ui, list);
        }
    }

    /// Opens Build mode's second window on `of`, once the server lets us
    /// build (`play --screenshot --economy`).
    pub fn open_economy(&mut self, of: m2_core::EconomyOf) {
        if self.screen == Screen::Game && self.game_windows {
            let command = self.build.open_economy(&mut self.ui, of);
            self.actions.extend(command.map(Action::Command));
        }
    }

    /// Whether what [`Self::open_build`], and with `economy`
    /// [`Self::open_economy`], opens is there to be drawn.
    pub fn build_ready(&self, economy: bool) -> bool {
        self.build.is_ready(&self.ui, economy)
    }

    /// Draws the picture of Build mode's button for the interface's scale,
    /// once for each.
    pub fn draw_build_button(&mut self, gpu: &Gpu) -> anyhow::Result<()> {
        let side = (build::BUTTON * self.ui.scale()).round() as u32;
        if side != self.build_button
            && let Some(interface) = &mut self.gpu
        {
            let image = build_button::picture(side)?;
            interface.set_image(gpu, build::BUTTON_PICTURE, &image)?;
            self.build_button = side;
        }
        Ok(())
    }

    /// The monsters Build mode's window shows on a `width` × `height`
    /// screen whose pictures were not drawn yet, and the pictures' size in
    /// pixels; `None` while it lacks none.
    pub fn build_looks(&mut self, width: u32, height: u32) -> Option<((u32, u32), Vec<u32>)> {
        if self.screen != Screen::Game || !self.game_windows || !self.ui.is_visible(ids::BUILD) {
            return None;
        }
        self.ui.layout(width as f32, height as f32);
        self.build.looks(&self.ui)
    }

    /// Shows `view`, a `width` × `height` picture `play` drew, for monster
    /// `look` in Build mode's window; without one, that it has none.
    pub fn set_build_picture(
        &mut self,
        gpu: &Gpu,
        look: u32,
        view: Option<&wgpu::TextureView>,
        (width, height): (u32, u32),
    ) {
        let Some(view) = view else {
            self.build.not_pictured(look);
            return;
        };
        let (image, name) = self.build.pictured(look);
        if let Some(interface) = &mut self.gpu {
            interface.set_picture(gpu, image, view);
        }
        // Icons are drawn at their size times the scale: this one was drawn
        // for the screen's pixels.
        let scale = self.ui.scale();
        let sprite = Sprite {
            image,
            uv: Rect::new(0.0, 0.0, 1.0, 1.0),
            size: (width as f32 / scale, height as f32 / scale),
        };
        self.ui.set_sprite(&name, sprite);
    }

    /// The wheel turned `lines` (positive away from the user): Build mode's
    /// pages, or the log under the pointer. True if the pointer is over a
    /// window.
    pub fn wheel(&mut self, lines: f32) -> bool {
        (self.screen == Screen::Game && self.build.wheel(&self.ui, lines)) || self.ui.wheel(lines)
    }

    /// Texts over the world (damage over heads): in the game, with its
    /// windows only.
    pub fn set_labels(&mut self, labels: Vec<Label>) {
        let shown = self.screen == Screen::Game && self.game_windows;
        self.ui.set_labels(if shown { labels } else { Vec::new() });
    }

    /// Says on the login screen that the server is asked for its providers.
    pub fn ask_providers(&mut self) {
        if !self.busy {
            self.asking = true;
            self.ui
                .set_text(ids::LOGIN_STATUS, "Asking the server how to sign in...");
        }
    }

    /// Shows a message on the login screen (why the session stopped).
    pub fn fail(&mut self, message: &str) {
        self.busy = false;
        self.ui.set_text(ids::LOGIN_STATUS, message);
        if self.screen == Screen::Login && !message.is_empty() {
            self.sounds.push(InterfaceSound::SignInFailed);
        }
    }

    fn go(&mut self, screen: Screen) {
        if self.screen == screen {
            return;
        }
        let from = self.screen;
        self.screen = screen;
        self.flourish = None;
        self.made = None;
        show_screen(&mut self.ui, screen, self.game_windows);
        if screen == Screen::Login {
            self.show_login_board();
        }
        if from == Screen::Game {
            self.inventory.reset(&mut self.ui);
            self.amount.close(&mut self.ui);
            self.shop.reset(&mut self.ui);
            self.stall.reset(&mut self.ui);
            self.teacher.reset(&mut self.ui);
            self.skill_choice.reset(&mut self.ui);
            self.stable.reset(&mut self.ui);
            self.storeroom.reset(&mut self.ui);
            self.upgrade.reset(&mut self.ui);
            self.sockets.reset(&mut self.ui);
            self.bonuses.reset(&mut self.ui);
            self.whispers.reset(&mut self.ui);
            self.friends.reset(&mut self.ui);
            self.guild.reset(&mut self.ui);
            self.party.reset(&mut self.ui);
            self.trading.reset(&mut self.ui);
            self.emotes.reset(&mut self.ui);
            self.target.reset();
            self.build.reset(&mut self.ui);
            self.character.reset(&mut self.ui);
            self.skills.reset();
            self.menu.reset(&mut self.ui);
            self.ui.set_labels(Vec::new());
        }
        if from == Screen::Login {
            // Signed in: "Signing in..." is over. A failure later says why
            // when the screen comes back.
            self.ui.set_text(ids::LOGIN_STATUS, "");
        }
        match screen {
            Screen::Login => self.ui.blur(),
            Screen::Create => {
                self.ui.set_text(ids::CREATE_STATUS, "");
                self.ui.focus(ids::CREATE_NAME);
            }
            Screen::Select if from != Screen::Create => {
                self.ui.set_text(ids::SELECT_STATUS, "");
                self.ui.blur();
            }
            Screen::Select | Screen::Loading | Screen::Game => self.ui.blur(),
        }
    }

    /// Follows the session to the screen it is at, and writes its values
    /// into the windows.
    pub fn follow(&mut self, progress: Progress, world: &World) {
        // A click made in the game before this is one on what its windows
        // showed then. The other screens' wait: what they begin, as a
        // sign-in, isn't in `progress` yet, which would undo it.
        if self.screen == Screen::Game {
            self.hear();
        }
        match progress {
            Progress::Offline => {
                self.busy = false;
                self.go(Screen::Login);
                self.ui.set_text(ids::LOGIN_QUIT, "Quit");
            }
            Progress::Connecting => {
                self.busy = true;
                self.go(Screen::Login);
                self.ui.set_text(ids::LOGIN_STATUS, "Signing in...");
                self.ui.set_text(ids::LOGIN_QUIT, "Cancel");
            }
            Progress::SigningIn => {
                self.busy = true;
                self.go(Screen::Login);
                self.ui
                    .set_text(ids::LOGIN_STATUS, "Continue in your browser...");
                self.ui.set_text(ids::LOGIN_QUIT, "Cancel");
            }
            Progress::Choosing | Progress::Creating => {
                let creating = progress == Progress::Creating;
                self.busy = creating || self.flourishing();
                self.take_characters(world);
                if self.made.is_some() && self.flourishing() {
                    // Made already: its flourish goes on.
                    return;
                }
                if let Some(name) = self.made.take() {
                    self.ui.set_text(ids::CREATE_NAME, "");
                    self.go(Screen::Select);
                    self.ui
                        .set_text(ids::SELECT_STATUS, &format!("{name} was created."));
                }
                if !self.busy {
                    self.flourish = None;
                }
                if self.leaving {
                    // The list came: the select screen is the player's again.
                    self.leaving = false;
                    self.ui.set_text(ids::SELECT_STATUS, "");
                }
                if self.screen == Screen::Login {
                    self.sounds.push(InterfaceSound::SignedIn);
                }
                if !matches!(self.screen, Screen::Select | Screen::Create) {
                    // A new account starts by making a character.
                    self.go(if self.characters.is_empty() {
                        Screen::Create
                    } else {
                        Screen::Select
                    });
                }
                if creating {
                    self.go(Screen::Create);
                    self.ui.set_text(ids::CREATE_STATUS, "Creating...");
                }
                self.fill_select();
                self.fill_create();
            }
            Progress::Loading(value) => {
                self.busy = true;
                if self.screen == Screen::Select && self.flourishing() {
                    return;
                }
                self.go(Screen::Loading);
                self.ui.set_value(ids::LOADING_GAUGE, value);
                let text = match world.me.as_ref() {
                    Some(me) => format!("Loading {}", printable(&me.name)),
                    None => "Loading".to_owned(),
                };
                self.ui.set_text(ids::LOADING_TEXT, &text);
            }
            Progress::Leaving => {
                // Change character: the select screen at once, showing the
                // character just left, its buttons waiting for the list.
                self.busy = true;
                if self.screen == Screen::Game {
                    self.show_slot = self.played;
                }
                self.take_characters(world);
                self.go(Screen::Select);
                self.leaving = true;
                self.ui.set_text(ids::SELECT_STATUS, "Leaving the game...");
                self.fill_select();
            }
            Progress::Playing => {
                self.busy = false;
                self.played = world.selected.or(self.played);
                self.go(Screen::Game);
                self.hud.update(&mut self.ui, world);
                if self.game_windows {
                    self.inventory.set_skills(self.skills.shown(world));
                    self.stall.update(&mut self.ui, world);
                    self.inventory.set_wares(self.stall.slots());
                    self.inventory.update(&mut self.ui, world);
                    self.stall.show_tooltip(&mut self.ui);
                    self.character.update(&mut self.ui, world);
                    self.skills.set_clock(unix_now());
                    self.skills.update(&mut self.ui, world);
                    self.affects.update(&mut self.ui, world, self.hud.now);
                    let title = world
                        .shop
                        .as_ref()
                        .and_then(|shop| world.entities.get(&shop.vid))
                        .map(|whose| match &whose.stall {
                            Some(stall) => printable(&stall.name),
                            None => self.hud.name_of(whose),
                        });
                    if self.shop.update(&mut self.ui, world, title) {
                        self.open_inventory();
                    }
                    if self.storeroom.update(&mut self.ui, world) {
                        self.open_inventory();
                    }
                    let trading = self.trading.update(&mut self.ui, world);
                    if trading.opened {
                        self.open_inventory();
                    }
                    self.actions.extend(trading.command.map(Action::Command));
                    self.emotes.update(&mut self.ui, world);
                    // After the bag and the shop, which it counts from.
                    self.update_amount();
                    let title = world
                        .teacher
                        .and_then(|teacher| world.entities.get(&teacher.vid))
                        .map(|npc| self.hud.name_of(npc));
                    self.teacher.update(&mut self.ui, world, title);
                    let title = world
                        .skill_choice
                        .as_ref()
                        .and_then(|choice| self.inventory.name_at(choice.slot));
                    self.skill_choice.update(&mut self.ui, world, title);
                    let title = world
                        .stable
                        .as_ref()
                        .and_then(|stable| world.entities.get(&stable.vid))
                        .map(|npc| self.hud.name_of(npc));
                    self.stable.update(&mut self.ui, world, title);
                    let title = world.upgrade.as_ref().and_then(|offer| match offer.scroll {
                        Some(scroll) => self.inventory.name_at(scroll),
                        None => offer
                            .smith
                            .and_then(|vid| world.entities.get(&vid))
                            .map(|npc| self.hud.name_of(npc)),
                    });
                    self.upgrade.update(&mut self.ui, world, title);
                    self.sockets.update(&mut self.ui, world);
                    self.bonuses.update(&mut self.ui, world, self.hud.now);
                    let me = world.me.as_ref().map(|me| me.name.as_str()).unwrap_or("");
                    self.whispers.update(&mut self.ui, world, me, self.hud.now);
                    self.friends.update(&mut self.ui, world);
                    let change = self.guild.update(&mut self.ui, world, &mut self.marks);
                    self.actions.extend(change.map(Action::Command));
                    self.party.update(&mut self.ui, world);
                    let here = world
                        .my_entity()
                        .map(|me| me.track.point(self.hud.now))
                        .unwrap_or_default();
                    self.build.update(&mut self.ui, world, here);
                    self.hud.update_taskbar(&mut self.ui, world);
                    self.hud.update_fight(&mut self.ui, world);
                    self.target.update(&mut self.ui, world);
                }
            }
        }
    }

    /// The question how many follows what there is: it goes with the
    /// stack, our gold or the good it asks about, and with the window that
    /// was open for it.
    fn update_amount(&mut self) {
        let Some(what) = self.amount.asked() else {
            return;
        };
        let bag = self.ui.is_visible(ids::INVENTORY);
        let shown = |spot: Spot| bag || spot.0 == Window::Storeroom;
        let most = match what {
            Counted::Stack { spot, vnum } if shown(spot) && self.inventory.may_split(spot) => {
                Some(u32::from(self.inventory.count_at(spot, vnum)))
            }
            Counted::Gold if bag => Some(self.inventory.gold()),
            Counted::Offer if self.trading.is_open() => Some(self.inventory.gold()),
            Counted::Stack { .. } | Counted::Gold | Counted::Offer => None,
            Counted::Buy { position, good } => Some(self.shop.most_times(position, good)),
            Counted::Price(ware) => self.stall.is_there(ware).then_some(MOST_PRICE),
        };
        self.amount.follow(&mut self.ui, most);
    }

    /// OK on the question how many: that many of a stack, or that much of
    /// our gold, on the pointer or into the trade; or the shop's question
    /// for so many.
    fn answer_amount(&mut self) {
        match self.amount.answer(&mut self.ui) {
            Some((Counted::Stack { spot, vnum }, count)) => {
                if self.inventory.count_at(spot, vnum) > 0 {
                    self.inventory.hold_some(spot, count);
                }
            }
            Some((Counted::Gold, amount)) => self.inventory.hold_gold(amount),
            Some((Counted::Offer, gold)) => {
                self.actions
                    .push(Action::Command(Command::OfferGold { gold }));
            }
            Some((Counted::Buy { position, good }, times)) => {
                self.shop.ask_buy_times(&mut self.ui, position, good, times);
            }
            Some((Counted::Price(ware), price)) => self.stall.price(ware, price),
            None => {}
        }
        self.ui.blur();
    }

    /// What the interface sounded like since the last call.
    pub fn take_sounds(&mut self) -> Vec<InterfaceSound> {
        let mut sounds = Vec::new();
        if self.ui.take_typed() {
            sounds.push(InterfaceSound::Type);
        }
        sounds.append(&mut self.sounds);
        sounds.extend(self.inventory.take_sounds());
        sounds.extend(self.shop.take_sounds());
        sounds.extend(self.stall.take_sounds());
        sounds.extend(self.trading.take_sounds());
        sounds
    }

    /// Reacts to the session's events about making characters, the
    /// shop's refusals and a group learned at a teacher (the Skills tab
    /// opens to show it).
    pub fn on_event(&mut self, event: &Event) {
        self.target.on_event(event);
        if self.screen == Screen::Game && self.game_windows {
            self.guild.on_event(&mut self.ui, event);
        }
        self.trading.on_event(event);
        match event {
            Event::ShopRefused(refusal) if self.screen == Screen::Game => {
                ShopWindow::refused(&mut self.ui, *refusal);
            }
            Event::StallSetUp { slot } if self.screen == Screen::Game && self.game_windows => {
                self.stall.begin(&mut self.ui, *slot);
            }
            Event::StallClosed { .. } if self.screen == Screen::Game && !self.shop.is_own() => {
                self.notice("That shop has closed.");
            }
            // A refusal shows in its conversation when it is open, else in
            // the chat.
            Event::WhisperRefused { name, reason }
                if self.screen == Screen::Game && !self.whispers.showing(name) =>
            {
                self.notice(&refusal(name, *reason));
            }
            Event::FriendNotice { name, notice } if self.screen == Screen::Game => {
                if let Some(line) = friend_line(name, Some(*notice), None) {
                    self.notice(&line);
                }
            }
            Event::FriendChanged { name, change } if self.screen == Screen::Game => {
                if let Some(line) = friend_line(name, None, Some(*change)) {
                    self.notice(&line);
                }
            }
            Event::GuildJoined { .. }
            | Event::GuildMember { .. }
            | Event::GuildEnded { .. }
            | Event::GuildNotice { .. }
                if self.screen == Screen::Game =>
            {
                if let Some(line) = guild_line(event, printable) {
                    self.notice(&line);
                }
            }
            Event::PartyJoined { .. }
            | Event::PartyMember { .. }
            | Event::PartyEnded(_)
            | Event::PartyShare(_)
            | Event::PartyNotice { .. }
                if self.screen == Screen::Game =>
            {
                if let Some(line) = party_line(event, printable) {
                    self.notice(&line);
                }
            }
            Event::TradeNotice { .. }
            | Event::TradeOpened { .. }
            | Event::TradeChanged { .. }
            | Event::TradeEnded { .. }
                if self.screen == Screen::Game =>
            {
                if let Some(line) = trade_line(event, printable) {
                    self.notice(&line);
                }
            }
            Event::Duel { .. } | Event::DuelOver { .. } if self.screen == Screen::Game => {
                if let Some(line) = duel_line(event, printable) {
                    self.notice(&line);
                }
            }
            Event::EmoteNotice { .. } if self.screen == Screen::Game => {
                if let Some(line) = emote_line(event, printable) {
                    self.notice(&line);
                }
            }
            Event::SkillGroupChanged { group }
                if self.screen == Screen::Game
                    && self.game_windows
                    && *group != 0
                    && self.teacher.is_open() =>
            {
                self.character.open(&mut self.ui, Tab::Skills);
            }
            Event::UpgradeDone { worked, .. } => self.sounds.push(if *worked {
                InterfaceSound::Upgraded
            } else {
                InterfaceSound::UpgradeFailed
            }),
            Event::Created(character) => {
                self.show_slot = Some(character.slot);
                self.made = Some(printable(&character.name));
            }
            Event::CreateRefused { error } => {
                let text = match error {
                    0 => "That name is taken.".to_owned(),
                    other => format!("The server refused the character (error {other})."),
                };
                self.ui.set_text(ids::CREATE_STATUS, &text);
                self.flourish = None;
                if self.screen == Screen::Create {
                    self.ui.focus(ids::CREATE_NAME);
                }
            }
            _ => {}
        }
    }

    /// `seconds` went by.
    pub fn advance(&mut self, seconds: f32) {
        if let Some(flourish) = &mut self.flourish {
            flourish.waited += seconds;
            if self.flourish_lasts.is_some() {
                flourish.since += seconds;
            }
        }
    }

    /// The flourish of the character just chosen keeps its screen up.
    fn flourishing(&self) -> bool {
        self.flourish.is_some_and(|flourish| {
            !flourish.hurried
                && self
                    .flourish_lasts
                    .is_none_or(|lasts| flourish.since < lasts)
        })
    }

    /// The flourish of the character in front lasts `seconds`; 0 for one
    /// without, whose screen waits for nothing, and `None` while it is
    /// still being read: the flourish begins once it is.
    pub fn set_flourish(&mut self, seconds: Option<f32>) {
        self.flourish_lasts = seconds;
    }

    /// The player pressed a key or a button: a flourish under way holds the
    /// next screen back no longer.
    pub fn hurry(&mut self) {
        if let Some(flourish) = &mut self.flourish
            && flourish.waited >= FLOURISH_KEPT
        {
            flourish.hurried = true;
        }
    }

    /// The character list and the empire from the session, the character
    /// to show among them.
    fn take_characters(&mut self, world: &World) {
        self.characters.clone_from(&world.characters);
        self.picks_empire = world.empire.is_none();
        self.empire = world.empire;
        if let Some(slot) = self.show_slot
            && let Some(at) = self.characters.iter().position(|c| c.slot == slot)
        {
            self.shown = at;
            self.show_slot = None;
        }
        self.shown = self.shown.min(self.characters.len().saturating_sub(1));
    }

    fn fill_select(&mut self) {
        let count = self.characters.len();
        let ui = &mut self.ui;
        ui.set_visible(ids::SELECT_LEFT, count > 1);
        ui.set_visible(ids::SELECT_RIGHT, count > 1);
        ui.set_visible(ids::SELECT_PLAY, count > 0);
        ui.set_visible(ids::SELECT_CREATE, count < 4);
        ui.set_visible(ids::INFO, self.screen == Screen::Select && count > 0);
        if count == 0 && ui.text(ids::SELECT_STATUS).is_none_or(str::is_empty) {
            ui.set_text(ids::SELECT_STATUS, "No characters yet: create one.");
        }
        let Some(c) = self.characters.get(self.shown) else {
            return;
        };
        let title = format!("Character {} of {count}", self.shown + 1);
        let guild = printable(&c.guild);
        for (id, text) in [
            (ids::SELECT_TITLE, title),
            (ids::SELECT_NAME, printable(&c.name)),
            (ids::SELECT_CLASS, class_name(c.class).to_owned()),
            (ids::SELECT_LEVEL, c.level.to_string()),
            (ids::SELECT_EMPIRE, empire_name(self.empire)),
            (
                ids::SELECT_GUILD,
                if guild.is_empty() {
                    "-".to_owned()
                } else {
                    guild
                },
            ),
            (ids::SELECT_HT, c.ht.to_string()),
            (ids::SELECT_IQ, c.iq.to_string()),
            (ids::SELECT_ST, c.st.to_string()),
            (ids::SELECT_DX, c.dx.to_string()),
        ] {
            ui.set_text(id, &text);
        }
    }

    fn fill_create(&mut self) {
        let choice = self.choice;
        let ui = &mut self.ui;
        let class = CLASSES.get(choice.class).map_or("", |c| c.0);
        ui.set_text(ids::CREATE_CLASS, class);
        ui.set_text(
            ids::CREATE_GENDER,
            if choice.female { "Female" } else { "Male" },
        );
        // Only an account without an empire picks one: one without
        // characters, or a game master's (`session.md`, "Characters").
        ui.set_visible(ids::CREATE_EMPIRE, self.picks_empire);
        for (at, (name, _, flag)) in EMPIRES.iter().enumerate() {
            ui.set_visible(flag, at == choice.empire);
            if at == choice.empire {
                ui.set_text(ids::CREATE_EMPIRE_NAME, name);
            }
        }
    }

    /// The ring of characters to draw on this screen: the account's, each at
    /// its slot's place, or the four classes in the gender chosen.
    pub fn ring(&self) -> Option<Ring> {
        let mut places = [None; PLACES];
        let front = match self.screen {
            Screen::Select => {
                for c in &self.characters {
                    if let Some(place) = places.get_mut(usize::from(c.slot)) {
                        *place = Some(Stander {
                            race: u16::from(c.class),
                            hair: c.hair_part,
                            body: c.body_part,
                        });
                    }
                }
                self.characters
                    .get(self.shown)
                    .map_or(0, |c| usize::from(c.slot))
            }
            Screen::Create => {
                for (class, place) in places.iter_mut().enumerate() {
                    let choice = Choice {
                        class,
                        ..self.choice
                    };
                    *place = Some(Stander {
                        race: u16::from(choice.class().to_wire()),
                        hair: 0,
                        body: 0,
                    });
                }
                self.choice.class
            }
            Screen::Login | Screen::Loading | Screen::Game => return None,
        };
        Some(Ring {
            screen: self.screen,
            places,
            front,
            chosen: self
                .flourish
                .filter(|_| self.flourish_lasts.is_some())
                .map(|flourish| flourish.since),
        })
    }

    /// Where the ring's picture goes on a `width` × `height` screen,
    /// if this screen shows it.
    pub fn picture_rect(&mut self, width: u32, height: u32) -> Option<Rect> {
        if !matches!(self.screen, Screen::Select | Screen::Create) {
            return None;
        }
        self.ui.layout(width as f32, height as f32);
        self.ui
            .rect(ids::MODEL)
            .filter(|r| r.w >= 1.0 && r.h >= 1.0)
    }

    /// Shows `view`, a `width` × `height` picture `play` draws, as the ring
    /// of characters.
    pub fn set_picture(
        &mut self,
        gpu: &Gpu,
        view: &wgpu::TextureView,
        (width, height): (u32, u32),
    ) {
        if let Some(interface) = &mut self.gpu {
            interface.set_picture(gpu, PICTURE, view);
        }
        let sprite = Sprite {
            image: PICTURE,
            uv: Rect::new(0.0, 0.0, 1.0, 1.0),
            size: (width as f32, height as f32),
        };
        self.ui.set_sprite(CHARACTER, sprite);
    }

    /// Where the minimap's picture goes on a `width` × `height` screen,
    /// while the game shows it.
    pub fn minimap_rect(&mut self, width: u32, height: u32) -> Option<Rect> {
        self.game_picture_rect(ids::MINIMAP, ids::MINIMAP_PICTURE, width, height)
    }

    /// Where the atlas's picture goes, while the atlas is open.
    pub fn atlas_rect(&mut self, width: u32, height: u32) -> Option<Rect> {
        self.game_picture_rect(ids::ATLAS, ids::ATLAS_PICTURE, width, height)
    }

    fn game_picture_rect(
        &mut self,
        window: &str,
        picture: &str,
        width: u32,
        height: u32,
    ) -> Option<Rect> {
        if self.screen != Screen::Game || !self.game_windows || !self.ui.is_visible(window) {
            return None;
        }
        self.ui.layout(width as f32, height as f32);
        self.ui.rect(picture).filter(|r| r.w >= 1.0 && r.h >= 1.0)
    }

    /// The minimap's zoom step, an index into [`ZOOMS`].
    pub fn minimap_zoom(&self) -> usize {
        self.minimap_zoom
    }

    /// Shows `image` as the minimap's picture.
    pub fn set_minimap(&mut self, gpu: &Gpu, image: &RgbaImage) -> anyhow::Result<()> {
        self.set_game_picture(gpu, MINIMAP_PICTURE, MINIMAP, image)
    }

    /// Shows `image` as the atlas's picture, of the map named `name`.
    pub fn set_atlas(&mut self, gpu: &Gpu, image: &RgbaImage, name: &str) -> anyhow::Result<()> {
        self.ui.set_text(ids::ATLAS_NAME, name);
        self.set_game_picture(gpu, ATLAS_PICTURE, ATLAS, image)
    }

    fn set_game_picture(
        &mut self,
        gpu: &Gpu,
        id: ImageId,
        name: &str,
        image: &RgbaImage,
    ) -> anyhow::Result<()> {
        if let Some(interface) = &mut self.gpu {
            interface.set_image(gpu, id, image)?;
        }
        let sprite = Sprite {
            image: id,
            uv: Rect::new(0.0, 0.0, 1.0, 1.0),
            size: (image.width() as f32, image.height() as f32),
        };
        self.ui.set_sprite(name, sprite);
        Ok(())
    }

    /// Opens or closes our guild's window, or says that we are in none.
    fn toggle_guild(&mut self) {
        if let Some(why) = self.guild.toggle(&mut self.ui) {
            self.notice(why);
        }
    }

    /// The folder the player's pictures for guilds' marks are in.
    pub fn set_mark_folder(&mut self, folder: std::path::PathBuf) {
        self.guild.set_folder(MarkFolder(Some(folder)));
    }

    /// Opens or closes the atlas.
    fn toggle_atlas(&mut self) {
        let open = !self.ui.is_visible(ids::ATLAS);
        self.ui.set_visible(ids::ATLAS, open);
        if open {
            self.ui.raise(ids::ATLAS);
        }
    }

    /// Draws the interface over `view`, loading new item icons from
    /// `files`.
    pub fn draw(
        &mut self,
        gpu: &Gpu,
        files: &dyn Files,
        view: &wgpu::TextureView,
        size: (u32, u32),
    ) -> anyhow::Result<()> {
        match &mut self.gpu {
            Some(interface) => {
                for (id, mark) in self.marks.take() {
                    interface.set_image(gpu, id, &mark)?;
                }
                interface.draw(gpu, &mut self.ui, Some(files), view, size)
            }
            None => Ok(()),
        }
    }

    /// A press of the main button on the world, not on a window, in the
    /// game. True if the inventory took it: the pointer carried something,
    /// which is put back (a quickslot is emptied, an item of the bag asked
    /// about before it is dropped), so the click is no walk.
    pub fn world_press(&mut self) -> bool {
        if self.screen != Screen::Game || !self.inventory.holding() {
            return false;
        }
        if let Some(command) = self.inventory.world_press() {
            self.actions.push(Action::Command(command));
        }
        true
    }

    /// A press of the main button on an NPC, in the game, while the
    /// pointer carries an item of the bag: the item goes back to its place,
    /// and its slot is returned, for the NPC to be asked about upgrading it.
    pub fn drop_on_npc(&mut self) -> Option<u16> {
        if self.screen != Screen::Game {
            return None;
        }
        let slot = self.inventory.held_bag_item()?;
        let _ = self.inventory.put_back();
        Some(slot)
    }

    /// What the pointer carries, an item or our gold, let go over player
    /// `vid` in the world: it goes back to its place, and we ask that player
    /// to trade, or put it into the trade with it. False when it carries
    /// neither.
    pub fn drop_on_player(&mut self, world: &World, vid: u32) -> bool {
        if self.screen != Screen::Game || !self.inventory.holds_a_gift() {
            return false;
        }
        if let Some(what) = self.inventory.take_carried() {
            let command = self.trading.drop_on(&mut self.ui, world, vid, what);
            self.actions.extend(command.map(Action::Command));
        }
        true
    }

    /// Opens the inventory window if it is closed (`play --screenshot
    /// --inventory`).
    pub fn open_inventory(&mut self) {
        if self.game_windows && !self.ui.is_visible(ids::INVENTORY) {
            self.inventory.toggle(&mut self.ui);
        }
    }

    /// Opens the character window on `tab` (`play --screenshot --skills`,
    /// `--character`).
    pub fn open_character(&mut self, tab: Tab) {
        if self.game_windows {
            self.character.open(&mut self.ui, tab);
        }
    }

    /// Opens the atlas if it is closed (`play --screenshot --atlas`).
    pub fn open_atlas(&mut self) {
        if self.game_windows && !self.ui.is_visible(ids::ATLAS) {
            self.toggle_atlas();
        }
    }

    /// The game's own keys outside fields: I opens the inventory, C the
    /// character window's Character tab, K its Skills tab, J its Emotes tab, G
    /// our guild (the client's Alt and G too), M the atlas, R gets on or off our mount, B opens Build mode while we may build, 1 to 4 and F1 to F4 use the quickslots of
    /// the page the bar shows. Escape closes the menu (and the
    /// Settings window), else the question how many, else the shop's
    /// question, else puts back what the
    /// pointer carries or closes the drop question or the one before
    /// forgetting, else gives up the shop of our own being set up, else
    /// closes the trade, else the shop, else the storeroom, else the
    /// teacher, else the skill choice, else the inventory, else the character window, else the
    /// atlas, else opens the menu. True if it was one of them.
    fn game_key(&mut self, key: &winit::keyboard::Key) -> bool {
        use winit::keyboard::{Key, NamedKey};
        if !self.game_windows {
            return false;
        }
        let quick = match key {
            Key::Character(c) if c.eq_ignore_ascii_case("i") => {
                self.inventory.toggle(&mut self.ui);
                return true;
            }
            Key::Character(c) if c.eq_ignore_ascii_case("m") => {
                self.toggle_atlas();
                return true;
            }
            Key::Character(c) if c.eq_ignore_ascii_case("c") => {
                self.character.key(&mut self.ui, Tab::Status);
                return true;
            }
            Key::Character(c) if c.eq_ignore_ascii_case("k") => {
                self.character.key(&mut self.ui, Tab::Skills);
                return true;
            }
            Key::Character(c) if c.eq_ignore_ascii_case("j") => {
                self.character.key(&mut self.ui, Tab::Emotes);
                return true;
            }
            Key::Character(c) if c.eq_ignore_ascii_case("g") => {
                self.toggle_guild();
                return true;
            }
            Key::Character(c) if c.eq_ignore_ascii_case("r") => {
                self.actions.push(Action::ToggleRide);
                return true;
            }
            Key::Character(c) if c.eq_ignore_ascii_case("b") => {
                return self.build.toggle(&mut self.ui);
            }
            Key::Character(c) => match c.as_str() {
                "1" => 0,
                "2" => 1,
                "3" => 2,
                "4" => 3,
                _ => return false,
            },
            Key::Named(NamedKey::F1) => 4,
            Key::Named(NamedKey::F2) => 5,
            Key::Named(NamedKey::F3) => 6,
            Key::Named(NamedKey::F4) => 7,
            Key::Named(NamedKey::Escape) => {
                if self.menu.cancel(&mut self.ui)
                    || self.amount.close(&mut self.ui)
                    || self.shop.cancel_question(&mut self.ui)
                {
                    return true;
                }
                if self.build.cancel(&mut self.ui) {
                    return true;
                }
                if let Some(command) = self.friends.cancel_question(&mut self.ui) {
                    self.actions.extend(command.map(Action::Command));
                    return true;
                }
                if let Some(command) = self.guild.cancel_question(&mut self.ui) {
                    self.actions.extend(command.map(Action::Command));
                    return true;
                }
                if let Some(command) = self.party.cancel_question(&mut self.ui) {
                    self.actions.push(Action::Command(command));
                    return true;
                }
                if let Some(command) = self.trading.cancel_question(&mut self.ui) {
                    self.actions.push(Action::Command(command));
                    return true;
                }
                if let Some(command) = self.emotes.cancel_question(&mut self.ui) {
                    self.actions.push(Action::Command(command));
                    return true;
                }
                if self.inventory.busy() {
                    return self.inventory.cancel(&mut self.ui);
                }
                if self.stall.cancel(&mut self.ui) {
                    return true;
                }
                if self.trading.is_open() {
                    self.actions.push(Action::Command(Command::CloseTrade));
                    return true;
                }
                if self.shop.is_open() {
                    self.actions.push(Action::Command(Command::CloseShop));
                    return true;
                }
                if self.storeroom.is_open() {
                    self.actions.push(Action::Command(Command::CloseStoreroom));
                    return true;
                }
                if self.teacher.is_open() {
                    self.actions.push(Action::Command(Command::CloseTeacher));
                    return true;
                }
                if self.skill_choice.is_open() {
                    self.actions
                        .push(Action::Command(Command::CloseSkillChoice));
                    return true;
                }
                if self.stable.is_open() {
                    self.actions.push(Action::Command(Command::CloseStable));
                    return true;
                }
                if self.upgrade.is_open() {
                    self.actions.push(Action::Command(Command::CloseUpgrade));
                    return true;
                }
                if self.sockets.is_open() {
                    self.actions.push(Action::Command(Command::CloseSockets));
                    return true;
                }
                if self.bonuses.is_open() {
                    self.actions.push(Action::Command(Command::CloseBonuses));
                    return true;
                }
                if self.guild.cancel(&mut self.ui)
                    || self.party.cancel()
                    || self.whispers.cancel(&mut self.ui)
                    || self.friends.cancel(&mut self.ui)
                {
                    return true;
                }
                if self.inventory.cancel(&mut self.ui) || self.character.cancel(&mut self.ui) {
                    return true;
                }
                if self.ui.is_visible(ids::ATLAS) {
                    self.ui.set_visible(ids::ATLAS, false);
                } else {
                    self.menu.toggle(&mut self.ui);
                }
                return true;
            }
            _ => return false,
        };
        if let Some(command) = self.inventory.use_key(quick) {
            self.actions.push(Action::Command(command));
        }
        true
    }

    /// Shift held with a digit key down (`digit` 1 to 9, the key's place on
    /// the keyboard, whatever it types): 1 to 4 choose the quickslot bar's
    /// page, as in the original. True if it was taken.
    pub fn page_key(&mut self, digit: u8) -> bool {
        if self.screen != Screen::Game || !self.game_windows || self.ui.focused().is_some() {
            return false;
        }
        if !(1..=4).contains(&digit) {
            return false;
        }
        self.inventory.set_quick_page(digit - 1);
        true
    }

    /// Alt or Shift held or let go: the quickslot bar shows the next page
    /// while Alt is held, and with Shift a click on a stack or a good asks
    /// how many.
    pub fn set_modifiers(&mut self, alt: bool, shift: bool) {
        // A click made before Shift changed is one of before.
        if shift != self.shift {
            self.hear();
        }
        self.inventory.set_alt(alt);
        self.shift = shift;
    }

    /// A key went down. True if the interface took it: any key while a
    /// field has the keyboard, and the screens' own keys (Enter, Escape, the
    /// arrows on the select screen; the inventory's and quickslots' keys in
    /// the game).
    pub fn key(&mut self, key: &winit::keyboard::Key, text: Option<&str>) -> bool {
        // The name's caret has nowhere to go in an empty field: the arrows
        // turn the ring until the player types.
        let turns = self.screen == Screen::Create
            && self.ui.text(ids::CREATE_NAME).is_none_or(str::is_empty)
            && matches!(ui_key(key), Some(m2_ui::Key::Left | m2_ui::Key::Right));
        if self.ui.focused().is_some() && !turns {
            if !ui_key(key).is_some_and(|key| self.ui.key(key))
                && let Some(text) = text
            {
                self.ui.text_input(text);
            }
            return true;
        }
        if self.screen == Screen::Game && self.game_key(key) {
            return true;
        }
        let Some(key) = ui_key(key) else {
            return false;
        };
        use m2_ui::Key;
        match (self.screen, key) {
            (Screen::Login, Key::Enter) if self.picking => {
                let actions = self.servers.enter(&mut self.ui);
                self.server_actions(actions);
            }
            (Screen::Login, Key::Escape) if self.picking => match self.servers.escape(&mut self.ui)
            {
                Some(actions) => self.server_actions(actions),
                None => self.actions.push(Action::Quit),
            },
            (Screen::Login, Key::Enter) => self.sign_in(0),
            // A sign-in under way is cancelled; else back to the servers.
            (Screen::Login, Key::Escape) if self.busy => self.quit_or_cancel(),
            (Screen::Login, Key::Escape) => self.back_to_servers(),
            (Screen::Select, Key::Left) => self.turn(-1),
            (Screen::Select, Key::Right) => self.turn(1),
            (Screen::Select, Key::Enter) => self.play(),
            (Screen::Select | Screen::Loading, Key::Escape) => self.actions.push(Action::Back),
            (Screen::Create, Key::Left) if turns => self.turn_class(-1),
            (Screen::Create, Key::Right) if turns => self.turn_class(1),
            (Screen::Create, Key::Enter) => self.create(),
            (Screen::Create, Key::Escape) => self.cancel_create(),
            (Screen::Game, Key::Enter) => {
                self.ui.set_visible(ids::CHAT_BAR, true);
                self.ui.focus(ids::CHAT_INPUT);
            }
            _ => return false,
        }
        true
    }

    /// What the player asked for since the last call.
    pub fn take_actions(&mut self) -> Vec<Action> {
        self.hear();
        std::mem::take(&mut self.actions)
    }

    /// Makes actions of what the player did on the windows so far, by what
    /// they show now.
    fn hear(&mut self) {
        for event in self.ui.take_events() {
            if matches!(event, UiEvent::Clicked(_) | UiEvent::Submitted { .. }) {
                self.sounds.push(InterfaceSound::Click);
            }
            match event {
                UiEvent::Clicked(id) if id == ids::AGENT_GIVE => {
                    self.actions.push(Action::GiveBack);
                }
                UiEvent::Clicked(id) => {
                    if self.screen == Screen::Game
                        && let Some(action) = self.menu.clicked(&mut self.ui, &id)
                    {
                        self.actions.extend(action);
                    } else if self.screen == Screen::Game
                        && let Some(command) = self
                            .character
                            .clicked(&mut self.ui, &id)
                            .or_else(|| self.skills.clicked(&id))
                    {
                        self.actions.extend(command.map(Action::Command));
                    } else if self.screen == Screen::Game
                        && let Some(command) = self.whispers.clicked(&mut self.ui, &id)
                    {
                        self.actions.extend(command.map(Action::Command));
                    } else if self.screen == Screen::Game
                        && let Some(commands) = self.build.clicked(&mut self.ui, &id)
                    {
                        self.actions
                            .extend(commands.into_iter().map(Action::Command));
                    } else if self.screen == Screen::Game
                        && let Some(actions) = self.friends.clicked(&mut self.ui, &id)
                    {
                        self.friend_actions(actions);
                    } else if self.screen == Screen::Game && id == ids::MESSENGER_GUILD {
                        self.toggle_guild();
                    } else if self.screen == Screen::Game
                        && let Some(actions) = self.guild.clicked(&mut self.ui, &id)
                    {
                        self.friend_actions(actions);
                    } else if self.screen == Screen::Game
                        && let Some(action) = self.target.clicked(&id)
                    {
                        self.friend_actions(action);
                    } else if self.screen == Screen::Game
                        && let Some(command) = self.party.clicked(&mut self.ui, &id)
                    {
                        self.actions.extend(command.map(Action::Command));
                    } else if self.screen == Screen::Game
                        && let Some(command) = self
                            .trading
                            .clicked(&mut self.ui, &id)
                            .or_else(|| self.emotes.clicked(&mut self.ui, &id))
                    {
                        self.actions.extend(command.map(Action::Command));
                    } else if !(self.screen == Screen::Game
                        && self.inventory.clicked(&mut self.ui, &id))
                    {
                        self.clicked(&id);
                    }
                }
                UiEvent::SlotPressed { ref id, button, .. } if SkillWindow::is_icon(id) => {
                    // A learned skill: picked up for a quickslot, or used.
                    if let Some(skill) = self.skills.skill_at(id) {
                        match button {
                            PointerButton::Main => self.inventory.hold_skill(skill, id, 0),
                            PointerButton::Secondary => self.actions.push(Action::UseSkill(skill)),
                        }
                    }
                }
                UiEvent::SlotPressed {
                    ref id,
                    cell,
                    button,
                } if let Some(emote) = EmoteWindow::at(id, cell) => match button {
                    // Let go there again it is done; dragged off, it is for a
                    // quickslot.
                    PointerButton::Main => self.inventory.hold_emote(emote, id, cell),
                    PointerButton::Secondary => self.actions.push(Action::Emote(emote)),
                },
                UiEvent::SlotReleased { ref id, cell }
                    if let Some(emote) = self.inventory.click_emote(id, cell) =>
                {
                    self.actions.push(Action::Emote(emote));
                }
                UiEvent::SlotPressed {
                    ref id,
                    cell,
                    button,
                } if id == ids::BUILD_GRID => {
                    let command = self.build.pressed(&mut self.ui, cell, button);
                    self.actions.extend(command.map(Action::Command));
                }
                UiEvent::SlotPressed {
                    ref id,
                    cell,
                    button,
                } if id == ids::BUILD_LIST_GRID => {
                    self.build.list_pressed(&mut self.ui, cell, button);
                }
                UiEvent::SlotPressed {
                    ref id,
                    cell,
                    button,
                } if id == ids::TRADING_OURS || id == ids::TRADING_THEIRS => {
                    self.trading_pressed(id == ids::TRADING_OURS, cell, button);
                }
                UiEvent::SlotReleased { ref id, cell }
                    if id == ids::TRADING_OURS || id == ids::TRADING_THEIRS =>
                {
                    // An item dragged from the bag let go over the trade.
                    if self.inventory.holding() {
                        let main = PointerButton::Main;
                        self.trading_pressed(id == ids::TRADING_OURS, cell, main);
                    }
                }
                UiEvent::SlotPressed {
                    ref id,
                    cell,
                    button: PointerButton::Secondary,
                } if id == ids::INVENTORY_BAG
                    && self.trading.is_open()
                    && !self.inventory.holding() =>
                {
                    if let Some(((_, slot), vnum, count)) = self.inventory.stack_at(id, cell) {
                        let command = self.trading.toggle(&mut self.ui, slot, vnum, count);
                        self.actions.extend(command.map(Action::Command));
                    }
                }
                UiEvent::SlotPressed { ref id, cell, .. } if id == ids::STALL_GOODS => {
                    self.stall_pressed(cell);
                }
                UiEvent::SlotReleased { ref id, cell } if id == ids::STALL_GOODS => {
                    // An item dragged from the bag let go over it.
                    if self.inventory.holding() {
                        self.stall_pressed(cell);
                    }
                }
                UiEvent::SlotPressed {
                    ref id,
                    cell,
                    button: PointerButton::Secondary,
                } if id == ids::INVENTORY_BAG
                    && self.stall.is_open()
                    && !self.inventory.holding() =>
                {
                    if let Some(((_, slot), _, count)) = self.inventory.stack_at(id, cell)
                        && !self.stall.take_out_slot(slot)
                    {
                        self.put_ware((slot, count), None);
                    }
                }
                UiEvent::SlotPressed { ref id, cell, .. } if id == ids::SHOP_GOODS => {
                    // What the pointer carries goes onto the shop: sold
                    // after a question. Else a click on a place buys it,
                    // with Shift as often as the player says.
                    if self.inventory.holding() {
                        if let Some((slot, count)) = self.inventory.put_back() {
                            self.shop.ask_sell(&mut self.ui, slot, count);
                        }
                    } else {
                        let times = self
                            .shop
                            .good_at(cell)
                            .filter(|_| self.shift)
                            .map(|(position, good)| {
                                let most = self.shop.most_times(position, good);
                                (Counted::Buy { position, good }, most)
                            })
                            .filter(|(_, most)| *most > 1);
                        match times {
                            Some((what, most)) => self.amount.ask(&mut self.ui, what, most),
                            None => self.shop.ask_buy(&mut self.ui, cell),
                        }
                    }
                }
                UiEvent::SlotReleased { ref id, .. } if id == ids::SHOP_GOODS => {
                    // An item dragged from the bag let go over the shop.
                    if let Some((slot, count)) = self.inventory.put_back() {
                        self.shop.ask_sell(&mut self.ui, slot, count);
                    }
                }
                UiEvent::SlotPressed {
                    ref id,
                    cell,
                    button: PointerButton::Main,
                } if self.shift
                    && self.screen == Screen::Game
                    && !self.inventory.holding()
                    && self.inventory.stack_at(id, cell).is_some() =>
                {
                    // One alone is not split, nor what sockets hold together.
                    if let Some((spot, vnum, count)) = self.inventory.stack_at(id, cell)
                        && count > 1
                    {
                        if !self.inventory.may_split(spot) {
                            self.notice("A stack with something in its sockets cannot be split.");
                            continue;
                        }
                        let what = Counted::Stack { spot, vnum };
                        self.amount.ask(&mut self.ui, what, u32::from(count));
                    }
                }
                UiEvent::SlotPressed { .. } | UiEvent::SlotReleased { .. } => {
                    if self.screen == Screen::Game
                        && let Some(command) = self.inventory.on_event(&event)
                    {
                        self.actions.push(Action::Command(command));
                    }
                    if let Some(line) = self.inventory.take_notice() {
                        self.notice(line);
                    }
                }
                UiEvent::Changed(id) => {
                    if self.screen == Screen::Game {
                        self.actions.extend(self.menu.changed(&mut self.ui, &id));
                    }
                }
                UiEvent::Submitted { id, text } => self.submitted(&id, &text),
                UiEvent::Cancelled(id) => {
                    if id == ids::CHAT_INPUT {
                        self.close_chat();
                    } else if id == ids::AMOUNT_VALUE {
                        self.amount.close(&mut self.ui);
                    } else if id == ids::STALL_NAME_VALUE {
                        self.stall.cancel(&mut self.ui);
                    } else if id == ids::CREATE_NAME {
                        self.cancel_create();
                    } else if id == ids::WHISPER_INPUT {
                        // Escape in the line only gives the keyboard back.
                        self.ui.blur();
                    } else if id == ids::MESSENGER_NAME {
                        self.friends.cancel(&mut self.ui);
                    } else if id == ids::GUILD_WRITE {
                        // Escape in the line only gives the keyboard back.
                        self.ui.blur();
                    } else if id == ids::GUILD_RENAME_NAME || id == ids::GUILD_NAME_VALUE {
                        self.guild.cancelled(&mut self.ui, &id);
                    } else if id.starts_with("build.") {
                        // Escape in Build mode's fields only gives the
                        // keyboard back.
                        self.ui.blur();
                    } else if id == ids::SERVER_EDIT_NAME || id == ids::SERVER_EDIT_ADDRESS {
                        // Escape in the dialog's fields closes it.
                        if let Some(actions) = self.servers.escape(&mut self.ui) {
                            self.server_actions(actions);
                        }
                    }
                }
            }
        }
        // Skills and emotes used from the quickslots, by key or click.
        let skills = self.inventory.take_skills();
        self.actions
            .extend(skills.into_iter().map(Action::UseSkill));
        let emotes = self.inventory.take_emotes();
        self.actions.extend(emotes.into_iter().map(Action::Emote));
    }

    fn clicked(&mut self, id: &str) {
        if self.screen == Screen::Login
            && self.picking
            && let Some(actions) = self.servers.clicked(&mut self.ui, id)
        {
            self.server_actions(actions);
            return;
        }
        match id {
            id if ids::PROVIDER_BUTTONS.contains(&id) => {
                if let Some(at) = ids::PROVIDER_BUTTONS.iter().position(|b| *b == id) {
                    self.sign_in(at);
                }
            }
            ids::LOGIN_QUIT => self.quit_or_cancel(),
            ids::LOGIN_BACK => self.back_to_servers(),
            ids::LOGIN_CLOSE => self.actions.push(Action::Quit),
            ids::SELECT_LEFT => self.turn(-1),
            ids::SELECT_RIGHT => self.turn(1),
            ids::SELECT_PLAY => self.play(),
            ids::SELECT_CREATE if !self.busy && self.characters.len() < 4 => {
                self.go(Screen::Create);
                self.fill_create();
            }
            ids::SELECT_BACK => self.actions.push(Action::Back),
            ids::CREATE_OK => self.create(),
            ids::CREATE_CANCEL | ids::CREATE_CLOSE => self.cancel_create(),
            ids::CLASS_PREV => self.turn_class(-1),
            ids::CLASS_NEXT => self.turn_class(1),
            ids::GENDER_PREV | ids::GENDER_NEXT => self.change(|c| c.female = !c.female),
            ids::EMPIRE_PREV => {
                self.change(|c| c.empire = (c.empire + EMPIRES.len() - 1) % EMPIRES.len());
            }
            ids::EMPIRE_NEXT => self.change(|c| c.empire = (c.empire + 1) % EMPIRES.len()),
            ids::RESTART_HERE | ids::RESTART_TOWN => {
                let town = id == ids::RESTART_TOWN;
                self.actions
                    .push(Action::Command(Command::Restart { town }));
            }
            ids::DROP_YES | ids::DROP_NO => {
                if let Some(command) = self.inventory.answer_drop(id == ids::DROP_YES) {
                    self.actions.push(Action::Command(command));
                }
            }
            ids::FORGET_YES | ids::FORGET_NO => {
                if let Some(command) = self.inventory.answer_forget(id == ids::FORGET_YES) {
                    self.actions.push(Action::Command(command));
                }
            }
            ids::INVENTORY_GOLD_PICK => {
                // What the pointer carries is put back first.
                if self.inventory.holding() {
                    let _ = self.inventory.put_back();
                } else {
                    let gold = self.inventory.gold();
                    self.amount.ask(&mut self.ui, Counted::Gold, gold);
                }
            }
            ids::TRADING_GOLD_PICK => {
                // Gold on the pointer goes in, an item goes back.
                if let Some(carried) = self.inventory.take_carried() {
                    if matches!(carried, Carried::Gold(_)) {
                        let command = self.trading.put(&mut self.ui, carried, None);
                        self.actions.extend(command.map(Action::Command));
                    }
                } else if let Some(given) = self.trading.our_gold() {
                    let gold = self.inventory.gold();
                    self.amount.ask(&mut self.ui, Counted::Offer, gold);
                    if given > 0 {
                        self.ui.set_text(ids::AMOUNT_VALUE, &given.to_string());
                        self.ui.choose_text(ids::AMOUNT_VALUE);
                    }
                }
            }
            ids::AMOUNT_OK => self.answer_amount(),
            ids::AMOUNT_CANCEL | ids::AMOUNT_CLOSE => {
                self.amount.close(&mut self.ui);
            }
            ids::CHOOSE_SKILL_CLOSE => {
                self.actions
                    .push(Action::Command(Command::CloseSkillChoice));
            }
            train if ids::CHOOSE_SKILL_TRAIN.contains(&train) => {
                if let Some(command) = self.skill_choice.train(train) {
                    self.actions.push(Action::Command(command));
                }
            }
            ids::SHOP_CLOSE => self.actions.push(Action::Command(Command::CloseShop)),
            ids::SHOP_END => self.shop.ask_close(),
            ids::STALL_NAME_OK => self.name_stall(),
            ids::STALL_NAME_CANCEL
            | ids::STALL_NAME_CLOSE
            | ids::STALL_CANCEL
            | ids::STALL_CLOSE => {
                self.stall.cancel(&mut self.ui);
            }
            ids::STALL_OK => {
                let command = self.stall.open(&mut self.ui);
                self.actions.extend(command.map(Action::Command));
            }
            ids::STOREROOM_CLOSE | ids::STOREROOM_EXIT => {
                self.actions.push(Action::Command(Command::CloseStoreroom));
            }
            ids::TEACHER_CLOSE => self.actions.push(Action::Command(Command::CloseTeacher)),
            ids::STABLE_CLOSE => self.actions.push(Action::Command(Command::CloseStable)),
            ids::UPGRADE_CLOSE | ids::UPGRADE_CANCEL => {
                self.actions.push(Action::Command(Command::CloseUpgrade));
            }
            ids::UPGRADE_OK => {
                if let Some(command) = self.upgrade.upgrade() {
                    self.actions.push(Action::Command(command));
                }
            }
            ids::SOCKETS_CLOSE | ids::SOCKETS_CANCEL => {
                self.actions.push(Action::Command(Command::CloseSockets));
            }
            ids::SOCKETS_OK => {
                if let Some((command, sound)) = self.sockets.accept() {
                    self.sounds.extend(sound);
                    self.actions.push(Action::Command(command));
                }
            }
            ids::BONUSES_CLOSE | ids::BONUSES_CANCEL => {
                self.actions.push(Action::Command(Command::CloseBonuses));
            }
            ids::BONUSES_OK => {
                let change = self.bonuses.accept();
                self.actions.extend(change.map(Action::Command));
            }
            ids::STABLE_TRAIN => {
                if let Some(command) = self.stable.train() {
                    self.actions.push(Action::Command(command));
                }
            }
            ids::TEACHER_LEARN => {
                if let Some(command) = self.teacher.learn() {
                    self.actions.push(Action::Command(command));
                }
            }
            ids::TRADE_YES | ids::TRADE_NO => {
                let commands = self.shop.answer(&mut self.ui, id == ids::TRADE_YES);
                self.actions
                    .extend(commands.into_iter().map(Action::Command));
            }
            ids::MINIMAP_ZOOM_IN => {
                self.minimap_zoom = (self.minimap_zoom + 1).min(ZOOMS.len() - 1);
            }
            ids::MINIMAP_ZOOM_OUT => self.minimap_zoom = self.minimap_zoom.saturating_sub(1),
            ids::MINIMAP_CLOSE | ids::MINIMAP_OPEN => {
                let open = id == ids::MINIMAP_OPEN;
                self.ui.set_visible(ids::MINIMAP, open);
                self.ui.set_visible(ids::MINIMAP_CLOSED, !open);
            }
            ids::MINIMAP_ATLAS => self.toggle_atlas(),
            ids::ATLAS_CLOSE => {
                self.ui.set_visible(ids::ATLAS, false);
            }
            _ => {}
        }
    }

    /// The name of a shop of our own given: its window, beside the bag.
    fn name_stall(&mut self) {
        if self.stall.named(&mut self.ui) {
            self.open_inventory();
        }
    }

    /// A press on the shop of our own being set up, or a drag let go there:
    /// what the pointer carries goes in for a price, and with nothing on it
    /// the item there comes out.
    fn stall_pressed(&mut self, cell: usize) {
        if !self.inventory.holding() {
            self.stall.take_out(cell);
        } else if let Some(item) = self.inventory.put_back() {
            self.put_ware(item, Some(cell));
        }
    }

    /// Asks what an item of the bag (its slot, and how many of it) is to
    /// cost in the shop of our own being set up, at `cell` of it.
    fn put_ware(&mut self, item: (u16, u8), cell: Option<usize>) {
        if let Some((ware, price)) = self.stall.put(&mut self.ui, item, cell) {
            self.amount
                .ask(&mut self.ui, Counted::Price(ware), MOST_PRICE);
            // Without a price to offer none stands there: Enter sells nothing
            // for 1 gold.
            let offered = (price > 0).then(|| price.to_string());
            let offered = offered.unwrap_or_default();
            self.ui.set_text(ids::AMOUNT_VALUE, &offered);
            self.ui.choose_text(ids::AMOUNT_VALUE);
        }
    }

    /// A press on a side of the trade, or a drag let go there: onto ours what
    /// the pointer carries goes in, and with nothing on it the item there
    /// comes back; anywhere else what it carries goes back to its place.
    fn trading_pressed(&mut self, ours: bool, cell: usize, button: PointerButton) {
        let command = if !self.inventory.holding() {
            ours.then(|| self.trading.take_back(cell)).flatten()
        } else if ours && button == PointerButton::Main {
            self.inventory
                .take_carried()
                .and_then(|what| self.trading.put(&mut self.ui, what, Some(cell)))
        } else {
            let _ = self.inventory.put_back();
            None
        };
        self.actions.extend(command.map(Action::Command));
    }

    fn friend_actions(&mut self, actions: impl IntoIterator<Item = FriendAction>) {
        for action in actions {
            match action {
                FriendAction::Command(command) => self.actions.push(Action::Command(command)),
                FriendAction::Whisper(name) => self.whispers.open(&mut self.ui, &name),
            }
        }
    }

    fn submitted(&mut self, id: &str, text: &str) {
        match id {
            ids::SERVER_EDIT_NAME | ids::SERVER_EDIT_ADDRESS => {
                let actions = self.servers.submitted(&mut self.ui, id);
                self.server_actions(actions);
            }
            ids::CREATE_NAME => self.create(),
            ids::AMOUNT_VALUE => self.answer_amount(),
            ids::STALL_NAME_VALUE => self.name_stall(),
            ids::CHAT_INPUT => {
                self.close_chat();
                self.ui.set_text(ids::CHAT_INPUT, "");
                match parse_whisper(text.trim()) {
                    Some(ChatWhisper::Say { name, text }) => {
                        self.actions
                            .push(Action::Command(Command::Whisper { name, text }));
                    }
                    Some(ChatWhisper::Open(name)) => self.whispers.open(&mut self.ui, &name),
                    Some(ChatWhisper::Bad) => {
                        self.notice("Whisper to whom? /w NAME TEXT");
                    }
                    None if !text.trim().is_empty() => {
                        // To the party after a `#`, to the guild after a `%`,
                        // as the client has it.
                        let line = text.trim();
                        let (kind, text) = if let Some(text) = line.strip_prefix('#') {
                            (ChatKind::Party, text.trim())
                        } else if let Some(text) = line.strip_prefix('%') {
                            (ChatKind::Guild, text.trim())
                        } else {
                            (ChatKind::Talk, text)
                        };
                        if !text.is_empty() {
                            let text = text.to_owned();
                            self.actions
                                .push(Action::Command(Command::Chat { kind, text }));
                        }
                    }
                    None => {}
                }
            }
            ids::WHISPER_INPUT => {
                if let Some(command) = self.whispers.submitted(&mut self.ui, text) {
                    self.actions.push(Action::Command(command));
                }
            }
            _ if let Some(command) = self.guild.submitted(&mut self.ui, id) => {
                self.actions.extend(command.map(Action::Command));
            }
            ids::MESSENGER_NAME => {
                if let Some(command) = self.friends.submitted(&mut self.ui, text) {
                    self.actions.push(Action::Command(command));
                }
            }
            // Enter in a field of Build mode's second window is its Apply.
            _ if id.starts_with(ids::BUILD_LIST) => {
                let commands = self.build.clicked(&mut self.ui, ids::BUILD_LIST_APPLY);
                self.actions
                    .extend(commands.into_iter().flatten().map(Action::Command));
            }
            _ => {}
        }
    }

    fn close_chat(&mut self) {
        self.ui.blur();
        self.ui.set_visible(ids::CHAT_BAR, false);
    }

    /// The providers the server offers: a button each, the first four, the
    /// login board as tall as they need (Quit sits at its bottom). The
    /// status changes only from asking for them: a sign-in under way, or why
    /// one failed, stays.
    pub fn set_providers(&mut self, providers: Vec<SignInProvider>) {
        self.fit_login_board(providers.len().min(ids::PROVIDER_BUTTONS.len()));
        if !self.busy {
            if providers.is_empty() {
                self.ui
                    .set_text(ids::LOGIN_STATUS, "The server offers no way to sign in.");
            } else if self.asking {
                self.ui.set_text(ids::LOGIN_STATUS, "");
            }
        }
        self.asking = false;
        for (at, button) in ids::PROVIDER_BUTTONS.iter().enumerate() {
            let provider = providers.get(at);
            if let Some(provider) = provider {
                self.ui.set_text(button, &printable(&provider.name));
            }
            self.ui.set_visible(button, provider.is_some());
        }
        self.providers = providers;
    }

    /// Makes the login board as tall as `buttons` provider buttons need.
    fn fit_login_board(&mut self, buttons: usize) {
        let height = LOGIN_BOARD_EMPTY + LOGIN_BUTTON_STEP * buttons as f32;
        self.ui
            .set_size(ids::LOGIN, (Length::Px(300.0), Length::Px(height)));
    }

    /// A provider's button (Enter for the first): a sign-in in the browser.
    /// While one is under way (its browser closed, perhaps), it starts over.
    fn sign_in(&mut self, at: usize) {
        if self.screen != Screen::Login {
            return;
        }
        let Some(provider) = self.providers.get(at) else {
            return;
        };
        match SessionConfig::provider(&provider.id) {
            Ok(config) => {
                if self.busy {
                    self.actions.push(Action::Back);
                }
                self.busy = true;
                let status = if config.signs_with_key() {
                    "Signing in..."
                } else {
                    "Opening your browser..."
                };
                self.ui.set_text(ids::LOGIN_STATUS, status);
                self.ui.set_text(ids::LOGIN_QUIT, "Cancel");
                self.actions.push(Action::LogIn(config));
            }
            Err(error) => {
                self.ui
                    .set_text(ids::LOGIN_STATUS, &sentence(&error.to_string()));
            }
        }
    }

    /// Quit, or Escape, on the login screen: cancels a sign-in under way,
    /// else closes the window.
    fn quit_or_cancel(&mut self) {
        if self.busy {
            self.busy = false;
            self.ui.set_text(ids::LOGIN_STATUS, "");
            self.ui.set_text(ids::LOGIN_QUIT, "Quit");
            self.actions.push(Action::Back);
        } else {
            self.actions.push(Action::Quit);
        }
    }

    /// The Servers board's answers as the window's actions.
    fn server_actions(&mut self, actions: Vec<ServerAction>) {
        for action in actions {
            self.actions.push(match action {
                ServerAction::Quit => Action::Quit,
                action => Action::Servers(action),
            });
        }
    }

    /// Back from the Sign in board (its Back, or Escape): a sign-in under
    /// way ends, and the Servers board comes back.
    fn back_to_servers(&mut self) {
        if self.busy {
            self.quit_or_cancel();
        }
        self.picking = true;
        self.show_login_board();
        self.actions.push(Action::ToServers);
    }

    /// The login screen's board: the Servers board (with its dialog or
    /// question as they were) or the Sign in board of the server joined.
    fn show_login_board(&mut self) {
        self.ui.set_visible(ids::SERVERS, self.picking);
        self.ui.set_visible(ids::LOGIN, !self.picking);
        self.servers.show(&mut self.ui, self.picking);
        if self.picking {
            self.ui.set_text(ids::SERVER, "");
        }
    }

    /// True while the login screen shows the Servers board.
    #[cfg(test)]
    pub fn picking_server(&self) -> bool {
        self.picking
    }

    /// The servers for the Servers board, with the one to pick.
    pub fn set_server_rows(&mut self, rows: Vec<ServerRow>, picked: Option<usize>) {
        self.servers.set_rows(&mut self.ui, rows, picked);
    }

    /// The server of the Servers board's row `at`.
    pub fn server_row(&self, at: usize) -> Option<&ServerRow> {
        self.servers.row(at)
    }

    /// Every row of the Servers board asked again.
    pub fn servers_asking(&mut self) {
        self.servers.asking(&mut self.ui);
    }

    /// How row `at`'s server answered.
    pub fn set_server_state(&mut self, at: usize, text: &str) {
        self.servers.set_state(&mut self.ui, at, text);
    }

    /// The Servers board's status line.
    pub fn server_status(&mut self, text: &str) {
        self.servers.status(&mut self.ui, text);
    }

    /// A join is being checked, or not any more.
    pub fn set_checking(&mut self, checking: bool) {
        self.servers.set_checking(&mut self.ui, checking);
    }

    /// Asks whether to trust the key row `at`'s server showed.
    pub fn ask_trust(&mut self, at: usize, key: m2_protocol::tls::KeyPin) {
        self.servers.ask_trust(&mut self.ui, at, key);
    }

    /// The server `name` at `place` was joined: its Sign in board, with its
    /// buttons once it says which providers it has (`set_providers`).
    pub fn join_server(&mut self, name: &str, place: &str) {
        self.picking = false;
        self.providers.clear();
        for button in ids::PROVIDER_BUTTONS {
            self.ui.set_visible(button, false);
        }
        self.fit_login_board(0);
        self.ui.set_text(ids::LOGIN_STATUS, "");
        self.servers.status(&mut self.ui, "");
        if self.screen == Screen::Login {
            self.show_login_board();
        }
        self.ui.set_text(
            ids::SERVER,
            &format!("Server {} · {place}", printable(name)),
        );
    }

    /// Shows the next (`1`) or previous (`-1`) character.
    fn turn(&mut self, by: isize) {
        let count = self.characters.len();
        if self.screen != Screen::Select || count < 2 || self.flourish.is_some() {
            return;
        }
        self.shown = self.shown.saturating_add_signed(by + count as isize) % count;
        self.ui.set_text(ids::SELECT_STATUS, "");
        self.fill_select();
    }

    fn play(&mut self) {
        if self.busy || self.screen != Screen::Select {
            return;
        }
        if let Some(c) = self.characters.get(self.shown) {
            self.busy = true;
            self.flourish = Some(Flourish::default());
            self.ui.set_text(ids::SELECT_STATUS, "");
            let slot = c.slot;
            self.actions.push(Action::Command(Command::Select { slot }));
        }
    }

    /// Turns the ring to the next (`1`) or previous (`-1`) class.
    fn turn_class(&mut self, by: isize) {
        self.change(|c| {
            c.class = c.class.saturating_add_signed(by + CLASSES.len() as isize) % CLASSES.len();
        });
    }

    fn change(&mut self, change: impl FnOnce(&mut Choice)) {
        if self.screen == Screen::Create && !self.busy {
            change(&mut self.choice);
            self.fill_create();
            // The click took the keyboard from the name: the player goes on
            // typing it.
            self.ui.focus(ids::CREATE_NAME);
        }
    }

    /// The name and choices typed: a new character, or why not.
    fn create(&mut self) {
        if self.busy || self.screen != Screen::Create {
            return;
        }
        let name = self
            .ui
            .text(ids::CREATE_NAME)
            .unwrap_or_default()
            .trim()
            .to_owned();
        match NewCharacter::new(&name, self.choice.class(), self.choice.empire()) {
            Ok(new) => {
                self.busy = true;
                self.flourish = Some(Flourish::default());
                self.ui.blur();
                self.ui.set_text(ids::CREATE_STATUS, "Creating...");
                self.actions.push(Action::Command(Command::Create(new)));
            }
            Err(error) => {
                self.ui
                    .set_text(ids::CREATE_STATUS, &sentence(&error.to_string()));
                self.ui.focus(ids::CREATE_NAME);
            }
        }
    }

    fn cancel_create(&mut self) {
        if self.screen == Screen::Create && !self.busy {
            self.go(Screen::Select);
            self.fill_select();
        }
    }
}

/// The computer's Unix time, in seconds; 0 if its clock is before 1970.
fn unix_now() -> u64 {
    web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;
    use m2_core::Refusals;
    use m2_ui::{Fonts, Layout, Skins};
    use winit::keyboard::{Key, NamedKey};

    fn interface() -> PlayInterface {
        let mut ui = Ui::new(
            Skins::parse(crate::interface::SKIN).unwrap(),
            Fonts::empty(),
        );
        for layout in [
            INTRO,
            LOGIN,
            SERVERS,
            SELECT,
            GAME,
            INVENTORY,
            AMOUNT,
            SHOP,
            STALL,
            STOREROOM,
            TEACHER,
            CHOOSE_SKILL,
            STABLE,
            UPGRADE,
            SOCKETS,
            BONUSES,
            CHARACTER_WINDOW,
            MENU,
            WHISPER,
            MESSENGER,
            GUILD_WINDOW,
            PARTY_WINDOW,
            TRADING,
            EMOTES,
            BUILD,
            AGENT,
        ] {
            ui.add(&Layout::parse(layout).unwrap()).unwrap();
        }
        PlayInterface::with_ui(ui, true)
    }

    fn character(slot: u8, name: &str, class: u8) -> CharacterSummary {
        CharacterSummary {
            slot,
            id: u32::from(slot) + 1,
            name: name.to_owned(),
            class,
            level: 10 + slot,
            playtime: 0,
            st: 6,
            ht: 3,
            dx: 3,
            iq: 4,
            body_part: 0,
            hair_part: 2,
            guild: String::new(),
        }
    }

    fn type_text(interface: &mut PlayInterface, text: &str) {
        for c in text.chars() {
            let s = c.to_string();
            interface.key(&Key::Character(s.as_str().into()), Some(&s));
        }
    }

    fn press(interface: &mut PlayInterface, key: NamedKey) -> bool {
        interface.key(&Key::Named(key), None)
    }

    fn visible_screens(interface: &PlayInterface) -> Vec<&'static str> {
        let all = [
            ids::INTRO,
            ids::LOGO,
            ids::SERVERS,
            ids::LOGIN,
            ids::SERVER,
            ids::PLACE,
            ids::MODEL,
            ids::SELECT,
            ids::INFO,
            ids::CREATE,
            ids::LOADING,
            ids::CHAT,
            ids::TASKBAR,
            ids::INVENTORY,
        ];
        all.into_iter()
            .filter(|id| interface.ui.is_visible(id))
            .collect()
    }

    #[test]
    fn the_games_own_logo_takes_the_clients_place() {
        let mut interface = interface();
        let shown = |interface: &PlayInterface| {
            (
                interface.ui.is_visible(ids::LOGO_CLIENT),
                interface.ui.is_visible(ids::LOGO_OWN),
            )
        };
        assert_eq!(shown(&interface), (true, false));
        // Twice as wide as high: as high as the room, centred across it.
        let logo = RgbaImage::from_pixels(400, 200, vec![255; 400 * 200 * 4]).unwrap();
        interface.set_logo(logo);
        assert_eq!(shown(&interface), (false, true));
        interface.ui.layout(1280.0, 800.0);
        let room = interface.ui.rect(ids::LOGO).unwrap();
        let logo = interface.ui.rect(ids::LOGO_OWN).unwrap();
        assert_eq!((logo.w, logo.h), (340.0, 170.0));
        assert_eq!((logo.x - room.x, logo.y - room.y), (110.0, 0.0));
        // Very wide: as wide as the room.
        let wide = RgbaImage::from_pixels(1120, 70, vec![255; 1120 * 70 * 4]).unwrap();
        interface.set_logo(wide);
        interface.ui.layout(1280.0, 800.0);
        let logo = interface.ui.rect(ids::LOGO_OWN).unwrap();
        assert_eq!((logo.w, logo.h), (560.0, 35.0));
    }

    #[test]
    fn the_layouts_have_every_id_the_screens_use() {
        let mut interface = interface();
        let guild = ids::GUILD_ARRAYS.into_iter().flatten().copied();
        for id in ids::ALL.into_iter().chain(guild) {
            assert!(interface.ui.has(id), "{id}");
        }
        // The client's interface art, its characters' faces, a game master's mark from its locale,
        // and from its locale's windows the skill points' label and what is
        // behind the ring of characters.
        for path in interface.ui.image_paths() {
            assert!(
                path.starts_with("d:/ymir work/ui/")
                    || path.starts_with("icon/face/")
                    || path == "locale/en/effect/ymirred.tga"
                    || path == "locale/en/ui/windows/label_uppt.sub"
                    || path == "locale/en/ui/select.sub",
                "{path}"
            );
        }
        assert_eq!(interface.screen(), Screen::Login);
        // The Servers board first; a server joined, its Sign in board.
        assert_eq!(
            visible_screens(&interface),
            [ids::INTRO, ids::LOGO, ids::SERVERS, ids::SERVER]
        );
        assert!(interface.picking_server());
        interface.join_server("Example", "play.example.net");
        assert_eq!(
            visible_screens(&interface),
            [ids::INTRO, ids::LOGO, ids::LOGIN, ids::SERVER]
        );
        assert_eq!(
            interface.ui.text(ids::SERVER),
            Some("Server Example · play.example.net")
        );
        // No provider buttons until the server says it has providers.
        assert!(!interface.ui.is_visible(ids::PROVIDER_BUTTONS[0]));
    }

    #[test]
    fn a_providers_button_signs_in_with_it() {
        let mut interface = interface();
        interface.join_server("Example", "play.example.net");
        let provider = |id: &str, name: &str| SignInProvider {
            id: id.to_owned(),
            name: name.to_owned(),
            authorize: "https://id.example/authorize".to_owned(),
            client_id: "openm2".to_owned(),
        };
        interface.ask_providers();
        assert_eq!(
            interface.ui.text(ids::LOGIN_STATUS),
            Some("Asking the server how to sign in...")
        );
        interface.set_providers(vec![
            provider("example", "Example ID"),
            provider("other", "Other\nID"),
        ]);
        assert_eq!(interface.ui.text(ids::LOGIN_STATUS), Some(""));
        // The board is as tall as two buttons need, Quit 12 px under them.
        interface.ui.layout(1280.0, 800.0);
        let board = interface.ui.rect(ids::LOGIN).unwrap();
        assert_eq!(board.h, LOGIN_BOARD_EMPTY + 2.0 * LOGIN_BUTTON_STEP);
        let button = interface.ui.rect(ids::PROVIDER_BUTTONS[1]).unwrap();
        let quit = interface.ui.rect(ids::LOGIN_QUIT).unwrap();
        assert_eq!(quit.y - (button.y + button.h), 12.0);
        assert_eq!(
            interface.ui.text(ids::PROVIDER_BUTTONS[0]),
            Some("Example ID")
        );
        assert_eq!(
            interface.ui.text(ids::PROVIDER_BUTTONS[1]),
            Some("Other?ID")
        );
        assert!(interface.ui.is_visible(ids::PROVIDER_BUTTONS[1]));
        assert!(!interface.ui.is_visible(ids::PROVIDER_BUTTONS[2]));

        interface.clicked(ids::PROVIDER_BUTTONS[1]);
        let actions = interface.take_actions();
        let [Action::LogIn(config)] = actions.as_slice() else {
            panic!("{actions:?}");
        };
        assert_eq!(config.provider_id(), Some("other"));
        assert_eq!(
            interface.ui.text(ids::LOGIN_STATUS),
            Some("Opening your browser...")
        );
        interface.follow(Progress::SigningIn, &World::default());
        assert_eq!(
            interface.ui.text(ids::LOGIN_STATUS),
            Some("Continue in your browser...")
        );
        assert_eq!(interface.ui.text(ids::LOGIN_QUIT), Some("Cancel"));
        // The browser closed: a button starts over, the old sign-in ended.
        interface.clicked(ids::PROVIDER_BUTTONS[0]);
        let actions = interface.take_actions();
        let [Action::Back, Action::LogIn(config)] = actions.as_slice() else {
            panic!("{actions:?}");
        };
        assert_eq!(config.provider_id(), Some("example"));
        // Cancel (or Escape) ends it, and the window stays.
        interface.follow(Progress::SigningIn, &World::default());
        interface.clicked(ids::LOGIN_QUIT);
        assert!(matches!(
            interface.take_actions().as_slice(),
            [Action::Back]
        ));
        assert_eq!(interface.ui.text(ids::LOGIN_STATUS), Some(""));
        interface.follow(Progress::Offline, &World::default());
        assert_eq!(interface.ui.text(ids::LOGIN_QUIT), Some("Quit"));
        interface.follow(Progress::SigningIn, &World::default());
        press(&mut interface, NamedKey::Escape);
        assert!(matches!(
            interface.take_actions().as_slice(),
            [Action::Back]
        ));
        interface.follow(Progress::Offline, &World::default());
        // A device's key opens no browser.
        interface.set_providers(vec![provider("key", "This device")]);
        interface.clicked(ids::PROVIDER_BUTTONS[0]);
        let actions = interface.take_actions();
        let [Action::LogIn(config)] = actions.as_slice() else {
            panic!("{actions:?}");
        };
        assert!(config.signs_with_key());
        assert_eq!(interface.ui.text(ids::LOGIN_STATUS), Some("Signing in..."));
        interface.clicked(ids::LOGIN_QUIT);
        interface.take_actions();
        interface.follow(Progress::Offline, &World::default());
        interface.set_providers(vec![provider("example", "Example ID")]);
        // A failure brings the screen back with the reason.
        let refused = SessionError::LoginRejected {
            server: m2_core::ServerKind::Auth,
            reason: LoginRefusal::ProviderRefused,
        };
        interface.fail(&failure_text(&refused));
        interface.follow(Progress::Offline, &World::default());
        assert_eq!(
            interface.ui.text(ids::LOGIN_STATUS),
            Some("The provider did not sign you in.")
        );
        // Enter signs in with the first; Escape goes back to the servers,
        // and there it quits.
        press(&mut interface, NamedKey::Enter);
        let actions = interface.take_actions();
        let [Action::LogIn(config)] = actions.as_slice() else {
            panic!("{actions:?}");
        };
        assert_eq!(config.provider_id(), Some("example"));
        interface.fail("");
        press(&mut interface, NamedKey::Escape);
        assert!(matches!(
            interface.take_actions().as_slice(),
            [Action::ToServers]
        ));
        assert!(interface.picking_server());
        assert!(interface.ui.is_visible(ids::SERVERS) && !interface.ui.is_visible(ids::LOGIN));
        press(&mut interface, NamedKey::Escape);
        assert!(matches!(
            interface.take_actions().as_slice(),
            [Action::Quit]
        ));
    }

    #[test]
    fn a_sign_in_clicked_before_a_frame_is_under_way_after_it() {
        let mut interface = interface();
        interface.join_server("Example", "play.example.net");
        interface.set_providers(vec![SignInProvider {
            id: "example".to_owned(),
            name: "Example ID".to_owned(),
            authorize: "https://id.example/authorize".to_owned(),
            client_id: "openm2".to_owned(),
        }]);
        interface.follow(Progress::Offline, &World::default());
        interface.ui.layout(1280.0, 800.0);
        let rect = interface.ui.rect(ids::PROVIDER_BUTTONS[0]).unwrap();
        interface
            .ui
            .pointer_moved(rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);
        interface.ui.press();
        interface.ui.release();
        interface.follow(Progress::Offline, &World::default());
        assert!(matches!(
            interface.take_actions().as_slice(),
            [Action::LogIn(_)]
        ));
        assert_eq!(interface.ui.text(ids::LOGIN_QUIT), Some("Cancel"));
        // Escape cancels it: it doesn't quit.
        press(&mut interface, NamedKey::Escape);
        assert!(matches!(
            interface.take_actions().as_slice(),
            [Action::Back]
        ));
    }

    #[test]
    fn providers_that_come_during_a_sign_in_at_once_keep_its_status_and_can_sign_in_again() {
        let provider = SignInProvider {
            id: "example".to_owned(),
            name: "Example ID".to_owned(),
            authorize: "https://id.example/authorize".to_owned(),
            client_id: "openm2".to_owned(),
        };
        // `--provider` (or the settings file's) signs in at once, and the
        // server's providers come while it runs (`play` joined the game's
        // own server first).
        let mut interface = interface();
        interface.join_server("Example", "play.example.net");
        interface.follow(Progress::SigningIn, &World::default());
        interface.set_providers(vec![provider.clone()]);
        assert_eq!(
            interface.ui.text(ids::LOGIN_STATUS),
            Some("Continue in your browser...")
        );
        assert!(interface.ui.is_visible(ids::PROVIDER_BUTTONS[0]));
        // Cancelled (its browser closed): the button signs in again.
        interface.clicked(ids::LOGIN_QUIT);
        assert!(matches!(
            interface.take_actions().as_slice(),
            [Action::Back]
        ));
        interface.follow(Progress::Offline, &World::default());
        assert!(interface.ui.is_visible(ids::PROVIDER_BUTTONS[0]));
        interface.clicked(ids::PROVIDER_BUTTONS[0]);
        let actions = interface.take_actions();
        let [Action::LogIn(config)] = actions.as_slice() else {
            panic!("{actions:?}");
        };
        assert_eq!(config.provider_id(), Some("example"));

        // A sign-in that failed before they came keeps its reason.
        let mut failed = self::interface();
        failed.join_server("Example", "play.example.net");
        failed.fail("The provider did not sign you in.");
        failed.set_providers(vec![provider]);
        assert_eq!(
            failed.ui.text(ids::LOGIN_STATUS),
            Some("The provider did not sign you in.")
        );
        assert!(failed.ui.is_visible(ids::PROVIDER_BUTTONS[0]));
    }

    #[test]
    fn a_server_without_providers_says_so() {
        let mut interface = interface();
        interface.ask_providers();
        interface.set_providers(Vec::new());
        assert_eq!(
            interface.ui.text(ids::LOGIN_STATUS),
            Some("The server offers no way to sign in.")
        );
        press(&mut interface, NamedKey::Enter);
        assert!(interface.take_actions().is_empty());
        let old = SessionError::LoginRejected {
            server: m2_core::ServerKind::Auth,
            reason: LoginRefusal::Other(1),
        };
        assert_eq!(
            failure_text(&old),
            "The server refused the login (reason 1)."
        );
    }

    #[test]
    fn the_select_screen_goes_through_the_characters_and_picks_one() {
        let mut interface = interface();
        let world = World {
            characters: vec![
                character(0, "Alice", 3),
                // Wearing an armour.
                CharacterSummary {
                    body_part: 11299,
                    ..character(2, "Bob", 0)
                },
                character(3, "Carol", 5),
            ],
            empire: Some(Empire::Chunjo),
            ..World::default()
        };
        interface.set_flourish(Some(2.5));
        interface.follow(Progress::Connecting, &World::default());
        interface.follow(Progress::Choosing, &world);
        assert_eq!(interface.screen(), Screen::Select);
        assert_eq!(
            visible_screens(&interface),
            [ids::INTRO, ids::PLACE, ids::MODEL, ids::SELECT, ids::INFO]
        );
        assert_eq!(interface.ui.text(ids::SELECT_NAME), Some("Alice"));
        assert_eq!(
            interface.ui.text(ids::SELECT_CLASS),
            Some("Shaman (female)")
        );
        assert_eq!(interface.ui.text(ids::SELECT_EMPIRE), Some("Chunjo"));
        assert_eq!(
            interface.ui.text(ids::SELECT_TITLE),
            Some("Character 1 of 3")
        );
        // Each stands at its slot's place; the second is empty.
        let stander = |race, body| {
            Some(Stander {
                race,
                hair: 2,
                body,
            })
        };
        let ring = Ring {
            screen: Screen::Select,
            places: [stander(3, 0), None, stander(0, 11299), stander(5, 0)],
            front: 0,
            chosen: None,
        };
        assert_eq!(interface.ring(), Some(ring));
        press(&mut interface, NamedKey::ArrowLeft);
        assert_eq!(interface.ui.text(ids::SELECT_NAME), Some("Carol"), "round");
        interface.clicked(ids::SELECT_RIGHT);
        interface.clicked(ids::SELECT_RIGHT);
        assert_eq!(interface.ui.text(ids::SELECT_NAME), Some("Bob"));
        assert_eq!(interface.ring(), Some(Ring { front: 2, ..ring }));
        press(&mut interface, NamedKey::Enter);
        let actions = interface.take_actions();
        assert!(
            matches!(
                actions.as_slice(),
                [Action::Command(Command::Select { slot: 2 })]
            ),
            "{actions:?}"
        );
        // Picked: its flourish first, whatever the player asks for now, while
        // the server lets it in; then loading, then the game.
        let chosen = Ring {
            front: 2,
            chosen: Some(0.0),
            ..ring
        };
        assert_eq!(interface.ring(), Some(chosen));
        interface.advance(2.4);
        interface.follow(Progress::Loading(0.5), &world);
        interface.clicked(ids::SELECT_LEFT);
        interface.clicked(ids::SELECT_PLAY);
        interface.clicked(ids::SELECT_CREATE);
        assert!(interface.take_actions().is_empty());
        let chosen = Ring {
            chosen: Some(2.4),
            ..chosen
        };
        assert_eq!(interface.ring(), Some(chosen));
        interface.advance(0.2);
        interface.follow(Progress::Loading(0.5), &world);
        assert_eq!(interface.screen(), Screen::Loading);
        assert_eq!(interface.ring(), None);
        interface.follow(Progress::Playing, &world);
        assert_eq!(visible_screens(&interface), [ids::CHAT, ids::TASKBAR]);
        // Logged out: the login screen again, without the old status.
        interface.follow(Progress::Offline, &World::default());
        assert_eq!(interface.screen(), Screen::Login);
        assert_eq!(interface.ui.text(ids::LOGIN_STATUS), Some(""));
        assert_eq!(interface.ui.focused(), None);
    }

    #[test]
    fn a_press_cuts_the_flourish_short() {
        let mut interface = interface();
        let world = World {
            characters: vec![character(0, "Alice", 3)],
            empire: Some(Empire::Chunjo),
            ..World::default()
        };
        interface.set_flourish(Some(2.5));
        interface.follow(Progress::Choosing, &world);
        // Nothing chosen: nothing to cut short.
        interface.hurry();
        interface.clicked(ids::SELECT_PLAY);
        // The second press of a double click is not one.
        interface.advance(0.1);
        interface.hurry();
        interface.follow(Progress::Loading(0.5), &world);
        assert_eq!(interface.screen(), Screen::Select);
        interface.advance(0.3);
        interface.hurry();
        interface.follow(Progress::Loading(0.5), &world);
        assert_eq!(interface.screen(), Screen::Loading);
        // Back at the select screen, nobody is chosen any more; and a
        // session that ends during the flourish shows why at once.
        interface.follow(Progress::Offline, &World::default());
        interface.follow(Progress::Choosing, &world);
        assert_eq!(interface.ring().unwrap().chosen, None);
        interface.clicked(ids::SELECT_PLAY);
        interface.follow(Progress::Offline, &World::default());
        assert_eq!(interface.screen(), Screen::Login);
        // One without a flourish (its asset folder has none) waits for
        // nothing.
        interface.set_flourish(Some(0.0));
        interface.follow(Progress::Choosing, &world);
        interface.clicked(ids::SELECT_PLAY);
        interface.follow(Progress::Loading(0.5), &world);
        assert_eq!(interface.screen(), Screen::Loading);
    }

    #[test]
    fn a_flourish_begins_once_its_character_is_read() {
        let mut interface = interface();
        let world = World {
            characters: vec![character(0, "Alice", 3)],
            empire: Some(Empire::Chunjo),
            ..World::default()
        };
        // Its files come late, as a page's do.
        interface.set_flourish(None);
        interface.follow(Progress::Choosing, &world);
        interface.clicked(ids::SELECT_PLAY);
        interface.advance(5.0);
        interface.follow(Progress::Loading(0.5), &world);
        assert_eq!(interface.screen(), Screen::Select, "it waits");
        assert_eq!(interface.ring().unwrap().chosen, None);
        // Read: the whole of it, from its beginning.
        interface.set_flourish(Some(2.5));
        assert_eq!(interface.ring().unwrap().chosen, Some(0.0));
        interface.advance(2.4);
        interface.follow(Progress::Loading(0.5), &world);
        assert_eq!(interface.screen(), Screen::Select);
        interface.advance(0.2);
        interface.follow(Progress::Loading(0.5), &world);
        assert_eq!(interface.screen(), Screen::Loading);
        // A press doesn't wait for the files either.
        interface.follow(Progress::Offline, &World::default());
        interface.set_flourish(None);
        interface.follow(Progress::Choosing, &world);
        interface.clicked(ids::SELECT_PLAY);
        interface.advance(0.5);
        interface.hurry();
        interface.follow(Progress::Loading(0.5), &world);
        assert_eq!(interface.screen(), Screen::Loading);
    }

    #[test]
    fn the_arrows_turn_the_classes_until_a_name_is_typed() {
        let mut interface = interface();
        interface.follow(Progress::Choosing, &World::default());
        assert_eq!(interface.screen(), Screen::Create);
        // The four classes, all in the gender chosen.
        let races = |interface: &PlayInterface| {
            let ring = interface.ring().unwrap();
            (
                ring.places.map(|place| place.unwrap().race),
                ring.front,
                interface.ui.text(ids::CREATE_CLASS).unwrap().to_owned(),
            )
        };
        assert_eq!(races(&interface), ([0, 5, 2, 7], 0, "Warrior".to_owned()));
        press(&mut interface, NamedKey::ArrowLeft);
        assert_eq!(races(&interface), ([0, 5, 2, 7], 3, "Shaman".to_owned()));
        press(&mut interface, NamedKey::ArrowRight);
        press(&mut interface, NamedKey::ArrowRight);
        interface.clicked(ids::GENDER_NEXT);
        assert_eq!(races(&interface), ([4, 1, 6, 3], 1, "Ninja".to_owned()));
        // Typed, the arrows are the name's caret's; the swords still turn.
        type_text(&mut interface, "Hro");
        press(&mut interface, NamedKey::ArrowLeft);
        press(&mut interface, NamedKey::ArrowLeft);
        type_text(&mut interface, "e");
        assert_eq!(interface.ui.text(ids::CREATE_NAME), Some("Hero"));
        assert_eq!(races(&interface).1, 1);
        // Nor do they turn it when a click elsewhere left the field.
        interface.ui.blur();
        press(&mut interface, NamedKey::ArrowLeft);
        assert_eq!(races(&interface).1, 1);
        // Clicked, the name keeps the keyboard, to go on at its end.
        interface.ui.layout(1280.0, 800.0);
        click(&mut interface, ids::CLASS_NEXT);
        assert_eq!(races(&interface).1, 2);
        type_text(&mut interface, "s");
        assert_eq!(interface.ui.text(ids::CREATE_NAME), Some("Heros"));
    }

    #[test]
    fn a_game_masters_account_picks_the_empire_of_every_character() {
        // The server says no empire to a game master's account, whatever
        // its characters.
        let mut interface = interface();
        let world = World {
            characters: vec![character(0, "Hero", 1)],
            empire: None,
            ..World::default()
        };
        interface.follow(Progress::Choosing, &world);
        assert_eq!(interface.screen(), Screen::Select);
        interface.clicked(ids::SELECT_CREATE);
        assert!(interface.ui.is_visible(ids::CREATE_EMPIRE));
        type_text(&mut interface, "Other");
        interface.clicked(ids::EMPIRE_NEXT);
        press(&mut interface, NamedKey::Enter);
        let actions = interface.take_actions();
        let [Action::Command(Command::Create(new))] = actions.as_slice() else {
            panic!("{actions:?}");
        };
        assert_eq!(new.empire, Empire::Chunjo);
    }

    #[test]
    fn a_new_account_makes_a_character_first_and_picks_its_empire() {
        let mut interface = interface();
        interface.set_flourish(Some(2.5));
        let mut world = World::default();
        interface.follow(Progress::Choosing, &world);
        assert_eq!(interface.screen(), Screen::Create);
        assert!(interface.ui.is_visible(ids::CREATE_EMPIRE));
        assert_eq!(interface.ui.focused(), Some(ids::CREATE_NAME));
        type_text(&mut interface, "Hero!");
        interface.clicked(ids::CLASS_NEXT);
        interface.clicked(ids::GENDER_NEXT);
        interface.clicked(ids::EMPIRE_PREV);
        assert_eq!(interface.ui.text(ids::CREATE_CLASS), Some("Ninja"));
        assert_eq!(interface.ui.text(ids::CREATE_EMPIRE_NAME), Some("Jinno"));
        assert!(interface.ui.is_visible(ids::FLAG_JINNO));
        assert!(!interface.ui.is_visible(ids::FLAG_SHINSOO));
        press(&mut interface, NamedKey::Enter);
        assert!(interface.take_actions().is_empty());
        assert_eq!(
            interface.ui.text(ids::CREATE_STATUS),
            Some("The character name must be ASCII letters and digits only.")
        );
        press(&mut interface, NamedKey::Backspace);
        press(&mut interface, NamedKey::Enter);
        let actions = interface.take_actions();
        let [Action::Command(Command::Create(new))] = actions.as_slice() else {
            panic!("{actions:?}");
        };
        assert_eq!(new.name().as_bytes(), b"Hero");
        assert_eq!(new.class, CharacterClass::NinjaFemale);
        assert_eq!(new.empire, Empire::Jinno);
        let chosen = |interface: &PlayInterface| interface.ring().unwrap().chosen.is_some();
        assert!(chosen(&interface));
        // The name is taken: say so and stay, the name there to change.
        interface.follow(Progress::Creating, &world);
        interface.on_event(&Event::CreateRefused { error: 0 });
        interface.follow(Progress::Choosing, &world);
        assert_eq!(interface.screen(), Screen::Create);
        assert!(!chosen(&interface));
        assert_eq!(interface.ui.focused(), Some(ids::CREATE_NAME));
        assert_eq!(interface.ui.text(ids::CREATE_NAME), Some("Hero"));
        assert_eq!(
            interface.ui.text(ids::CREATE_STATUS),
            Some("That name is taken.")
        );
        // Made: listed and shown once its flourish is over; the account's
        // empire is the first character's.
        press(&mut interface, NamedKey::Enter);
        assert_eq!(interface.take_actions().len(), 1);
        interface.follow(Progress::Creating, &world);
        let hero = character(0, "Hero", 1);
        world.characters = vec![hero.clone()];
        world.empire = Some(Empire::Jinno);
        interface.on_event(&Event::Created(hero));
        interface.advance(2.4);
        interface.follow(Progress::Choosing, &world);
        assert_eq!(interface.screen(), Screen::Create);
        assert!(chosen(&interface));
        assert!(interface.ui.is_visible(ids::CREATE_EMPIRE), "nothing jumps");
        press(&mut interface, NamedKey::Enter);
        assert!(interface.take_actions().is_empty(), "made once");
        interface.advance(0.2);
        interface.follow(Progress::Choosing, &world);
        assert_eq!(interface.screen(), Screen::Select);
        assert_eq!(interface.ui.text(ids::SELECT_NAME), Some("Hero"));
        assert_eq!(
            interface.ui.text(ids::SELECT_STATUS),
            Some("Hero was created.")
        );
        // An account with characters keeps its empire.
        interface.clicked(ids::SELECT_CREATE);
        assert!(!interface.ui.is_visible(ids::CREATE_EMPIRE));
        press(&mut interface, NamedKey::Escape);
        assert!(interface.take_actions().is_empty());
        assert_eq!(
            interface.screen(),
            Screen::Select,
            "Escape leaves the field and the screen"
        );
        // Played, the news of it goes.
        press(&mut interface, NamedKey::Enter);
        assert_eq!(interface.take_actions().len(), 1);
        assert_eq!(interface.ui.text(ids::SELECT_STATUS), Some(""));
        press(&mut interface, NamedKey::Escape);
        assert!(matches!(
            interface.take_actions().as_slice(),
            [Action::Back]
        ));
    }

    #[test]
    fn the_game_screen_keeps_the_chat_line() {
        let mut interface = interface();
        interface.follow(Progress::Playing, &World::default());
        let enter = NamedKey::Enter;
        assert!(press(&mut interface, enter));
        assert!(interface.ui.is_visible(ids::CHAT_BAR));
        type_text(&mut interface, "hi");
        press(&mut interface, enter);
        let actions = interface.take_actions();
        assert!(
            matches!(actions.as_slice(), [Action::Command(Command::Chat { .. })]),
            "{actions:?}"
        );
        // Escape with nothing else to close opens the menu, and closes it.
        assert!(press(&mut interface, NamedKey::Escape), "the menu");
        assert!(interface.ui.is_visible(ids::MENU));
        assert!(press(&mut interface, NamedKey::Escape));
        assert!(!interface.ui.is_visible(ids::MENU));
        // I opens the inventory; Escape closes it before it opens the menu.
        type_text(&mut interface, "i");
        assert_eq!(
            visible_screens(&interface),
            [ids::CHAT, ids::TASKBAR, ids::INVENTORY]
        );
        assert!(press(&mut interface, NamedKey::Escape));
        assert!(!interface.ui.is_visible(ids::INVENTORY));
        // Leaving the game closes it.
        type_text(&mut interface, "I");
        interface.follow(Progress::Offline, &World::default());
        interface.follow(Progress::Playing, &World::default());
        assert!(!interface.ui.is_visible(ids::INVENTORY));
        let mut hidden = self::interface();
        hidden.game_windows = false;
        hidden.follow(Progress::Playing, &World::default());
        assert!(visible_screens(&hidden).is_empty());
        assert!(!press(&mut hidden, NamedKey::Escape), "no menu either");
    }

    #[test]
    fn whispers_and_friends_from_the_chat_line_the_taskbar_and_escape() {
        let mut interface = interface();
        let mut world = World::default();
        interface.follow(Progress::Playing, &world);
        let enter = NamedKey::Enter;
        // `/w NAME TEXT` whispers; `/w NAME` opens the conversation.
        press(&mut interface, enter);
        type_text(&mut interface, "/w Bob hello there");
        press(&mut interface, enter);
        let actions = interface.take_actions();
        assert!(
            matches!(actions.as_slice(), [Action::Command(Command::Whisper { name, text })]
                if name == "Bob" && text == "hello there"),
            "{actions:?}"
        );
        press(&mut interface, enter);
        type_text(&mut interface, "/w Bob");
        press(&mut interface, enter);
        assert!(interface.take_actions().is_empty());
        assert!(interface.ui.is_visible(ids::WHISPER));
        assert_eq!(interface.ui.focused(), Some(ids::WHISPER_INPUT));
        // Escape in its line gives the keyboard back; then closes it.
        press(&mut interface, NamedKey::Escape);
        interface.take_actions();
        assert_eq!(interface.ui.focused(), None);
        assert!(press(&mut interface, NamedKey::Escape));
        assert!(!interface.ui.is_visible(ids::WHISPER));
        // The taskbar opens the friends list; a request gets the question,
        // which Escape answers No before anything else closes.
        click(&mut interface, ids::TASKBAR_MESSENGER);
        assert!(interface.ui.is_visible(ids::MESSENGER));
        world.friend_requests.push("Cid".to_owned());
        interface.follow(Progress::Playing, &world);
        assert!(interface.ui.is_visible(ids::FRIEND_QUESTION));
        assert!(press(&mut interface, NamedKey::Escape));
        let actions = interface.take_actions();
        assert!(
            matches!(
                actions.as_slice(),
                [Action::Command(Command::AnswerFriend { accept: false, .. })]
            ),
            "{actions:?}"
        );
        assert!(interface.ui.is_visible(ids::MESSENGER));
        assert!(press(&mut interface, NamedKey::Escape));
        assert!(!interface.ui.is_visible(ids::MESSENGER));
        // The taskbar's hammer opens Build mode's window, and closes it,
        // while the server lets us build.
        assert!(!interface.ui.is_visible(ids::TASKBAR_BUILD));
        world.build = Some(m2_core::Build::default());
        interface.follow(Progress::Playing, &world);
        assert!(interface.ui.is_visible(ids::TASKBAR_BUILD));
        click(&mut interface, ids::TASKBAR_BUILD);
        assert!(interface.ui.is_visible(ids::BUILD));
        click(&mut interface, ids::TASKBAR_BUILD);
        assert!(!interface.ui.is_visible(ids::BUILD));
        world.build = None;
        interface.follow(Progress::Playing, &world);
        assert!(!interface.ui.is_visible(ids::TASKBAR_BUILD));
        // News from the server are chat lines.
        let notice = Event::FriendNotice {
            name: "Cid".to_owned(),
            notice: m2_core::FriendNotice::Declined,
        };
        interface.on_event(&notice);
        let lines = interface.ui.lines(ids::CHAT_LOG);
        assert_eq!(lines.last(), Some(&"Cid declined your friend request."));
    }

    #[test]
    fn a_trade_from_the_question_to_its_end() {
        use m2_core::{Trade, TradeEnd, TradeSide};
        let mut interface = interface();
        // Potions in slot 7, 500 gold, and Cid who asks.
        let item = m2_core::Item {
            vnum: 27_001,
            count: 20,
            flags: 0,
            anti_flags: 0,
            sockets: [0; 3],
            bonuses: Vec::new(),
        };
        let mut world = World::default();
        world.items.insert((m2_core::Window::Inventory, 7), item);
        world.points.insert(m2_core::GOLD_POINT, 500);
        world.trade_asks.push("Cid".to_owned());
        interface.follow(Progress::Playing, &world);
        let answer = |accept| Command::AnswerTrade {
            name: "Cid".to_owned(),
            accept,
        };
        assert!(press(&mut interface, NamedKey::Escape));
        assert_eq!(commands(interface.take_actions()), [answer(false)]);
        interface.follow(Progress::Playing, &world);
        let sent = commands(click(&mut interface, ids::TRADING_QUESTION_YES));
        assert_eq!(sent, [answer(true)]);
        // It opens, the bag beside it.
        world.trade_asks.clear();
        let trade = |turn, ours| Trade {
            vid: 5,
            name: "Cid".to_owned(),
            turn,
            ours,
            theirs: TradeSide::default(),
        };
        world.trade = Some(trade(1, TradeSide::default()));
        interface.on_event(&Event::TradeOpened {
            name: "Cid".to_owned(),
        });
        interface.follow(Progress::Playing, &world);
        assert!(interface.ui.is_visible(ids::TRADING));
        assert!(interface.ui.is_visible(ids::INVENTORY));
        // Four of the potions, by Shift and a click, onto the third place.
        assert!(click_cell(&mut interface, ids::INVENTORY_BAG, 7, true).is_empty());
        interface.follow(Progress::Playing, &world);
        type_text(&mut interface, "4");
        assert!(press(&mut interface, NamedKey::Enter));
        interface.follow(Progress::Playing, &world);
        let sent = commands(click_cell(&mut interface, ids::TRADING_OURS, 2, false));
        let offer = |count, place| Command::OfferItem {
            slot: 7,
            count: Some(count),
            place,
        };
        assert_eq!(sent, [offer(4, 2)]);
        // On their side it goes back to its place.
        click_cell(&mut interface, ids::INVENTORY_BAG, 7, false);
        assert!(interface.inventory.holding());
        assert!(click_cell(&mut interface, ids::TRADING_THEIRS, 1, false).is_empty());
        assert!(!interface.inventory.holding());
        // A right click puts all of it in, and uses nothing.
        let right_click = |interface: &mut PlayInterface| {
            interface.ui.layout(1280.0, 800.0);
            let rect = interface.ui.rect(ids::INVENTORY_BAG).unwrap();
            let (x, y) = (rect.x + 16.0 + 64.0, rect.y + 16.0 + 32.0);
            interface.ui.pointer_moved(x, y);
            interface.ui.press_secondary();
            commands(interface.take_actions())
        };
        assert_eq!(right_click(&mut interface), [offer(20, 0)]);
        // What is in the trade lies dimmed, and comes back by a click.
        let potions = m2_core::TradeItem {
            slot: 7,
            vnum: 27_001,
            count: 4,
            sockets: [0; 3],
            bonuses: Vec::new(),
        };
        let ours = TradeSide {
            gold: 120,
            accepted: false,
            items: [(2, potions)].into(),
        };
        world.trade = Some(trade(3, ours));
        interface.follow(Progress::Playing, &world);
        let shown = interface.ui.slot(ids::INVENTORY_BAG, 7).unwrap();
        assert!(shown.dimmed && shown.count == 20);
        let back = [Command::TakeBackItem { place: 2 }];
        let sent = commands(click_cell(&mut interface, ids::TRADING_OURS, 2, false));
        assert_eq!(sent, back);
        assert_eq!(right_click(&mut interface), back);
        // Our gold: what is given stands there to change, to nothing too.
        for (typed, gold) in [("250", 250), ("0", 0), ("900", 500)] {
            click(&mut interface, ids::TRADING_GOLD_PICK);
            interface.follow(Progress::Playing, &world);
            assert_eq!(interface.ui.text(ids::AMOUNT_VALUE), Some("120"));
            type_text(&mut interface, typed);
            assert!(press(&mut interface, NamedKey::Enter));
            let sent = commands(interface.take_actions());
            assert_eq!(sent, [Command::OfferGold { gold }], "{typed}");
        }
        // Accepting names what is shown; a change of theirs after that is a
        // line in the chat; Escape closes the trade.
        let sent = commands(click(&mut interface, ids::TRADING_ACCEPT));
        assert_eq!(sent, [Command::AcceptTrade { turn: 3 }]);
        for taken_back in [false, true] {
            interface.on_event(&Event::TradeChanged { taken_back });
        }
        assert!(press(&mut interface, NamedKey::Escape));
        assert_eq!(commands(interface.take_actions()), [Command::CloseTrade]);
        // Its question how much goes with the trade, and the chat says why
        // it is over.
        click(&mut interface, ids::TRADING_GOLD_PICK);
        world.trade = None;
        interface.on_event(&Event::TradeEnded {
            name: "Cid".to_owned(),
            end: TradeEnd::ClosedThere,
        });
        interface.follow(Progress::Playing, &world);
        assert!(!interface.ui.is_visible(ids::TRADING));
        assert!(!interface.ui.is_visible(ids::AMOUNT));
        let lines = interface.ui.lines(ids::CHAT_LOG);
        assert_eq!(
            lines,
            [
                "You trade with Cid.",
                "They changed the trade: accept it again if you agree.",
                "Cid closed the trade."
            ]
        );
    }

    /// An item or gold on the pointer let go over a player asks for a trade.
    #[test]
    fn what_is_carried_onto_a_player_asks_it_to_trade() {
        let mut interface = interface();
        let mut world = World::default();
        world.points.insert(m2_core::GOLD_POINT, 500);
        interface.follow(Progress::Playing, &world);
        assert!(!interface.drop_on_player(&world, 5));
        interface.inventory.hold_gold(40);
        assert!(interface.drop_on_player(&world, 5));
        assert!(!interface.inventory.holding());
        let sent = commands(interface.take_actions());
        assert_eq!(sent, [Command::AskToTrade { vid: 5 }]);
    }

    #[test]
    fn a_party_from_the_chat_line_the_question_and_the_board() {
        use m2_core::{Party, PartyAsk, PartyMember, PartyRole, PartyShare};
        let commands = |actions: Vec<Action>| -> Vec<Command> {
            let command = |action| match action {
                Action::Command(command) => command,
                other => panic!("{other:?}"),
            };
            actions.into_iter().map(command).collect()
        };
        let mut interface = interface();
        let mut world = World::default();
        interface.follow(Progress::Playing, &world);
        // What starts with # goes to the party; # alone nowhere.
        let enter = NamedKey::Enter;
        for (typed, said) in [
            ("#over here", Some((ChatKind::Party, "over here"))),
            ("over #here", Some((ChatKind::Talk, "over #here"))),
            ("# ", None),
        ] {
            press(&mut interface, enter);
            type_text(&mut interface, typed);
            press(&mut interface, enter);
            let sent = commands(interface.take_actions());
            let expected = said.map(|(kind, text)| Command::Chat {
                kind,
                text: text.to_owned(),
            });
            assert_eq!(sent, Vec::from_iter(expected), "{typed}");
        }
        // An invitation gets the question; Escape is a no, and opens no
        // menu.
        world.party_asks.push(PartyAsk {
            name: "Cid".to_owned(),
            join: false,
        });
        interface.follow(Progress::Playing, &world);
        assert!(interface.ui.is_visible(ids::PARTY_QUESTION));
        assert!(press(&mut interface, NamedKey::Escape));
        let name = "Cid".to_owned();
        let accept = false;
        assert_eq!(
            commands(interface.take_actions()),
            [Command::AnswerParty { name, accept }]
        );
        assert!(!interface.ui.is_visible(ids::MENU));
        // In a party: the board, its menu, and Escape shuts that first.
        world.party_asks.clear();
        let member = |name: &str, vid, role| PartyMember {
            name: name.to_owned(),
            vid: Some(vid),
            level: 1,
            health: 100,
            role,
            bonus: 0,
            experience: 12,
        };
        world.party = Some(Party {
            you: 2,
            share: PartyShare::Level,
            members: [
                (1, member("Cid", 5, PartyRole::Leader)),
                (2, member("Admin", 1, PartyRole::None)),
            ]
            .into(),
            open_roles: Vec::new(),
        });
        interface.follow(Progress::Playing, &world);
        assert!(interface.ui.is_visible(ids::PARTY));
        click(&mut interface, ids::PARTY_MENU);
        interface.follow(Progress::Playing, &world);
        assert!(interface.ui.is_visible(ids::PARTY_BOARD));
        assert!(press(&mut interface, NamedKey::Escape));
        interface.follow(Progress::Playing, &world);
        assert!(!interface.ui.is_visible(ids::PARTY_BOARD));
        assert!(!interface.ui.is_visible(ids::MENU));
        click(&mut interface, ids::PARTY_MENU);
        interface.follow(Progress::Playing, &world);
        let sent = commands(click(&mut interface, ids::PARTY_LEAVE));
        assert_eq!(sent, [Command::LeaveParty]);
        // What happens to it is a line in the chat.
        interface.on_event(&Event::PartyEnded(m2_core::PartyEnd::Ended));
        let lines = interface.ui.lines(ids::CHAT_LOG);
        assert_eq!(lines.last(), Some(&"Your party ended."));
        // Leaving the game takes the board away.
        interface.follow(Progress::Choosing, &World::default());
        assert!(!interface.ui.is_visible(ids::PARTY));
    }

    #[test]
    fn a_guild_from_the_chat_line_the_question_the_key_and_the_friends_list() {
        use m2_core::{Guild, GuildAsk, GuildMember, GuildNotice, KnownGuild};
        let commands = |actions: Vec<Action>| -> Vec<Command> {
            let command = |action| match action {
                Action::Command(command) => command,
                other => panic!("{other:?}"),
            };
            actions.into_iter().map(command).collect()
        };
        let mut interface = interface();
        let mut world = World::default();
        interface.follow(Progress::Playing, &world);
        // What starts with % goes to the guild; % alone nowhere.
        let enter = NamedKey::Enter;
        for (typed, said) in [
            ("%over here", Some((ChatKind::Guild, "over here"))),
            ("50% off", Some((ChatKind::Talk, "50% off"))),
            ("% ", None),
        ] {
            press(&mut interface, enter);
            type_text(&mut interface, typed);
            press(&mut interface, enter);
            let sent = commands(interface.take_actions());
            let expected = said.map(|(kind, text)| Command::Chat {
                kind,
                text: text.to_owned(),
            });
            assert_eq!(sent, Vec::from_iter(expected), "{typed}");
        }
        // In none, G says so.
        type_text(&mut interface, "g");
        assert!(!interface.ui.is_visible(ids::GUILD));
        let last = |interface: &PlayInterface| {
            let lines = interface.ui.lines(ids::CHAT_LOG);
            lines.last().map(|line| (*line).to_owned())
        };
        assert_eq!(last(&interface).as_deref(), Some("You are in no guild."));
        // An invitation gets the question; Escape is a no, and opens no
        // menu.
        let ask = GuildAsk {
            name: "Cid".to_owned(),
            guild: "Wolves".to_owned(),
        };
        world.guild_asks.push(ask);
        interface.follow(Progress::Playing, &world);
        assert!(interface.ui.is_visible(ids::GUILD_QUESTION));
        assert!(press(&mut interface, NamedKey::Escape));
        let name = "Cid".to_owned();
        let accept = false;
        assert_eq!(
            commands(interface.take_actions()),
            [Command::AnswerGuild { name, accept }]
        );
        assert!(!interface.ui.is_visible(ids::MENU));
        // In a guild: G and the friends list's button open and close it.
        world.guild_asks.clear();
        let member = GuildMember {
            name: "Cid".to_owned(),
            class: 0,
            level: 1,
            rank: 1,
            online: true,
        };
        world.guild = Some(Guild {
            id: 4,
            you: 1,
            most: 32,
            ranks: Vec::new(),
            members: [(1, member)].into(),
            board: Vec::new(),
        });
        let known = KnownGuild {
            name: "Wolves".to_owned(),
            mark: Some(vec![1; 768].into()),
        };
        world.guilds.insert(4, known);
        interface.follow(Progress::Playing, &world);
        type_text(&mut interface, "G");
        interface.follow(Progress::Playing, &world);
        assert!(interface.ui.is_visible(ids::GUILD));
        assert_eq!(interface.ui.text(ids::GUILD_NAME), Some("Wolves"));
        // A letter typed in a field of its is no key of the game.
        interface.ui.focus(ids::GUILD_WRITE);
        type_text(&mut interface, "g");
        assert!(interface.ui.is_visible(ids::GUILD));
        assert_eq!(interface.ui.text(ids::GUILD_WRITE), Some("g"));
        press(&mut interface, enter);
        let text = "g".to_owned();
        let announcement = false;
        assert_eq!(
            commands(interface.take_actions()),
            [Command::PostToGuild { text, announcement }]
        );
        // Escape leaves the field, then shuts the window, and no more.
        assert!(press(&mut interface, NamedKey::Escape));
        interface.take_actions();
        assert!(interface.ui.is_visible(ids::GUILD));
        assert!(press(&mut interface, NamedKey::Escape));
        assert!(!interface.ui.is_visible(ids::GUILD));
        assert!(!interface.ui.is_visible(ids::MENU));
        interface.ui.set_visible(ids::MESSENGER, true);
        click(&mut interface, ids::MESSENGER_GUILD);
        assert!(interface.ui.is_visible(ids::GUILD));
        // What happens to it is a line in the chat.
        interface.on_event(&Event::GuildNotice {
            name: "Dee".to_owned(),
            notice: GuildNotice::Declined,
        });
        let line = last(&interface).unwrap();
        assert_eq!(line, "Dee declined your invitation.");
        // Leaving the game takes its windows away.
        interface.follow(Progress::Choosing, &World::default());
        assert!(!interface.ui.is_visible(ids::GUILD));
    }

    /// Clicks the middle of a node, as the pointer would.
    fn click(interface: &mut PlayInterface, id: &str) -> Vec<Action> {
        interface.ui.layout(1280.0, 800.0);
        let rect = interface.ui.rect(id).unwrap();
        interface
            .ui
            .pointer_moved(rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);
        interface.ui.press();
        interface.ui.release();
        interface.take_actions()
    }

    /// Presses the middle of cell `cell` of the 5 wide grid `id`, with Shift
    /// or without, and lets go there.
    fn click_cell(interface: &mut PlayInterface, id: &str, cell: u16, shift: bool) -> Vec<Action> {
        interface.ui.layout(1280.0, 800.0);
        let rect = interface.ui.rect(id).unwrap();
        interface.ui.pointer_moved(
            rect.x + 16.0 + 32.0 * f32::from(cell % 5),
            rect.y + 16.0 + 32.0 * f32::from(cell / 5),
        );
        interface.set_modifiers(false, shift);
        interface.ui.press();
        interface.ui.release();
        // Let go before the frame that sees the click.
        interface.set_modifiers(false, false);
        interface.take_actions()
    }

    /// Whether button `id` is drawn pressed, as what it turns on is.
    fn is_held_down(interface: &PlayInterface, id: &str) -> bool {
        let outline = interface.ui.outline();
        let button = outline.iter().find(|shown| shown.id == id).unwrap();
        matches!(button.shows, m2_ui::Shows::Button { latched: true, .. })
    }

    fn commands(actions: Vec<Action>) -> Vec<Command> {
        actions
            .into_iter()
            .map(|action| match action {
                Action::Command(command) => command,
                other => panic!("{other:?}"),
            })
            .collect()
    }

    #[test]
    fn an_emote_is_clicked_dragged_to_a_quickslot_and_asked_for() {
        let mut interface = interface();
        let mut world = trading();
        interface.follow(Progress::Playing, &world);
        type_text(&mut interface, "j");
        assert!(interface.ui.is_visible(ids::EMOTES_ALONE));
        interface.follow(Progress::Playing, &world);
        // The middle of a cell of the 6 wide grids.
        let cell = |interface: &PlayInterface, id: &str, cell: u8| {
            let rect = interface.ui.rect(id).unwrap();
            (
                rect.x + 16.0 + 32.0 * f32::from(cell % 6),
                rect.y + 16.0 + 32.0 * f32::from(cell / 6),
            )
        };
        interface.ui.layout(1280.0, 800.0);
        let emotes = |actions: Vec<Action>| -> Vec<Emote> {
            let emote = |action| match action {
                Action::Emote(emote) => emote,
                other => panic!("{other:?}"),
            };
            actions.into_iter().map(emote).collect()
        };
        // Pressed and let go on one: it is done, and off the pointer.
        let (x, y) = cell(&interface, ids::EMOTES_ALONE, 12);
        interface.ui.pointer_moved(x, y);
        interface.ui.press();
        interface.ui.release();
        assert_eq!(emotes(interface.take_actions()), [Emote::Dance1]);
        interface.follow(Progress::Playing, &world);
        assert!(interface.ui.held().is_none());
        // So does a right click, on one for two as well.
        let (x, y) = cell(&interface, ids::EMOTES_TOGETHER, 2);
        interface.ui.pointer_moved(x, y);
        interface.ui.press_secondary();
        assert_eq!(emotes(interface.take_actions()), [Emote::Slap]);
        // An empty cell does nothing.
        let (x, y) = cell(&interface, ids::EMOTES_TOGETHER, 3);
        interface.ui.pointer_moved(x, y);
        interface.ui.press();
        interface.ui.release();
        assert!(interface.take_actions().is_empty());
        // Dragged from its cell to the second quickslot: it goes there, and
        // isn't done.
        let (x, y) = cell(&interface, ids::EMOTES_ALONE, 0);
        interface.ui.pointer_moved(x, y);
        interface.ui.press();
        interface.take_actions();
        interface.follow(Progress::Playing, &world);
        assert_eq!(interface.ui.held().map(|h| h.name.as_str()), Some("Clap"));
        let quick = interface.ui.rect(ids::TASKBAR_QUICK).unwrap();
        interface.ui.pointer_moved(quick.x + 48.0, quick.y + 16.0);
        interface.ui.release();
        let slot = m2_core::QuickSlot {
            kind: m2_core::QuickSlotKind::Emote,
            position: 1,
        };
        assert_eq!(
            commands(interface.take_actions()),
            [Command::SetQuickSlot { index: 1, slot }]
        );
        // The quickslot shows it, and its key does it.
        world.quickslots.insert(1, slot);
        interface.follow(Progress::Playing, &world);
        let shown = interface.ui.slot(ids::TASKBAR_QUICK, 1).unwrap();
        assert_eq!(shown.name, "Clap");
        type_text(&mut interface, "2");
        assert_eq!(emotes(interface.take_actions()), [Emote::Clap]);

        // Who asks waits for an answer: Escape says no. What became of a
        // request is a line in the chat.
        world.emote_asks.push(m2_core::EmoteAsk {
            name: "Bob".to_owned(),
            emote: Emote::Kiss,
        });
        interface.follow(Progress::Playing, &world);
        assert!(interface.ui.is_visible(ids::EMOTES_QUESTION));
        assert!(press(&mut interface, NamedKey::Escape));
        let no = Command::AnswerEmote {
            name: "Bob".to_owned(),
            emote: Emote::Kiss,
            accept: false,
        };
        assert_eq!(commands(interface.take_actions()), [no]);
        interface.on_event(&Event::EmoteNotice {
            name: "Bob".to_owned(),
            notice: m2_core::EmoteNotice::Declined,
        });
        let lines = interface.ui.lines(ids::CHAT_LOG);
        assert!(lines.contains(&"Bob does not want to."));
    }

    #[test]
    fn a_duels_turns_are_lines_in_the_chat() {
        let mut interface = interface();
        interface.follow(Progress::Playing, &World::default());
        interface.on_event(&Event::Duel {
            vid: 5,
            name: "Bob".to_owned(),
            stage: m2_core::DuelStage::Fight,
        });
        interface.on_event(&Event::DuelOver {
            vid: 5,
            name: "Bob".to_owned(),
            why: m2_core::DuelEnd::Left,
        });
        let lines = interface.ui.lines(ids::CHAT_LOG);
        let ours = &lines[lines.len() - 2..];
        assert_eq!(
            ours,
            ["The duel with Bob begins!", "Bob left: your duel is over."]
        );
    }

    /// A click counts for the offer it was made on, though another comes
    /// before the frame that sees it, or between its press and its release.
    #[test]
    fn a_click_is_for_the_offer_it_was_made_on() {
        let sockets = |slot| m2_core::SocketOffer {
            work: m2_core::SocketWork::PutIn,
            slot,
            used: 9_411,
            onto: 4,
            vnum: 9_401,
            sockets: [9_411, 1, 0],
            chance: 30,
        };
        let upgrade = |slot| m2_core::UpgradeOffer {
            smith: None,
            scroll: Some(9),
            slot,
            vnum: 9_301,
            next: 9_302,
            gold: 0,
            items: Vec::new(),
            chance: 50,
            on_fail: m2_core::UpgradeFailure::Destroyed,
        };
        let stones = |slot| World {
            sockets: Some(sockets(slot)),
            ..World::default()
        };
        let scroll = |slot| World {
            upgrade: Some(upgrade(slot)),
            ..World::default()
        };
        for (button, first, second, asked) in [
            (
                ids::SOCKETS_OK,
                stones(7),
                stones(8),
                [7, 8].map(|slot| Command::ChangeSockets {
                    offer: sockets(slot),
                }),
            ),
            (
                ids::UPGRADE_OK,
                scroll(7),
                scroll(8),
                [7, 8].map(|slot| Command::Upgrade {
                    offer: upgrade(slot),
                }),
            ),
        ] {
            let [of_first, of_second] = asked;
            let mut interface = interface();
            interface.follow(Progress::Playing, &first);
            interface.ui.layout(1280.0, 800.0);
            let rect = interface.ui.rect(button).unwrap();
            interface
                .ui
                .pointer_moved(rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);
            // Clicked, and another comes before the frame sees it.
            interface.ui.press();
            interface.ui.release();
            interface.follow(Progress::Playing, &second);
            assert_eq!(commands(interface.take_actions()), [of_first]);
            // Pressed, and the first is back before the button comes up.
            interface.ui.press();
            interface.follow(Progress::Playing, &first);
            interface.ui.release();
            assert!(interface.take_actions().is_empty());
            // Held while nothing changes, it is a click as ever.
            interface.follow(Progress::Playing, &second);
            interface.ui.press();
            interface.follow(Progress::Playing, &second);
            interface.ui.release();
            assert_eq!(commands(interface.take_actions()), [of_second]);
        }
    }

    /// Alice in the game with 1,000 gold, 40 potions in slot 6 and one in
    /// slot 7, and a shopkeeper's shop that sells two for 30.
    fn trading() -> World {
        let item = |count| m2_core::Item {
            vnum: 27_001,
            count,
            flags: 0,
            anti_flags: 0,
            sockets: [0; 3],
            bonuses: Vec::new(),
        };
        let mut world = World::default();
        world.points.insert(m2_core::GOLD_POINT, 1_000);
        for (slot, count) in [(6, 40), (7, 1)] {
            world
                .items
                .insert((m2_core::Window::Inventory, slot), item(count));
        }
        world
    }

    #[test]
    fn the_storeroom_opens_with_the_bag_splits_stacks_and_closes() {
        let mut interface = interface();
        let mut world = trading();
        let stored = |slot| (m2_core::Window::Storeroom, slot);
        let of = |slot| (m2_core::Window::Inventory, slot);
        interface.follow(Progress::Playing, &world);
        assert!(!interface.ui.is_visible(ids::STOREROOM));
        world.storeroom = Some(m2_core::Storeroom {
            vid: 9,
            pages: 3,
            takes: 3,
        });
        let potions = world.items[&of(6)].clone();
        world.items.insert(stored(3), potions);
        interface.follow(Progress::Playing, &world);
        interface.follow(Progress::Playing, &world);
        assert!(interface.ui.is_visible(ids::STOREROOM));
        assert!(interface.ui.is_visible(ids::INVENTORY), "beside it");
        assert!(interface.ui.is_visible(ids::STOREROOM_PAGE[2]));

        // Part of a stack in it, with Shift; the bag's window need not be
        // open.
        type_text(&mut interface, "i");
        assert!(click_cell(&mut interface, ids::STOREROOM_PLACES, 3, true).is_empty());
        assert_eq!(interface.ui.text(ids::AMOUNT_MOST), Some("/ 40"));
        interface.follow(Progress::Playing, &world);
        assert!(interface.ui.is_visible(ids::AMOUNT));
        type_text(&mut interface, "15");
        assert!(press(&mut interface, NamedKey::Enter));
        interface.follow(Progress::Playing, &world);
        assert_eq!(interface.ui.held().map(|held| held.count), Some(15));
        let moved = click_cell(&mut interface, ids::STOREROOM_PLACES, 20, false);
        assert_eq!(
            commands(moved),
            [Command::MoveItem {
                from: stored(3),
                to: stored(20),
                count: 15
            }]
        );
        // The question goes with the storeroom.
        click_cell(&mut interface, ids::STOREROOM_PLACES, 3, true);
        assert!(interface.ui.is_visible(ids::AMOUNT));
        let mut shut = world.clone();
        shut.storeroom = None;
        shut.items.remove(&stored(3));
        interface.follow(Progress::Playing, &shut);
        assert!(!interface.ui.is_visible(ids::AMOUNT));
        assert!(!interface.ui.is_visible(ids::STOREROOM));

        // The X, Close and Escape ask to close it; Escape puts back what the
        // pointer carries first.
        interface.follow(Progress::Playing, &world);
        interface.follow(Progress::Playing, &world);
        for id in [ids::STOREROOM_CLOSE, ids::STOREROOM_EXIT] {
            assert_eq!(
                commands(click(&mut interface, id)),
                [Command::CloseStoreroom]
            );
        }
        click_cell(&mut interface, ids::STOREROOM_PLACES, 3, false);
        assert!(press(&mut interface, NamedKey::Escape));
        assert!(interface.take_actions().is_empty());
        assert!(press(&mut interface, NamedKey::Escape));
        assert_eq!(
            commands(interface.take_actions()),
            [Command::CloseStoreroom]
        );
    }

    #[test]
    fn a_stack_is_split_and_gold_dropped_through_the_question_how_many() {
        let mut interface = interface();
        let world = trading();
        interface.follow(Progress::Playing, &world);
        type_text(&mut interface, "i");
        interface.follow(Progress::Playing, &world);
        interface.take_sounds();

        // Shift and a click on the 40: how many? Twelve, by Enter.
        assert!(click_cell(&mut interface, ids::INVENTORY_BAG, 6, true).is_empty());
        assert!(interface.ui.is_visible(ids::AMOUNT));
        assert_eq!(interface.ui.text(ids::AMOUNT_MOST), Some("/ 40"));
        type_text(&mut interface, "12");
        assert!(press(&mut interface, NamedKey::Enter));
        assert!(interface.take_actions().is_empty());
        assert!(!interface.ui.is_visible(ids::AMOUNT));
        assert_eq!(interface.ui.focused(), None);
        interface.follow(Progress::Playing, &world);
        assert_eq!(interface.ui.held().map(|held| held.count), Some(12));
        let left = interface.ui.slot(ids::INVENTORY_BAG, 6).unwrap();
        assert_eq!((left.count, left.dimmed), (28, false), "what stays");
        // Put on a free place: twelve move.
        let moved = click_cell(&mut interface, ids::INVENTORY_BAG, 20, false);
        let from = (m2_core::Window::Inventory, 6);
        let to = (m2_core::Window::Inventory, 20);
        assert_eq!(
            commands(moved),
            [Command::MoveItem {
                from,
                to,
                count: 12
            }]
        );
        // What was typed, Enter, and what was put down.
        use InterfaceSound as Sound;
        assert_eq!(
            interface.take_sounds(),
            [Sound::Type, Sound::Click, Sound::Put]
        );

        // The single potion isn't split, nor picked up by it.
        assert!(click_cell(&mut interface, ids::INVENTORY_BAG, 7, true).is_empty());
        assert!(!interface.ui.is_visible(ids::AMOUNT));
        interface.follow(Progress::Playing, &world);
        assert!(interface.ui.held().is_none());

        // Three of them dropped on the ground, after the question.
        click_cell(&mut interface, ids::INVENTORY_BAG, 6, true);
        type_text(&mut interface, "3");
        assert!(click(&mut interface, ids::AMOUNT_OK).is_empty());
        assert!(interface.world_press());
        interface.follow(Progress::Playing, &world);
        assert_eq!(
            interface.ui.text(ids::DROP_TEXT),
            Some("Drop 3 Item 27001?")
        );
        assert_eq!(
            commands(click(&mut interface, ids::DROP_YES)),
            [Command::Drop { slot: 6, count: 3 }]
        );

        // Our gold: a click on it, 250 of it, on the ground.
        assert!(click(&mut interface, ids::INVENTORY_GOLD_PICK).is_empty());
        assert_eq!(interface.ui.text(ids::AMOUNT_MOST), Some("/ 1,000"));
        type_text(&mut interface, "250");
        press(&mut interface, NamedKey::Enter);
        interface.take_actions();
        interface.follow(Progress::Playing, &world);
        assert_eq!(interface.ui.held().map(|held| held.count), Some(250));
        // It goes into no slot of the bag.
        assert!(click_cell(&mut interface, ids::INVENTORY_BAG, 30, false).is_empty());
        assert!(!interface.world_press(), "put back");
        click(&mut interface, ids::INVENTORY_GOLD_PICK);
        type_text(&mut interface, "250");
        press(&mut interface, NamedKey::Enter);
        interface.take_actions();
        assert!(interface.world_press());
        interface.follow(Progress::Playing, &world);
        assert_eq!(interface.ui.text(ids::DROP_TEXT), Some("Drop 250 gold?"));
        interface.take_sounds();
        assert_eq!(
            commands(click(&mut interface, ids::DROP_YES)),
            [Command::DropGold { amount: 250 }]
        );
        assert_eq!(interface.take_sounds(), [Sound::Click, Sound::Gold]);
        // Gone meanwhile: the question goes, and nothing is dropped.
        click(&mut interface, ids::INVENTORY_GOLD_PICK);
        type_text(&mut interface, "999");
        press(&mut interface, NamedKey::Enter);
        interface.take_actions();
        interface.world_press();
        let mut poor = trading();
        poor.points.insert(m2_core::GOLD_POINT, 5);
        interface.follow(Progress::Playing, &poor);
        assert!(!interface.ui.is_visible(ids::DROP));
    }

    /// The server moves and drops such a stack only as a whole.
    #[test]
    fn a_stack_with_something_in_its_sockets_is_not_split() {
        let mut interface = interface();
        let mut world = trading();
        let slot = (m2_core::Window::Inventory, 6);
        world.items.get_mut(&slot).unwrap().sockets = [0, 0, 1];
        interface.follow(Progress::Playing, &world);
        type_text(&mut interface, "i");
        interface.follow(Progress::Playing, &world);
        assert!(click_cell(&mut interface, ids::INVENTORY_BAG, 6, true).is_empty());
        assert!(!interface.ui.is_visible(ids::AMOUNT));
        assert_eq!(
            interface.ui.lines(ids::CHAT_LOG).last().copied(),
            Some("A stack with something in its sockets cannot be split.")
        );
        interface.follow(Progress::Playing, &world);
        assert!(interface.ui.held().is_none());
        // All of it is carried as any item.
        click_cell(&mut interface, ids::INVENTORY_BAG, 6, false);
        interface.follow(Progress::Playing, &world);
        assert_eq!(interface.ui.held().map(|held| held.count), Some(40));
        press(&mut interface, NamedKey::Escape);
        // The question goes when something comes into them.
        interface.follow(Progress::Playing, &trading());
        click_cell(&mut interface, ids::INVENTORY_BAG, 6, true);
        assert!(interface.ui.is_visible(ids::AMOUNT));
        interface.follow(Progress::Playing, &world);
        assert!(!interface.ui.is_visible(ids::AMOUNT));
    }

    #[test]
    fn the_question_how_many_closes_by_escape_and_with_what_it_asks_about() {
        let mut interface = interface();
        let world = trading();
        interface.follow(Progress::Playing, &world);
        type_text(&mut interface, "i");
        interface.follow(Progress::Playing, &world);
        let ask = |interface: &mut PlayInterface| {
            interface.follow(Progress::Playing, &world);
            click_cell(interface, ids::INVENTORY_BAG, 6, true);
            assert!(interface.ui.is_visible(ids::AMOUNT));
        };
        // Escape in its field, and out of it.
        ask(&mut interface);
        press(&mut interface, NamedKey::Escape);
        interface.take_actions();
        assert!(!interface.ui.is_visible(ids::AMOUNT));
        assert!(interface.ui.is_visible(ids::INVENTORY));
        ask(&mut interface);
        interface.ui.blur();
        press(&mut interface, NamedKey::Escape);
        assert!(!interface.ui.is_visible(ids::AMOUNT));
        assert!(interface.ui.is_visible(ids::INVENTORY));
        // Its X and Cancel.
        for id in [ids::AMOUNT_CLOSE, ids::AMOUNT_CANCEL] {
            ask(&mut interface);
            assert!(click(&mut interface, id).is_empty());
            assert!(!interface.ui.is_visible(ids::AMOUNT), "{id}");
            interface.follow(Progress::Playing, &world);
            assert!(interface.ui.held().is_none());
        }
        // The stack is used up, the bag closes, the game is left.
        ask(&mut interface);
        let mut used = trading();
        used.items.remove(&(m2_core::Window::Inventory, 6));
        interface.follow(Progress::Playing, &used);
        assert!(!interface.ui.is_visible(ids::AMOUNT));
        ask(&mut interface);
        click(&mut interface, ids::INVENTORY_CLOSE);
        interface.follow(Progress::Playing, &world);
        assert!(!interface.ui.is_visible(ids::AMOUNT));
        type_text(&mut interface, "i");
        ask(&mut interface);
        interface.follow(Progress::Offline, &World::default());
        assert!(!interface.ui.is_visible(ids::AMOUNT));
    }

    #[test]
    fn a_shop_sells_several_times_and_takes_part_of_a_stack() {
        let mut interface = interface();
        let mut world = trading();
        let good = m2_core::ShopGood {
            vnum: 27_001,
            price: 30,
            count: 2,
        };
        world.shop = Some(m2_core::Shop {
            vid: 9,
            stall: None,
            goods: [(11, good)].into(),
        });
        interface.follow(Progress::Playing, &world);
        interface.follow(Progress::Playing, &world);
        // Without Shift, once.
        click_cell(&mut interface, ids::SHOP_GOODS, 11, false);
        assert!(!interface.ui.is_visible(ids::AMOUNT));
        interface.follow(Progress::Playing, &world);
        assert_eq!(
            commands(click(&mut interface, ids::TRADE_YES)),
            [Command::Buy {
                position: 11,
                stall: None
            }]
        );
        // With it, how many times: 33 for 1,000 gold.
        click_cell(&mut interface, ids::SHOP_GOODS, 11, true);
        assert_eq!(
            interface.ui.text(ids::AMOUNT_TITLE),
            Some("How many times 2?")
        );
        assert_eq!(interface.ui.text(ids::AMOUNT_MOST), Some("/ 33"));
        // It goes by the gold and the shop of the same frame.
        let mut now = world.clone();
        now.points.insert(m2_core::GOLD_POINT, 300);
        interface.follow(Progress::Playing, &now);
        assert_eq!(interface.ui.text(ids::AMOUNT_MOST), Some("/ 10"));
        now.shop = None;
        interface.follow(Progress::Playing, &now);
        assert!(!interface.ui.is_visible(ids::AMOUNT));
        interface.follow(Progress::Playing, &world);
        click_cell(&mut interface, ids::SHOP_GOODS, 11, true);
        type_text(&mut interface, "4");
        press(&mut interface, NamedKey::Enter);
        interface.take_actions();
        interface.follow(Progress::Playing, &world);
        assert_eq!(
            interface.ui.text(ids::TRADE_TEXT),
            Some("Buy 4 × 2 Item 27001 for 120 gold?")
        );
        assert_eq!(
            commands(click(&mut interface, ids::TRADE_YES)),
            vec![
                Command::Buy {
                    position: 11,
                    stall: None
                };
                4
            ]
        );
        // Ten of the 40 sold.
        click_cell(&mut interface, ids::INVENTORY_BAG, 6, true);
        type_text(&mut interface, "10");
        press(&mut interface, NamedKey::Enter);
        interface.take_actions();
        interface.follow(Progress::Playing, &world);
        interface.take_sounds();
        click_cell(&mut interface, ids::SHOP_GOODS, 3, false);
        interface.follow(Progress::Playing, &world);
        assert_eq!(
            commands(click(&mut interface, ids::TRADE_YES)),
            [Command::Sell {
                slot: 6,
                count: Some(10)
            }]
        );
        assert_eq!(
            interface.take_sounds(),
            [InterfaceSound::Click, InterfaceSound::Gold]
        );
        // The shop closes: so does its question how many.
        click_cell(&mut interface, ids::SHOP_GOODS, 11, true);
        world.shop = None;
        interface.follow(Progress::Playing, &world);
        interface.follow(Progress::Playing, &world);
        assert!(!interface.ui.is_visible(ids::AMOUNT));
    }

    /// The pointer goes onto cell `cell` of the 5 wide grid `id`.
    fn point_at(interface: &mut PlayInterface, id: &str, cell: u16) {
        interface.ui.layout(1280.0, 800.0);
        let rect = interface.ui.rect(id).unwrap();
        interface.ui.pointer_moved(
            rect.x + 16.0 + 32.0 * f32::from(cell % 5),
            rect.y + 16.0 + 32.0 * f32::from(cell / 5),
        );
    }

    /// A right click on cell `cell` of the 5 wide grid `id`.
    fn right_click_cell(interface: &mut PlayInterface, id: &str, cell: u16) -> Vec<Action> {
        point_at(interface, id, cell);
        interface.ui.press_secondary();
        interface.take_actions()
    }

    #[test]
    fn a_shop_of_our_own_is_named_filled_opened_and_closed() {
        let mut interface = interface();
        let mut world = trading();
        let me = m2_core::Me {
            vid: 1,
            name: "Alice".to_owned(),
            class: 0,
            empire: Empire::Shinsoo,
            position: (0, 0, 0),
        };
        world.me = Some(me);
        let at = m2_core::Point::new(0, 0);
        let entity = crate::play::preview_entity(0, 0, at, Millis(0));
        let player = m2_core::Entity {
            vid: 1,
            kind: m2_core::EntityKind::Player,
            ..entity
        };
        world.entities.insert(1, player);
        let bundle = m2_core::Item {
            vnum: 50_200,
            ..world.items[&(Window::Inventory, 7)].clone()
        };
        world.items.insert((Window::Inventory, 2), bundle);
        let next = |interface: &mut PlayInterface, world: &World| {
            interface.follow(Progress::Playing, world);
        };
        next(&mut interface, &world);
        interface.on_event(&Event::StallSetUp { slot: 2 });
        assert!(interface.ui.is_visible(ids::STALL_NAME));
        // The keys go into its name, not to the game's windows; Escape gives
        // it up.
        type_text(&mut interface, "i");
        assert!(!interface.ui.is_visible(ids::INVENTORY));
        press(&mut interface, NamedKey::Escape);
        interface.take_actions();
        assert!(!interface.ui.is_visible(ids::STALL_NAME));
        interface.on_event(&Event::StallSetUp { slot: 2 });
        type_text(&mut interface, "Red potions");
        press(&mut interface, NamedKey::Enter);
        interface.take_actions();
        next(&mut interface, &world);
        assert!(interface.ui.is_visible(ids::STALL) && interface.ui.is_visible(ids::INVENTORY));
        assert_eq!(interface.ui.text(ids::STALL_SIGN), Some("Red potions"));

        // A right click in the bag asks the price, and uses nothing.
        assert!(right_click_cell(&mut interface, ids::INVENTORY_BAG, 6).is_empty());
        assert_eq!(
            interface.ui.text(ids::AMOUNT_TITLE),
            Some("Price for all 40")
        );
        // None is offered: Enter alone sells nothing.
        assert_eq!(interface.ui.text(ids::AMOUNT_VALUE), Some(""));
        press(&mut interface, NamedKey::Enter);
        interface.take_actions();
        next(&mut interface, &world);
        assert!(interface.ui.slot(ids::STALL_GOODS, 0).is_none());
        right_click_cell(&mut interface, ids::INVENTORY_BAG, 6);
        type_text(&mut interface, "80");
        press(&mut interface, NamedKey::Enter);
        interface.take_actions();
        next(&mut interface, &world);
        assert_eq!(interface.ui.slot(ids::STALL_GOODS, 0).unwrap().count, 40);
        // Under the pointer, what it is and its price.
        point_at(&mut interface, ids::STALL_GOODS, 0);
        next(&mut interface, &world);
        let told = interface.ui.tooltip().last().map(|(line, _)| line.as_str());
        assert_eq!(told, Some("Price: 80 gold"));
        // It lies dimmed in the bag. One dragged there from the bag.
        assert!(interface.ui.slot(ids::INVENTORY_BAG, 6).unwrap().dimmed);
        assert!(!interface.ui.slot(ids::INVENTORY_BAG, 7).unwrap().dimmed);
        click_cell(&mut interface, ids::INVENTORY_BAG, 7, false);
        next(&mut interface, &world);
        click_cell(&mut interface, ids::STALL_GOODS, 13, false);
        assert_eq!(interface.ui.text(ids::AMOUNT_TITLE), Some("Price"));
        // Offered at what one of the 40 costs.
        assert_eq!(interface.ui.text(ids::AMOUNT_VALUE), Some("2"));
        click(&mut interface, ids::AMOUNT_OK);
        // Another right click takes the 40 out, and one in the shop the
        // other; asked for again, they are back.
        right_click_cell(&mut interface, ids::INVENTORY_BAG, 6);
        next(&mut interface, &world);
        assert!(interface.ui.slot(ids::STALL_GOODS, 0).is_none());
        assert!(interface.ui.slot(ids::STALL_GOODS, 13).is_some());
        click_cell(&mut interface, ids::STALL_GOODS, 13, false);
        next(&mut interface, &world);
        assert!(interface.ui.slot(ids::STALL_GOODS, 13).is_none());
        right_click_cell(&mut interface, ids::INVENTORY_BAG, 6);
        assert_eq!(interface.ui.text(ids::AMOUNT_VALUE), Some("80"));
        press(&mut interface, NamedKey::Enter);
        interface.take_actions();
        let sent = commands(click(&mut interface, ids::STALL_OK));
        let offer = m2_core::StallOffer {
            place: 0,
            slot: 6,
            vnum: 27_001,
            count: 40,
            price: 80,
        };
        let open = Command::OpenStall {
            slot: 2,
            name: "Red potions".to_owned(),
            goods: vec![offer],
        };
        assert_eq!(sent, [open]);
        // Until the server opens it the window stays, for another try.
        next(&mut interface, &world);
        assert!(interface.ui.is_visible(ids::STALL));
        let sign = m2_core::StallSign {
            look: 30_000,
            name: "Red potions".to_owned(),
        };
        world.entities.get_mut(&1).unwrap().stall = Some(sign);
        next(&mut interface, &world);
        assert!(!interface.ui.is_visible(ids::STALL));

        // Looked at, it shows under its sign, and its button closes it.
        let good = m2_core::ShopGood {
            vnum: 27_001,
            price: 80,
            count: 40,
        };
        world.shop = Some(m2_core::Shop {
            vid: 1,
            stall: Some(m2_core::Stall {
                number: 3,
                items: Default::default(),
            }),
            goods: [(0, good)].into(),
        });
        next(&mut interface, &world);
        assert_eq!(interface.ui.text(ids::SHOP_TITLE), Some("Red potions"));
        assert!(click_cell(&mut interface, ids::SHOP_GOODS, 0, true).is_empty());
        assert!(!interface.ui.is_visible(ids::AMOUNT));
        click(&mut interface, ids::SHOP_END);
        next(&mut interface, &world);
        assert_eq!(
            commands(click(&mut interface, ids::TRADE_YES)),
            [Command::CloseStall]
        );
        let last = |interface: &PlayInterface| {
            let lines = interface.ui.lines(ids::CHAT_LOG);
            lines.last().copied().map(str::to_owned)
        };
        let before = last(&interface);
        interface.on_event(&Event::StallClosed { vid: 1 });
        assert_eq!(last(&interface), before, "we know");
        // Another player's: a line says so.
        world.shop.as_mut().unwrap().vid = 9;
        next(&mut interface, &world);
        interface.on_event(&Event::StallClosed { vid: 9 });
        assert_eq!(last(&interface).as_deref(), Some("That shop has closed."));
    }

    #[test]
    fn escape_gives_up_a_shop_being_set_up() {
        let mut interface = interface();
        let mut world = trading();
        let at = m2_core::Point::new(0, 0);
        let entity = crate::play::preview_entity(0, 0, at, Millis(0));
        world.me = Some(m2_core::Me {
            vid: entity.vid,
            name: "Alice".to_owned(),
            class: 0,
            empire: Empire::Shinsoo,
            position: (0, 0, 0),
        });
        world.entities.insert(entity.vid, entity);
        interface.follow(Progress::Playing, &world);
        for close in [ids::STALL_CLOSE, ids::STALL_CANCEL, ""] {
            interface.on_event(&Event::StallSetUp { slot: 7 });
            type_text(&mut interface, "Wares");
            click(&mut interface, ids::STALL_NAME_OK);
            interface.follow(Progress::Playing, &world);
            assert!(interface.ui.is_visible(ids::STALL));
            if close.is_empty() {
                // The question for a price first, then the shop.
                right_click_cell(&mut interface, ids::INVENTORY_BAG, 6);
                interface.follow(Progress::Playing, &world);
                assert!(interface.ui.is_visible(ids::AMOUNT));
                press(&mut interface, NamedKey::Escape);
                interface.take_actions();
                interface.follow(Progress::Playing, &world);
                assert!(!interface.ui.is_visible(ids::AMOUNT));
                assert!(interface.ui.is_visible(ids::STALL));
                press(&mut interface, NamedKey::Escape);
                interface.take_actions();
            } else {
                click(&mut interface, close);
            }
            interface.follow(Progress::Playing, &world);
            assert!(!interface.ui.is_visible(ids::STALL), "{close:?}");
            assert!(interface.ui.is_visible(ids::INVENTORY));
        }
        for close in [ids::STALL_NAME_CLOSE, ids::STALL_NAME_CANCEL] {
            interface.on_event(&Event::StallSetUp { slot: 7 });
            click(&mut interface, close);
            assert!(!interface.ui.is_visible(ids::STALL_NAME));
        }
    }

    #[test]
    fn windows_move_and_stay_where_they_were_put() {
        let mut interface = interface();
        let world = World::default();
        interface.follow(Progress::Playing, &world);
        type_text(&mut interface, "i");
        interface.ui.layout(1280.0, 800.0);
        let home = interface.ui.rect(ids::INVENTORY).unwrap();
        // By its title bar.
        interface.ui.pointer_moved(home.x + 40.0, home.y + 15.0);
        assert!(interface.ui.press());
        interface.ui.pointer_moved(340.0, 65.0);
        interface.ui.release();
        assert!(interface.take_actions().is_empty());
        let moved = Rect {
            x: 300.0,
            y: 50.0,
            ..home
        };
        // Closed and opened again, and in the next game: still there.
        type_text(&mut interface, "i");
        type_text(&mut interface, "i");
        interface.ui.layout(1280.0, 800.0);
        assert_eq!(interface.ui.rect(ids::INVENTORY), Some(moved));
        interface.follow(Progress::Offline, &world);
        interface.follow(Progress::Playing, &world);
        type_text(&mut interface, "i");
        interface.ui.layout(1280.0, 800.0);
        assert_eq!(interface.ui.rect(ids::INVENTORY), Some(moved));
        // The taskbar and the minimap don't move.
        for id in [ids::TASKBAR, ids::MINIMAP] {
            let there = interface.ui.rect(id).unwrap();
            interface
                .ui
                .pointer_moved(there.x + 1.0, there.bottom() - 2.0);
            interface.ui.press();
            interface.ui.pointer_moved(500.0, 300.0);
            interface.ui.release();
            interface.ui.layout(1280.0, 800.0);
            assert_eq!(interface.ui.rect(id), Some(there), "{id}");
        }
    }

    #[test]
    fn a_click_is_a_shift_click_by_when_it_was_made() {
        let mut interface = interface();
        let world = trading();
        interface.follow(Progress::Playing, &world);
        type_text(&mut interface, "i");
        interface.follow(Progress::Playing, &world);
        // Shift goes down after the click, before the frame that sees it:
        // the stack is picked up.
        interface.ui.layout(1280.0, 800.0);
        let bag = interface.ui.rect(ids::INVENTORY_BAG).unwrap();
        interface.ui.pointer_moved(bag.x + 48.0, bag.y + 48.0);
        interface.ui.press();
        interface.ui.release();
        interface.set_modifiers(false, true);
        assert!(interface.take_actions().is_empty());
        assert!(!interface.ui.is_visible(ids::AMOUNT));
        interface.follow(Progress::Playing, &world);
        assert_eq!(interface.ui.held().map(|held| held.count), Some(40));
        // What such a click asked for is not lost.
        interface.set_modifiers(false, false);
        interface.ui.pointer_moved(bag.x + 16.0, bag.y + 144.0);
        interface.ui.press();
        interface.set_modifiers(false, true);
        assert_eq!(commands(interface.take_actions()).len(), 1);
    }

    #[test]
    fn upgrades_are_heard_as_the_server_says_they_went() {
        let mut interface = interface();
        interface.follow(Progress::Playing, &World::default());
        interface.take_sounds();
        for (worked, sound) in [
            (true, InterfaceSound::Upgraded),
            (false, InterfaceSound::UpgradeFailed),
        ] {
            interface.on_event(&Event::UpgradeDone { slot: 4, worked });
            assert_eq!(interface.take_sounds(), [sound]);
        }
    }

    #[test]
    fn signing_in_and_failing_to_are_heard() {
        use InterfaceSound as Sound;
        let mut interface = interface();
        interface.follow(Progress::Connecting, &World::default());
        interface.fail("The server refused.");
        assert_eq!(interface.take_sounds(), [Sound::SignInFailed]);
        interface.fail("");
        assert!(interface.take_sounds().is_empty(), "nothing failed");
        let world = World {
            characters: vec![character(0, "Alice", 0)],
            ..World::default()
        };
        interface.follow(Progress::Choosing, &world);
        interface.follow(Progress::Choosing, &world);
        assert_eq!(interface.take_sounds(), [Sound::SignedIn]);
        // Out of the game back to the list, and a failure in it: neither.
        interface.follow(Progress::Playing, &world);
        interface.fail("The connection was lost.");
        interface.follow(Progress::Leaving, &world);
        interface.follow(Progress::Choosing, &world);
        assert!(interface.take_sounds().is_empty());
    }

    #[test]
    fn the_character_window_opens_by_key_and_from_the_taskbar() {
        let mut interface = interface();
        let mut world = World::default();
        world.points.insert(26, 3);
        interface.follow(Progress::Playing, &world);
        let open = |interface: &PlayInterface| {
            (
                interface.ui.is_visible(ids::CHARACTER),
                interface.ui.is_visible(ids::CHARACTER_STATUS),
                interface.ui.is_visible(ids::SKILLS),
            )
        };
        // C: the Character tab; K: the Skills tab; K again closes it.
        type_text(&mut interface, "c");
        assert_eq!(open(&interface), (true, true, false));
        type_text(&mut interface, "K");
        assert_eq!(open(&interface), (true, false, true));
        type_text(&mut interface, "k");
        assert!(!interface.ui.is_visible(ids::CHARACTER));
        // The taskbar's button opens it on the tab shown last.
        assert!(click(&mut interface, ids::TASKBAR_CHARACTER).is_empty());
        assert_eq!(open(&interface), (true, false, true));
        assert!(click(&mut interface, ids::CHARACTER_TAB_STATUS).is_empty());
        assert_eq!(open(&interface), (true, true, false));
        // A + spends a status point on its stat.
        interface.follow(Progress::Playing, &world);
        let actions = click(&mut interface, ids::CHARACTER_HT_UP);
        assert!(
            matches!(
                actions.as_slice(),
                [Action::Command(Command::RaiseStatus { point: 13 })]
            ),
            "{actions:?}"
        );
        // Escape closes it before it opens the menu; leaving the game too.
        assert!(press(&mut interface, NamedKey::Escape));
        assert!(!interface.ui.is_visible(ids::CHARACTER));
        assert!(!interface.ui.is_visible(ids::MENU));
        type_text(&mut interface, "c");
        interface.follow(Progress::Offline, &World::default());
        interface.follow(Progress::Playing, &World::default());
        assert!(!interface.ui.is_visible(ids::CHARACTER));
    }

    #[test]
    fn a_teachers_window_learns_and_closes() {
        let mut interface = interface();
        let mut world = World {
            me: Some(m2_core::Me {
                vid: 1,
                name: "Alice".to_owned(),
                class: 0,
                empire: m2_core::Empire::Shinsoo,
                position: (0, 0, 0),
            }),
            teacher: Some(m2_core::Teacher {
                vid: 9,
                job: 0,
                group: 1,
                level: 5,
            }),
            ..World::default()
        };
        world.points.insert(1, 5);
        interface.follow(Progress::Playing, &world);
        assert!(interface.ui.is_visible(ids::TEACHER));
        // Learn sends the teacher's vid; the group learned opens the
        // Skills tab.
        let actions = click(&mut interface, ids::TEACHER_LEARN);
        assert!(
            matches!(
                actions.as_slice(),
                [Action::Command(Command::LearnSkillGroup { vid: 9 })]
            ),
            "{actions:?}"
        );
        interface.on_event(&Event::SkillGroupChanged { group: 1 });
        assert!(interface.ui.is_visible(ids::SKILLS));
        world.skill_group = 1;
        interface.follow(Progress::Playing, &world);
        assert!(!interface.ui.is_visible(ids::TEACHER_LEARN));
        assert!(click(&mut interface, ids::TEACHER_LEARN).is_empty());
        // The X and Escape close it, Escape before the character window.
        let actions = click(&mut interface, ids::TEACHER_CLOSE);
        assert!(
            matches!(actions.as_slice(), [Action::Command(Command::CloseTeacher)]),
            "{actions:?}"
        );
        assert!(press(&mut interface, NamedKey::Escape));
        let actions = std::mem::take(&mut interface.actions);
        assert!(
            matches!(actions.as_slice(), [Action::Command(Command::CloseTeacher)]),
            "{actions:?}"
        );
        assert!(interface.ui.is_visible(ids::CHARACTER));
        // The session forgets it: the window goes.
        world.teacher = None;
        interface.follow(Progress::Playing, &world);
        assert!(!interface.ui.is_visible(ids::TEACHER));
    }

    #[test]
    fn a_soul_stones_window_trains_and_closes() {
        let mut interface = interface();
        let mut world = World {
            skill_choice: Some(m2_core::SkillChoice {
                slot: 3,
                skills: vec![1, 2],
            }),
            ..World::default()
        };
        interface.follow(Progress::Playing, &world);
        assert!(interface.ui.is_visible(ids::CHOOSE_SKILL));
        // Train sends the row's skill.
        let actions = click(&mut interface, ids::CHOOSE_SKILL_TRAIN[1]);
        assert!(
            matches!(
                actions.as_slice(),
                [Action::Command(Command::TrainSkill { skill: 2 })]
            ),
            "{actions:?}"
        );
        assert!(click(&mut interface, ids::CHOOSE_SKILL_TRAIN[2]).is_empty());
        // The X and Escape close it.
        let actions = click(&mut interface, ids::CHOOSE_SKILL_CLOSE);
        assert!(
            matches!(
                actions.as_slice(),
                [Action::Command(Command::CloseSkillChoice)]
            ),
            "{actions:?}"
        );
        assert!(press(&mut interface, NamedKey::Escape));
        let actions = std::mem::take(&mut interface.actions);
        assert!(
            matches!(
                actions.as_slice(),
                [Action::Command(Command::CloseSkillChoice)]
            ),
            "{actions:?}"
        );
        // The session forgets it: the window goes.
        world.skill_choice = None;
        interface.follow(Progress::Playing, &world);
        assert!(!interface.ui.is_visible(ids::CHOOSE_SKILL));
    }

    #[test]
    fn the_game_menu_keeps_settings_changes_character_logs_out_and_quits() {
        let mut interface = interface();
        interface.set_settings(Settings::default());
        let world = World {
            selected: Some(1),
            characters: vec![character(0, "Alice", 0), character(1, "Bob", 3)],
            ..World::default()
        };
        interface.follow(Progress::Playing, &world);
        // The taskbar's gears open the menu, as Escape does.
        assert!(click(&mut interface, ids::TASKBAR_SYSTEM).is_empty());
        assert!(interface.ui.is_visible(ids::MENU));

        // Settings: the menu gives way to it.
        assert!(click(&mut interface, ids::MENU_SETTINGS).is_empty());
        assert!(!interface.ui.is_visible(ids::MENU));
        assert!(interface.ui.is_visible(ids::SETTINGS));
        let text = |interface: &PlayInterface, id| interface.ui.text(id).unwrap_or("").to_owned();
        assert_eq!(text(&interface, ids::SETTINGS_MUSIC_VALUE), "50%");
        // The music's slider pressed at its left end: silent.
        let music = interface.ui.rect(ids::SETTINGS_MUSIC).unwrap();
        interface.ui.pointer_moved(music.x, music.y + music.h / 2.0);
        interface.ui.press();
        interface.ui.release();
        let actions = interface.take_actions();
        assert!(
            matches!(actions.as_slice(), [Action::Settings(s)] if s.music == 0.0 && s.sounds == 1.0),
            "{actions:?}"
        );
        assert_eq!(text(&interface, ids::SETTINGS_MUSIC_VALUE), "0%");
        let actions = click(&mut interface, ids::SETTINGS_MUTE);
        assert!(
            matches!(actions.as_slice(), [Action::Settings(s)] if s.mute),
            "{actions:?}"
        );
        assert_eq!(text(&interface, ids::SETTINGS_MUTE), "On");
        let actions = click(&mut interface, ids::SETTINGS_SIZE_UP);
        assert!(
            matches!(actions.as_slice(), [Action::Settings(s)] if s.interface == 1.1),
            "{actions:?}"
        );
        assert_eq!(text(&interface, ids::SETTINGS_SIZE_VALUE), "110%");
        assert_eq!(text(&interface, ids::SETTINGS_NAMES), "On");
        let actions = click(&mut interface, ids::SETTINGS_NAMES);
        assert!(
            matches!(actions.as_slice(), [Action::Settings(s)] if !s.names),
            "{actions:?}"
        );
        assert_eq!(text(&interface, ids::SETTINGS_NAMES), "Off");
        // Each kind of request refused has its button, held down while on.
        let all = Refusals {
            trades: true,
            invitations: true,
            joining: true,
            friends: true,
            whispers: true,
            emotes: true,
            guilds: true,
        };
        let mut bits = 0;
        for (bit, button) in ids::SETTINGS_REFUSE.into_iter().enumerate() {
            bits |= 1 << bit;
            let actions = click(&mut interface, button);
            assert!(
                matches!(actions.as_slice(), [Action::Settings(s)] if s.refusals.to_wire() == bits),
                "{actions:?}"
            );
            assert!(is_held_down(&interface, button));
        }
        let actions = click(&mut interface, ids::SETTINGS_REFUSE[4]);
        let whispers_again = Refusals {
            whispers: false,
            ..all
        };
        assert!(
            matches!(actions.as_slice(), [Action::Settings(s)] if s.refusals == whispers_again),
            "{actions:?}"
        );
        assert!(!is_held_down(&interface, ids::SETTINGS_REFUSE[4]));
        // Back goes back to the menu; Escape closes it.
        assert!(click(&mut interface, ids::SETTINGS_BACK).is_empty());
        assert!(interface.ui.is_visible(ids::MENU));
        assert!(press(&mut interface, NamedKey::Escape));
        assert!(!interface.ui.is_visible(ids::MENU));

        // Change character: the select screen at once, showing the one just
        // left, its buttons waiting for the list.
        press(&mut interface, NamedKey::Escape);
        let actions = click(&mut interface, ids::MENU_CHARACTERS);
        assert!(
            matches!(
                actions.as_slice(),
                [Action::Command(Command::ChangeCharacter)]
            ),
            "{actions:?}"
        );
        assert!(!interface.ui.is_visible(ids::MENU));
        interface.follow(Progress::Leaving, &world);
        assert_eq!(interface.screen(), Screen::Select);
        assert_eq!(text(&interface, ids::SELECT_STATUS), "Leaving the game...");
        assert_eq!(text(&interface, ids::SELECT_NAME), "Bob");
        interface.clicked(ids::SELECT_PLAY);
        assert!(
            interface.take_actions().is_empty(),
            "the list is not here yet"
        );
        let back = World {
            selected: None,
            ..world.clone()
        };
        interface.follow(Progress::Choosing, &back);
        assert_eq!(text(&interface, ids::SELECT_STATUS), "");
        assert_eq!(text(&interface, ids::SELECT_NAME), "Bob");

        // Log out, and quit.
        interface.follow(Progress::Playing, &world);
        press(&mut interface, NamedKey::Escape);
        let actions = click(&mut interface, ids::MENU_LOGOUT);
        assert!(matches!(actions.as_slice(), [Action::Back]), "{actions:?}");
        press(&mut interface, NamedKey::Escape);
        let actions = click(&mut interface, ids::MENU_QUIT);
        assert!(matches!(actions.as_slice(), [Action::Quit]), "{actions:?}");
    }

    #[test]
    fn the_restart_window_comes_with_our_death_and_sends_the_choice() {
        use m2_core::{Entity, EntityKind, Me, Millis, MoveKind, Point, Track};
        let mut interface = interface();
        let mut world = World {
            me: Some(Me {
                vid: 1,
                name: "Alice".to_owned(),
                class: 3,
                empire: Empire::Shinsoo,
                position: (0, 0, 0),
            }),
            ..World::default()
        };
        let me = Entity {
            vid: 1,
            kind: EntityKind::Player,
            race: 3,
            track: Track::still(Point::new(0, 0), Millis(0)),
            angle: 0,
            z: 0,
            action: MoveKind::Wait,
            argument: 0,
            move_speed: 100,
            attack_speed: 100,
            state: 0,
            affects: 0,
            parts: [0; 4],
            dead: true,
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
        world.entities.insert(1, me);
        interface.follow(Progress::Playing, &world);
        assert!(interface.ui.is_visible(ids::RESTART));
        interface.ui.draw(1024.0, 768.0);
        for (button, town) in [(ids::RESTART_HERE, false), (ids::RESTART_TOWN, true)] {
            let rect = interface.ui.rect(button).unwrap();
            interface
                .ui
                .pointer_moved(rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);
            assert!(interface.ui.press());
            interface.ui.release();
            let actions = interface.take_actions();
            assert!(
                matches!(actions.as_slice(), [Action::Command(Command::Restart { town: t })] if *t == town),
                "{actions:?}"
            );
        }
        // Back alive, it goes; leaving the game hides it.
        world.entities.get_mut(&1).unwrap().dead = false;
        interface.follow(Progress::Playing, &world);
        assert!(!interface.ui.is_visible(ids::RESTART));
        world.entities.get_mut(&1).unwrap().dead = true;
        interface.follow(Progress::Playing, &world);
        interface.follow(Progress::Offline, &World::default());
        assert!(!interface.ui.is_visible(ids::RESTART));
    }

    #[test]
    fn failures_read_as_sentences() {
        let refused = |reason| SessionError::LoginRejected {
            server: m2_core::ServerKind::Auth,
            reason,
        };
        assert_eq!(
            failure_text(&refused(LoginRefusal::InGame)),
            "The account is in the game already."
        );
        assert_eq!(
            failure_text(&refused(LoginRefusal::Other(9))),
            "The server refused the login (reason 9)."
        );
        let old = SessionError::Refused {
            server: m2_core::ServerKind::Auth,
            refusal: Refusal::Version {
                oldest: 2,
                newest: 3,
            },
            text: "update at example.org\n".to_owned(),
        };
        assert_eq!(
            failure_text(&old),
            "The server speaks another version of openm2. Update at example.org?."
        );
        let closed = SessionError::Disconnected {
            server: m2_core::ServerKind::Game,
            stage: m2_core::Stage::Joining,
            reason: "peer closed".to_owned(),
        };
        assert_eq!(
            failure_text(&closed),
            "The game connection closed while joining the game server: peer closed."
        );
    }
}
