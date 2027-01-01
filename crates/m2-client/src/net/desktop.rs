//! The network on the desktop: TCP under TLS 1.3 (`m2_net::Net`), the
//! session on a thread of its own, each question and check on one too.
//! The window takes what they found through channels and the session's
//! [`Shared`], without waiting.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::{self, JoinHandle};

use anyhow::{Context as _, Result};
use m2_core::{Command, Event, Session, SessionConfig, SignInProvider};
use m2_net::Net;

use super::{PINGS_AT_ONCE, Publisher, Shared, Snapshot, providers_of};
use crate::cli::open_capture;
use crate::play::PlayArgs;
use crate::servers::{Check, Reach, ServerAddress};

/// Sends commands to the session from the window.
pub(crate) use m2_net::Remote;
/// How the desktop trusts a server: its pinned key, or the system's
/// authorities.
pub use m2_net::Trust;

/// Where a server is and how it is trusted, as the desktop's driver
/// takes it.
pub type ServerNet = m2_net::NetConfig;

/// Opens `url` (`https`, or `http` on this machine: `m2_net::signin`
/// checked it) in the system's browser.
pub(super) fn open_browser(url: &str) -> std::io::Result<()> {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err(std::io::Error::other("not a web address"));
    }
    let mut command = if cfg!(windows) {
        let mut command = std::process::Command::new("rundll32.exe");
        command.arg("url.dll,FileProtocolHandler");
        command
    } else if cfg!(target_os = "macos") {
        std::process::Command::new("open")
    } else {
        std::process::Command::new("xdg-open")
    };
    command
        .arg(url)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(|_| ())
}

/// The capture file of the window's login number `login`: `path` for the
/// first, then `name-2.m2cap`, `name-3.m2cap`, ... beside it, so a new
/// login does not overwrite what the last one recorded.
fn capture_path(path: &Path, login: u32) -> PathBuf {
    if login <= 1 {
        return path.to_owned();
    }
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let name = match path.extension() {
        Some(extension) => format!("{stem}-{login}.{}", extension.to_string_lossy()),
        None => format!("{stem}-{login}"),
    };
    path.with_file_name(name)
}

/// The session, running on its own thread.
pub(crate) struct Connection {
    /// Sends it commands.
    pub(crate) remote: Remote,
    shared: Arc<Mutex<Shared>>,
    thread: Option<JoinHandle<()>>,
    /// It signs in with the device's key: no browser to wait for.
    pub(crate) key: bool,
}

impl Connection {
    /// Logs in on a new thread, like `bot`: the window's login number
    /// `login`, from 1, which names its capture.
    pub(crate) fn start(
        args: &PlayArgs,
        mut net_config: ServerNet,
        config: SessionConfig,
        login: u32,
    ) -> Result<Self> {
        let key = config.signs_with_key();
        if key {
            net_config.device_key = Some(crate::key::load(
                args.device_key.as_deref(),
                args.settings.as_deref(),
            )?);
        }
        let path = args
            .capture
            .as_deref()
            .map(|path| capture_path(path, login));
        let mut capture = path.as_deref().map(open_capture).transpose()?;
        let mut session = Session::new(config);
        let net = Net::new();
        let remote = net.remote();
        let shared = Arc::new(Mutex::new(Shared::new(args.agent)));
        let mut publisher = Publisher {
            shared: Arc::clone(&shared),
            events: Vec::new(),
            browser: !args.no_browser,
        };
        let thread = thread::Builder::new()
            .name("openm2 net".to_owned())
            .spawn(move || {
                let result = net.run(&mut session, &net_config, &mut publisher, capture.as_mut());
                if let Ok(mut shared) = publisher.shared.lock() {
                    shared.finished = true;
                    shared.stage = session.stage();
                    shared.failure = session.error().cloned();
                    shared.error = match result {
                        Err(error) => Some(format!("{error:#}")),
                        Ok(_) => session.error().map(ToString::to_string),
                    };
                }
            })
            .context("starting the network thread")?;
        Ok(Self {
            remote,
            shared,
            thread: Some(thread),
            key,
        })
    }

