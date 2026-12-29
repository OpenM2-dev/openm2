//! An agent's steps, a line of text each: what it does with the pointer and
//! the keys, as a player would; errands our character runs (a walk, a
//! fight); a few things asked straight of the session; and waiting. The
//! list is `docs/specs/agent.md`'s, "Steps".

use std::fmt;

/// The longest text a step types or says, in bytes: a chat line's most.
const MOST_TEXT: usize = 512;
/// The longest a step may hold a key or wait, in seconds.
const MOST_SECONDS: f64 = 600.0;
/// The farthest a walk goes, in metres.
const MOST_METRES: f64 = 10_000.0;

/// Something to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    /// The pointer moved somewhere, and left there: what it shows a tooltip
    /// for tells it.
    Point(Target),
    /// A click, with the right button if `right`.
    Click {
        /// Where.
        at: Target,
        /// The right button.
        right: bool,
        /// Shift is held.
        shift: bool,
    },
    /// The main button pressed at one place and let go of at another.
    Drag {
        /// Where it goes down.
        from: Target,
        /// Where it comes up.
        to: Target,
    },
    /// The wheel turned this many notches, away from the player if positive.
    Wheel(f32),
    /// A slider pressed at a value, 0 to 1.
    Set {
        /// The slider.
        id: String,
        /// The value.
        value: f32,
    },
    /// A field clicked, and its text replaced.
    Fill {
        /// The field.
        id: String,
        /// Its new text; may be empty.
        text: String,
    },
    /// Text typed into the field that has the keyboard, after what is there.
    Type(String),
    /// A key pressed and let go of.
    Key(Press),
    /// A key held for some seconds.
    Hold(Press, f64),
    /// A line said in the chat; `/…` is a command.
    Say(String),
    /// The camera turned and moved, what is given of it: degrees around our
    /// character, degrees up, metres away.
    Camera {
        /// Degrees around our character; 0 looks north.
        yaw: Option<f32>,
        /// Degrees up from the ground.
        pitch: Option<f32>,
        /// Metres from our character.
        distance: Option<f32>,
    },
    /// Our character walked by this many metres east and south.
    Walk(f64, f64),
    /// Our character walked to a place of the map, in metres from its north
    /// west corner.
    Goto(f64, f64),
    /// Fought until it is dead.
    Attack(Who),
    /// Walked up to and talked to.
    Talk(Who),
    /// An item on the ground walked up to and picked up.
    PickUp(Who),
    /// Made the target.
    Target(Who),
    /// A skill used, at someone or at the target.
    Skill(u8, Option<Who>),
    /// The item in a slot used: put on, taken off, drunk.
    Use(u16),
    /// The item in a slot of the bag dropped, the whole stack.
    Drop(u16),
    /// A place of the open shop bought.
    Buy(u8),
    /// The item in a slot of the bag sold to the open shop.
    Sell(u16),
    /// Back to life, in town or where our character fell.
    Restart {
        /// In town.
        town: bool,
    },
    /// Waiting until something is so, at most this many seconds.
    Wait(Until, f64),
}

/// A place on the screen.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    /// A widget, or a cell of its slots.
    Widget {
        /// Its id.
        id: String,
        /// The cell.
        cell: Option<usize>,
    },
    /// Pixels from the top left corner.
    Pixel(f32, f32),
    /// The ground this many metres east and south of our character.
    Ground(f64, f64),
}

/// Whom or what an errand is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Who {
    /// The one of this number, as the state lists it.
    Number(u32),
    /// The nearest that will do.
    Nearest,
}

/// A key, with Shift held or not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Press {
    /// Its name, lowercase (`enter`, `f1`), or the character it types.
    pub key: String,
    /// Shift is held.
    pub shift: bool,
}

/// What a wait waits for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Until {
    /// Nothing but the time.
    Time,
    /// This screen: `login`, `select`, `create`, `loading` or `game`; or any
    /// of several, `|` between them.
    Screen(String),
    /// A widget or a window shown.
    Shown(String),
    /// A widget or a window not shown.
    Hidden(String),
    /// These words in what is new, since the agent was last told.
    Words(String),
    /// Someone or something no longer near, or dead.
    Gone(u32),
    /// The player gives the game back.
    Player,
}

