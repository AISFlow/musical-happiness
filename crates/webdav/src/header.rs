//! The request headers of RFC 4918 §10 besides `If` and `Lock-Token`: `Depth`,
//! `Overwrite` and `Timeout`, each with what its absence means.

use std::fmt;
use std::time::Duration;

use crate::method::Method;
use crate::xml::{Precondition, ResourceKind, Status};

/// A header this crate reads, as its errors name it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Header {
    /// `Depth`
    Depth,
    /// `Overwrite`
    Overwrite,
    /// `Timeout`
    Timeout,
    /// `Lock-Token`
    LockToken,
    /// `If`
    If,
}

impl fmt::Display for Header {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Header::Depth => "Depth",
            Header::Overwrite => "Overwrite",
            Header::Timeout => "Timeout",
            Header::LockToken => "Lock-Token",
            Header::If => "If",
        })
    }
}

/// Why a request header is refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum HeaderError {
    /// The header does not follow its grammar.
    #[error("the {0} header is malformed")]
    Malformed(Header),
    /// A depth the method does not take (`COPY` of a collection with `Depth: 1`).
    #[error("{method} takes no Depth: {depth}")]
    DepthNotAllowed {
        /// The method of the request.
        method: Method,
        /// The depth it asked for.
        depth: Depth,
    },
    /// `PROPFIND` asked for every level below a collection (or named no depth, which
    /// means that): RFC 4918 §9.1 lets a server refuse it, and this one does.
    #[error("PROPFIND answers Depth 0 and 1 only")]
    InfinitePropfind,
    /// An `If` header with more conditions than [`IfHeader`](crate::IfHeader) reads.
    #[error("the If header has more conditions than are read")]
    TooManyConditions,
}

impl HeaderError {
    /// The status to answer the request with.
    pub fn status(&self) -> Status {
        match self {
            HeaderError::InfinitePropfind => Status::Forbidden,
            HeaderError::Malformed(_)
            | HeaderError::DepthNotAllowed { .. }
            | HeaderError::TooManyConditions => Status::BadRequest,
        }
    }

    /// The `<D:error>` body that goes with [`status`](Self::status), if any.
    pub fn precondition(&self) -> Option<Precondition> {
        match self {
            HeaderError::InfinitePropfind => Some(Precondition::PropfindFiniteDepth),
            HeaderError::Malformed(_)
            | HeaderError::DepthNotAllowed { .. }
            | HeaderError::TooManyConditions => None,
        }
    }
}

/// How far below the request URI a method acts (RFC 4918 §10.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Depth {
    /// `0`: the resource alone.
    Zero,
    /// `1`: the resource and its members.
    One,
    /// `infinity`: the resource and everything below it.
    Infinity,
}

impl Depth {
    /// The depth `method` acts at on `target`, from its `Depth` header (`None` when
    /// there is none).
    ///
    /// The rules are the method's (RFC 4918 §9), and four of them are about
    /// collections. On a collection a missing header means `infinity`: `PROPFIND` takes
    /// 0 and 1 and refuses `infinity` (§9.1, [`HeaderError::InfinitePropfind`]), `COPY`
    /// takes 0 and `infinity` (§9.8.3), `MOVE` and `DELETE` take `infinity` alone
    /// (§9.9.2, §9.6.1). On a resource that is not a collection, or an unmapped URL,
    /// those four act on the resource alone: [`Depth::Zero`], once the header reads.
    /// `LOCK` takes 0 and `infinity` on either, a missing header meaning `infinity`
    /// (§9.10.3); a `LOCK` that refreshes a lock ignores the header (§9.10.2) and does
    /// not ask. The other methods define no depth and get [`Depth::Zero`], whatever the
    /// header says.
    ///
    /// # Errors
    ///
    /// [`HeaderError::Malformed`] for a value other than `0`, `1` or `infinity`,
    /// [`HeaderError::InfinitePropfind`] and [`HeaderError::DepthNotAllowed`] as above.
    pub fn for_method(
        method: Method,
        target: ResourceKind,
        value: Option<&[u8]>,
    ) -> Result<Depth, HeaderError> {
        let allowed: &[Depth] = match (method, target) {
            (Method::Lock, _) | (Method::Copy, ResourceKind::Collection) => {
                &[Depth::Zero, Depth::Infinity]
            }
            (Method::Propfind, ResourceKind::Collection) => &[Depth::Zero, Depth::One],
            (Method::Move | Method::Delete, ResourceKind::Collection) => &[Depth::Infinity],
            (
                Method::Propfind | Method::Copy | Method::Move | Method::Delete,
                ResourceKind::Resource,
            ) => {
                if let Some(value) = value {
                    Depth::parse(value)?;
                }
                return Ok(Depth::Zero);
            }
            (
                Method::Options
                | Method::Proppatch
                | Method::Mkcol
                | Method::Get
                | Method::Head
                | Method::Put
                | Method::Unlock,
                _,
            ) => return Ok(Depth::Zero),
        };
        let depth = match value {
            None => Depth::Infinity,
            Some(value) => Depth::parse(value)?,
        };
        if allowed.contains(&depth) {
            Ok(depth)
        } else if method == Method::Propfind {
            Err(HeaderError::InfinitePropfind)
        } else {
            Err(HeaderError::DepthNotAllowed { method, depth })
        }
    }

