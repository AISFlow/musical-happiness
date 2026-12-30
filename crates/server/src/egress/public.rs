//! Which addresses are public: the ones a host on the internet has.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

/// Whether an address is public: one that a host on the internet has. IPv4-mapped IPv6
/// addresses (`::ffff:a.b.c.d`) are unwrapped and judged by the IPv4 rules; other IPv6
/// addresses that embed or translate IPv4 (compatible, NAT64, 6to4, Teredo) are refused
/// in `is_public_v6` because what they reach is not plain from the IPv6 address alone.
#[must_use]
pub fn is_public(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(address) => is_public_v4(address),
        IpAddr::V6(address) => match address.to_ipv4_mapped() {
            Some(mapped) => is_public_v4(mapped),
            None => is_public_v6(address),
        },
    }
}

fn is_public_v4(address: Ipv4Addr) -> bool {
    let [a, b, c, _] = address.octets();
    let special = address.is_unspecified()
        || address.is_loopback()
        || address.is_private()
        || address.is_link_local()
        || address.is_multicast()
        || address.is_broadcast()
        || address.is_documentation()
        || a == 0
        // Shared address space (RFC 6598).
        || (a == 100 && (64..128).contains(&b))
        // IETF protocol assignments (RFC 6890).
        || (a == 192 && b == 0 && c == 0)
        // Benchmarking (RFC 2544).
        || (a == 198 && (b == 18 || b == 19))
        // The relays of 6to4 (RFC 7526).
        || (a == 192 && b == 88 && c == 99)
        // Reserved, 240.0.0.0/4.
        || a >= 240;
    !special
}

fn is_public_v6(address: Ipv6Addr) -> bool {
    let segments = address.segments();
    // Global unicast is 2000::/3; everything else (loopback, unspecified, unique local,
    // link-local, multicast, IPv4-compatible, NAT64 64:ff9b::/96) is not public.
    if segments[0] & 0xe000 != 0x2000 {
        return false;
    }
    let special =
        // IETF protocol assignments, 2001::/23 (Teredo, benchmarking, ORCHID), and
        // documentation, 2001:db8::/32 and 3fff::/20.
        (segments[0] == 0x2001 && (segments[1] < 0x0200 || segments[1] == 0x0db8))
        || (segments[0] == 0x3fff && segments[1] < 0x1000)
        // 6to4, 2002::/16, which carries an IPv4 address.
        || segments[0] == 0x2002;
    !special
}
