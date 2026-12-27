//! The throwaway server an agent plays on: `openm2-server` on this machine
//! alone, with a world of its own that goes with it, the agent its game
//! master, who may build in it (`docs/server.md`, "Run by another
//! program"). It stops when its stdin closes, so also when this program
//! ends by crashing.

use std::fs::File;
use std::io::{BufRead as _, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use m2_protocol::tls::KeyPin;

/// The address it listens on: this machine only.
pub(super) const LOCAL: &str = "127.0.0.1";
/// How long it may take to be ready: it reads the world's content first.
const READY: Duration = Duration::from_secs(120);
/// How long it may take to stop before it is ended: its world goes anyway.
const STOP: Duration = Duration::from_secs(5);
/// How many of its log's last lines a failure shows.
const SHOWN_LINES: usize = 8;

/// Where a server is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Ready {
    pub auth: u16,
    pub game: u16,
    /// Its key's pin.
    pub key: String,
}

impl Ready {
    /// Reads `ready auth=PORT game=PORT key=sha256:…`.
    fn parse(line: &str) -> Option<Self> {
        let mut parts = line.trim_end().strip_prefix("ready ")?.split(' ');
        let auth = parts.next()?.strip_prefix("auth=")?.parse().ok()?;
        let game = parts.next()?.strip_prefix("game=")?.parse().ok()?;
        let key: KeyPin = parts.next()?.strip_prefix("key=")?.parse().ok()?;
        Some(Self {
            auth,
            game,
            key: key.to_string(),
        })
    }
}

/// The server, running.
pub(super) struct Hosted {
    child: Child,
    stdin: Option<ChildStdin>,
    ready: Ready,
}

impl Hosted {
    /// Starts `program` (else the one beside this program) on a new world
    /// kept in `save`, made from `content`, for the device whose public key
    /// is `owner`, and waits until it is ready.
    pub fn start(
        program: Option<&Path>,
        content: Option<&Path>,
        save: &Path,
        owner: &str,
    ) -> Result<Self> {
        let program = match program {
            Some(program) => program.to_owned(),
            None => beside()?,
        };
        std::fs::create_dir_all(save).with_context(|| format!("creating {}", save.display()))?;
        let log = save.join("server.log");
        let mut command = Command::new(&program);
        command
            .arg("serve")
            .arg("--save")
            .arg(save)
            .args(["--key-sign-in", "--owner-key", owner, "--building"])
            .args(["--listen", LOCAL, "--auth-port", "0", "--game-port", "0"])
            .args(["--ready-line", "--until-stdin-closes"]);
        if let Some(content) = content {
            command.arg("--content").arg(content);
        }
        // Whoever runs this may have a server's settings around: another
        // database, port or way in.
        for (name, _) in std::env::vars_os() {
            let upper = name.to_string_lossy().to_ascii_uppercase();
            if upper.starts_with("OPENM2_") || upper.starts_with("OTEL_") {
                command.env_remove(&name);
            }
        }
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(File::create(&log).with_context(|| format!("writing {}", log.display()))?)
            .spawn()
            .with_context(|| format!("starting the server, {}", program.display()))?;
        let stdin = child.stdin.take();
        let stdout = child.stdout.take();
        match wait_ready(stdout) {
            Ok(ready) => Ok(Self {
                child,
                stdin,
                ready,
            }),
            Err(why) => {
                let _ = child.kill();
                let _ = child.wait();
                bail!("{why}{}", tail(&log));
            }
        }
    }

    pub fn ready(&self) -> &Ready {
        &self.ready
    }

    /// Stops it: its stdin closes; ended if that takes too long.
    pub fn stop(mut self) {
        self.stdin = None;
        let since = Instant::now();
        while since.elapsed() < STOP {
            match self.child.try_wait() {
                Ok(None) => thread::sleep(Duration::from_millis(20)),
                Ok(Some(_)) | Err(_) => return,
            }
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// `openm2-server` beside this program, as releases and builds have them.
fn beside() -> Result<PathBuf> {
    let name = format!("openm2-server{}", std::env::consts::EXE_SUFFIX);
    let program = std::env::current_exe()
        .context("where this program is")?
        .with_file_name(&name);
    if !program.is_file() {
        bail!(
            "{name} is not beside this program: build it (`cargo build -p m2-server`), or give --server-program FILE"
        );
    }
    Ok(program)
}

/// Waits for the ready line; the error says why it did not come.
fn wait_ready(stdout: Option<impl std::io::Read + Send + 'static>) -> Result<Ready, String> {
    let stdout = stdout.ok_or("the server has no stdout to read")?;
    let (lines, said) = mpsc::channel();
    thread::Builder::new()
        .name("openm2-server stdout".to_owned())
        .spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if lines.send(line).is_err() {
                    break;
                }
            }
        })
        .map_err(|error| format!("reading the server's stdout: {error}"))?;
    let since = Instant::now();
    loop {
        match said.recv_timeout(READY.saturating_sub(since.elapsed())) {
            Ok(line) => {
                if let Some(ready) = Ready::parse(&line) {
                    return Ok(ready);
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                return Err(format!(
                    "the server was not ready within {} s",
                    READY.as_secs()
                ));
            }
            Err(RecvTimeoutError::Disconnected) => {
                return Err("the server stopped before it was ready".to_owned());
            }
        }
    }
}

/// The log's last lines, for a failure.
fn tail(log: &Path) -> String {
    let text = std::fs::read(log).unwrap_or_default();
    let text = String::from_utf8_lossy(&text);
    let lines: Vec<&str> = text.lines().filter(|line| !line.is_empty()).collect();
    let from = lines.len().saturating_sub(SHOWN_LINES);
    lines
        .iter()
        .skip(from)
        .map(|line| format!("\n{}", m2_client::cli::shown(line)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ready_line_gives_the_ports_and_the_key() {
        let pin = format!("sha256:{}", "ab".repeat(32));
        let ready = Ready::parse(&format!("ready auth=5001 game=5002 key={pin}\n"));
        assert_eq!(
            ready,
            Some(Ready {
                auth: 5001,
                game: 5002,
                key: pin
            })
        );
        assert_eq!(
            Ready::parse("ready auth=5001 game=5002 key=sha256:ab"),
            None
        );
        assert_eq!(Ready::parse("listening on 5001"), None);
    }
}
