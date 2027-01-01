//! A world played in a browser's page (`docs/specs/server/storage.md`, "In
//! a page", and `docs/specs/server/session.md`, "A world in a page"): the
//! server core stepped by the page itself, with no sockets, files, threads
//! or clock of its own. It runs on any system; the page's worker that drives
//! it is in `m2-web`.
//!
//! - **Connections** are the page's own game, over a channel the page made:
//!   [`PageWorld::accept`] numbers each, [`PageWorld::received`] takes what
//!   it sends (frames, as on a socket, cut anywhere), and
//!   [`PageWorld::take_out`] says what to send it and what to close.
//! - **Time** is the page's, passed in as [`Millis`] since the world opened;
//!   the page ticks it every [`TICK`] milliseconds.
//! - **Storage** is the store's own rules, answered at once and in turn.
//!   [`PageWorld::take_world`] gives the save's file (`world.json`, the
//!   format of a save's folder) after a change, for the page to keep.
//! - **Signing in:** nothing but the page's own game reaches the world, and
//!   it plays as the world's owner. A sign-in with a device's key is the
//!   owner's, whatever key it names and with no signature: a page has no TLS
//!   channel to bind one to, and there is no one else to keep out. The owner
//!   is the world's game master, and builds it (Build mode: its placements
//!   and economy are kept in the world's file); no provider is offered.

use std::collections::{BTreeMap, VecDeque};
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;

use m2_content::Content;
use m2_protocol::key_sign_in::ISSUER;
use m2_protocol::profile::openm2::{ClientMessage, MAX_CLIENT_FRAME};
use m2_protocol::{DecodeError, Deframer};
use m2_server_core::{Config, Effect, Identity, Input, Server, SignInRefusal};

use crate::store::world::{self, FORMAT, MAX_SIZE, ParseError};
use crate::store::{MemoryData, key_account_name};
use crate::{MAX_MESSAGES_PER_SECOND, frame};

/// What a page's worker names to drive a world: the key it is played
/// with, its connections, which server each reaches, and its time.
pub use m2_protocol::key_sign_in::PublicKey;
pub use m2_server_core::{ConnId, Listener, Millis};

/// The largest world's file a page reads, in bytes: 64 MiB, as a save's
/// folder.
pub const MAX_FILE: u64 = MAX_SIZE;

/// Milliseconds between the page's ticks.
pub const TICK: u64 = 100;

/// Milliseconds between saves of the characters in game: a page can be
/// closed at any time, and its world goes with it, so more often than a
/// server on a machine.
pub const SAVE_EVERY: u64 = 30_000;

/// What the world asks the page to do with its connections.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Out {
    /// Send these bytes to the connection.
    Send(ConnId, Vec<u8>),
    /// Close the connection; the world has forgotten it.
    Close(ConnId),
}

/// Why a world's file could not be opened.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum OpenError {
    /// It is larger than any save.
    #[error("the world's file is larger than 64 MiB")]
    TooLarge,
    /// A newer openm2 wrote it.
    #[error("the world's file has format {0}, newer than this openm2's {FORMAT}")]
    Newer(u32),
    /// It is not a save, or breaks a rule.
    #[error("the world's file is damaged: {0}")]
    Damaged(String),
}

/// One world, played in a page.
pub struct PageWorld {
    server: Server,
    data: MemoryData,
    owner: Identity,
    conns: BTreeMap<ConnId, Reader>,
    next_conn: u64,
    out: Vec<Out>,
    notes: Vec<String>,
    changed: bool,
}

