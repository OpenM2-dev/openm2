//! What the launcher shows: its look ([`Look`], from a game's `[window]`), its
//! stages ([`Stage`]) and what each shows ([`show`]) where it is drawn
//! ([`Host`]: the desktop's window or a web page's canvas), and what a
//! click asks for ([`action`]). No GPU and no window, so it is tested as it
//! is.

use m2_ui::{Colour, Fonts, Kind, Layout, Length, Node, Skin, Skins, Ui, UiError};

use crate::{Rgb, WindowLook, share, size_text};

/// The built-in skin: flat colours only.
pub const SKIN: &str = include_str!("../ui/skin.ron");
/// The window's layout.
pub const LAYOUT: &str = include_str!("../ui/launcher.ron");
/// The image name the game's picture is drawn under.
pub const PICTURE: &str = "@picture";
/// The window's size in logical pixels.
pub const SIZE: (u32, u32) = (640, 400);

/// The name shown when the game names none.
const DEFAULT_NAME: &str = "openm2";
/// The gauge's and the main button's colour when the game names none.
const DEFAULT_ACCENT: Rgb = [61, 123, 217];
/// The colour behind everything when the game names none.
const DEFAULT_BACKGROUND: Rgb = [28, 32, 38];
/// Text on dark colours, and on light ones.
const LIGHT_TEXT: Rgb = [232, 234, 238];
const DARK_TEXT: Rgb = [24, 26, 30];
/// The most characters of a game's line shown under the status.
const MAX_LINE: usize = 90;
/// The most characters of the worlds' note, across from the status.
const MAX_NOTE: usize = 60;
/// The errors' panel: its tallest, the space around its lines, a line's
/// height and about how many characters fit across.
const ERRORS_HEIGHT: f32 = 112.0;
const ERRORS_PADDING: f32 = 12.0;
const ERRORS_LINE: f32 = 19.0;
const ERRORS_WIDTH: usize = 80;
/// The local saves' rows on a page.
pub const ROWS: usize = 4;
/// A row's height, and the room the arrows beside the rows take.
const ROW_HEIGHT: f32 = 28.0;
const ARROWS_WIDTH: f32 = 36.0;
/// The main buttons, beside Close on the desktop; in its corner on a page.
const MAIN_BUTTONS: [&str; 5] = [
    "launcher.play",
    "launcher.import",
    "launcher.retry",
    "launcher.create",
    "launcher.confirm",
];
/// The corner's place, from the bottom right.
const CORNER: (f32, f32) = (32.0, 24.0);

/// Where the screens are drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Host {
    /// The launcher's window. With `browse`, the client and keys fields
    /// have Browse buttons, for the system's own dialogs; without, the
    /// fields take the whole width, and paths are typed, pasted or dropped.
    Desktop {
        /// The fields have Browse buttons.
        browse: bool,
    },
    /// A web page's canvas. No Close (the browser's tab closes the page):
    /// the main button takes its corner. The client folder and keys file
    /// come from the browser's own pickers (Browse…), and boxes in the
    /// fields' place say what they took. The page imports and keeps the
    /// import itself: Stop while it imports, Import again on the ready
    /// screen, and Remove the import and Back while it asks for the client
    /// ([`Stage::Asking`]). Back from a failure too, as it has no Close.
    Page,
}

impl Host {
    /// The desktop's window: Browse on Windows, which has the dialogs.
    pub const DESKTOP: Self = Self::Desktop {
        browse: cfg!(windows),
    };
}

/// How the window looks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Look {
    /// The game's name: the title, and the large text without a picture.
    pub name: String,
    /// The game's picture, as a PNG file's bytes, already checked.
    pub picture: Option<Vec<u8>>,
    /// The gauge's and the main button's colour.
    pub accent: Rgb,
    /// The colour behind everything.
    pub background: Rgb,
}

impl Default for Look {
    fn default() -> Self {
        Self::new(&WindowLook::default(), None)
    }
}

impl Look {
    /// The look a game asks for (`launcher.toml`'s `[window]`, a version's
    /// `window.toml`), with its picture's bytes.
    pub fn new(settings: &WindowLook, picture: Option<Vec<u8>>) -> Self {
        Self {
            name: settings
                .name
                .clone()
                .unwrap_or_else(|| DEFAULT_NAME.to_owned()),
            picture,
            accent: settings.accent.unwrap_or(DEFAULT_ACCENT),
            background: settings.background.unwrap_or(DEFAULT_BACKGROUND),
        }
    }

    /// The background as the renderer clears with it.
    pub fn clear_colour(&self) -> [f64; 4] {
        let [r, g, b] = self.background.map(|c| f64::from(c) / 255.0);
        [r, g, b, 1.0]
    }

    /// The colour of text over the background.
    pub fn text(&self) -> Colour {
        opaque(readable_on(self.background))
    }

    /// The colour of the lesser texts.
    pub fn dim(&self) -> Colour {
        let [r, g, b, _] = self.text();
        [r, g, b, 160]
    }

    /// See-through shades over the background: darker over a dark one,
    /// and the same over a light one, but fainter.
    fn shade(&self, alpha_dark: u8, alpha_light: u8) -> Colour {
        if is_light(self.background) {
            [0, 0, 0, alpha_light]
        } else {
            [0, 0, 0, alpha_dark]
        }
    }

