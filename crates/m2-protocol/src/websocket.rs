//! What a WebSocket under the frames needs from the protocol, for clients
//! in a browser (`docs/specs/protocol/openm2/README.md`, "WebSocket"): the
//! major version as a subprotocol, the two servers' paths, and the largest
//! message either side reads.

/// The subprotocol of openm2's protocol, major version 1: what the ALPN
/// name [`crate::tls::ALPN`] is on TLS. A subprotocol's name may not hold
/// a `/`, hence the dot.
pub const PROTOCOL: &str = "openm2.1";

/// The auth server's path.
pub const AUTH_PATH: &str = "/auth";

/// The game server's path.
pub const GAME_PATH: &str = "/game";

/// The largest WebSocket message either side reads, in bytes: a message
/// carries frames, which are much smaller
/// ([`crate::profile::openm2::MAX_CLIENT_FRAME`]), so this only bounds a
/// batch of them.
pub const MAX_MESSAGE: usize = 64 * 1024;