impl PageWorld {
    /// Opens a world of `content`: the one in `file` (its `world.json`), or
    /// a new one. `owner` is the key it is played with, `seed` the page's
    /// randomness and `epoch` the Unix time in seconds, which waits that
    /// outlive the page are kept in.
    pub fn open(
        content: Arc<Content>,
        file: Option<&[u8]>,
        owner: PublicKey,
        seed: [u8; 32],
        epoch: u64,
    ) -> Result<Self, OpenError> {
        let data = match file {
            None => MemoryData::default(),
            Some(bytes) => read(bytes)?,
        };
        let config = Config {
            key_sign_in: true,
            save_every: SAVE_EVERY,
            game_masters: [key_account_name(&owner)].into(),
            building: true,
            ..Config::default()
        };
        let (placements, economy) = (data.placements(), data.economy());
        let guilds = data.guilds();
        Ok(Self {
            server: Server::with_content(config, content, seed)
                .started_at(epoch)
                .with_placements(placements)
                .with_economy(economy)
                .with_guilds(guilds),
            data,
            owner: Identity {
                issuer: ISSUER.to_owned(),
                subject: owner.to_string(),
            },
            conns: BTreeMap::new(),
            next_conn: 0,
            out: Vec::new(),
            notes: Vec::new(),
            changed: false,
        })
    }

    /// A connection of the page's game to the auth or the game server; its
    /// number, for what it sends and what it is sent.
    pub fn accept(&mut self, now: Millis, listener: Listener) -> ConnId {
        self.next_conn += 1;
        let conn = ConnId(self.next_conn);
        self.conns.insert(conn, Reader::new(now));
        self.step(
            now,
            Input::Accepted {
                conn,
                listener,
                peer: IpAddr::V4(Ipv4Addr::LOCALHOST),
                page: None,
            },
        );
        conn
    }

    /// Bytes a connection sent: every message they complete goes to the
    /// core, within the limits a socket has
    /// (`docs/specs/server/session.md`, "Connections").
    pub fn received(&mut self, now: Millis, conn: ConnId, bytes: &[u8]) {
        let Some(reader) = self.conns.get_mut(&conn) else {
            return;
        };
        let (messages, stop) = reader.take(now, bytes);
        for message in messages {
            if self.conns.contains_key(&conn) {
                self.step(now, Input::Message(conn, message));
            }
        }
        if let Some(reason) = stop {
            self.close(now, conn, reason);
        }
    }

    /// The page's game closed a connection.
    pub fn closed(&mut self, now: Millis, conn: ConnId) {
        if self.conns.remove(&conn).is_some() {
            self.step(
                now,
                Input::Closed {
                    conn,
                    reason: "the game closed the connection".to_owned(),
                },
            );
        }
    }

    /// Time passed: timeouts, pings, saves, regeneration and monsters.
    pub fn tick(&mut self, now: Millis) {
        self.step(now, Input::Tick);
    }

    /// The page is going: every connection closes, and so every player in
    /// game is saved.
    pub fn shutdown(&mut self, now: Millis) {
        self.step(now, Input::Shutdown);
        self.conns.clear();
    }

    /// What to send and what to close since the last call.
    pub fn take_out(&mut self) -> Vec<Out> {
        std::mem::take(&mut self.out)
    }

    /// What happened since the last call, a line each, for the page's
    /// console.
    pub fn take_notes(&mut self) -> Vec<String> {
        std::mem::take(&mut self.notes)
    }

    /// The world's file (`world.json`), when something in it changed since
    /// the last call; an error says why it could not be written out.
    pub fn take_world(&mut self) -> Option<Result<Vec<u8>, String>> {
        if !std::mem::take(&mut self.changed) {
            return None;
        }
        Some(world::to_bytes(&self.data).map_err(|error| error.to_string()))
    }

    /// Players in game.
    pub fn players(&self) -> usize {
        self.server.players()
    }

    /// Closes a connection the world can no longer read.
    fn close(&mut self, now: Millis, conn: ConnId, reason: String) {
        if self.conns.remove(&conn).is_some() {
            self.out.push(Out::Close(conn));
            self.step(now, Input::Closed { conn, reason });
        }
    }

