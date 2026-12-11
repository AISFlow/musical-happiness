//! The rules for the infrastructure: private host names, R2 account endpoints, and IP
//! addresses that are neither private nor set aside for documentation.
//!
//! They are classes, never a list of hosts: names under a suffix only a private network
//! resolves, the Tailscale ranges, and any public address outside the ranges RFC 5737,
//! RFC 3849 and RFC 9637 keep for documentation. As in [`super::rules`], each rule
//! starts from the standard library's search for a dot or a colon.

use std::net::{Ipv4Addr, Ipv6Addr};

use super::rules::{Hits, is_word_byte, is_word_start};

pub(super) const PRIVATE_HOST: &str = "private host name";
pub(super) const R2_ENDPOINT: &str = "Cloudflare R2 account endpoint";
pub(super) const IPV4: &str = "IPv4 address outside the private and documentation ranges";
pub(super) const IPV6: &str = "IPv6 address outside the private and documentation ranges";

/// Suffixes only a private network resolves: a tailnet, a home network, the internal
/// names of a cloud's network, a cluster, an intranet. (`.internal` alone is everyone's
/// placeholder: `host.docker.internal`, `bridge.internal`.)
const PRIVATE_SUFFIXES: [&str; 10] = [
    ".ts.net",
    ".home.arpa",
    ".oraclevcn.com",
    ".oraclecloud.internal",
    ".compute.internal",
    ".ec2.internal",
    ".cluster.local",
    ".intranet",
    ".lan",
    ".corp",
];

/// Suffixes that are also words of prose and code (`a.lan`, `x.corp`): refused only
/// where the name is an address (after `//` or `@`, before `:` or `/`).
const WORDLIKE_SUFFIXES: [&str; 2] = [".lan", ".corp"];

/// The host of R2's S3 endpoint, after the 32 hex digits of the account.
const R2_HOST: &str = ".r2.cloudflarestorage.com";

/// The hex digits of a Cloudflare account ID.
const ACCOUNT_DIGITS: usize = 32;

/// The longest IPv6 address written out, with an IPv4 tail.
const MAX_IPV6_CHARS: usize = 45;

/// Addresses that are everyone's, which code and tests name: the first two of the
/// shared range (100.64.0.0/10) the egress rules are tried at, resolvers, the old
/// address of `example.com`, and `1.2.3.4`.
const SHARED_IPV4: [[u8; 4]; 9] = [
    [100, 64, 0, 0],
    [100, 64, 0, 1],
    [1, 1, 1, 1],
    [1, 0, 0, 1],
    [1, 2, 3, 4],
    [8, 8, 8, 8],
    [8, 8, 4, 4],
    [9, 9, 9, 9],
    [93, 184, 216, 34],
];

/// The public resolvers' IPv6 addresses.
const SHARED_IPV6: [[u16; 8]; 4] = [
    [0x2001, 0x4860, 0x4860, 0, 0, 0, 0, 0x8888],
    [0x2001, 0x4860, 0x4860, 0, 0, 0, 0, 0x8844],
    [0x2606, 0x4700, 0x4700, 0, 0, 0, 0, 0x1111],
    [0x2606, 0x4700, 0x4700, 0, 0, 0, 0, 0x1001],
];

/// Runs the host-name and address rules on `text`.
pub(super) fn check(text: &str, hits: &mut Hits) {
    dotted(text, hits);
    ipv6(text, hits);
}

/// The rules that start from a dot: host names, R2 endpoints, IPv4 addresses.
fn dotted(text: &str, hits: &mut Hits) {
    let bytes = text.as_bytes();
    let mut quad_end = 0;
    for (dot, _) in text.match_indices('.') {
        let rest = &text[dot..];
        let suffix_may_follow = matches!(
            bytes.get(dot + 1),
            Some(b't' | b'h' | b'o' | b'c' | b'e' | b'i' | b'l')
        );
        if suffix_may_follow
            && let Some(suffix) = PRIVATE_SUFFIXES
                .iter()
                .find(|suffix| rest.starts_with(**suffix))
            && let Some(start) = private_host(bytes, dot, suffix)
        {
            hits.push((start, PRIVATE_HOST.to_owned()));
        }
        if rest.starts_with(R2_HOST)
            && dot >= ACCOUNT_DIGITS
            && bytes[dot - ACCOUNT_DIGITS..dot]
                .iter()
                .all(u8::is_ascii_hexdigit)
            && (dot == ACCOUNT_DIGITS || !is_word_byte(bytes[dot - ACCOUNT_DIGITS - 1]))
        {
            hits.push((dot - ACCOUNT_DIGITS, R2_ENDPOINT.to_owned()));
        }
        let digits_around = dot > 0
            && bytes[dot - 1].is_ascii_digit()
            && bytes.get(dot + 1).is_some_and(u8::is_ascii_digit);
        if dot >= quad_end
            && digits_around
            && let Some((start, end)) = public_quad(text, dot)
        {
            hits.push((start, IPV4.to_owned()));
            quad_end = end;
        }
    }
}

/// Where the host name that ends in `suffix` at `dot` starts, if it is one.
fn private_host(bytes: &[u8], dot: usize, suffix: &str) -> Option<usize> {
    let host_byte = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'-';
    let end = dot + suffix.len();
    if bytes.get(end).is_some_and(|&after| host_byte(after)) {
        return None;
    }
    let start = bytes[..dot]
        .iter()
        .rposition(|&byte| !(host_byte(byte) || byte == b'.'))
        .map_or(0, |index| index + 1);
    let named = start < dot && bytes[start] != b'.';
    let address = !WORDLIKE_SUFFIXES.contains(&suffix)
        || matches!(
            start.checked_sub(1).map(|index| bytes[index]),
            Some(b'/' | b'@')
        )
        || matches!(bytes.get(end), Some(b':' | b'/'));
    (named && address).then_some(start)
}

