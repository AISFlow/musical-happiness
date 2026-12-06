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
//! An address written in the URL is connected to without the resolver: every caller
//! checks a target first ([`check_target`]), and may refuse more on top of it.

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

/// Why [`check_target`] refuses a target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum Refusal {
    /// It has no host.
    #[error("the address has no host")]
    NoHost,
    /// It is not `https`, nor `http` where any address is allowed.
    #[error("the address is not https")]
    NotHttps,
    /// It carries a user or a password.
    #[error("the address carries credentials")]
    Credentials,
    /// Its host is an address that is not allowed.
    #[error("the address is not public")]
    NotPublic,
}

/// Checks what can be checked of a target before it is resolved: a host; `https`, or
/// `http` too where `addresses` is [`Addresses::Any`]; no user or password; a host that,
/// if it is an address, is one `addresses` allows. Any port of a host that is allowed.
///
/// # Errors
///
/// Returns why the target is refused.
pub fn check_target(url: &Url, addresses: Addresses) -> Result<(), Refusal> {
    if url.host_str().is_none_or(str::is_empty) {
        return Err(Refusal::NoHost);
    }
    match (addresses, url.scheme()) {
        (_, "https") | (Addresses::Any, "http") => {}
        _ => return Err(Refusal::NotHttps),
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(Refusal::Credentials);
    }
    if let Some(address) = literal_address(url)
        && !addresses.allows(address)
    {
        return Err(Refusal::NotPublic);
    }
    Ok(())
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
    /// No answer ever, for the tests of a resolver that does not answer.
    #[cfg(test)]
    Never,
}

impl std::fmt::Debug for Lookup {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::System => f.write_str("System"),
            #[cfg(test)]
            Self::Given(_) => f.write_str("Given"),
            #[cfg(test)]
            Self::Never => f.write_str("Never"),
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

