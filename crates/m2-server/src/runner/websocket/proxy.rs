//! The proxies in front of the WebSocket listener, which end TLS for it
//! (`docs/server.md`, "Behind a proxy"): which addresses they are, and the
//! player's address they forward in `X-Forwarded-For`.
//!
//! Each proxy adds, at the right of `X-Forwarded-For`, the address that
//! connected to it. So the header is read from the right: past the
//! entries the named proxies added for each other, the first that is not a
//! proxy is the player. Whatever stands to its left came from the player,
//! who can write anything there.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use super::WebSocketError;

/// The proxies in front of the listener; none when clients connect to it
/// themselves.
#[derive(Debug, Clone, Default)]
pub(super) struct Proxies(Vec<Range>);

/// Addresses that share their first `bits` bits: `203.0.113.0/24`, or one
/// address (`203.0.113.7`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Range {
    /// The first address; its other bits are zero.
    first: IpAddr,
    bits: u8,
}

impl Proxies {
    /// The proxies as the operator names them, each an address or a range,
    /// written as [`Range`]'s `Display` writes it.
    pub(super) fn new(given: &[String]) -> Result<Self, WebSocketError> {
        given
            .iter()
            .map(|given| Range::new(given))
            .collect::<Result<_, _>>()
            .map(Self)
    }

    /// True when none are named.
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// True when `address` is one of them.
    pub(super) fn contains(&self, address: IpAddr) -> bool {
        let address = address.to_canonical();
        self.0.iter().any(|range| range.contains(address))
    }

    /// The player's address on a connection from `peer`, given the lines
    /// of its `X-Forwarded-For` in order: `peer` itself unless it is a
    /// proxy; from a proxy, the rightmost entry that is not one, or the
    /// leftmost when all of them are. Refused, with why, when a proxy
    /// forwards no address or one that cannot be read.
    pub(super) fn player(&self, peer: IpAddr, forwarded: &[&str]) -> Result<IpAddr, &'static str> {
        if !self.contains(peer) {
            return Ok(peer.to_canonical());
        }
        let mut player = None;
        for entry in forwarded.iter().rev().flat_map(|line| line.rsplit(',')) {
            let address =
                forwarded_address(entry.trim()).ok_or("an X-Forwarded-For entry is no address")?;
            player = Some(address);
            if !self.contains(address) {
                break;
            }
        }
        player.ok_or("a proxy forwarded no X-Forwarded-For")
    }

    /// As the operator wrote them, for the log.
    pub(super) fn describe(&self) -> String {
        let ranges: Vec<String> = self.0.iter().map(ToString::to_string).collect();
        ranges.join(", ")
    }
}

impl Range {
    /// `given` if it is an address or a range written as [`Range`]'s
    /// `Display` writes it.
    fn new(given: &str) -> Result<Self, WebSocketError> {
        let not_one = || WebSocketError::NotAProxy(given.to_owned());
        let trimmed = given.trim();
        let (address, bits) = match trimmed.split_once('/') {
            Some((address, bits)) => (address, Some(bits)),
            None => (trimmed, None),
        };
        let address: IpAddr = address.parse().map_err(|_| not_one())?;
        let most = if address.is_ipv4() { 32 } else { 128 };
        let bits = match bits {
            None => most,
            Some(bits) if bits.bytes().all(|b| b.is_ascii_digit()) => bits
                .parse::<u8>()
                .ok()
                .filter(|&bits| bits <= most)
                .ok_or_else(not_one)?,
            Some(_) => return Err(not_one()),
        };
        // An IPv4 address in IPv6 (::ffff:203.0.113.7) is written as
        // IPv4, which is how it is compared.
        let (address, bits) = match address {
            IpAddr::V6(v6) if bits >= 96 && v6.to_ipv4_mapped().is_some() => {
                (address.to_canonical(), bits - 96)
            }
            _ => (address, bits),
        };
        let range = Self {
            first: first(address, bits),
            bits,
        };
        let should = range.to_string();
        if should != given {
            return Err(WebSocketError::ProxyForm {
                given: given.to_owned(),
                should,
            });
        }
        Ok(range)
    }

