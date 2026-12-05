//! The one guard of the requests the server sends to addresses that people named: an
//! organization's login provider, its webhooks, the certificates of a mail service.
//!
//! A client built by [`guarded_client`]
//!
//! * resolves a host with [`CheckedResolver`], which refuses the whole answer if one of
//!   its addresses is not allowed (no loopback, private, link-local, shared,
//!   documentation or reserved address, and none of these written as an IPv4-mapped
//!   IPv6 address), unless [`Addresses::Any`] lets it go anywhere;
//! * connects to the addresses that resolver checked, not to those of a second
//!   resolution: what a name resolves to later does not move a connection;
//! * does not follow a redirect, and takes no proxy.
//!
//! An address written in the URL is connected to without the resolver: who takes such
//! a URL checks it first ([`literal_address`]).

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;

use reqwest::Url;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use thiserror::Error;

/// Which addresses an outbound target may be at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Addresses {
    /// Public addresses only.
    PublicOnly,
    /// Any address (`oidc_allow_private_addresses`, `webhook_allow_private_addresses`).
    Any,
}

impl Addresses {
    /// Whether an outbound target may be at `address`.
    #[must_use]
    pub fn allows(self, address: IpAddr) -> bool {
        match self {
            Self::Any => true,
            Self::PublicOnly => is_public(address),
        }
    }
}

/// A client builder that resolves through [`CheckedResolver`] for `addresses`, follows
/// no redirect and takes no proxy: the start of every client of the guarded requests.
/// What it is built with besides (timeouts, `https_only`, roots) is the caller's.
pub fn guarded_client(addresses: Addresses) -> reqwest::ClientBuilder {
    guarded_client_with(CheckedResolver::new(addresses))
}

/// [`guarded_client`] with this resolver: for the tests that give it their answers.
pub(crate) fn guarded_client_with(resolver: CheckedResolver) -> reqwest::ClientBuilder {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .dns_resolver(Arc::new(resolver))
}

/// The address a URL names as its host, if it names one rather than a name: such a
/// host is connected to as it is, without the resolver. The parser has written it in
/// its plain form by then: `0x7f.1` is `127.0.0.1`, and an IPv6 address is in brackets.
#[must_use]
pub fn literal_address(url: &Url) -> Option<IpAddr> {
    let host = url.host_str()?;
    host.strip_prefix('[')
        .and_then(|host| host.strip_suffix(']'))
        .unwrap_or(host)
        .parse::<IpAddr>()
        .ok()
}

/// Whether a failed request failed because the resolver refused the host's addresses.
#[must_use]
pub fn is_refused_address(error: &reqwest::Error) -> bool {
    let mut source: Option<&(dyn std::error::Error + 'static)> = Some(error);
    while let Some(current) = source {
        if current.downcast_ref::<RefusedAddress>().is_some() {
            return true;
        }
        source = current.source();
    }
    false
}

/// The resolver refused a host for its addresses.
#[derive(Debug, Error)]
#[error("the host resolves to an address that is not allowed")]
pub struct RefusedAddress;

/// The addresses a test answers a name with.
#[cfg(test)]
type Answers = Arc<dyn Fn(&str) -> Vec<IpAddr> + Send + Sync>;

/// Where a [`CheckedResolver`] asks what a name resolves to.
#[derive(Clone)]
enum Lookup {
    /// The system's resolver.
    System,
    /// A fixed answer for each call, for the tests.
    #[cfg(test)]
    Given(Answers),
}

impl std::fmt::Debug for Lookup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::System => f.write_str("System"),
            #[cfg(test)]
            Self::Given(_) => f.write_str("Given"),
        }
    }
}

/// The resolver of the guarded clients: the system's, whose answer is refused whole if
/// one of its addresses is not allowed.
#[derive(Debug, Clone)]
pub struct CheckedResolver {
    addresses: Addresses,
    lookup: Lookup,
}

impl CheckedResolver {
    /// A resolver for `addresses`, asking the system.
    #[must_use]
    pub const fn new(addresses: Addresses) -> Self {
        Self {
            addresses,
            lookup: Lookup::System,
        }
    }

    /// A resolver for `addresses` that is answered `answer(name)` for each name.
    #[cfg(test)]
    pub(crate) fn answering(
        addresses: Addresses,
        answer: impl Fn(&str) -> Vec<IpAddr> + Send + Sync + 'static,
    ) -> Self {
        Self {
            addresses,
            lookup: Lookup::Given(Arc::new(answer)),
        }
    }

    /// What `host` resolves to, each address allowed; [`RefusedAddress`] if one is
    /// not, or there are none.
    ///
    /// # Errors
    ///
    /// Returns the resolver's error, or [`RefusedAddress`].
    pub async fn checked(
        &self,
        host: &str,
    ) -> Result<Vec<SocketAddr>, Box<dyn std::error::Error + Send + Sync>> {
        let found: Vec<SocketAddr> = match &self.lookup {
            Lookup::System => tokio::net::lookup_host((host, 0)).await?.collect(),
            #[cfg(test)]
            Lookup::Given(answer) => answer(host)
                .into_iter()
                .map(|address| SocketAddr::new(address, 0))
                .collect(),
        };
        // A name with one address that may not be reached is refused whole: it is
        // not for the client to pick the harmless ones and be turned away to the
        // others by a second answer.
        if found.is_empty() || !found.iter().all(|found| self.addresses.allows(found.ip())) {
            return Err(Box::new(RefusedAddress));
        }
        Ok(found)
    }
}

impl Resolve for CheckedResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let resolver = self.clone();
        let host = name.as_str().to_owned();
        Box::pin(async move {
            let found: Addrs = Box::new(resolver.checked(&host).await?.into_iter());
            Ok(found)
        })
    }
}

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

#[cfg(test)]
pub(crate) mod receiver;
#[cfg(test)]
mod tests;