/// The keys a step may press by name; a character is a key too.
pub(crate) const KEYS: [&str; 24] = [
    "enter",
    "escape",
    "tab",
    "space",
    "backspace",
    "delete",
    "left",
    "right",
    "up",
    "down",
    "home",
    "end",
    "f1",
    "f2",
    "f3",
    "f4",
    "f5",
    "f6",
    "f7",
    "f8",
    "f9",
    "f10",
    "f11",
    "f12",
];

/// The screens a wait may name.
pub(crate) const SCREENS: [&str; 5] = ["login", "select", "create", "loading", "game"];

/// How long a wait waits when it doesn't say, in seconds.
const WAIT: f64 = 30.0;

impl Step {
    /// Reads a step from its line. The error says what it should be.
    pub fn parse(line: &str) -> Result<Self, String> {
        let line = line.trim();
        let (verb, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        let rest = rest.trim();
        let words: Vec<&str> = rest.split_whitespace().collect();
        let wrong = |usage: &str| Err(format!("`{line}`: it is `{usage}`"));
        let step = match verb {
            "point" => match target(&words) {
                Some((at, [])) => Self::Point(at),
                _ => return wrong("point ID [CELL]"),
            },
            "click" | "rclick" => {
                let (words, shift) = match words[..] {
                    [ref place @ .., "shift"] if !place.is_empty() => (place, true),
                    ref place => (place, false),
                };
                match target(words) {
                    Some((at, [])) => Self::Click {
                        at,
                        right: verb == "rclick",
                        shift,
                    },
                    _ => {
                        return wrong(
                            "click ID [CELL], click X,Y or click ground EAST,SOUTH, `shift` after it with Shift held",
                        );
                    }
                }
            }
            "drag" => {
                let mut halves = words.split(|word| *word == "to");
                let (from, to) = (halves.next(), halves.next());
                match (from.and_then(target), to.and_then(target), halves.next()) {
                    (Some((from, [])), Some((to, [])), None) => Self::Drag { from, to },
                    _ => return wrong("drag ID [CELL] to ID [CELL]"),
                }
            }
            "wheel" => match words[..] {
                [notches] => match number(notches, 100.0) {
                    Some(notches) => Self::Wheel(notches as f32),
                    None => return wrong("wheel NOTCHES"),
                },
                _ => return wrong("wheel NOTCHES"),
            },
            "set" => match words[..] {
                [id, value] => match number(value, 1.0).filter(|value| *value >= 0.0) {
                    Some(value) => Self::Set {
                        id: id.to_owned(),
                        value: value as f32,
                    },
                    None => return wrong("set SLIDER VALUE, the value from 0 to 1"),
                },
                _ => return wrong("set SLIDER VALUE, the value from 0 to 1"),
            },
            "fill" => {
                let (id, text) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
                let text = text.trim();
                if id.is_empty() || text.len() > MOST_TEXT || text.chars().any(char::is_control) {
                    return wrong("fill FIELD TEXT");
                }
                Self::Fill {
                    id: id.to_owned(),
                    text: text.to_owned(),
                }
            }
            "type" | "say" => {
                if rest.is_empty() || rest.len() > MOST_TEXT || rest.chars().any(char::is_control) {
                    return Err(format!(
                        "`{verb}` takes 1 to {MOST_TEXT} bytes of text, without control characters"
                    ));
                }
                if verb == "type" {
                    Self::Type(rest.to_owned())
                } else {
                    Self::Say(rest.to_owned())
                }
            }
            "key" => match words[..] {
                [key] => Self::Key(press(key)?),
                _ => return wrong("key KEY"),
            },
            "hold" => match words[..] {
                [key, time] => match seconds(time) {
                    Some(time) => Self::Hold(press(key)?, time),
                    None => return wrong("hold KEY SECONDS"),
                },
                _ => return wrong("hold KEY SECONDS"),
            },
            "camera" => camera(&words).ok_or_else(|| {
                format!("`{line}`: it is `camera yaw=DEGREES pitch=DEGREES distance=METRES`, one or more of them")
            })?,
            "walk" | "goto" => match words[..] {
                [place] => match pair(place, MOST_METRES) {
                    Some((x, y)) if verb == "walk" => Self::Walk(x, y),
                    Some((x, y)) => Self::Goto(x, y),
                    None => return wrong("walk EAST,SOUTH or goto X,Y, in metres"),
                },
                _ => return wrong("walk EAST,SOUTH or goto X,Y, in metres"),
            },
            "attack" | "talk" | "pickup" | "target" => {
                let Some(who) = who(&words) else {
                    return wrong(&format!("{verb} NUMBER or {verb} nearest"));
                };
                match verb {
                    "attack" => Self::Attack(who),
                    "talk" => Self::Talk(who),
                    "pickup" => Self::PickUp(who),
                    _ => Self::Target(who),
                }
            }
            "skill" => match &words[..] {
                [skill, at @ ..] => match (skill.parse(), at, who(at)) {
                    (Ok(skill), [], _) => Self::Skill(skill, None),
                    (Ok(skill), _, Some(who)) => Self::Skill(skill, Some(who)),
                    _ => return wrong("skill SKILL [NUMBER or nearest]"),
                },
                _ => return wrong("skill SKILL [NUMBER or nearest]"),
            },
            "use" | "drop" | "sell" => match words[..] {
                [slot] => match (slot.parse(), verb) {
                    (Ok(slot), "use") => Self::Use(slot),
                    (Ok(slot), "drop") => Self::Drop(slot),
                    (Ok(slot), _) => Self::Sell(slot),
                    _ => return wrong(&format!("{verb} SLOT")),
                },
                _ => return wrong(&format!("{verb} SLOT")),
            },
            "buy" => match words[..] {
                [place] => match place.parse() {
                    Ok(place) => Self::Buy(place),
                    Err(_) => return wrong("buy PLACE"),
                },
                _ => return wrong("buy PLACE"),
            },
            "restart" => match words[..] {
                ["here"] | [] => Self::Restart { town: false },
                ["town"] => Self::Restart { town: true },
                _ => return wrong("restart here or restart town"),
            },
            "wait" => wait(rest).ok_or_else(|| {
                format!(
                    "`{line}`: it is `wait SECONDS`, or `wait` with one of screen=SCREEN, shown=ID, hidden=ID, gone=NUMBER, player or words=TEXT, then the most seconds (words= takes the rest of the line)"
                )
            })?,
            _ => {
                return Err(format!(
                    "`{verb}` is no step: there are click, rclick, point, drag, wheel, set, fill, type, key, hold, say, camera, walk, goto, attack, talk, pickup, target, skill, use, drop, buy, sell, restart and wait"
                ));
            }
        };
        Ok(step)
    }
}

/// A place on the screen, from the first words, and the words after it.
fn target<'a, 'w>(words: &'a [&'w str]) -> Option<(Target, &'a [&'w str])> {
    match words {
        ["ground", place, rest @ ..] => {
            let (x, y) = pair(place, MOST_METRES)?;
            Some((Target::Ground(x, y), rest))
        }
        [first, rest @ ..] if first.contains(',') => {
            let (x, y) =
                pair(first, f64::from(u16::MAX)).filter(|(x, y)| *x >= 0.0 && *y >= 0.0)?;
            Some((Target::Pixel(x as f32, y as f32), rest))
        }
        [id, rest @ ..] => {
            let id = (*id).to_owned();
            match rest {
                [cell, rest @ ..] => {
                    let cell = Some(cell.parse().ok()?);
                    Some((Target::Widget { id, cell }, rest))
                }
                [] => Some((Target::Widget { id, cell: None }, rest)),
            }
        }
        [] => None,
    }
}