    /// The built-in skin in this look's colours.
    fn skins(&self) -> Result<Skins, UiError> {
        let mut skins = Skins::parse(SKIN)?;
        let text = self.text();
        let light = is_light(self.background);
        skins.text_colour = text;
        for (name, skin) in &mut skins.skins {
            match (name.as_str(), skin) {
                ("background", Skin::Colour(colour)) => *colour = opaque(self.background),
                ("gauge_slot", Skin::Colour(colour)) => {
                    *colour = if light {
                        [0, 0, 0, 30]
                    } else {
                        [255, 255, 255, 30]
                    };
                }
                ("gauge", Skin::Gauge { fallback, .. }) => *fallback = opaque(self.accent),
                (
                    "primary",
                    Skin::Button {
                        fallback,
                        text_colour,
                        ..
                    },
                ) => {
                    *fallback = opaque(self.accent);
                    *text_colour = opaque(readable_on(self.accent));
                }
                (
                    "secondary",
                    Skin::Button {
                        fallback,
                        text_colour,
                        ..
                    },
                ) => {
                    *fallback = if light {
                        [0, 0, 0, 24]
                    } else {
                        [255, 255, 255, 28]
                    };
                    *text_colour = text;
                }
                (
                    "row",
                    Skin::Button {
                        fallback,
                        text_colour,
                        ..
                    },
                ) => {
                    *fallback = if light {
                        [0, 0, 0, 14]
                    } else {
                        [255, 255, 255, 14]
                    };
                    *text_colour = text;
                }
                ("mark", Skin::Colour(colour)) => *colour = opaque(self.accent),
                ("field", Skin::Colour(colour)) => *colour = self.shade(110, 24),
                ("well", Skin::Colour(colour)) => *colour = self.shade(70, 16),
                _ => {}
            }
        }
        Ok(skins)
    }
}

/// True for a colour dark text reads better on.
fn is_light([r, g, b]: Rgb) -> bool {
    // Rec. 709's weights, on the colour as it is (gamma space).
    0.2126 * f32::from(r) + 0.7152 * f32::from(g) + 0.0722 * f32::from(b) > 150.0
}

/// Text that reads on `colour`: dark on light colours, light on dark ones.
pub fn readable_on(colour: Rgb) -> Rgb {
    if is_light(colour) {
        DARK_TEXT
    } else {
        LIGHT_TEXT
    }
}

fn opaque([r, g, b]: Rgb) -> Colour {
    [r, g, b, 255]
}

/// The window's interface in `look`, with `fonts`, as `host` draws it;
/// the picture's node shows when there is a picture, the name's otherwise.
pub fn new_ui(look: &Look, fonts: Fonts, host: Host) -> Result<Ui, UiError> {
    let mut layout = Layout::parse(LAYOUT)?;
    let nodes = &mut layout.windows;
    match host {
        Host::Desktop { browse: true } => {}
        Host::Desktop { browse: false } => {
            for id in ["launcher.browse.client", "launcher.browse.keys"] {
                change(nodes, id, &mut |node| node.hidden = true);
            }
            for id in ["launcher.client", "launcher.keys"] {
                change(nodes, id, &mut |node| {
                    node.size = (Length::Fill(0.0), Length::Px(26.0));
                });
            }
            retext(
                nodes,
                "launcher.ask.hint",
                "Type or paste the paths, or drop the folder and the file on this window.",
            );
        }
        Host::Page => {
            change(nodes, "launcher.close", &mut |node| node.hidden = true);
            for id in MAIN_BUTTONS {
                change(nodes, id, &mut |node| node.pos = CORNER);
            }
            for (field, picked) in [
                ("launcher.client", "launcher.client.picked"),
                ("launcher.keys", "launcher.keys.picked"),
            ] {
                change(nodes, field, &mut |node| node.hidden = true);
                change(nodes, picked, &mut |node| node.hidden = false);
            }
            retext(
                nodes,
                "launcher.ask.hint",
                "Chrome asks to “upload” the folder: nothing leaves this computer, and the keys are not kept.",
            );
        }
    }
    let details = (0..ROWS).map(|at| format!("launcher.save.{at}.detail"));
    let dim = [
        "launcher.detail",
        "launcher.note",
        "launcher.ask.client",
        "launcher.ask.keys",
        "launcher.ask.hint",
        "launcher.naming.hint",
        "launcher.singleplayer.line",
        "launcher.multiplayer.line",
    ]
    .map(str::to_owned);
    for id in dim.into_iter().chain(details) {
        recolour(&mut layout.windows, &id, look.dim());
    }
    let mut ui = Ui::new(look.skins()?, fonts);
    ui.add(&layout)?;
    ui.set_text("launcher.name", &look.name);
    let picture = look.picture.is_some();
    ui.set_visible("launcher.picture", picture);
    ui.set_visible("launcher.name", !picture);
    Ok(ui)
}

/// Changes the node `id` of a layout with `how`, before the interface
/// takes it.
fn change(nodes: &mut [Node], id: &str, how: &mut dyn FnMut(&mut Node)) {
    for node in nodes {
        if node.id.as_deref() == Some(id) {
            how(node);
        }
        change(&mut node.children, id, how);
    }
}

/// Gives the text node `id` its own colour.
fn recolour(nodes: &mut [Node], id: &str, new: Colour) {
    change(nodes, id, &mut |node| {
        if let Kind::Text { colour, .. } = &mut node.kind {
            *colour = Some(new);
        }
    });
}

/// Gives the text node `id` another text.
fn retext(nodes: &mut [Node], id: &str, new: &str) {
    change(nodes, id, &mut |node| {
        if let Kind::Text { text, .. } = &mut node.kind {
            new.clone_into(text);
        }
    });
}