    /// True when `address` (canonical) is in the range.
    fn contains(self, address: IpAddr) -> bool {
        address.is_ipv4() == self.first.is_ipv4() && first(address, self.bits) == self.first
    }
}

impl std::fmt::Display for Range {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let one = if self.first.is_ipv4() { 32 } else { 128 };
        if self.bits == one {
            write!(f, "{}", self.first)
        } else {
            write!(f, "{}/{}", self.first, self.bits)
        }
    }
}

/// `address` with all but its first `bits` bits zero.
fn first(address: IpAddr, bits: u8) -> IpAddr {
    match address {
        IpAddr::V4(v4) => {
            let mask = u32::MAX.checked_shl(32 - u32::from(bits)).unwrap_or(0);
            IpAddr::V4(Ipv4Addr::from_bits(v4.to_bits() & mask))
        }
        IpAddr::V6(v6) => {
            let mask = u128::MAX.checked_shl(128 - u32::from(bits)).unwrap_or(0);
            IpAddr::V6(Ipv6Addr::from_bits(v6.to_bits() & mask))
        }
    }
}

/// An `X-Forwarded-For` entry's address: `203.0.113.7` or `2001:db8::7`,
/// in brackets or not, with a port or not (some proxies add it).
fn forwarded_address(entry: &str) -> Option<IpAddr> {
    let bare = entry
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .unwrap_or(entry);
    bare.parse::<IpAddr>()
        .or_else(|_| entry.parse::<SocketAddr>().map(|socket| socket.ip()))
        .ok()
        .map(|address| address.to_canonical())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proxies(given: &[&str]) -> Proxies {
        let given: Vec<String> = given.iter().map(|g| (*g).to_owned()).collect();
        Proxies::new(&given).unwrap()
    }

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    #[test]
    fn proxies_are_addresses_and_ranges_written_one_way() {
        let named = proxies(&["10.0.0.0/8", "203.0.113.7", "2400:cb00::/32", "::1"]);
        assert_eq!(
            named.describe(),
            "10.0.0.0/8, 203.0.113.7, 2400:cb00::/32, ::1"
        );
        for (given, should) in [
            ("10.0.0.1/8", "10.0.0.0/8"),
            ("203.0.113.7/32", "203.0.113.7"),
            ("10.0.0.0/08", "10.0.0.0/8"),
            ("2400:CB00::/32", "2400:cb00::/32"),
            ("2400:cb00:0:0::/32", "2400:cb00::/32"),
            ("::ffff:203.0.113.7", "203.0.113.7"),
            ("::ffff:10.0.0.0/104", "10.0.0.0/8"),
            (" 10.0.0.0/8", "10.0.0.0/8"),
            ("0.0.0.1/0", "0.0.0.0/0"),
        ] {
            match Proxies::new(&[given.to_owned()]) {
                Err(WebSocketError::ProxyForm {
                    should: written, ..
                }) => assert_eq!(written, should, "{given}"),
                other => panic!("{given}: {other:?}"),
            }
        }
        for given in [
            "",
            "proxy.example.org",
            "10.0.0.0/",
            "10.0.0.0/33",
            "2400:cb00::/129",
            "10.0.0.0/+8",
            "10.0.0.0/-1",
            "10.0.0/8",
            "10.0.0.0:443",
            "[::1]",
            "fe80::1%eth0",
        ] {
            let Err(WebSocketError::NotAProxy(_)) = Proxies::new(&[given.to_owned()]) else {
                panic!("{given:?} taken");
            };
        }
    }

    #[test]
    fn a_range_holds_the_addresses_that_share_its_first_bits() {
        let named = proxies(&["10.0.0.0/8", "203.0.113.7", "2400:cb00::/32"]);
        for inside in [
            "10.0.0.0",
            "10.255.255.255",
            "203.0.113.7",
            "::ffff:10.1.2.3",
            "2400:cb00::1",
            "2400:cb00:ffff::",
        ] {
            assert!(named.contains(ip(inside)), "{inside}");
        }
        for outside in [
            "11.0.0.0",
            "9.255.255.255",
            "203.0.113.8",
            "::a00:1",
            "2400:cb01::",
            "::1",
        ] {
            assert!(!named.contains(ip(outside)), "{outside}");
        }
        assert!(proxies(&["0.0.0.0/0"]).contains(ip("198.51.100.1")));
        assert!(!proxies(&["0.0.0.0/0"]).contains(ip("2001:db8::1")));
        assert!(proxies(&["::/0"]).contains(ip("2001:db8::1")));
        assert!(!Proxies::default().contains(ip("127.0.0.1")));
    }

    #[test]
    fn the_player_is_the_rightmost_entry_no_proxy_added() {
        let named = proxies(&["10.0.0.0/8", "2400:cb00::/32"]);
        let proxy = ip("10.0.0.2");
        let player = |lines: &[&str]| named.player(proxy, lines);
        assert_eq!(player(&["198.51.100.7"]), Ok(ip("198.51.100.7")));
        // What the player wrote is to the left.
        assert_eq!(player(&["1.2.3.4, 198.51.100.7"]), Ok(ip("198.51.100.7")));
        assert_eq!(player(&["garbage, 198.51.100.7"]), Ok(ip("198.51.100.7")));
        // A proxy in front of a proxy.
        assert_eq!(
            player(&["1.2.3.4, 198.51.100.7, 2400:cb00::9"]),
            Ok(ip("198.51.100.7"))
        );
        assert_eq!(
            player(&["1.2.3.4, 198.51.100.7", "10.9.9.9"]),
            Ok(ip("198.51.100.7"))
        );
        // Several lines are one list, in order.
        assert_eq!(player(&["198.51.100.7", "1.2.3.4"]), Ok(ip("1.2.3.4")));
        // All of them proxies: the leftmost.
        assert_eq!(player(&["10.1.1.1, 10.2.2.2"]), Ok(ip("10.1.1.1")));
        // Ports, brackets, and IPv4 in IPv6.
        assert_eq!(player(&["198.51.100.7:51234"]), Ok(ip("198.51.100.7")));
        assert_eq!(player(&["[2001:db8::7]:51234"]), Ok(ip("2001:db8::7")));
        assert_eq!(player(&["[2001:db8::7]"]), Ok(ip("2001:db8::7")));
        assert_eq!(player(&[" 2001:db8::7 "]), Ok(ip("2001:db8::7")));
        assert_eq!(player(&["::ffff:198.51.100.7"]), Ok(ip("198.51.100.7")));
        // A proxy that forwards nothing, or something else.
        assert!(player(&[]).is_err());
        assert!(player(&[""]).is_err());
        assert!(player(&["unknown"]).is_err());
        assert!(player(&["198.51.100.7, unknown"]).is_err());
        assert!(player(&["198.51.100.7,"]).is_err());
        assert!(player(&["2001:db8::7%eth0"]).is_err());
        // A proxy's address in IPv6 form is still the proxy.
        assert_eq!(
            named.player(ip("::ffff:10.0.0.2"), &["198.51.100.7"]),
            Ok(ip("198.51.100.7"))
        );
    }

    #[test]
    fn a_client_that_is_no_proxy_is_its_own_address() {
        let named = proxies(&["10.0.0.0/8"]);
        assert_eq!(
            named.player(ip("198.51.100.7"), &["1.2.3.4"]),
            Ok(ip("198.51.100.7"))
        );
        assert_eq!(
            Proxies::default().player(ip("127.0.0.1"), &["1.2.3.4"]),
            Ok(ip("127.0.0.1"))
        );
        assert_eq!(
            Proxies::default().player(ip("::ffff:127.0.0.1"), &[]),
            Ok(ip("127.0.0.1"))
        );
    }
}