    /// Reads `0`, `1` or `infinity`, the last in any case (RFC 2616's literals).
    fn parse(value: &[u8]) -> Result<Depth, HeaderError> {
        match value.trim_ascii() {
            b"0" => Ok(Depth::Zero),
            b"1" => Ok(Depth::One),
            word if word.eq_ignore_ascii_case(b"infinity") => Ok(Depth::Infinity),
            _ => Err(HeaderError::Malformed(Header::Depth)),
        }
    }
}

impl fmt::Display for Depth {
    /// The depth as `Depth` and `<D:depth>` write it.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Depth::Zero => "0",
            Depth::One => "1",
            Depth::Infinity => "infinity",
        })
    }
}

/// Whether `COPY` or `MOVE` may replace what is at the destination (RFC 4918 §10.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Overwrite {
    /// `T`: the destination is deleted first.
    Allowed,
    /// `F`: a destination that exists fails the request with 412.
    Forbidden,
}

impl Overwrite {
    /// Reads the `Overwrite` header; without one the answer is `T` (§10.6).
    ///
    /// # Errors
    ///
    /// [`HeaderError::Malformed`] for a value other than `T` or `F`, in either case.
    pub fn from_header(value: Option<&[u8]>) -> Result<Overwrite, HeaderError> {
        let Some(value) = value else {
            return Ok(Overwrite::Allowed);
        };
        match value.trim_ascii() {
            b"T" | b"t" => Ok(Overwrite::Allowed),
            b"F" | b"f" => Ok(Overwrite::Forbidden),
            _ => Err(HeaderError::Malformed(Header::Overwrite)),
        }
    }
}

/// The lock timeout a `LOCK` asks for first (RFC 4918 §10.7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Timeout {
    /// `Second-n`. A number over 2^32−1, which the RFC forbids, is read as 2^32−1.
    Seconds(u32),
    /// `Infinite`, and what a request without the header asks for: the server decides.
    Infinite,
}

impl Timeout {
    /// Reads the client's first choice of the `Timeout` list. The others are read for
    /// their grammar only: the server is free to take any (§10.7), and it takes the
    /// first, held to its ceiling by [`grant`](Self::grant).
    ///
    /// # Errors
    ///
    /// [`HeaderError::Malformed`] where an entry of the list is neither `Second-n` nor
    /// `Infinite`.
    pub fn from_header(value: Option<&[u8]>) -> Result<Timeout, HeaderError> {
        let Some(value) = value else {
            return Ok(Timeout::Infinite);
        };
        let mut first = None;
        for entry in value.split(|byte| *byte == b',') {
            let entry = entry.trim_ascii();
            if entry.is_empty() {
                // `1#` lists allow empty elements (RFC 9110 §5.6.1).
                continue;
            }
            let timeout = Timeout::parse(entry)?;
            first.get_or_insert(timeout);
        }
        first.ok_or(HeaderError::Malformed(Header::Timeout))
    }

    fn parse(entry: &[u8]) -> Result<Timeout, HeaderError> {
        if entry.eq_ignore_ascii_case(b"Infinite") {
            return Ok(Timeout::Infinite);
        }
        let digits = entry
            .get(..7)
            .filter(|prefix| prefix.eq_ignore_ascii_case(b"Second-"))
            .and_then(|_| entry.get(7..))
            .filter(|digits| !digits.is_empty() && digits.iter().all(u8::is_ascii_digit))
            .ok_or(HeaderError::Malformed(Header::Timeout))?;
        let seconds = digits.iter().fold(0_u32, |seconds, digit| {
            seconds
                .saturating_mul(10)
                .saturating_add(u32::from(digit - b'0'))
        });
        Ok(Timeout::Seconds(seconds))
    }

    /// The timeout to give the lock: what was asked for, at most `ceiling`, which is
    /// also what `Infinite` gets.
    pub fn grant(self, ceiling: Duration) -> Duration {
        match self {
            Timeout::Seconds(seconds) => Duration::from_secs(u64::from(seconds)).min(ceiling),
            Timeout::Infinite => ceiling,
        }
    }
}

#[cfg(test)]
mod tests;