/// Where the launcher is.
#[derive(Clone, Debug, PartialEq)]
pub enum Stage {
    /// Before anything: the install folder is taken.
    Starting,
    /// The channel is asked for its version.
    Looking,
    /// The files there are checked against the new version's.
    Checking {
        /// Files checked.
        done: usize,
        /// Files to check.
        of: usize,
    },
    /// The update is downloaded.
    Downloading {
        /// Bytes come.
        done: u64,
        /// Bytes to come.
        total: u64,
    },
    /// The new version is put in place.
    Swapping,
    /// The player's client folder and keys file are asked for.
    Asking {
        /// What was wrong with the last ones, if anything.
        problem: Option<String>,
        /// A page's browser holds an import, which Remove the import takes
        /// away.
        remove: bool,
        /// That import plays, so Back goes to the ready screen (a page's).
        back: bool,
    },
    /// The player's client is imported.
    Importing {
        /// Why.
        why: String,
        /// The importer's last line.
        line: String,
        /// Seconds since it started.
        seconds: u64,
        /// How far it has got, from 0 to 1, when the importer says (a
        /// page's import): the gauge shows it.
        share: Option<f32>,
    },
    /// The player's client folder is checked with their keys (a game that
    /// doesn't import).
    CheckingClient {
        /// Seconds since it started.
        seconds: u64,
    },
    /// The game can start: always the latest version; the one before it
    /// is offered only once something failed.
    Ready {
        /// The version, when the update said.
        version: Option<String>,
        /// What the player should know (the launcher updated itself).
        notes: Vec<String>,
        /// The version can play local saves: the player chooses
        /// Singleplayer (the saves) or Multiplayer (the servers), else
        /// there is only Play.
        saves: bool,
    },
    /// The player's worlds (local saves), to play one, make one or delete
    /// one.
    Saves {
        /// Every world, the last played first.
        rows: Vec<SaveRow>,
        /// The first row shown.
        first: usize,
        /// The one chosen, which Play plays and Delete deletes.
        selected: Option<usize>,
        /// What the player should know (a world was deleted).
        note: Option<String>,
    },
    /// A new world's name is asked for.
    Naming {
        /// What was wrong with the last one, if anything.
        problem: Option<String>,
    },
    /// Deleting a world is asked about first.
    Confirm {
        /// The world's name.
        name: String,
    },
    /// A world is made ready, then its game starts.
    Hosting {
        /// What it does, in a few words.
        step: String,
        /// The game's last line, while it imports the world.
        line: String,
        /// Seconds since it started.
        seconds: u64,
    },
    /// Playing a world failed (its import, its server or its game), or
    /// deleting it did.
    SaveFailed {
        /// What failed, in a few words.
        what: String,
        /// Why: the error, and the end of a log.
        why: Vec<String>,
    },
    /// The game is being started.
    Launching,
    /// Something failed.
    Failed {
        /// What failed, in a few words.
        what: String,
        /// Why: the error, and the end of a log.
        why: Vec<String>,
        /// The installed version can start anyway.
        play: bool,
        /// A version before it can.
        previous: bool,
    },
    /// The game stopped with an error.
    GameFailed {
        /// Its exit code, when it had one.
        code: Option<i32>,
        /// The end of `game.log`.
        lines: Vec<String>,
        /// A version before it can be played.
        previous: bool,
    },
}

/// A world's row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaveRow {
    /// Its name.
    pub name: String,
    /// Beside it: when it was last played.
    pub detail: String,
}

/// What a click (or Enter) asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Start the installed version: Play, Multiplayer, or a world's Play
    /// on the worlds' screen.
    Play,
    /// Start the version before it.
    Previous,
    /// Do again what failed.
    Retry,
    /// Import (or check) the client folder and keys file in the fields.
    Import,
    /// Pick the client folder in the system's dialog.
    BrowseClient,
    /// Pick the keys file in the system's dialog.
    BrowseKeys,
    /// Show the worlds (Singleplayer).
    Saves,
    /// Ask for a new world's name.
    NewSave,
    /// Make the world named in the field.
    Create,
    /// Ask whether to delete the world chosen.
    Delete,
    /// Delete it: the question's Delete.
    ConfirmDelete,
    /// Go back: from the worlds to the choice of Singleplayer and
    /// Multiplayer; from a new world, the question (its No) or a failure
    /// to the worlds.
    Back,
    /// Choose the world of this row of the page.
    Pick(usize),
    /// Show the rows above the page.
    Up,
    /// Show the rows below it.
    Down,
    /// Close the window, stopping what runs.
    Close,
    /// Stop the import (a page's).
    Stop,
    /// Ask for the client folder and keys file again, to import again (a
    /// page's).
    ImportAgain,
    /// Take the browser's import away (a page's).
    RemoveImport,
}

/// The buttons, and what they ask for.
const BUTTONS: [(&str, Action); 25] = [
    ("launcher.play", Action::Play),
    ("launcher.singleplayer", Action::Saves),
    ("launcher.multiplayer", Action::Play),
    ("launcher.previous", Action::Previous),
    ("launcher.retry", Action::Retry),
    ("launcher.again", Action::Retry),
    ("launcher.import", Action::Import),
    ("launcher.browse.client", Action::BrowseClient),
    ("launcher.browse.keys", Action::BrowseKeys),
    ("launcher.new", Action::NewSave),
    ("launcher.create", Action::Create),
    ("launcher.delete", Action::Delete),
    ("launcher.confirm", Action::ConfirmDelete),
    ("launcher.no", Action::Back),
    ("launcher.back", Action::Back),
    ("launcher.save.0", Action::Pick(0)),
    ("launcher.save.1", Action::Pick(1)),
    ("launcher.save.2", Action::Pick(2)),
    ("launcher.save.3", Action::Pick(3)),
    ("launcher.saves.up", Action::Up),
    ("launcher.saves.down", Action::Down),
    ("launcher.close", Action::Close),
    ("launcher.stop", Action::Stop),
    ("launcher.reimport", Action::ImportAgain),
    ("launcher.remove", Action::RemoveImport),
];

