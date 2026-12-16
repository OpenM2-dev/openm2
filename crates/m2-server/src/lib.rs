//! openm2's own server: the edges around `m2-server-core`.
//!
//! - [`start`]: binds the auth and game listeners, and a WebSocket one for
//!   browsers when [`ServerConfig::websocket`] asks, and runs the server on
//!   the current tokio runtime ([`runtime`] makes one); tests start it on
//!   port 0.
//! - [`store`]: storage in memory, in a save's folder or in Postgres; no
//!   passwords.
//! - [`content`]: the world's content folder, read from disk or from files
//!   in memory.
//! - [`tls`]: the certificate both listeners prove themselves with (TLS
//!   1.3): the operator's, or a self-signed one of the server's own.
//! - [`oidc`]: the OpenID Connect providers players sign in with: their
//!   discovery, the code exchange and the ID token's checks.
//! - [`key_sign_in`]: the other way in, when the operator allows it: a
//!   device's own key, its signature checked against the connection's TLS
//!   channel binding.
//! - [`telemetry`]: logs, and traces and metrics through OpenTelemetry.
//! - [`page`]: a world played in a browser's page, the core stepped by the
//!   page itself with no sockets, files or clock of its own. Only it,
//!   [`content`] and the store's rules and file ([`store`]) build for a
//!   browser (wasm32).

#![forbid(unsafe_code)]

use m2_protocol::profile::openm2::{MAX_SERVER_FRAME, ServerMessage};
use m2_protocol::wire;

pub mod content;
#[cfg(not(target_arch = "wasm32"))]
pub mod key_sign_in;
#[cfg(not(target_arch = "wasm32"))]
pub mod oidc;
pub mod page;
#[cfg(not(target_arch = "wasm32"))]
mod runner;
pub mod store;
#[cfg(not(target_arch = "wasm32"))]
pub mod telemetry;
#[cfg(not(target_arch = "wasm32"))]
pub mod tls;

#[cfg(not(target_arch = "wasm32"))]
pub use runner::{
    Running, ServerConfig, StartError, WebSocketConfig, WebSocketError, WebSocketTls, runtime,
    start,
};

/// The most messages a client may send in a second, whatever it connects
/// through (`docs/specs/server/session.md`, "Connections").
const MAX_MESSAGES_PER_SECOND: u32 = 100;

/// A message as it goes on the wire: its length, then the message.
fn frame(message: &ServerMessage) -> Result<Vec<u8>, String> {
    let bytes = message.to_bytes().map_err(|e| e.to_string())?;
    wire::frame(&bytes, MAX_SERVER_FRAME).map_err(|e| e.to_string())
}