fn who(words: &[&str]) -> Option<Who> {
    match words {
        ["nearest"] => Some(Who::Nearest),
        [number] => number.parse().ok().map(Who::Number),
        _ => None,
    }
}

/// A finite number from −`most` to `most`.
fn number(text: &str, most: f64) -> Option<f64> {
    text.parse::<f64>()
        .ok()
        .filter(|n| n.is_finite() && n.abs() <= most)
}

fn seconds(text: &str) -> Option<f64> {
    number(text, MOST_SECONDS).filter(|n| *n >= 0.0)
}

/// `X,Y`.
fn pair(text: &str, most: f64) -> Option<(f64, f64)> {
    let (x, y) = text.split_once(',')?;
    Some((number(x, most)?, number(y, most)?))
}

/// `KEY` or `shift+KEY`.
fn press(text: &str) -> Result<Press, String> {
    let (shift, key) = match text.strip_prefix("shift+") {
        Some(key) => (true, key),
        None => (false, text),
    };
    let named = key.to_ascii_lowercase();
    let named = if named == "esc" {
        "escape"
    } else {
        named.as_str()
    };
    if KEYS.contains(&named) {
        return Ok(Press {
            key: named.to_owned(),
            shift,
        });
    }
    let mut letters = key.chars();
    match (letters.next(), letters.next()) {
        (Some(letter), None) if !letter.is_control() => Ok(Press {
            key: letter.to_string(),
            shift,
        }),
        _ => Err(format!(
            "`{key}` is no key: a character, or one of {}",
            KEYS.join(", ")
        )),
    }
}

