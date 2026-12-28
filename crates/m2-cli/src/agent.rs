//! `openm2 agent`: a coding agent plays the game (`docs/specs/agent.md`).
//! It is an MCP server on stdin and stdout ([`mcp`]), with five tools:
//! `start` begins a game on a throwaway server of this machine
//! ([`server`]), `look`, `do` and `picture` play it (`m2_client::agent`),
//! and `stop` ends it.
//!
//! Only servers of this machine: its own, or one already running here, by
//! its ports. There is no flag for another host, so that this is no bot
//! for anyone's server.
//!
//! The game runs on this program's first thread, as windows want it; a
//! second reads stdin, and answers by itself what needs no game.

mod mcp;
mod server;

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::ffi::OsString;
use std::hash::{BuildHasher as _, RandomState};
use std::io;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;

use anyhow::{Context, Result, bail};
use clap::{Args, ValueEnum as _};
use m2_client::agent::steps::{Step, Until};
use m2_client::agent::{Answer, Ask, CANCELLED, Reply, Request, Requests, run_session};
use m2_client::play::{Windows, args_from, run_for_agent};
use m2_core::NewCharacter;
use m2_net::DeviceKey;
use m2_protocol::tls::KeyPin;
use serde_json::Value;

use self::mcp::{Call, Out};
use self::server::{Hosted, Ready};
use crate::bot::{ClassArg, EmpireArg};

/// How long a game has to begin, in seconds: a map is read first.
const START: f64 = 120.0;
/// The most steps of one `do`.
const MOST_STEPS: usize = 100;

/// Arguments of `openm2 agent`.
#[derive(Debug, Args)]
pub struct AgentArgs {
    /// The asset folder the game plays with (`openm2 assets import` makes
    /// one of your client). Without it the agent plays without windows and
    /// pictures, straight on the session: enough to test a server
    #[arg(long, value_name = "DIR")]
    assets: Option<PathBuf>,
    /// The content folder of the throwaway server's world (`openm2 content
    /// import` makes one); without it, an empty world
    #[arg(long, value_name = "DIR", conflicts_with = "server_key")]
    content: Option<PathBuf>,
    /// The server's program (default: openm2-server beside this one)
    #[arg(
        long = "server-program",
        value_name = "FILE",
        conflicts_with = "server_key"
    )]
    server_program: Option<PathBuf>,
    /// Play on a server already running on this machine, by its key, in
    /// place of a throwaway one; it must take devices' keys
    /// (--key-sign-in)
    #[arg(
        long,
        value_name = "sha256:…",
        requires = "auth_port",
        requires = "game_port"
    )]
    server_key: Option<KeyPin>,
    /// With --server-key: its auth port
    #[arg(long, value_name = "PORT", requires = "server_key")]
    auth_port: Option<u16>,
    /// With --server-key: its game port
    #[arg(long, value_name = "PORT", requires = "server_key")]
    game_port: Option<u16>,
    /// The device's key file the agent signs in with (default: one of its
    /// own, gone with the game)
    #[arg(long = "device-key", value_name = "FILE")]
    device_key: Option<PathBuf>,
    /// No window: nobody watches, or can take over
    #[arg(long)]
    no_window: bool,
    /// Size of the window or of the view without one, WIDTHxHEIGHT
    #[arg(long, default_value = "1280x800", value_parser = m2_client::cli::parse_size)]
    size: (u32, u32),
    /// Play the game's sounds and music
    #[arg(long)]
    sound: bool,
    /// Use a software adapter (no GPU needed; slower)
    #[arg(long)]
    software: bool,
}

/// What `start` asks for.
#[derive(Debug, Clone, PartialEq)]
struct Start {
    /// The character to play, made first; none stops at the select screen.
    character: Option<NewCharacter>,
}

/// Runs `openm2 agent` until its client closes stdin.
pub fn run(args: AgentArgs) -> Result<ExitCode> {
    if let Some(assets) = &args.assets
        && !assets.is_dir()
    {
        bail!("--assets {}: there is no such folder", assets.display());
    }
    let out = Out::stdout();
    let (tx, calls) = mpsc::channel();
    let answers = out.clone();
    let windows = args.assets.is_some();
    thread::Builder::new()
        .name("openm2 mcp".to_owned())
        .spawn(move || mcp::read(std::io::stdin().lock(), &answers, windows, &tx))
        .context("reading stdin")?;
    let mut agent = Agent {
        args,
        out,
        calls: Rc::new(calls),
        waiting: Rc::default(),
        windows: Windows::default(),
        folder: Folder::new()?,
        games: 0,
    };
    agent.serve();
    Ok(ExitCode::SUCCESS)
}

