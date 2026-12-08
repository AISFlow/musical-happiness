//! The live properties the server computes (RFC 4918 §15, RFC 4331 §3–4) and how
//! their values are written.

use std::fmt;
use std::sync::LazyLock;
use std::time::Duration;

use jiff::Timestamp;
use jiff::fmt::rfc2822::DateTimePrinter;

use super::name::PropertyName;
use super::value::Property;
use super::write::{D, Xml};
use crate::header::Depth;
use crate::href::Href;
use crate::token::{EntityTag, LockToken};

/// Whether a lock is the only one on what it covers (§6.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LockScope {
    /// `DAV:exclusive`
    Exclusive,
    /// `DAV:shared`
    Shared,
}

impl LockScope {
    fn local(self) -> &'static str {
        match self {
            LockScope::Exclusive => "exclusive",
            LockScope::Shared => "shared",
        }
    }
}

/// Whether a resource is a collection, as `DAV:resourcetype` says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ResourceKind {
    /// A collection: `<D:resourcetype><D:collection/></D:resourcetype>`.
    Collection,
    /// A resource that is not: an empty `<D:resourcetype/>`.
    Resource,
}

/// The name of a live property the server computes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LiveName {
    /// `DAV:creationdate`
    CreationDate,
    /// `DAV:displayname`
    DisplayName,
    /// `DAV:getcontentlength`
    GetContentLength,
    /// `DAV:getcontenttype`
    GetContentType,
    /// `DAV:getetag`
    GetEtag,
    /// `DAV:getlastmodified`
    GetLastModified,
    /// `DAV:lockdiscovery`
    LockDiscovery,
    /// `DAV:resourcetype`
    ResourceType,
    /// `DAV:supportedlock`
    SupportedLock,
    /// `DAV:quota-available-bytes` (RFC 4331)
    QuotaAvailableBytes,
    /// `DAV:quota-used-bytes` (RFC 4331)
    QuotaUsedBytes,
}

impl LiveName {
    /// Every live name, as `propname` lists them.
    pub const ALL: [LiveName; 11] = [
        LiveName::CreationDate,
        LiveName::DisplayName,
        LiveName::GetContentLength,
        LiveName::GetContentType,
        LiveName::GetEtag,
        LiveName::GetLastModified,
        LiveName::LockDiscovery,
        LiveName::ResourceType,
        LiveName::SupportedLock,
        LiveName::QuotaAvailableBytes,
        LiveName::QuotaUsedBytes,
    ];

    /// The property's name, in WebDAV's namespace.
    pub fn name(self) -> &'static PropertyName {
        static NAMES: LazyLock<[PropertyName; 11]> = LazyLock::new(|| {
            [
                PropertyName::dav("creationdate"),
                PropertyName::dav("displayname"),
                PropertyName::dav("getcontentlength"),
                PropertyName::dav("getcontenttype"),
                PropertyName::dav("getetag"),
                PropertyName::dav("getlastmodified"),
                PropertyName::dav("lockdiscovery"),
                PropertyName::dav("resourcetype"),
                PropertyName::dav("supportedlock"),
                PropertyName::dav("quota-available-bytes"),
                PropertyName::dav("quota-used-bytes"),
            ]
        });
        let [
            created,
            display,
            length,
            media,
            etag,
            modified,
            discovery,
            kind,
            supported,
            available,
            used,
        ] = &*NAMES;
        match self {
            LiveName::CreationDate => created,
            LiveName::DisplayName => display,
            LiveName::GetContentLength => length,
            LiveName::GetContentType => media,
            LiveName::GetEtag => etag,
            LiveName::GetLastModified => modified,
            LiveName::LockDiscovery => discovery,
            LiveName::ResourceType => kind,
            LiveName::SupportedLock => supported,
            LiveName::QuotaAvailableBytes => available,
            LiveName::QuotaUsedBytes => used,
        }
    }

    /// Whether `allprop` gives the property: RFC 4331's quota properties it does not
    /// (§2), `propname` and a `prop` that names them do.
    pub fn is_in_allprop(self) -> bool {
        !matches!(
            self,
            LiveName::QuotaAvailableBytes | LiveName::QuotaUsedBytes
        )
    }
}

impl PropertyName {
    /// The live property of this name, if the server computes one: a `PROPFIND` gives
    /// its value, a `PROPPATCH` of it is the server's to refuse or to take.
    pub fn live(&self) -> Option<LiveName> {
        LiveName::ALL.into_iter().find(|live| live.name() == self)
    }
}

/// A time as WebDAV writes it, in whole seconds: `DAV:creationdate` as RFC 3339 and
/// `DAV:getlastmodified` (and `Last-Modified`, its [`Display`](fmt::Display)) as
/// RFC 9110's IMF-fixdate. Both write a year of four digits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct HttpTime(Timestamp);

/// A time before the year 0, which HTTP's dates cannot write.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("a time before the year 0 has no form in HTTP")]
pub struct TimeError;

impl TryFrom<Timestamp> for HttpTime {
    type Error = TimeError;

    fn try_from(time: Timestamp) -> Result<Self, Self::Error> {
        let whole = Timestamp::from_second(time.as_second())
            .expect("the whole second of a timestamp is a timestamp");
        let year = jiff::tz::TimeZone::UTC.to_datetime(whole).year();
        if year < 0 {
            Err(TimeError)
        } else {
            Ok(HttpTime(whole))
        }
    }
}

impl HttpTime {
    fn rfc3339(self) -> String {
        self.0.to_string()
    }
}

impl fmt::Display for HttpTime {
    /// `Sun, 06 Nov 1994 08:49:37 GMT`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let printed = DateTimePrinter::new()
            .timestamp_to_rfc9110_string(&self.0)
            .expect("an HttpTime's year is from 0 to 9999");
        f.write_str(&printed)
    }
}