fn camera(words: &[&str]) -> Option<Step> {
    let (mut yaw, mut pitch, mut distance) = (None, None, None);
    for word in words {
        let (name, value) = word.split_once('=')?;
        let value = number(value, 1_000.0)? as f32;
        match name {
            "yaw" => yaw = Some(value),
            "pitch" => pitch = Some(value),
            "distance" if value > 0.0 => distance = Some(value),
            _ => return None,
        }
    }
    (!words.is_empty()).then_some(Step::Camera {
        yaw,
        pitch,
        distance,
    })
}

fn wait(rest: &str) -> Option<Step> {
    // Words may have spaces: they take the line.
    if let Some(words) = rest.strip_prefix("words=") {
        return (!words.is_empty()).then(|| Step::Wait(Until::Words(words.to_owned()), WAIT));
    }
    let mut words = rest.split_whitespace();
    let first = words.next()?;
    let most = words.next();
    if words.next().is_some() {
        return None;
    }
    let until = match first.split_once('=') {
        Some(("screen", screens)) if screens.split('|').all(|s| SCREENS.contains(&s)) => {
            Until::Screen(screens.to_owned())
        }
        Some(("shown", id)) if !id.is_empty() => Until::Shown(id.to_owned()),
        Some(("hidden", id)) if !id.is_empty() => Until::Hidden(id.to_owned()),
        Some(("gone", vid)) => Until::Gone(vid.parse().ok()?),
        Some(_) => return None,
        None if first == "player" => Until::Player,
        None => {
            return match most {
                None => Some(Step::Wait(Until::Time, seconds(first)?)),
                Some(_) => None,
            };
        }
    };
    let most = most.map_or(Some(WAIT), seconds)?;
    Some(Step::Wait(until, most))
}

impl fmt::Display for Press {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let shift = if self.shift { "shift+" } else { "" };
        write!(f, "{shift}{}", self.key)
    }
}

impl fmt::Display for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Widget { id, cell: None } => f.write_str(id),
            Self::Widget {
                id,
                cell: Some(cell),
            } => write!(f, "{id} {cell}"),
            Self::Pixel(x, y) => write!(f, "{x},{y}"),
            Self::Ground(x, y) => write!(f, "ground {x},{y}"),
        }
    }
}

impl fmt::Display for Who {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Number(vid) => write!(f, "{vid}"),
            Self::Nearest => f.write_str("nearest"),
        }
    }
}