/// The dotted quad around `dot`, where it starts and ends, if it is written as an
/// address and is one that is ours to hide.
fn public_quad(text: &str, dot: usize) -> Option<(usize, usize)> {
    let bytes = text.as_bytes();
    let quad_byte = |byte: &u8| byte.is_ascii_digit() || *byte == b'.';
    let start = bytes[..dot]
        .iter()
        .rposition(|byte| !quad_byte(byte))
        .map_or(0, |index| index + 1);
    let end = bytes[dot..]
        .iter()
        .position(|byte| !quad_byte(byte))
        .map_or(bytes.len(), |index| dot + index);
    let literal = text[start..end].trim_end_matches('.');
    let written = is_quad_position(bytes, start, start + literal.len());
    let address = parse_quad(literal)?;
    (written && is_ours_to_hide_v4(address)).then_some((start, end))
}

fn is_quad_position(bytes: &[u8], start: usize, end: usize) -> bool {
    let before = start.checked_sub(1).map(|index| bytes[index]);
    let after = bytes.get(end).copied();
    let joined = |byte: u8| is_word_byte(byte) || matches!(byte, b'-' | b'.');
    if before.is_some_and(joined) || after.is_some_and(joined) {
        return false;
    }
    // `Chrome/140.0.0.0`: a version after a name, not an address.
    if before == Some(b'/') && start >= 2 && bytes[start - 2].is_ascii_alphanumeric() {
        return false;
    }
    // What leads it past spaces: `host: 198.51.100.7` and `- 198.51.100.7` are
    // addresses, `section 3.1.1.1` is prose.
    let lead = bytes[..start].iter().rev().find(|&&byte| byte != b' ');
    matches!(
        lead,
        None | Some(b'"' | b'\'' | b'`' | b'/' | b'@' | b'=' | b':' | b'[' | b',' | b'(' | b'-')
    ) && matches!(
        after,
        None | Some(b':' | b'/' | b'"' | b'\'' | b'`' | b']' | b',' | b')' | b' ' | b';' | b'\n')
    )
}

/// Four decimal octets without leading zeros: `1.02.3.4` is a version, not an address.
fn parse_quad(literal: &str) -> Option<Ipv4Addr> {
    let mut octets = [0_u8; 4];
    let mut parts = literal.split('.');
    for octet in &mut octets {
        let part = parts.next()?;
        if part.is_empty() || (part.len() > 1 && part.starts_with('0')) {
            return None;
        }
        *octet = part.parse().ok()?;
    }
    parts.next().is_none().then_some(Ipv4Addr::from(octets))
}

/// A Tailscale address, or a public one that is not everyone's.
fn is_ours_to_hide_v4(address: Ipv4Addr) -> bool {
    let [a, b, c, _] = address.octets();
    let tailscale = a == 100 && (64..=127).contains(&b);
    let set_aside = address.is_private()
        || address.is_loopback()
        || address.is_link_local()
        || address.is_unspecified()
        || address.is_broadcast()
        || address.is_documentation()
        || a == 0
        || a >= 224
        || (a == 192 && b == 0 && c == 0)
        || (a == 192 && b == 88 && c == 99)
        || (a == 198 && (b == 18 || b == 19));
    (tailscale || !set_aside) && !SHARED_IPV4.contains(&address.octets())
}

/// Groups of hex digits joined by two colons or more that parse as an IPv6 address.
fn ipv6(text: &str, hits: &mut Hits) {
    let bytes = text.as_bytes();
    let group = |byte: &u8| byte.is_ascii_hexdigit() || matches!(byte, b':' | b'.');
    let mut skip_to = 0;
    for (colon, _) in text.match_indices(':') {
        if colon < skip_to {
            continue;
        }
        let head = bytes[..colon]
            .iter()
            .rev()
            .take_while(|byte| byte.is_ascii_hexdigit())
            .count();
        let start = colon - head;
        let end = bytes[colon..]
            .iter()
            .take(MAX_IPV6_CHARS + 1)
            .position(|byte| !group(byte))
            .map_or(bytes.len().min(colon + MAX_IPV6_CHARS + 1), |index| {
                colon + index
            });
        skip_to = end;
        let literal = text[start..end].trim_end_matches(['.', ':']);
        let free =
            is_word_start(bytes, start) && bytes.get(end).is_none_or(|&after| !is_word_byte(after));
        if head <= 4
            && free
            && literal.len() <= MAX_IPV6_CHARS
            && literal.matches(':').count() >= 2
            && literal.bytes().any(|byte| byte.is_ascii_digit())
            && let Ok(address) = literal.parse::<Ipv6Addr>()
            && is_ours_to_hide_v6(address)
        {
            hits.push((start, IPV6.to_owned()));
        }
    }
}

/// A Tailscale address, or a global unicast one outside the documentation ranges and
/// the public resolvers.
fn is_ours_to_hide_v6(address: Ipv6Addr) -> bool {
    let segments = address.segments();
    if segments[..3] == [0xfd7a, 0x115c, 0xa1e0] {
        return true;
    }
    if let Some(v4) = address.to_ipv4_mapped() {
        return is_ours_to_hide_v4(v4);
    }
    let global_unicast = segments[0] & 0xe000 == 0x2000;
    let set_aside = segments[0] == 0x2002
        || (segments[0] == 0x2001 && (segments[1] < 0x0200 || segments[1] == 0x0db8))
        || (segments[0] == 0x3fff && segments[1] <= 0x0fff)
        || SHARED_IPV6.contains(&segments);
    global_unicast && !set_aside
}