/// What clicking the node `id` asks for, if it's a button.
pub fn action(id: &str) -> Option<Action> {
    BUTTONS
        .iter()
        .find(|(button, _)| *button == id)
        .map(|(_, action)| *action)
}

/// What Enter asks for at `stage`: its main button's action. The choice
/// of Singleplayer and Multiplayer has none, and nor has the question
/// whether to delete a world: deleting takes a click.
pub fn main_action(stage: &Stage) -> Option<Action> {
    match stage {
        Stage::Ready { saves: true, .. } => None,
        Stage::Ready { .. } | Stage::GameFailed { .. } => Some(Action::Play),
        Stage::Asking { .. } => Some(Action::Import),
        Stage::Failed { play: true, .. } => Some(Action::Play),
        Stage::Failed { .. } | Stage::SaveFailed { .. } => Some(Action::Retry),
        Stage::Saves { rows, .. } if rows.is_empty() => Some(Action::NewSave),
        Stage::Saves {
            selected: Some(_), ..
        } => Some(Action::Play),
        Stage::Naming { .. } => Some(Action::Create),
        _ => None,
    }
}

/// Sets what `ui` shows for `stage` where `host` draws it. `look` colours
/// the lines of a log.
pub fn show(ui: &mut Ui, stage: &Stage, look: &Look, host: Host) {
    let page = host == Host::Page;
    for id in [
        "launcher.gauge",
        "launcher.errors",
        "launcher.ask",
        "launcher.previous",
        "launcher.again",
        "launcher.play",
        "launcher.import",
        "launcher.retry",
        "launcher.modes",
        "launcher.saves.list",
        "launcher.naming",
        "launcher.back",
        "launcher.new",
        "launcher.delete",
        "launcher.create",
        "launcher.no",
        "launcher.confirm",
        "launcher.stop",
        "launcher.reimport",
        "launcher.remove",
    ] {
        ui.set_visible(id, false);
    }
    ui.set_text("launcher.play", "Play");
    ui.set_text("launcher.note", "");
    let gauge = |ui: &mut Ui, value: Option<f32>| {
        ui.set_visible("launcher.gauge", true);
        ui.set_value("launcher.gauge", value.unwrap_or(0.0));
    };
    let (status, detail): (String, String) = match stage {
        Stage::Starting => ("Starting".to_owned(), String::new()),
        Stage::Looking => {
            gauge(ui, Some(0.0));
            ("Looking for updates".to_owned(), String::new())
        }
        Stage::Checking { done, of } => {
            gauge(ui, share(*done as u64, *of as u64));
            (
                "Checking the files you have".to_owned(),
                format!("{done} of {of} files"),
            )
        }
        Stage::Downloading { done, total } => {
            gauge(ui, share(*done, *total));
            (
                "Downloading the update".to_owned(),
                format!("{} of {}", size_text(*done), size_text(*total)),
            )
        }
        Stage::Swapping => {
            gauge(ui, Some(1.0));
            ("Installing the update".to_owned(), String::new())
        }
        Stage::Asking {
            problem,
            remove,
            back,
        } => {
            ui.set_visible("launcher.ask", true);
            ui.set_visible("launcher.import", true);
            ui.set_visible("launcher.remove", *remove);
            ui.set_visible("launcher.back", *back);
            (
                problem
                    .clone()
                    .unwrap_or_else(|| "The game plays with your own client's files".to_owned()),
                String::new(),
            )
        }
        Stage::Importing {
            why,
            line,
            seconds,
            share,
        } => {
            if share.is_some() {
                gauge(ui, *share);
            }
            ui.set_visible("launcher.stop", page);
            (
                format!("Importing your client ({why})"),
                joined(&elapsed(*seconds), &shortened(line)),
            )
        }
        Stage::CheckingClient { seconds } => (
            "Checking your client folder with your keys".to_owned(),
            joined(
                &elapsed(*seconds),
                "every file is read, which can take a few minutes",
            ),
        ),
        Stage::Ready {
            version,
            notes,
            saves,
        } => {
            // Singleplayer and Multiplayer where the version plays local
            // saves, else Play alone.
            ui.set_visible("launcher.modes", *saves);
            ui.set_visible("launcher.play", !*saves);
            ui.set_visible("launcher.reimport", page);
            let version = version
                .as_ref()
                .map(|version| format!("Version {version}"))
                .unwrap_or_default();
            let detail = std::iter::once(version.as_str())
                .chain(notes.iter().map(String::as_str))
                .filter(|part| !part.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
            ("Ready to play".to_owned(), detail)
        }
        Stage::Launching => ("Starting the game".to_owned(), String::new()),
        Stage::Saves {
            rows,
            first,
            selected,
            note,
        } => {
            ui.set_visible("launcher.back", true);
            ui.set_visible("launcher.new", true);
            ui.set_visible("launcher.delete", selected.is_some());
            ui.set_visible("launcher.play", selected.is_some());
            saves(ui, rows, *first, *selected);
            if let Some(note) = note {
                ui.set_text("launcher.note", &cut(note, MAX_NOTE));
            }
            let detail = if rows.is_empty() {
                "No worlds yet. A world is kept on this computer, where you are the game master."
                    .to_owned()
            } else {
                String::new()
            };
            ("Singleplayer".to_owned(), detail)
        }
        Stage::Naming { problem } => {
            ui.set_visible("launcher.naming", true);
            ui.set_visible("launcher.back", true);
            ui.set_visible("launcher.create", true);
            // Hidden a moment ago, which took the keyboard from it.
            ui.focus("launcher.save.name");
            (
                problem
                    .clone()
                    .unwrap_or_else(|| "Name the new world".to_owned()),
                String::new(),
            )
        }
        Stage::Confirm { name } => {
            ui.set_visible("launcher.no", true);
            ui.set_visible("launcher.confirm", true);
            (
                format!("Delete {name} for good?"),
                "Its characters go with it.".to_owned(),
            )
        }
        Stage::Hosting {
            step,
            line,
            seconds,
        } => (step.clone(), joined(&elapsed(*seconds), &shortened(line))),
        Stage::SaveFailed { what, why } => {
            errors(ui, why, look);
            ui.set_visible("launcher.retry", true);
            ui.set_visible("launcher.back", true);
            (what.clone(), String::new())
        }
        Stage::Failed {
            what,
            why,
            play,
            previous,
        } => {
            errors(ui, why, look);
            ui.set_visible("launcher.retry", !*play);
            ui.set_visible("launcher.play", *play);
            ui.set_visible("launcher.again", *play);
            ui.set_visible("launcher.previous", *previous);
            ui.set_visible("launcher.back", page && !*previous);
            (what.clone(), String::new())
        }
        Stage::GameFailed {
            code,
            lines,
            previous,
        } => {
            let why = if lines.is_empty() {
                vec!["The game wrote nothing about it.".to_owned()]
            } else {
                lines.clone()
            };
            errors(ui, &why, look);
            ui.set_visible("launcher.play", true);
            ui.set_text("launcher.play", "Play again");
            ui.set_visible("launcher.previous", *previous);
            ui.set_visible("launcher.back", page);
            let status = match code {
                Some(code) => format!("The game stopped with exit code {code}"),
                None => "The game stopped".to_owned(),
            };
            (status, String::new())
        }
    };
    ui.set_text("launcher.status", &status);
    ui.set_text("launcher.detail", &detail);
}

/// Fills the saves' rows from `first`, marking `selected`, with the
/// arrows beside them when there are more than a page.
fn saves(ui: &mut Ui, rows: &[SaveRow], first: usize, selected: Option<usize>) {
    ui.set_visible("launcher.saves.list", !rows.is_empty());
    let paged = rows.len() > ROWS;
    ui.set_visible("launcher.saves.up", paged);
    ui.set_visible("launcher.saves.down", paged);
    let room = if paged { ARROWS_WIDTH } else { 0.0 };
    for at in 0..ROWS {
        let index = first + at;
        let row = rows.get(index);
        let id = format!("launcher.row.{at}");
        ui.set_visible(&id, row.is_some());
        ui.set_size(&id, (Length::Fill(room), Length::Px(ROW_HEIGHT)));
        if let Some(row) = row {
            ui.set_text(&format!("launcher.save.{at}.name"), &row.name);
            ui.set_text(&format!("launcher.save.{at}.detail"), &row.detail);
        }
        ui.set_visible(&format!("launcher.save.{at}.mark"), selected == Some(index));
    }
}

/// The first row to show so that `selected` is on the page, from the page
/// that started at `first`, among `count` rows.
pub fn page(first: usize, selected: Option<usize>, count: usize) -> usize {
    let last_first = count.saturating_sub(ROWS);
    let first = match selected {
        Some(at) if at < first => at,
        Some(at) if at >= first + ROWS => at + 1 - ROWS,
        _ => first,
    };
    first.min(last_first)
}

/// Fills the errors' panel with `lines`, sized to about what they take.
fn errors(ui: &mut Ui, lines: &[String], look: &Look) {
    ui.set_visible("launcher.errors", true);
    ui.clear_lines("launcher.log");
    let mut rows = 0usize;
    for line in lines {
        ui.push_line("launcher.log", line, look.text());
        rows += line.chars().count().div_ceil(ERRORS_WIDTH).max(1);
    }
    let height = (ERRORS_PADDING + rows as f32 * ERRORS_LINE).min(ERRORS_HEIGHT);
    ui.set_size("launcher.errors", (Length::Fill(32.0), Length::Px(height)));
}

/// Minutes and seconds.
fn elapsed(seconds: u64) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

fn joined(a: &str, b: &str) -> String {
    match (a.is_empty(), b.is_empty()) {
        (true, _) => b.to_owned(),
        (_, true) => a.to_owned(),
        _ => format!("{a} · {b}"),
    }
}

/// A line cut to fit, with an ellipsis.
fn shortened(line: &str) -> String {
    cut(line, MAX_LINE)
}

/// `line` cut to `most` characters, with an ellipsis.
fn cut(line: &str, most: usize) -> String {
    if line.chars().count() <= most {
        return line.to_owned();
    }
    let kept: String = line.chars().take(most.saturating_sub(1)).collect();
    format!("{kept}…")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The desktop's window with Browse buttons, on any system.
    const DESKTOP: Host = Host::Desktop { browse: true };

    fn made(look: &Look) -> Ui {
        new_ui(look, Fonts::empty(), DESKTOP).unwrap()
    }

    fn shown(ui: &Ui) -> Vec<&'static str> {
        [
            "launcher.gauge",
            "launcher.errors",
            "launcher.ask",
            "launcher.previous",
            "launcher.again",
            "launcher.play",
            "launcher.import",
            "launcher.retry",
            "launcher.modes",
            "launcher.saves.list",
            "launcher.naming",
            "launcher.back",
            "launcher.new",
            "launcher.delete",
            "launcher.create",
            "launcher.no",
            "launcher.confirm",
            "launcher.stop",
            "launcher.reimport",
            "launcher.remove",
            "launcher.close",
        ]
        .into_iter()
        .filter(|id| ui.is_visible(id))
        .collect()
    }

    fn rows(count: usize) -> Vec<SaveRow> {
        (0..count)
            .map(|at| SaveRow {
                name: format!("save {at}"),
                detail: "new".to_owned(),
            })
            .collect()
    }

    #[test]
    fn every_stage_shows_its_own_nodes() {
        let look = Look::default();
        let mut ui = made(&look);
        let cases = [
            (Stage::Starting, vec!["launcher.close"], "Starting", ""),
            (
                Stage::Downloading {
                    done: 1_100_000_000,
                    total: 2_200_000_000,
                },
                vec!["launcher.gauge", "launcher.close"],
                "Downloading the update",
                "1.10 GB of 2.20 GB",
            ),
            (
                Stage::Checking { done: 3, of: 4 },
                vec!["launcher.gauge", "launcher.close"],
                "Checking the files you have",
                "3 of 4 files",
            ),
            (
                Stage::Asking {
                    problem: None,
                    remove: false,
                    back: false,
                },
                vec!["launcher.ask", "launcher.import", "launcher.close"],
                "The game plays with your own client's files",
                "",
            ),
            (
                Stage::Importing {
                    why: "no import yet".to_owned(),
                    line: "map a read".to_owned(),
                    seconds: 75,
                    share: None,
                },
                vec!["launcher.close"],
                "Importing your client (no import yet)",
                "1:15 · map a read",
            ),
            (
                Stage::Ready {
                    version: Some("1.0+abc".to_owned()),
                    notes: vec!["the launcher was updated".to_owned()],
                    saves: false,
                },
                vec!["launcher.play", "launcher.close"],
                "Ready to play",
                "Version 1.0+abc · the launcher was updated",
            ),
            (
                Stage::Ready {
                    version: None,
                    notes: Vec::new(),
                    saves: true,
                },
                vec!["launcher.modes", "launcher.close"],
                "Ready to play",
                "",
            ),
            (
                Stage::Saves {
                    rows: Vec::new(),
                    first: 0,
                    selected: None,
                    note: None,
                },
                vec!["launcher.back", "launcher.new", "launcher.close"],
                "Singleplayer",
                "No worlds yet. A world is kept on this computer, where you are the game master.",
            ),
            (
                Stage::Saves {
                    rows: rows(2),
                    first: 0,
                    selected: Some(1),
                    note: None,
                },
                vec![
                    "launcher.play",
                    "launcher.saves.list",
                    "launcher.back",
                    "launcher.new",
                    "launcher.delete",
                    "launcher.close",
                ],
                "Singleplayer",
                "",
            ),
            (
                Stage::Saves {
                    rows: Vec::new(),
                    first: 0,
                    selected: None,
                    note: Some("The world Lume is deleted".to_owned()),
                },
                vec!["launcher.back", "launcher.new", "launcher.close"],
                "Singleplayer",
                "No worlds yet. A world is kept on this computer, where you are the game master.",
            ),
            (
                Stage::Naming { problem: None },
                vec![
                    "launcher.naming",
                    "launcher.back",
                    "launcher.create",
                    "launcher.close",
                ],
                "Name the new world",
                "",
            ),
            (
                Stage::Confirm {
                    name: "Lume".to_owned(),
                },
                vec!["launcher.no", "launcher.confirm", "launcher.close"],
                "Delete Lume for good?",
                "Its characters go with it.",
            ),
            (
                Stage::Hosting {
                    step: "Starting Mine".to_owned(),
                    line: String::new(),
                    seconds: 3,
                },
                vec!["launcher.close"],
                "Starting Mine",
                "0:03",
            ),
            (
                Stage::SaveFailed {
                    what: "The world's server didn't start".to_owned(),
                    why: vec!["the save is held".to_owned()],
                },
                vec![
                    "launcher.errors",
                    "launcher.retry",
                    "launcher.back",
                    "launcher.close",
                ],
                "The world's server didn't start",
                "",
            ),
            (
                Stage::Failed {
                    what: "The update failed".to_owned(),
                    why: vec!["no connection".to_owned()],
                    play: false,
                    previous: false,
                },
                vec!["launcher.errors", "launcher.retry", "launcher.close"],
                "The update failed",
                "",
            ),
            (
                Stage::GameFailed {
                    code: Some(3),
                    lines: Vec::new(),
                    previous: false,
                },
                vec!["launcher.errors", "launcher.play", "launcher.close"],
                "The game stopped with exit code 3",
                "",
            ),
        ];
        for (stage, nodes, status, detail) in cases {
            show(&mut ui, &stage, &look, DESKTOP);
            assert_eq!(shown(&ui), nodes, "{stage:?}");
            assert_eq!(ui.text("launcher.status"), Some(status), "{stage:?}");
            assert_eq!(ui.text("launcher.detail"), Some(detail), "{stage:?}");
            // The worlds' note, across from the status, theirs only.
            let note = match &stage {
                Stage::Saves {
                    note: Some(note), ..
                } => note.as_str(),
                _ => "",
            };
            assert_eq!(ui.text("launcher.note"), Some(note), "{stage:?}");
        }
        assert_eq!(ui.text("launcher.play"), Some("Play again"));
        show(&mut ui, &Stage::Naming { problem: None }, &look, DESKTOP);
        assert_eq!(
            ui.focused(),
            Some("launcher.save.name"),
            "the name is typed at once"
        );
        assert_eq!(
            ui.lines("launcher.log"),
            ["The game wrote nothing about it."],
            "the last failure's lines only"
        );
        show(
            &mut ui,
            &Stage::Downloading { done: 1, total: 4 },
            &look,
            DESKTOP,
        );
        assert_eq!(ui.value("launcher.gauge"), Some(0.25));
    }

    #[test]
    fn a_page_has_its_own_buttons_and_no_close() {
        let look = Look::default();
        let mut ui = new_ui(&look, Fonts::empty(), Host::Page).unwrap();
        let cases = [
            (
                Stage::Asking {
                    problem: None,
                    remove: false,
                    back: false,
                },
                vec!["launcher.ask", "launcher.import"],
            ),
            (
                Stage::Asking {
                    problem: None,
                    remove: true,
                    back: true,
                },
                vec![
                    "launcher.ask",
                    "launcher.import",
                    "launcher.back",
                    "launcher.remove",
                ],
            ),
            (
                Stage::Importing {
                    why: "no import yet".to_owned(),
                    line: "models 3 of 9".to_owned(),
                    seconds: 5,
                    share: Some(0.25),
                },
                vec!["launcher.gauge", "launcher.stop"],
            ),
            (
                Stage::Ready {
                    version: None,
                    notes: Vec::new(),
                    saves: true,
                },
                vec!["launcher.modes", "launcher.reimport"],
            ),
            (
                Stage::GameFailed {
                    code: None,
                    lines: vec!["no connection".to_owned()],
                    previous: false,
                },
                vec!["launcher.errors", "launcher.play", "launcher.back"],
            ),
            (
                Stage::Failed {
                    what: "The import failed".to_owned(),
                    why: vec!["no pack folder".to_owned()],
                    play: false,
                    previous: false,
                },
                vec!["launcher.errors", "launcher.retry", "launcher.back"],
            ),
        ];
        for (stage, nodes) in cases {
            show(&mut ui, &stage, &look, Host::Page);
            assert_eq!(shown(&ui), nodes, "{stage:?}");
        }
        assert_eq!(ui.value("launcher.gauge"), Some(0.25));
        assert_eq!(action("launcher.stop"), Some(Action::Stop));
        assert_eq!(action("launcher.reimport"), Some(Action::ImportAgain));
        assert_eq!(action("launcher.remove"), Some(Action::RemoveImport));

        // The picked boxes in the fields' place, the main button in the
        // corner, and the page's hint.
        show(
            &mut ui,
            &Stage::Asking {
                problem: None,
                remove: false,
                back: false,
            },
            &look,
            Host::Page,
        );
        assert!(!ui.is_visible("launcher.client") && ui.is_visible("launcher.client.picked"));
        assert!(!ui.is_visible("launcher.keys") && ui.is_visible("launcher.keys.picked"));
        assert!(ui.is_visible("launcher.browse.client"));
        assert!(
            ui.text("launcher.ask.hint")
                .is_some_and(|hint| hint.starts_with("Chrome"))
        );
        ui.layout(SIZE.0 as f32, SIZE.1 as f32);
        let import = ui.rect("launcher.import").unwrap();
        assert_eq!((import.right(), import.bottom()), (608.0, 376.0));

        // The desktop's window keeps its fields, and its main button
        // beside Close.
        let mut ui = made(&look);
        ui.layout(SIZE.0 as f32, SIZE.1 as f32);
        assert!(ui.is_visible("launcher.close") && !ui.is_visible("launcher.client.picked"));
        assert_eq!(ui.rect("launcher.import").unwrap().right(), 500.0);
    }

    #[test]
    fn without_browse_the_fields_take_the_width() {
        let look = Look::default();
        let mut ui = new_ui(&look, Fonts::empty(), Host::Desktop { browse: false }).unwrap();
        let asking = Stage::Asking {
            problem: None,
            remove: false,
            back: false,
        };
        show(&mut ui, &asking, &look, Host::Desktop { browse: false });
        assert!(!ui.is_visible("launcher.browse.client") && !ui.is_visible("launcher.browse.keys"));
        assert!(
            ui.text("launcher.ask.hint")
                .is_some_and(|hint| hint.starts_with("Type"))
        );
        ui.layout(SIZE.0 as f32, SIZE.1 as f32);
        assert_eq!(ui.rect("launcher.client").unwrap().w, 576.0);
    }

    #[test]
    fn the_saves_rows_show_a_page_and_mark_the_one_chosen() {
        let look = Look::default();
        let mut ui = made(&look);
        let stage = |first, selected| Stage::Saves {
            rows: rows(6),
            first,
            selected,
            note: None,
        };
        show(&mut ui, &stage(2, Some(3)), &look, DESKTOP);
        assert!(ui.is_visible("launcher.saves.up") && ui.is_visible("launcher.saves.down"));
        assert_eq!(ui.text("launcher.save.0.name"), Some("save 2"));
        assert_eq!(ui.text("launcher.save.3.name"), Some("save 5"));
        let marked: Vec<bool> = (0..ROWS)
            .map(|at| ui.is_visible(&format!("launcher.save.{at}.mark")))
            .collect();
        assert_eq!(marked, [false, true, false, false]);

        show(
            &mut ui,
            &Stage::Saves {
                rows: rows(3),
                first: 0,
                selected: Some(0),
                note: None,
            },
            &look,
            DESKTOP,
        );
        assert!(!ui.is_visible("launcher.saves.up"));
        assert!(ui.is_visible("launcher.row.2") && !ui.is_visible("launcher.row.3"));

        // The page follows the one chosen.
        assert_eq!(page(0, Some(5), 6), 2);
        assert_eq!(page(2, Some(1), 6), 1);
        assert_eq!(page(2, Some(3), 6), 2);
        assert_eq!(page(5, None, 6), 2, "never past the last page");
        assert_eq!(page(3, Some(0), 2), 0);
    }

    #[test]
    fn clicks_and_enter_ask_for_actions() {
        assert_eq!(action("launcher.play"), Some(Action::Play));
        assert_eq!(action("launcher.close"), Some(Action::Close));
        assert_eq!(action("launcher.browse.client"), Some(Action::BrowseClient));
        assert_eq!(action("launcher.browse.keys"), Some(Action::BrowseKeys));
        assert_eq!(action("launcher.log"), None);
        assert_eq!(
            main_action(&Stage::Asking {
                problem: None,
                remove: false,
                back: false,
            }),
            Some(Action::Import)
        );
        assert_eq!(main_action(&Stage::Looking), None);
        let failed = Stage::Failed {
            what: String::new(),
            why: Vec::new(),
            play: true,
            previous: false,
        };
        assert_eq!(main_action(&failed), Some(Action::Play));
        let failed = Stage::Failed {
            what: String::new(),
            why: Vec::new(),
            play: false,
            previous: false,
        };
        assert_eq!(main_action(&failed), Some(Action::Retry));
        assert_eq!(action("launcher.again"), Some(Action::Retry));
        assert_eq!(action("launcher.save.2"), Some(Action::Pick(2)));
        assert_eq!(action("launcher.singleplayer"), Some(Action::Saves));
        assert_eq!(action("launcher.multiplayer"), Some(Action::Play));
        let ready = |saves| Stage::Ready {
            version: None,
            notes: Vec::new(),
            saves,
        };
        assert_eq!(main_action(&ready(false)), Some(Action::Play));
        assert_eq!(main_action(&ready(true)), None, "two choices, no default");
        let saves = |rows, selected| Stage::Saves {
            rows,
            first: 0,
            selected,
            note: None,
        };
        assert_eq!(main_action(&saves(Vec::new(), None)), Some(Action::NewSave));
        assert_eq!(main_action(&saves(rows(1), Some(0))), Some(Action::Play));
        assert_eq!(
            main_action(&Stage::Naming { problem: None }),
            Some(Action::Create)
        );
        assert_eq!(action("launcher.delete"), Some(Action::Delete));
        assert_eq!(action("launcher.confirm"), Some(Action::ConfirmDelete));
        assert_eq!(action("launcher.no"), Some(Action::Back));
        let confirm = Stage::Confirm {
            name: "Lume".to_owned(),
        };
        assert_eq!(main_action(&confirm), None, "deleting takes a click");
    }

    #[test]
    fn the_look_follows_launcher_toml() {
        let plain = Look::default();
        assert_eq!(plain.name, "openm2");
        let ui = made(&plain);
        assert!(ui.is_visible("launcher.name") && !ui.is_visible("launcher.picture"));

        let settings = WindowLook {
            name: Some("My Game".to_owned()),
            picture: None,
            accent: Some([0xdf, 0xae, 0x4f]),
            background: Some([6, 7, 9]),
        };
        let look = Look::new(&settings, Some(vec![1, 2, 3]));
        let ui = made(&look);
        assert!(ui.is_visible("launcher.picture") && !ui.is_visible("launcher.name"));
        assert_eq!(ui.text("launcher.name"), Some("My Game"));
        let skins = ui.skins();
        // Gold is light: the main button's text is dark.
        let Some(Skin::Button {
            fallback,
            text_colour,
            ..
        }) = skins.skins.get("primary")
        else {
            panic!("no primary button");
        };
        assert_eq!(*fallback, [0xdf, 0xae, 0x4f, 255]);
        assert_eq!(*text_colour, opaque(DARK_TEXT));
        assert_eq!(skins.text_colour, opaque(LIGHT_TEXT), "on near black");
        assert_eq!(look.clear_colour()[3], 1.0);
    }

    #[test]
    fn text_reads_on_any_colour() {
        assert_eq!(readable_on([255, 255, 255]), DARK_TEXT);
        assert_eq!(readable_on([0, 0, 0]), LIGHT_TEXT);
        assert_eq!(readable_on(DEFAULT_ACCENT), LIGHT_TEXT);
        assert_eq!(readable_on([0xdf, 0xae, 0x4f]), DARK_TEXT);
        assert_eq!(readable_on([0xe8, 0x18, 0x0e]), LIGHT_TEXT, "ember red");
    }

    #[test]
    fn long_lines_are_cut() {
        let long = "x".repeat(MAX_LINE + 10);
        let cut = shortened(&long);
        assert_eq!(cut.chars().count(), MAX_LINE);
        assert!(cut.ends_with('…'));
        assert_eq!(shortened("short"), "short");
        assert_eq!(elapsed(5), "0:05");
        assert_eq!(joined("", "b"), "b");
    }
}