/// The step as its line, for the strip in the game's window and for saying
/// which one failed.
impl fmt::Display for Step {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Point(at) => write!(f, "point {at}"),
            Self::Click { at, right, shift } => write!(
                f,
                "{} {at}{}",
                if *right { "rclick" } else { "click" },
                if *shift { " shift" } else { "" }
            ),
            Self::Drag { from, to } => write!(f, "drag {from} to {to}"),
            Self::Wheel(notches) => write!(f, "wheel {notches}"),
            Self::Set { id, value } => write!(f, "set {id} {value}"),
            Self::Fill { id, text } if text.is_empty() => write!(f, "fill {id}"),
            Self::Fill { id, text } => write!(f, "fill {id} {text}"),
            Self::Type(text) => write!(f, "type {text}"),
            Self::Key(key) => write!(f, "key {key}"),
            Self::Hold(key, time) => write!(f, "hold {key} {time}"),
            Self::Say(text) => write!(f, "say {text}"),
            Self::Camera {
                yaw,
                pitch,
                distance,
            } => {
                f.write_str("camera")?;
                for (name, value) in [("yaw", yaw), ("pitch", pitch), ("distance", distance)] {
                    if let Some(value) = value {
                        write!(f, " {name}={value}")?;
                    }
                }
                Ok(())
            }
            Self::Walk(x, y) => write!(f, "walk {x},{y}"),
            Self::Goto(x, y) => write!(f, "goto {x},{y}"),
            Self::Attack(who) => write!(f, "attack {who}"),
            Self::Talk(who) => write!(f, "talk {who}"),
            Self::PickUp(who) => write!(f, "pickup {who}"),
            Self::Target(who) => write!(f, "target {who}"),
            Self::Skill(skill, None) => write!(f, "skill {skill}"),
            Self::Skill(skill, Some(who)) => write!(f, "skill {skill} {who}"),
            Self::Use(slot) => write!(f, "use {slot}"),
            Self::Drop(slot) => write!(f, "drop {slot}"),
            Self::Buy(place) => write!(f, "buy {place}"),
            Self::Sell(slot) => write!(f, "sell {slot}"),
            Self::Restart { town } => {
                write!(f, "restart {}", if *town { "town" } else { "here" })
            }
            Self::Wait(until, most) => match until {
                Until::Time => write!(f, "wait {most}"),
                Until::Screen(screen) => write!(f, "wait screen={screen} {most}"),
                Until::Shown(id) => write!(f, "wait shown={id} {most}"),
                Until::Hidden(id) => write!(f, "wait hidden={id} {most}"),
                Until::Words(words) => write!(f, "wait words={words}"),
                Until::Gone(vid) => write!(f, "wait gone={vid} {most}"),
                Until::Player => write!(f, "wait player {most}"),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_reads_back_from_the_line_it_shows() {
        for line in [
            "point inventory.bag 3",
            "click menu.settings",
            "rclick inventory.bag 0",
            "click 640,400",
            "click ground 3,-1.5",
            "click inventory.bag 3 shift",
            "rclick shop.close shift",
            "click 640,300 shift",
            "drag inventory.bag 3 to taskbar.quick 0",
            "drag inventory.bag 3 to ground 1,1",
            "wheel -2",
            "set settings.music 0.25",
            "fill build.count 1",
            "fill build.search Wild Dog",
            "fill build.search",
            "type Hello there",
            "key enter",
            "key f4",
            "key i",
            "key shift+2",
            "hold w 1.5",
            "say /level 30",
            "camera yaw=90 distance=8",
            "walk 3,0",
            "goto 512.5,630",
            "attack nearest",
            "attack 1042",
            "talk 7",
            "pickup nearest",
            "target 7",
            "skill 1",
            "skill 1 nearest",
            "use 93",
            "drop 2",
            "buy 0",
            "sell 4",
            "restart town",
            "restart here",
            "wait 2.5",
            "wait screen=game 60",
            "wait screen=select|create 60",
            "wait shown=shop 5",
            "wait hidden=shop 5",
            "wait gone=1042 5",
            "wait player 300",
            "wait words=not enough gold",
        ] {
            let step = Step::parse(line).unwrap_or_else(|why| panic!("{why}"));
            assert_eq!(step.to_string(), line);
        }
        assert_eq!(
            Step::parse("  wait   screen=game "),
            Ok(Step::Wait(Until::Screen("game".to_owned()), 30.0))
        );
        assert_eq!(Step::parse("key Esc"), Step::parse("key escape"));
    }

    #[test]
    fn a_line_that_is_no_step_says_what_it_should_be() {
        for (line, says) in [
            ("", "is no step"),
            ("jump", "is no step: there are click"),
            ("click", "click ID [CELL]"),
            ("click a b", "click ID [CELL]"),
            ("click a 1 2", "click ID [CELL]"),
            ("click a shift 1", "click ID [CELL]"),
            ("click -5,3", "click X,Y"),
            ("drag a 1", "drag ID [CELL] to ID [CELL]"),
            ("drag a to b to c", "drag ID [CELL] to ID [CELL]"),
            ("set a 1.5", "from 0 to 1"),
            ("set a nan", "from 0 to 1"),
            ("fill", "fill FIELD TEXT"),
            ("say", "1 to 512 bytes"),
            ("key", "key KEY"),
            ("key wat", "is no key"),
            ("hold w", "hold KEY SECONDS"),
            ("hold w 9999", "hold KEY SECONDS"),
            ("camera", "camera yaw=DEGREES"),
            ("camera roll=3", "camera yaw=DEGREES"),
            ("walk 3", "walk EAST,SOUTH"),
            ("walk 3,inf", "walk EAST,SOUTH"),
            ("attack", "attack NUMBER or attack nearest"),
            ("skill 300", "skill SKILL"),
            ("use -1", "use SLOT"),
            ("wait", "wait SECONDS"),
            ("wait screen=moon", "screen=SCREEN"),
            ("wait screen=select|moon", "screen=SCREEN"),
            ("wait 3 4", "wait SECONDS"),
        ] {
            let why = Step::parse(line).unwrap_err();
            assert!(why.contains(says), "`{line}`: {why}");
        }
        let long = format!("say {}", "a".repeat(513));
        assert!(Step::parse(&long).is_err());
    }
}
