//! The secrets of the step: a client secret and a password in each realm.

use std::fmt;

use anyhow::Result;

use super::Realm;

/// The secrets of the step, made anew for each trial: a client secret and a password in
/// each realm.
pub(in crate::docker) struct Credentials {
    pub(super) realms: [Realm; 2],
}

impl fmt::Debug for Credentials {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Credentials")
            .finish_non_exhaustive()
    }
}

impl Credentials {
    /// New secrets from the system's random source.
    pub(in crate::docker) fn new() -> Result<Self> {
        let realm = |name, client_id| -> Result<Realm> {
            Ok(Realm {
                name,
                client_id,
                client_secret: super::super::hex(&super::super::random::<24>()?),
                username: "trial-person",
                password: super::super::hex(&super::super::random::<16>()?),
            })
        };
        Ok(Self {
            realms: [
                realm("fvoci-a", "fvoci-client-a")?,
                realm("fvoci-b", "fvoci-client-b")?,
            ],
        })
    }

    /// What must be found nowhere in the installation.
    pub(in crate::docker) fn secrets(&self) -> Vec<String> {
        self.realms
            .iter()
            .flat_map(|realm| [realm.client_secret.clone(), realm.password.clone()])
            .collect()
    }

    #[cfg(test)]
    pub(in crate::docker) fn for_tests() -> Self {
        let realm = |name, client_id| Realm {
            name,
            client_id,
            client_secret: "a-secret-value".to_owned(),
            username: "trial-person",
            password: "a-secret-value".to_owned(),
        };
        Self {
            realms: [realm("fvoci-a", "client-a"), realm("fvoci-b", "client-b")],
        }
    }

    /// The realm the provider is set to first.
    pub(super) fn first(&self) -> &Realm {
        &self.realms[0]
    }

    /// The realm the provider moves to.
    pub(super) fn second(&self) -> &Realm {
        &self.realms[1]
    }
}