/// A folder of this program's own in the system's place for such, gone when
/// it ends: the worlds, the agent's key and settings.
struct Folder(PathBuf);

impl Folder {
    /// Always a new one: the system's place for such may be everyone's, and
    /// what somebody put there under its name (a link, say) must not be
    /// written through. So its name can't be guessed, either.
    fn new() -> Result<Self> {
        let unguessed = RandomState::new().hash_one(std::process::id());
        let path = std::env::temp_dir().join(format!("openm2-agent-{unguessed:016x}"));
        make_private(&path).with_context(|| format!("creating {}", path.display()))?;
        Ok(Self(path))
    }
}

/// Makes the folder `path` for this user alone; fails if anything is there.
#[cfg(unix)]
fn make_private(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt as _;
    std::fs::DirBuilder::new().mode(0o700).create(path)
}

/// Makes the folder `path`; fails if anything is there. The temporary
/// folder is the user's own here.
#[cfg(not(unix))]
fn make_private(path: &Path) -> io::Result<()> {
    std::fs::create_dir(path)
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The program between games.
struct Agent {
    args: AgentArgs,
    out: Out,
    calls: Rc<Receiver<Call>>,
    /// A call that ended a game and is not carried out yet: another
    /// `start`, or stdin closed.
    waiting: Rc<RefCell<Option<Call>>>,
    windows: Windows,
    folder: Folder,
    games: u32,
}

impl Agent {
    /// Waits for calls, and plays the games they start.
    fn serve(&mut self) {
        loop {
            let waiting = self.waiting.borrow_mut().take();
            let Some(call) = waiting.or_else(|| self.calls.recv().ok()) else {
                return;
            };
            match call {
                Call::Closed => return,
                Call::Cancel(_) => {}
                Call::Tool { id, name, input } if name == "start" => {
                    let begun = start_of(&input).and_then(|start| {
                        self.play(&id, start).map_err(|error| format!("{error:#}"))
                    });
                    // The start's own reply came from the game, unless it
                    // never began.
                    if let Err(why) = begun {
                        self.out.reply(&id, Err(why));
                    }
                }
                Call::Tool { id, .. } => {
                    self.out.reply(
                        &id,
                        Err("no game is running: call `start` first".to_owned()),
                    );
                }
            }
        }
    }

    /// Plays one game, begun by the call `id`, until it ends. An error only
    /// when `id` was not answered.
    fn play(&mut self, id: &Value, start: Start) -> Result<()> {
        self.games += 1;
        let key = self
            .args
            .device_key
            .clone()
            .unwrap_or_else(|| self.folder.0.join("device-key.pem"));
        let (ready, hosted) = match (
            &self.args.server_key,
            self.args.auth_port,
            self.args.game_port,
        ) {
            (Some(pin), Some(auth), Some(game)) => {
                let ready = Ready {
                    auth,
                    game,
                    key: pin.to_string(),
                };
                (ready, None)
            }
            _ => {
                let owner = DeviceKey::load_or_create(&key)?.public_key().to_string();
                let save = self.folder.0.join(format!("world-{}", self.games));
                let hosted = Hosted::start(
                    self.args.server_program.as_deref(),
                    self.args.content.as_deref(),
                    &save,
                    &owner,
                )?;
                (hosted.ready().clone(), Some(hosted))
            }
        };
        let answered = Rc::new(Cell::new(false));
        let requests = self.requests(id, &answered, start.character.is_some());
        let flags = self.flags(&ready, &key);
        let args = args_from(&flags)?;
        let result = match (&self.args.assets, start.character) {
            (Some(_), character) => {
                let windows = (!self.args.no_window).then_some(&mut self.windows);
                run_for_agent(args, character, windows, requests)
            }
            (None, Some(character)) => run_session(args, character, requests),
            (None, None) => Err(anyhow::anyhow!(
                "without --assets there are no screens to stop at: start with a character"
            )),
        };
        if let Some(hosted) = hosted {
            hosted.stop();
        }
        match result {
            Err(error) if !answered.get() => Err(error),
            Err(error) => {
                eprintln!("error: {error:#}");
                Ok(())
            }
            Ok(()) => Ok(()),
        }
    }

    /// `play`'s flags for the server `ready` says.
    fn flags(&self, ready: &Ready, key: &Path) -> Vec<OsString> {
        let mut flags: Vec<OsString> = [
            "--host",
            server::LOCAL,
            "--auth-port",
            &ready.auth.to_string(),
            "--game-port",
            &ready.game.to_string(),
            "--server-key",
            &ready.key,
            "--provider",
            "key",
            "--size",
            &format!("{}x{}", self.args.size.0, self.args.size.1),
        ]
        .map(OsString::from)
        .into();
        flags.extend(["--device-key".into(), key.into()]);
        let settings = self.folder.0.join("settings.toml");
        flags.extend(["--settings".into(), settings.into()]);
        if let Some(assets) = &self.args.assets {
            flags.extend(["--assets".into(), assets.into()]);
        }
        if !self.args.sound {
            flags.push("--mute".into());
        }
        if self.args.software {
            flags.push("--software".into());
        }
        flags
    }

    /// What the game is asked while it runs: first, for the call `id`, to
    /// wait until it began and tell what there is; then what the client
    /// calls. `answered` is set once `id` was.
    fn requests(&self, id: &Value, answered: &Rc<Cell<bool>>, plays: bool) -> Requests {
        // A new account, as a throwaway server's always is, has no character
        // to select: it comes to making one.
        let screen = if plays { "game" } else { "select|create" };
        let until = Until::Screen(screen.to_owned());
        // The calls not answered yet, each with its number in the game: only
        // those can be taken back.
        let open: Rc<RefCell<Vec<(Value, u64)>>> = Rc::new(RefCell::new(vec![(id.clone(), 0)]));
        let mut last = 0;
        let failed: Answer = {
            let (out, id, answered) = (self.out.clone(), id.clone(), Rc::clone(answered));
            let open = Rc::clone(&open);
            Box::new(move |reply| {
                if let Err(why) = reply
                    && !answered.replace(true)
                {
                    open.borrow_mut().retain(|(other, _)| *other != id);
                    let why = if why == CANCELLED {
                        // Only the wait for it was: it runs.
                        "cancelled, but the game goes on: `look` tells how far it is, `stop` ends it"
                            .to_owned()
                    } else {
                        format!("the game did not begin: {why}")
                    };
                    out.reply(&id, Err(why));
                }
            })
        };
        let begun: Answer = {
            let (out, id, answered) = (self.out.clone(), id.clone(), Rc::clone(answered));
            let open = Rc::clone(&open);
            Box::new(move |reply| {
                if !answered.replace(true) {
                    open.borrow_mut().retain(|(other, _)| *other != id);
                    out.reply(&id, reply);
                }
            })
        };
        let mut first = VecDeque::from([
            Request {
                id: 0,
                ask: Ask::Do(vec![Step::Wait(until, START)]),
                answer: failed,
            },
            Request {
                id: 0,
                ask: Ask::Look(None),
                answer: begun,
            },
        ]);
        let (out, calls, waiting) = (
            self.out.clone(),
            Rc::clone(&self.calls),
            Rc::clone(&self.waiting),
        );
        Box::new(move || {
            if let Some(request) = first.pop_front() {
                return Some(request);
            }
            loop {
                let call = match calls.try_recv() {
                    Ok(call) => call,
                    Err(TryRecvError::Empty) => return None,
                    Err(TryRecvError::Disconnected) => Call::Closed,
                };
                let (id, name, input) = match call {
                    Call::Tool { id, name, input } if name != "start" => (id, name, input),
                    Call::Cancel(id) => {
                        let open = open.borrow();
                        match open.iter().find(|(other, _)| *other == id) {
                            Some((_, number)) => return Some(unheard(Ask::Cancel(*number))),
                            None => continue,
                        }
                    }
                    // Another game, or none: this one ends first.
                    call => {
                        *waiting.borrow_mut() = Some(call);
                        return Some(unheard(Ask::Stop));
                    }
                };
                match ask_of(&name, &input) {
                    Ok(ask) => {
                        let (out, open) = (out.clone(), Rc::clone(&open));
                        last += 1;
                        open.borrow_mut().push((id.clone(), last));
                        let answer: Answer = Box::new(move |reply| {
                            open.borrow_mut().retain(|(other, _)| *other != id);
                            out.reply(&id, reply);
                        });
                        return Some(Request {
                            id: last,
                            ask,
                            answer,
                        });
                    }
                    Err(why) => out.reply(&id, Err(why)),
                }
            }
        })
    }
}

/// A request whose reply nobody waits for.
fn unheard(ask: Ask) -> Request {
    Request {
        id: 0,
        ask,
        answer: Box::new(|_: Result<Reply, String>| {}),
    }
}

/// What a tool's call asks of the running game.
fn ask_of(name: &str, input: &Value) -> Result<Ask, String> {
    let part = |key: &str| match input.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) if !text.is_empty() => Ok(Some(text.clone())),
        Some(_) => Err(format!("`{key}` is a text")),
    };
    match name {
        "look" => Ok(Ask::Look(part("at")?)),
        "picture" => Ok(Ask::Picture(part("of")?)),
        "stop" => Ok(Ask::Stop),
        "do" => {
            let steps = input
                .get("steps")
                .and_then(Value::as_array)
                .filter(|steps| !steps.is_empty() && steps.len() <= MOST_STEPS)
                .ok_or_else(|| format!("`steps` is a list of 1 to {MOST_STEPS} texts"))?;
            // All of them read before the first is done.
            let steps: Result<Vec<Step>, String> = steps
                .iter()
                .map(|step| Step::parse(step.as_str().ok_or("a step is a text")?))
                .collect();
            Ok(Ask::Do(steps?))
        }
        _ => Err(format!("there is no tool `{name}`")),
    }
}

