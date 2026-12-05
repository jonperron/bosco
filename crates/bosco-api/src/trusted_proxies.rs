//! `TRUSTED_PROXIES`: the reverse proxies whose `X-Forwarded-For` the public routes believe.

use std::net::IpAddr;

/// IP ranges, each an address and a prefix length. Empty (the default): no proxy is trusted,
/// loopback included, and every client is its TCP peer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrustedProxies(Vec<(IpAddr, u8)>);

impl TrustedProxies {
    /// A comma-separated list of IP addresses and CIDR ranges, IPv4 or IPv6
    /// (`172.17.0.1/32, fd00::/8`); a bare address is one host. Blank entries are skipped. The
    /// error names the first entry that is neither.
    pub fn parse(raw: &str) -> Result<Self, String> {
        raw.split(',')
            .map(str::trim)
            .filter(|entry| !entry.is_empty())
            .map(|entry| {
                parse_range(entry).ok_or_else(|| {
                    format!(
                        "TRUSTED_PROXIES: \"{entry}\" is not an IP address or CIDR range \
                         (such as 172.17.0.1/32 or fd00::/8)"
                    )
                })
            })
            .collect::<Result<_, _>>()
            .map(Self)
    }

    /// `peer` is inside one of the ranges; an IPv4-mapped IPv6 peer (a dual-stack socket)
    /// matches as its IPv4 address.
    pub fn contains(&self, peer: IpAddr) -> bool {
        let peer = peer.to_canonical();
        self.0
            .iter()
            .any(|&(network, prefix)| masked(network, prefix) == masked(peer, prefix))
    }
}

fn parse_range(entry: &str) -> Option<(IpAddr, u8)> {
    let (address, prefix) = match entry.split_once('/') {
        Some((address, prefix)) => (address, Some(prefix)),
        None => (entry, None),
    };
    let address: IpAddr = address.parse().ok()?;
    let width: u8 = if address.is_ipv4() { 32 } else { 128 };
    let prefix = match prefix {
        None => width,
        // Digits only: `u8::from_str` would also take `+8`.
        Some(digits) if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) => {
            digits.parse().ok().filter(|prefix| *prefix <= width)?
        }
        Some(_) => return None,
    };
    // An IPv4-mapped range (`::ffff:10.0.0.0/104`) is stored as IPv4, as peers are matched.
    match address.to_canonical() {
        IpAddr::V4(v4) if address.is_ipv6() => Some((IpAddr::V4(v4), prefix.checked_sub(96)?)),
        _ => Some((address, prefix)),
    }
}

/// The first `prefix` bits of `ip`, with its family; addresses of another family never match.
fn masked(ip: IpAddr, prefix: u8) -> (bool, u128) {
    match ip {
        IpAddr::V4(v4) => {
            let mask = u32::MAX.checked_shl(32u32.saturating_sub(prefix.into()));
            (true, u128::from(v4.to_bits() & mask.unwrap_or(0)))
        }
        IpAddr::V6(v6) => {
            let mask = u128::MAX.checked_shl(128u32.saturating_sub(prefix.into()));
            (false, v6.to_bits() & mask.unwrap_or(0))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    #[test]
    fn blank_trusts_nothing() {
        for raw in ["", " ", " , "] {
            let proxies = TrustedProxies::parse(raw).unwrap();
            assert_eq!(proxies, TrustedProxies::default(), "{raw:?}");
            for peer in ["127.0.0.1", "::1", "172.17.0.1"] {
                assert!(
                    !proxies.contains(ip(peer)),
                    "{raw:?}: {peer} is not trusted"
                );
            }
        }
    }

    #[test]
    fn matches_addresses_and_ranges_of_both_families() {
        let proxies = TrustedProxies::parse(" 172.17.0.1/32 ,10.1.0.0/16, fd00::/8,::1").unwrap();
        for inside in [
            "172.17.0.1",
            "::ffff:172.17.0.1",
            "10.1.255.3",
            "fd12::7",
            "::1",
        ] {
            assert!(proxies.contains(ip(inside)), "{inside} is trusted");
        }
        for outside in ["172.17.0.2", "10.2.0.1", "fe80::1", "127.0.0.1", "::2"] {
            assert!(!proxies.contains(ip(outside)), "{outside} is not trusted");
        }
        let everything = TrustedProxies::parse("0.0.0.0/0,::/0").unwrap();
        assert!(
            everything.contains(ip("203.0.113.5")),
            "/0 holds every IPv4"
        );
        assert!(
            everything.contains(ip("2001:db8::1")),
            "/0 holds every IPv6"
        );
        let v4_only = TrustedProxies::parse("0.0.0.0/0").unwrap();
        assert!(
            !v4_only.contains(ip("2001:db8::1")),
            "an IPv4 range holds no IPv6"
        );
        assert!(
            TrustedProxies::parse("10.0.0.9/8")
                .unwrap()
                .contains(ip("10.200.0.1")),
            "host bits under the prefix are ignored"
        );
        let mapped = TrustedProxies::parse("::ffff:172.18.0.0/112, ::ffff:10.0.0.1").unwrap();
        assert_eq!(
            mapped,
            TrustedProxies::parse("172.18.0.0/16, 10.0.0.1").unwrap(),
            "IPv4-mapped entries are IPv4 ranges"
        );
        assert!(
            mapped.contains(ip("172.18.3.4")),
            "a mapped range matches its IPv4 peers"
        );
    }

    #[test]
    fn refuses_what_is_not_an_address_or_a_range() {
        for bad in [
            "proxy.example",
            "172.17.0.1/33",
            "fd00::/129",
            "10.0.0.0/",
            "10.0.0.0/+8",
            "10.0.0.0/8/8",
            "172.17.0.1:80",
            "[::1]",
            "::ffff:10.0.0.0/95",
        ] {
            let error = TrustedProxies::parse(&format!("10.0.0.1, {bad}")).unwrap_err();
            assert!(error.contains(&format!("\"{bad}\"")), "{bad}: {error}");
        }
    }
}