    /// Steps the core and carries out its effects, the answers they lead to
    /// in turn.
    fn step(&mut self, now: Millis, input: Input) {
        let mut pending = VecDeque::from([input]);
        while let Some(input) = pending.pop_front() {
            for effect in self.server.step(now, input) {
                self.apply(effect, &mut pending);
            }
        }
    }

    fn apply(&mut self, effect: Effect, pending: &mut VecDeque<Input>) {
        match effect {
            Effect::Send { conn, message } => {
                if !self.conns.contains_key(&conn) {
                    return;
                }
                match frame(&message) {
                    Ok(bytes) => self.out.push(Out::Send(conn, bytes)),
                    Err(error) => {
                        let reason = format!("cannot encode {}: {error}", message.name());
                        self.notes.push(format!("{conn}: {reason}"));
                        self.conns.remove(&conn);
                        self.out.push(Out::Close(conn));
                        pending.push_back(Input::Closed { conn, reason });
                    }
                }
            }
            Effect::Close { conn } => {
                if self.conns.remove(&conn).is_some() {
                    self.out.push(Out::Close(conn));
                }
            }
            Effect::Store { request, what } => {
                let before = self.data.clone();
                let answer = self.data.apply(what);
                if self.data != before {
                    self.changed = true;
                }
                pending.push_back(Input::Stored { request, answer });
            }
            // No provider is offered, so the core never asks; refused if it did.
            Effect::CheckSignIn { request, .. } => pending.push_back(Input::SignInChecked {
                request,
                result: Err(SignInRefusal::Refused),
            }),
            Effect::CheckKeySignIn { request, .. } => pending.push_back(Input::SignInChecked {
                request,
                result: Ok(self.owner.clone()),
            }),
            Effect::Event(event) => self.notes.push(event.to_string()),
        }
    }
}

/// Whether a world's file opens, without opening it: the same checks as
/// [`PageWorld::open`]. A page that kept a newer copy of the file beside it
/// asks this before trusting the copy.
pub fn check_file(bytes: &[u8]) -> Result<(), OpenError> {
    read(bytes).map(drop)
}

/// The world in a file's bytes.
fn read(bytes: &[u8]) -> Result<MemoryData, OpenError> {
    if bytes.len() as u64 > MAX_SIZE {
        return Err(OpenError::TooLarge);
    }
    world::parse(bytes).map_err(|error| match error {
        ParseError::Newer(format) => OpenError::Newer(format),
        ParseError::Damaged(why) => OpenError::Damaged(why),
    })
}

/// Cuts what a connection sends into messages, as the server's sockets do.
struct Reader {
    deframer: Deframer,
    /// The start of this second, and the messages in it.
    second: Millis,
    count: u32,
}

impl Reader {
    fn new(now: Millis) -> Self {
        Self {
            deframer: Deframer::new(MAX_CLIENT_FRAME),
            second: now,
            count: 0,
        }
    }

    /// The messages `bytes` complete, and why the connection must close if
    /// it must.
    fn take(&mut self, now: Millis, bytes: &[u8]) -> (Vec<ClientMessage>, Option<String>) {
        self.deframer.push(bytes);
        let mut messages = Vec::new();
        loop {
            let frame = match self.deframer.next_frame() {
                Ok(Some(frame)) => frame,
                Ok(None) => return (messages, None),
                Err(error) => {
                    return (messages, Some(format!("bytes it cannot read: {error}")));
                }
            };
            if now.0.saturating_sub(self.second.0) >= 1_000 {
                self.second = now;
                self.count = 0;
            }
            self.count += 1;
            if self.count > MAX_MESSAGES_PER_SECOND {
                return (messages, Some("too many messages".to_owned()));
            }
            match ClientMessage::decode(&frame) {
                Ok(message) => messages.push(message),
                // A newer client's message: skipped, as the spec says.
                Err(DecodeError::UnknownId { .. }) => {}
                Err(error) => {
                    return (messages, Some(format!("a message it cannot read: {error}")));
                }
            }
        }
    }
}