    /// A resolver for `addresses` that never answers.
    #[cfg(test)]
    pub(crate) const fn never_answering(addresses: Addresses) -> Self {
        Self {
            addresses,
            lookup: Lookup::Never,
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
            #[cfg(test)]
            Lookup::Never => std::future::pending().await,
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
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::receiver::{Answer, Receiver};
    use super::*;

    fn public(text: &str) -> bool {
        is_public(text.parse().expect("an address"))
    }

    fn ip(text: &str) -> IpAddr {
        text.parse().expect("an address")
    }

    #[test]
    fn only_addresses_of_hosts_on_the_internet_are_public() {
        for yes in [
            "1.1.1.1",
            "8.8.8.8",
            "93.184.216.34",
            "2606:4700:4700::1111",
            "2a00:1450:4001::200e",
            "::ffff:8.8.8.8",
        ] {
            assert!(public(yes), "{yes}");
        }
        for no in [
            "0.0.0.0",
            "0.1.2.3",
            "127.0.0.1",
            "127.255.0.1",
            "10.0.0.1",
            "172.16.0.1",
            "172.31.255.255",
            "192.168.1.1",
            "169.254.169.254",
            "100.64.0.1",
            "192.0.0.8",
            "192.0.2.1",
            "192.88.99.1",
            "198.18.0.1",
            "198.51.100.1",
            "203.0.113.1",
            "224.0.0.1",
            "240.0.0.1",
            "255.255.255.255",
            "::",
            "::1",
            "fc00::1",
            "fd12:3456::1",
            "fe80::1",
            "ff02::1",
            "::ffff:127.0.0.1",
            "::ffff:10.0.0.1",
            "::ffff:169.254.169.254",
            "::127.0.0.1",
            "64:ff9b::a00:1",
            "2001::1",
            "2001:db8::1",
            "2002:a00:1::1",
            "3fff::1",
        ] {
            assert!(!public(no), "{no}");
        }
    }

    /// An address in the URL is read in its plain form, and refused unless it is allowed.
    #[test]
    fn a_target_is_https_without_credentials_at_an_address_that_is_allowed() {
        use Refusal::{Credentials, NoHost, NotHttps, NotPublic};
        let (public, any) = (Addresses::PublicOnly, Addresses::Any);
        for (url, to, refused) in [
            ("HTTPS://hooks.example.com:5432/x", public, None),
            ("http://hooks.example.com/x", public, Some(NotHttps)),
            ("https://u@hooks.example.com/x", any, Some(Credentials)),
            ("https://0x7f.1/x", public, Some(NotPublic)),
            ("https://2130706433/x", public, Some(NotPublic)),
            ("https://[::ffff:127.0.0.1]/x", public, Some(NotPublic)),
            ("unix:/run/socket", any, Some(NoHost)),
            ("http://[::1]:9/x", any, None),
        ] {
            let url = Url::parse(url).expect("a URL");
            assert_eq!(check_target(&url, to).err(), refused, "{url}");
        }
        let url = Url::parse("https://0x7f.1/x").expect("a URL");
        assert_eq!(literal_address(&url), Some(ip("127.0.0.1")));
    }

    /// A name that resolves to an address that is not public, or to such an address among
    /// public ones, is refused whole; with `Addresses::Any` it is not.
    #[tokio::test]
    async fn a_name_that_resolves_to_an_address_that_is_not_public_is_refused() {
        for answer in [
            vec!["169.254.169.254"],
            vec!["127.0.0.1"],
            vec!["::1"],
            vec!["10.0.0.1"],
            vec!["172.16.0.1"],
            vec!["192.168.1.1"],
            vec!["fe80::1"],
            vec!["169.254.1.1"],
            vec!["::ffff:127.0.0.1"],
            vec!["::ffff:169.254.169.254"],
            vec!["93.184.216.34", "10.0.0.1"],
            vec![],
        ] {
            let given: Vec<IpAddr> = answer.iter().map(|text| ip(text)).collect();
            let resolver =
                CheckedResolver::answering(Addresses::PublicOnly, move |_| given.clone());
            let refused = resolver
                .checked("hooks.example.test")
                .await
                .expect_err("refused");
            assert!(
                refused.downcast_ref::<RefusedAddress>().is_some(),
                "{answer:?}: {refused}"
            );
        }
        let resolver = CheckedResolver::answering(Addresses::Any, |_| vec![ip("10.0.0.1")]);
        assert!(resolver.checked("hooks.example.test").await.is_ok());
        let resolver = CheckedResolver::answering(Addresses::PublicOnly, |_| {
            vec![ip("93.184.216.34"), ip("2606:4700:4700::1111")]
        });
        assert!(resolver.checked("hooks.example.test").await.is_ok());
    }

    /// The system's resolver is checked as the given answers are.
    #[tokio::test]
    async fn localhost_from_the_system_resolver_is_refused() {
        let refused = CheckedResolver::new(Addresses::PublicOnly)
            .checked("localhost")
            .await
            .expect_err("refused");
        assert!(
            refused.downcast_ref::<RefusedAddress>().is_some(),
            "{refused}"
        );
    }

    /// A receiver on a loopback port: `/moved` answers 307 to `/elsewhere`, anything else
    /// 200.
    async fn receiver() -> Receiver {
        Receiver::start(|path| {
            if path == "/moved" {
                Answer::Redirect(307, "/elsewhere")
            } else {
                Answer::Status(200)
            }
        })
        .await
    }

    /// The client connects to the addresses the resolver checked: a name the system does
    /// not know reaches the receiver it was answered with.
    #[tokio::test]
    async fn the_client_connects_to_the_address_that_was_checked() {
        let receiver = receiver().await;
        let resolver = CheckedResolver::answering(Addresses::Any, |_| vec![ip("127.0.0.1")]);
        let client = guarded_client_with(resolver).build().expect("a client");
        let response = client
            .post(format!("http://hooks.example.test:{}/", receiver.port))
            .send()
            .await
            .expect("reached");
        assert!(response.status().is_success());
        assert_eq!(receiver.count("/"), 1);
    }

    /// A name that resolved to a public address when it was checked, and to a loopback one
    /// when the request connects, is refused then: every connection is checked as it is
    /// resolved, and the receiver hears nothing.
    #[tokio::test]
    async fn an_answer_that_changes_between_the_check_and_the_connection_is_refused() {
        let receiver = receiver().await;
        let calls = Arc::new(AtomicUsize::new(0));
        let resolver = CheckedResolver::answering(Addresses::PublicOnly, {
            let calls = Arc::clone(&calls);
            move |_| {
                if calls.fetch_add(1, Ordering::SeqCst) == 0 {
                    vec![ip("93.184.216.34")]
                } else {
                    vec![ip("127.0.0.1")]
                }
            }
        });
        assert!(resolver.checked("rebinding.example.test").await.is_ok());
        let client = guarded_client_with(resolver).build().expect("a client");
        let error = client
            .post(format!("http://rebinding.example.test:{}/", receiver.port))
            .send()
            .await
            .expect_err("refused");
        assert!(is_refused_address(&error), "{error}");
        assert!(receiver.heard().is_empty());
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    }

    /// A redirect is answered, not followed: what it points at is never asked.
    #[tokio::test]
    async fn a_redirect_is_not_followed() {
        let receiver = receiver().await;
        let resolver = CheckedResolver::answering(Addresses::Any, |_| vec![ip("127.0.0.1")]);
        let client = guarded_client_with(resolver).build().expect("a client");
        let response = client
            .post(format!("http://hooks.example.test:{}/moved", receiver.port))
            .send()
            .await
            .expect("answered");
        assert_eq!(response.status().as_u16(), 307);
        assert_eq!(receiver.count("/moved"), 1);
        assert_eq!(receiver.count("/elsewhere"), 0);
    }
}
