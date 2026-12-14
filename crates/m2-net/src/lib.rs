//! The client's side of the network: drivers that connect the core state
//! machine to a server and run it until it logs out or fails. There are two,
//! one for each place the client runs, and in both a [`Controller`] reacts
//! to the session's events.
//!
//! **On the desktop**, blocking TCP under TLS 1.3. [`run`] connects a
//! [`Session`] to real servers and returns when the session has logged out
//! or failed. [`Net`] does the same and also hands out a [`Remote`], so
//! another thread (a window) can send commands while it runs:
//!
//! - **TLS 1.3 on every connection** ([`tls`]): ALPN `openm2/1`, and the
//!   server trusted by a pinned key or the system's authorities ([`Trust`]).
//!   The handshake happens when the session connects, before its Hello; the
//!   game connection resumes the auth connection's TLS session.
//! - **One reader thread per connection** reads the socket and passes the
//!   encrypted bytes on through a bounded channel (when the session falls
//!   behind, the reader waits and TCP slows the server down).
//! - **The calling thread** runs the session: it decrypts the bytes, cuts
//!   them into frames (`m2_protocol::Deframer`), decodes them, calls
//!   `Session::step`, writes the messages the session sends, and ticks about
//!   every [`NetConfig::tick`]. Commands from a [`Remote`] arrive through the
//!   same channel as the bytes, so they are handled at once.
//! - **Pinned host:** the session only ever asks for "the auth server" or "the
//!   game server"; both map to [`NetConfig::host`]. An address sent by the
//!   server is never used.
//! - A frame over the server's limit or a message that does not decode closes
//!   that connection and is reported to the session as [`Input::Closed`],
//!   with the report as the reason. A message with an id this build does not
//!   know is skipped: a newer server may send it.
//! - **Signing in with a provider** ([`signin`]): when the session asks
//!   ([`Effect::SignIn`]), the driver listens for the redirect on the
//!   loopback address, hands the authorization URL to the
//!   [`Controller::sign_in`] (which opens a browser), and a thread of its own
//!   waits for the browser and passes the code back to the session.
//! - **Signing in with the device's key** ([`device_key`]): when the session
//!   asks ([`Effect::SignWithKey`]), the driver takes the auth connection's
//!   TLS channel binding (RFC 9266's exporter), signs it with the server's
//!   nonce using [`NetConfig::device_key`], and hands the signature back.
//! - Optionally every message is written to a [`Capture`] with secrets
//!   blanked.
//! - [`Traffic`]: the bytes on the sockets each way, TLS included.
//! - [`probe`] only opens a connection to one server and finishes its TLS
//!   handshake (`openm2 status`).
//!
//! **In a browser** ([`web`]), the server's WebSocket on the page's one
//! thread: the sockets' events and a timer step the session, and nothing
//! waits. A provider's sign-in opens in a window of the page's own. Only
//! that driver, [`authorize`] and [`Controller`] are built for a browser.
//!
//! Both build a provider's authorization request and read its redirect
//! with [`authorize`].
//!
//! Logging (`tracing`): connections at info, messages at debug (name and
//! length only, never contents).
//!
//! [`Input::Closed`]: m2_core::Input::Closed
//! [`Effect::SignIn`]: m2_core::Effect::SignIn
//! [`Effect::SignWithKey`]: m2_core::Effect::SignWithKey

pub mod authorize;
#[cfg(not(target_arch = "wasm32"))]
pub mod capture;
#[cfg(not(target_arch = "wasm32"))]
pub mod device_key;
#[cfg(not(target_arch = "wasm32"))]
pub mod signin;
#[cfg(not(target_arch = "wasm32"))]
mod tcp;
#[cfg(not(target_arch = "wasm32"))]
pub mod tls;
pub mod web;

use m2_core::{Command, Event, Millis, Session};

#[cfg(not(target_arch = "wasm32"))]
pub use capture::{Capture, CaptureError, Record, read_capture};
#[cfg(not(target_arch = "wasm32"))]
pub use device_key::{DeviceKey, DeviceKeyError};
#[cfg(not(target_arch = "wasm32"))]
pub use tcp::{Net, NetConfig, NetError, ProbeError, Remote, Traffic, probe, run, server_key};
#[cfg(not(target_arch = "wasm32"))]
pub use tls::Trust;

/// Reacts to session events: the bot script, the game window.
pub trait Controller {
    /// Called for every event. Returns commands to run next.
    fn on_event(&mut self, now: Millis, event: &Event) -> Vec<Command>;
    /// Called about every tick (on the desktop [`NetConfig::tick`], in a
    /// page [`web::WebConfig::tick`]). Returns commands to run next.
    fn on_tick(&mut self, now: Millis) -> Vec<Command>;
    /// Called after the session handled a batch of inputs (bytes from a
    /// connection, a tick, a command), to look at its state.
    fn on_update(&mut self, _now: Millis, _session: &Session) {}
    /// Called when the player must sign in at `provider` (its name): open
    /// `url` in a browser, or show it. Returns false when it cannot, which
    /// ends the sign-in. The driver waits for the browser on its own.
    fn sign_in(&mut self, _provider: &str, _url: &str) -> bool {
        false
    }
}