/// What `start`'s input asks for.
fn start_of(input: &Value) -> Result<Start, String> {
    let text = |key: &str, or: &str| match input.get(key) {
        None | Some(Value::Null) => Ok(or.to_owned()),
        Some(Value::String(text)) => Ok(text.clone()),
        Some(_) => Err(format!("`{key}` is a text")),
    };
    if text("screen", "game")? == "select" {
        return Ok(Start { character: None });
    }
    let class = text("class", "warrior-male")?;
    let class = ClassArg::from_str(&class, true).map_err(|_| {
        "`class` is warrior, ninja, sura or shaman, then -male or -female".to_owned()
    })?;
    let empire = text("empire", "shinsoo")?;
    let empire = EmpireArg::from_str(&empire, true)
        .map_err(|_| "`empire` is shinsoo, chunjo or jinno".to_owned())?;
    let name = text("name", "Agent")?;
    let character =
        NewCharacter::new(&name, class.into(), empire.into()).map_err(|why| why.to_string())?;
    Ok(Start {
        character: Some(character),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_folder_is_a_new_one_never_one_that_is_there() {
        let (one, other) = (Folder::new().unwrap(), Folder::new().unwrap());
        assert_ne!(one.0, other.0);
        let there = make_private(&one.0).unwrap_err();
        assert_eq!(there.kind(), io::ErrorKind::AlreadyExists);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&one.0).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700);
        }
        let path = one.0.clone();
        drop(one);
        assert!(!path.exists());
    }

    #[test]
    fn a_do_is_read_whole_before_any_step_is_done() {
        let asked = ask_of("do", &json!({"steps": ["walk 3,0", "wait 1"]})).unwrap();
        assert!(matches!(asked, Ask::Do(steps) if steps.len() == 2));
        let why = ask_of("do", &json!({"steps": ["walk 3,0", "fly"]})).unwrap_err();
        assert!(why.contains("`fly` is no step"), "{why}");
        for input in [
            json!({}),
            json!({"steps": []}),
            json!({"steps": "walk 3,0"}),
        ] {
            let why = ask_of("do", &input).unwrap_err();
            assert!(why.contains("a list of 1 to 100"), "{why}");
        }
    }

    #[test]
    fn a_start_makes_a_character_unless_it_stops_at_the_select_screen() {
        let start = start_of(&json!({})).unwrap();
        assert!(start.character.is_some());
        let none = start_of(&json!({"screen": "select"})).unwrap();
        assert_eq!(none.character, None);
        for (input, says) in [
            (json!({"class": "baker"}), "`class` is"),
            (json!({"empire": "rome"}), "`empire` is"),
            (json!({"name": "not a name"}), "name"),
            (json!({"name": 3}), "is a text"),
        ] {
            let why = start_of(&input).unwrap_err();
            assert!(why.contains(says), "{why}");
        }
    }
}
