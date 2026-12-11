//! The request methods the `/dav/…` routes serve.

use std::fmt;
use std::str::FromStr;

/// A method of HTTP and WebDAV that the `/dav/…` routes serve.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Method {
    /// `OPTIONS`
    Options,
    /// `PROPFIND` (RFC 4918 §9.1)
    Propfind,
    /// `PROPPATCH` (§9.2)
    Proppatch,
    /// `MKCOL` (§9.3, RFC 5689)
    Mkcol,
    /// `GET`
    Get,
    /// `HEAD`
    Head,
    /// `PUT` (§9.7)
    Put,
    /// `DELETE` (§9.6)
    Delete,
    /// `COPY` (§9.8)
    Copy,
    /// `MOVE` (§9.9)
    Move,
    /// `LOCK` (§9.10)
    Lock,
    /// `UNLOCK` (§9.11)
    Unlock,
}

/// Whether a WebDAV method only reads resources/metadata or mutates them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MethodAccess {
    /// Safe/read-only methods allowed for read-only credentials (`OPTIONS`, `GET`, `HEAD`, `PROPFIND`).
    Read,
    /// Mutating or lock-modifying methods that require read-write access.
    Write,
}

impl Method {
    /// Every method served, in the order `Allow` lists them.
    pub const ALL: [Method; 12] = [
        Method::Options,
        Method::Get,
        Method::Head,
        Method::Put,
        Method::Delete,
        Method::Propfind,
        Method::Proppatch,
        Method::Mkcol,
        Method::Copy,
        Method::Move,
        Method::Lock,
        Method::Unlock,
    ];

    /// Whether this method is read-only or requires write access.
    #[must_use]
    pub const fn access(self) -> MethodAccess {
        match self {
            Method::Options | Method::Get | Method::Head | Method::Propfind => MethodAccess::Read,
            Method::Put
            | Method::Delete
            | Method::Proppatch
            | Method::Mkcol
            | Method::Copy
            | Method::Move
            | Method::Lock
            | Method::Unlock => MethodAccess::Write,
        }
    }

    /// The method as a request line writes it.
    pub const fn as_str(self) -> &'static str {
        match self {
            Method::Options => "OPTIONS",
            Method::Propfind => "PROPFIND",
            Method::Proppatch => "PROPPATCH",
            Method::Mkcol => "MKCOL",
            Method::Get => "GET",
            Method::Head => "HEAD",
            Method::Put => "PUT",
            Method::Delete => "DELETE",
            Method::Copy => "COPY",
            Method::Move => "MOVE",
            Method::Lock => "LOCK",
            Method::Unlock => "UNLOCK",
        }
    }
}

impl fmt::Display for Method {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A request method that is not served: the route answers 405 with `Allow`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("the method is not one WebDAV serves here")]
pub struct UnknownMethod;

impl FromStr for Method {
    type Err = UnknownMethod;

    /// Reads a method as the request line has it. Methods are case-sensitive
    /// (RFC 9110 §9.1): `propfind` is not `PROPFIND`.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Method::ALL
            .into_iter()
            .find(|method| method.as_str() == text)
            .ok_or(UnknownMethod)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_method_reads_back_from_its_name() {
        for method in Method::ALL {
            assert_eq!(method.as_str().parse(), Ok(method), "{method}");
        }
    }

    #[test]
    fn methods_are_case_sensitive_and_closed() {
        for text in ["propfind", "Get", "PATCH", "POST", "", "GET "] {
            assert_eq!(text.parse::<Method>(), Err(UnknownMethod), "{text:?}");
        }
    }

    #[test]
    fn read_and_write_methods_are_classified_exhaustively() {
        let read: Vec<Method> = Method::ALL
            .into_iter()
            .filter(|m| m.access() == MethodAccess::Read)
            .collect();
        let write: Vec<Method> = Method::ALL
            .into_iter()
            .filter(|m| m.access() == MethodAccess::Write)
            .collect();
        assert_eq!(
            read,
            [Method::Options, Method::Get, Method::Head, Method::Propfind]
        );
        assert_eq!(
            write,
            [
                Method::Put,
                Method::Delete,
                Method::Proppatch,
                Method::Mkcol,
                Method::Copy,
                Method::Move,
                Method::Lock,
                Method::Unlock,
            ]
        );
    }
}