    /// Every event since the last call, for the agent that plays.
    pub(crate) fn heard(&self) -> Vec<Event> {
        super::heard(&self.shared)
    }

    /// The session's state; takes the events not taken yet.
    pub(crate) fn snapshot(&self) -> Result<Snapshot> {
        super::snapshot(&self.shared)
    }

    /// Logs out and waits for the network thread. Why the session failed,
    /// if it did, in words for the player.
    pub(crate) fn finish(&mut self) -> Option<String> {
        self.remote.send(Command::Logout);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        self.shared.lock().ok()?.ended_why()
    }
}

/// The server asked how to sign in, on a thread of its own.
pub(crate) struct Asking(mpsc::Receiver<Result<Vec<SignInProvider>, String>>);

impl Asking {
    /// Asks the auth server at `net` for its providers; the login screen
    /// shows a button each when they come, or why there are none.
    pub(crate) fn start(net: &ServerNet) -> Self {
        let (tx, rx) = mpsc::channel();
        let net = net.clone();
        let asked = thread::Builder::new()
            .name("openm2 providers".to_owned())
            .spawn(move || {
                let _ = tx.send(providers_of(crate::servers::ask(&net), true));
            });
        if let Err(error) = asked {
            say!("note: cannot ask the server for its providers: {error}");
        }
        Self(rx)
    }

    /// The providers once the server said, or why there are none.
    pub(crate) fn poll(&mut self) -> Option<Result<Vec<SignInProvider>, String>> {
        self.0.try_recv().ok()
    }
}

/// The Servers board's servers asked how they answer, a few at once, each
/// on a thread of its own. Dropping it drops the answers still to come.
pub(crate) struct Pings(mpsc::Receiver<(usize, Reach)>);

impl Pings {
    /// Asks each server of `rows` (its row, its address) how it answers.
    pub(crate) fn start(rows: Vec<(usize, ServerAddress)>) -> Self {
        let jobs = Arc::new(Mutex::new(rows.into_iter()));
        let (tx, rx) = mpsc::channel();
        for _ in 0..PINGS_AT_ONCE {
            let (jobs, tx) = (Arc::clone(&jobs), tx.clone());
            let started = thread::Builder::new()
                .name("openm2 ping".to_owned())
                .spawn(move || {
                    loop {
                        let job = jobs.lock().ok().and_then(|mut jobs| jobs.next());
                        let Some((at, address)) = job else {
                            return;
                        };
                        let reach = crate::servers::ping(&address, address.trust());
                        if tx.send((at, reach)).is_err() {
                            return;
                        }
                    }
                });
            if let Err(error) = started {
                say!("note: cannot ask the servers how they answer: {error}");
                break;
            }
        }
        Self(rx)
    }

    /// The answers that came since the last call: (row, answer).
    pub(crate) fn poll(&mut self) -> Vec<(usize, Reach)> {
        self.0.try_iter().collect()
    }
}

/// A server checked before joining it, on a thread of its own.
pub(crate) struct Checking(mpsc::Receiver<(usize, Check)>);

impl Checking {
    /// Checks the server of row `at` at `address` (`servers::check`); with
    /// `may_ask`, a new key is the player's to trust. The error, in words,
    /// when it cannot start.
    pub(crate) fn start(at: usize, address: ServerAddress, may_ask: bool) -> Result<Self, String> {
        let (tx, rx) = mpsc::channel();
        thread::Builder::new()
            .name("openm2 join".to_owned())
            .spawn(move || {
                let _ = tx.send((at, crate::servers::check(&address, may_ask)));
            })
            .map_err(|error| error.to_string())?;
        Ok(Self(rx))
    }

    /// What the check found, once it is done: (row, found).
    pub(crate) fn poll(&mut self) -> Option<(usize, Check)> {
        self.0.try_recv().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_login_in_the_window_has_its_own_capture() {
        let path = Path::new("local/try.m2cap");
        assert_eq!(capture_path(path, 1), Path::new("local/try.m2cap"));
        assert_eq!(capture_path(path, 2), Path::new("local/try-2.m2cap"));
        assert_eq!(capture_path(Path::new("try"), 3), Path::new("try-3"));
    }
}
