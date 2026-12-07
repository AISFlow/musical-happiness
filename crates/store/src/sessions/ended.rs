//! The witnesses of what an operation of the store ended: sessions, and with them the
//! connections their callers close (`Hub::close`).

use fvoci_model::EndedSessionScope;

use crate::oidc::StoredProvider;

/// The witness of the sessions an operation of the store ended, returned by every
/// operation that ends any, so that its caller closes the connections made with them
/// (`Hub::close`). Only the store makes one.
#[must_use = "close the connections of the sessions it ended with Hub::close"]
#[derive(Debug, PartialEq, Eq)]
pub struct SessionsEnded(Option<Box<EndedSessionScope>>);

/// The account whose password was set anew, and its sessions that ended with the old
/// password.
#[must_use = "close the connections of the sessions it ended with Hub::close"]
#[derive(Debug, PartialEq, Eq)]
pub struct PasswordSet {
    /// The account.
    pub user_id: String,
    /// Its sessions, all of which ended.
    pub ended: SessionsEnded,
}

/// A provider as it was stored in place of the one before, and the sessions that ended
/// with the one before: those made through it, when the issuer changed.
#[must_use = "close the connections of the sessions it ended with Hub::close"]
#[derive(Debug, PartialEq, Eq)]
pub struct ProviderPut {
    /// The provider as stored.
    pub provider: StoredProvider,
    /// The sessions that ended with the provider before.
    pub ended: SessionsEnded,
}

impl SessionsEnded {
    /// The witness of the sessions of `scope`.
    pub(crate) fn new(scope: EndedSessionScope) -> Self {
        match scope {
            EndedSessionScope::None => Self(None),
            other => Self(Some(Box::new(other))),
        }
    }

    /// The witness that no session ended.
    pub(crate) const fn none() -> Self {
        Self(None)
    }

    /// The sessions that ended.
    #[must_use]
    pub fn scope(&self) -> &EndedSessionScope {
        self.0.as_deref().unwrap_or(&EndedSessionScope::None)
    }

    /// The sessions that ended, for closing their connections.
    #[must_use]
    pub fn into_scope(self) -> EndedSessionScope {
        self.0.map_or(EndedSessionScope::None, |boxed| *boxed)
    }

    /// The identifiers of the sessions that ended, when they are named one by one.
    #[must_use]
    pub fn session_ids(&self) -> &[String] {
        match self.scope() {
            EndedSessionScope::Sessions(ids) => ids,
            _ => &[],
        }
    }
}