/// A lock as `DAV:lockdiscovery` and the answer to `LOCK` write it (§14.1).
#[derive(Debug, Clone, Copy)]
pub struct ActiveLock<'a> {
    /// Exclusive or shared.
    pub scope: LockScope,
    /// [`Depth::Zero`] or [`Depth::Infinity`], as `LOCK` read it.
    pub depth: Depth,
    /// The `DAV:owner` the `LOCK` gave, as [`LockInfo::owner`](crate::LockInfo::owner) read it.
    pub owner: Option<&'a Property>,
    /// What is left of the lock's time.
    pub timeout: Duration,
    /// The token of the lock.
    pub token: &'a LockToken,
    /// The resource the lock was taken on.
    pub root: &'a Href,
}

/// A live property with its value, as a `PROPFIND` gives it.
#[derive(Debug, Clone, Copy)]
pub enum LiveProperty<'a> {
    /// `DAV:creationdate`, RFC 3339.
    CreationDate(HttpTime),
    /// `DAV:displayname`.
    DisplayName(&'a str),
    /// `DAV:getcontentlength`, in bytes.
    GetContentLength(u64),
    /// `DAV:getcontenttype`, a media type.
    GetContentType(&'a str),
    /// `DAV:getetag`.
    GetEtag(&'a EntityTag),
    /// `DAV:getlastmodified`, as `Last-Modified` writes it.
    GetLastModified(HttpTime),
    /// `DAV:lockdiscovery`: every lock that covers the resource.
    LockDiscovery(&'a [ActiveLock<'a>]),
    /// `DAV:resourcetype`.
    ResourceType(ResourceKind),
    /// Exclusive and shared write locks, the locks this server takes.
    SupportedLock,
    /// RFC 4331 §3. A collection without a quota leaves it out.
    QuotaAvailableBytes(u64),
    /// RFC 4331 §4.
    QuotaUsedBytes(u64),
}

impl LiveProperty<'_> {
    /// The name of the property.
    pub fn name(&self) -> LiveName {
        match self {
            LiveProperty::CreationDate(_) => LiveName::CreationDate,
            LiveProperty::DisplayName(_) => LiveName::DisplayName,
            LiveProperty::GetContentLength(_) => LiveName::GetContentLength,
            LiveProperty::GetContentType(_) => LiveName::GetContentType,
            LiveProperty::GetEtag(_) => LiveName::GetEtag,
            LiveProperty::GetLastModified(_) => LiveName::GetLastModified,
            LiveProperty::LockDiscovery(_) => LiveName::LockDiscovery,
            LiveProperty::ResourceType(_) => LiveName::ResourceType,
            LiveProperty::SupportedLock => LiveName::SupportedLock,
            LiveProperty::QuotaAvailableBytes(_) => LiveName::QuotaAvailableBytes,
            LiveProperty::QuotaUsedBytes(_) => LiveName::QuotaUsedBytes,
        }
    }

    /// Writes the property element with its value, under the prefix `D`.
    pub(crate) fn write(&self, xml: &mut Xml) {
        let local = self.name().name().local_name();
        match self {
            LiveProperty::CreationDate(time) => xml.dav_text(local, &time.rfc3339()),
            LiveProperty::GetLastModified(time) => xml.dav_text(local, &time.to_string()),
            LiveProperty::DisplayName(text) | LiveProperty::GetContentType(text) => {
                xml.dav_text(local, text);
            }
            LiveProperty::GetContentLength(bytes)
            | LiveProperty::QuotaAvailableBytes(bytes)
            | LiveProperty::QuotaUsedBytes(bytes) => xml.dav_text(local, &bytes.to_string()),
            LiveProperty::GetEtag(tag) => xml.dav_text(local, &tag.to_string()),
            LiveProperty::ResourceType(ResourceKind::Resource)
            | LiveProperty::LockDiscovery([]) => {
                xml.dav_empty(local);
            }
            LiveProperty::ResourceType(ResourceKind::Collection) => {
                within(xml, local, |xml| xml.dav_empty("collection"));
            }
            LiveProperty::SupportedLock => within(xml, local, |xml| {
                for scope in [LockScope::Exclusive, LockScope::Shared] {
                    within(xml, "lockentry", |xml| lock_kind(xml, scope));
                }
            }),
            LiveProperty::LockDiscovery(locks) => within(xml, local, |xml| {
                for lock in *locks {
                    if xml.is_full() {
                        return;
                    }
                    write_lock(xml, lock);
                }
            }),
        }
    }
}

/// `<D:local>`, what `inside` writes, `</D:local>`.
fn within(xml: &mut Xml, local: &str, inside: impl FnOnce(&mut Xml)) {
    let name = format!("{D}:{local}");
    xml.start(&name, &[]);
    inside(xml);
    xml.end(&name);
}

/// `<D:lockscope>` and `<D:locktype>` of a write lock of `scope`.
fn lock_kind(xml: &mut Xml, scope: LockScope) {
    within(xml, "lockscope", |xml| xml.dav_empty(scope.local()));
    within(xml, "locktype", |xml| xml.dav_empty("write"));
}

fn write_lock(xml: &mut Xml, lock: &ActiveLock<'_>) {
    within(xml, "activelock", |xml| {
        lock_kind(xml, lock.scope);
        xml.dav_text("depth", &lock.depth.to_string());
        if let Some(owner) = lock.owner {
            owner.write(xml);
        }
        xml.dav_text("timeout", &format!("Second-{}", lock.timeout.as_secs()));
        within(xml, "locktoken", |xml| {
            xml.dav_text("href", &lock.token.to_string());
        });
        within(xml, "lockroot", |xml| {
            xml.dav_text("href", lock.root.as_str());
        });
    });
}
