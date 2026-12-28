//! The game played by a program: what an agent asks of a running game
//! ([`Ask`]) and is told ([`Reply`]), in words instead of pictures
//! (`docs/specs/agent.md`).
//!
//! - [`steps`]: what it may do, a line of text each (`click menu.settings`,
//!   `walk 3,0`).
//! - [`report`]: what it is told of the world and the windows, and what of
//!   it changed since it was last told.
//! - [`run`]: its steps carried out, a frame at a time, by whatever plays
//!   ([`run::Player`]): the game (`play/agent.rs`), which clicks and types
//!   as a player does, or a session alone, without the game's files
//!   (`agent/session.rs`).
//!
//! Who asks, and how, is the caller's: `openm2 agent` takes its questions
//! from an MCP client, a page from its JavaScript.

pub(crate) mod report;
pub(crate) mod run;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod session;
pub mod steps;

#[cfg(not(target_arch = "wasm32"))]
pub use self::session::run as run_session;
use self::steps::Step;

/// The error of a request that was taken back ([`Ask::Cancel`]).
pub const CANCELLED: &str = "cancelled";

/// Something an agent asks of the game.
#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    /// The state, whole; or only one part of it, whole: `near`, `bag`,
    /// `skills`, or a window's id.
    Look(Option<String>),
    /// Steps, one after another until one fails; then what changed.
    Do(Vec<Step>),
    /// The view as a picture, or only a window of it, by id.
    Picture(Option<String>),
    /// The requests of this number taken back: their steps under way are
    /// stopped, and what still waits its turn is forgotten. The others go
    /// on.
    Cancel(u64),
    /// End the game: log out and close it.
    Stop,
}

/// What an agent is told.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    /// Words.
    Text(String),
    /// A picture.
    Picture {
        /// A PNG's bytes.
        png: Vec<u8>,
        /// What it shows.
        text: String,
    },
}

/// Hears the reply, once: the error says what went wrong, in words.
pub type Answer = Box<dyn FnOnce(Result<Reply, String>)>;

/// An [`Ask`] and who hears its reply.
pub struct Request {
    /// Its number, to take it back by ([`Ask::Cancel`]).
    pub id: u64,
    /// What is asked.
    pub ask: Ask,
    /// Who hears the reply.
    pub answer: Answer,
}

/// Where the requests come from: asked each frame for the next one, and
/// never waits.
pub type Requests = Box<dyn FnMut() -> Option<Request>>;
