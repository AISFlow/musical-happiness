//! Where an account's personal data came from: what PIPA Article 20 asks a server to
//! tell the person on request (the source, what it is processed for, and the right to
//! have the processing stopped under Article 37), and what the yearly notice of
//! Article 20-2 repeats.
//!
//! The sources are read from what the server keeps of the account, never written by
//! anybody: how the account was made (`users.origin`), and the identities its person
//! tied at an organization's provider (`user_identities`).

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::compliance::ParseComplianceValueError;

/// How an account came to be, as the server keeps it (`users.origin`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum AccountOrigin {
    /// Its person signed up: everything of it came from them.
    Direct,
    /// Its person accepted an organization's invitation without an account, or
    /// confirmed a registration they began through one.
    Invitation,
    /// Its person signed in through an organization's provider for the first time,
    /// which vouched for who they are and gave their name and address.
    Oidc,
}

impl AccountOrigin {
    /// Canonical storage and wire spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::Invitation => "invitation",
            Self::Oidc => "oidc",
        }
    }
}

impl fmt::Display for AccountOrigin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for AccountOrigin {
    type Err = ParseComplianceValueError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "direct" => Ok(Self::Direct),
            "invitation" => Ok(Self::Invitation),
            "oidc" => Ok(Self::Oidc),
            other => Err(ParseComplianceValueError::new("account origin", other)),
        }
    }
}

/// What the data of a source is processed for: a key that the reader's language turns
/// into its text (`account_service`, `organization_sign_in`, `invitation_delivery`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CollectionPurpose {
    /// To keep the account its person made and give them the service they use with it.
    AccountService,
    /// To let an organization's provider sign its person in, and to show the name and
    /// keep the address the provider gives.
    OrganizationSignIn,
    /// To deliver an organization's invitation, and to make the account its link was
    /// accepted with.
    InvitationDelivery,
}

/// One source of an account's personal data; `kind` says which, and each kind has one
/// purpose (`purpose`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CollectionSource {
    /// The person gave it themselves, signing up.
    Direct(DirectCollection),
    /// An organization's `OpenID Connect` provider gave it: who the person is there,
    /// their address and their name. One for each identity tied to the account, and
    /// one for an account a provider made whose identity is no longer tied.
    Oidc(OidcCollection),
    /// An administrator of an organization entered the person's address to invite them,
    /// and the account was made with that invitation.
    Invitation(InvitationCollection),
}

/// Data the person gave themselves.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DirectCollection {
    /// What it is processed for: always `account_service`.
    pub purpose: CollectionPurpose,
    /// When the account was made, in milliseconds since the Unix epoch.
    pub first_at: i64,
}

/// Data an organization's provider gave.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct OidcCollection {
    /// What it is processed for: always `organization_sign_in`.
    pub purpose: CollectionPurpose,
    /// The provider's issuer; `null` for the provider that made an account whose
    /// identity is no longer tied to it.
    pub issuer: Option<String>,
    /// The name, as it is now, of the organization whose provider it is; `null` once
    /// the organization is gone, or for an identity that names none.
    pub organization: Option<String>,
    /// When the identity was first tied, or the account made, in milliseconds since
    /// the Unix epoch.
    pub first_at: i64,
}

/// Data an organization's invitation brought.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct InvitationCollection {
    /// What it is processed for: always `invitation_delivery`.
    pub purpose: CollectionPurpose,
    /// The name, as it is now, of the organization that invited; `null` once it is gone.
    pub organization: Option<String>,
    /// When the invitation the account was made with was made, in milliseconds since
    /// the Unix epoch.
    pub first_at: i64,
}

impl CollectionSource {
    /// What the person gave themselves, signing up at `first_at`.
    #[must_use]
    pub const fn direct(first_at: i64) -> Self {
        Self::Direct(DirectCollection {
            purpose: CollectionPurpose::AccountService,
            first_at,
        })
    }

    /// What the provider `issuer` of `organization` gave, first at `first_at`.
    #[must_use]
    pub const fn oidc(issuer: Option<String>, organization: Option<String>, first_at: i64) -> Self {
        Self::Oidc(OidcCollection {
            purpose: CollectionPurpose::OrganizationSignIn,
            issuer,
            organization,
            first_at,
        })
    }

    /// What the invitation of `organization` made at `first_at` brought.
    #[must_use]
    pub const fn invitation(organization: Option<String>, first_at: i64) -> Self {
        Self::Invitation(InvitationCollection {
            purpose: CollectionPurpose::InvitationDelivery,
            organization,
            first_at,
        })
    }

    /// What the data of the source is processed for.
    #[must_use]
    pub const fn purpose(&self) -> CollectionPurpose {
        match self {
            Self::Direct(source) => source.purpose,
            Self::Oidc(source) => source.purpose,
            Self::Invitation(source) => source.purpose,
        }
    }

    /// When the source first gave the data, in milliseconds since the Unix epoch.
    #[must_use]
    pub const fn first_at(&self) -> i64 {
        match self {
            Self::Direct(source) => source.first_at,
            Self::Oidc(source) => source.first_at,
            Self::Invitation(source) => source.first_at,
        }
    }

    /// Whether somebody other than the person gave the data: what Article 20 is about.
    #[must_use]
    pub const fn is_third_party(&self) -> bool {
        !matches!(self, Self::Direct(_))
    }
}

/// The law that gives a person the right to have the processing of their data stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SuspensionLaw {
    /// The Personal Information Protection Act of Korea, Article 37.
    #[serde(rename = "pipa_article_37")]
    PipaArticle37,
}

/// The right to have the processing of one's data stopped, and where to ask for it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SuspensionRight {
    /// The law that gives it: `pipa_article_37`.
    pub law: SuspensionLaw,
    /// Where the server's privacy policy, which says whom to ask, is read, as an
    /// absolute URL (`privacy_url`); `null` when the operator set none.
    pub privacy_url: Option<String>,
    /// Since when the processing of the account is stopped, in milliseconds since the
    /// Unix epoch; `null` while it is not.
    pub suspended_at: Option<i64>,
}

/// What PIPA Article 20 asks to be told of an account: where its data came from, what
/// each source's data is processed for, and how to have the processing stopped.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CollectionNotice {
    /// The sources, oldest first (by `firstAt`, then by kind).
    pub sources: Vec<CollectionSource>,
    /// The right to have the processing stopped (Article 37).
    pub suspension_right: SuspensionRight,
}

impl CollectionNotice {
    /// Whether any source is one other than the person: an organization's provider or
    /// invitation.
    #[must_use]
    pub fn has_third_party_source(&self) -> bool {
        self.sources.iter().any(CollectionSource::is_third_party)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn origins_round_trip_their_spelling_and_refuse_others() {
        for origin in [
            AccountOrigin::Direct,
            AccountOrigin::Invitation,
            AccountOrigin::Oidc,
        ] {
            assert_eq!(origin.as_str().parse::<AccountOrigin>(), Ok(origin));
            assert_eq!(origin.to_string(), origin.as_str());
        }
        assert!("Direct".parse::<AccountOrigin>().is_err());
        assert!("".parse::<AccountOrigin>().is_err());
    }

    #[test]
    fn each_kind_carries_its_one_purpose() {
        let sources = [
            CollectionSource::direct(1),
            CollectionSource::oidc(Some("https://id.example".to_owned()), None, 2),
            CollectionSource::invitation(Some("Acme".to_owned()), 3),
        ];
        let purposes: Vec<CollectionPurpose> =
            sources.iter().map(CollectionSource::purpose).collect();
        assert_eq!(
            purposes,
            [
                CollectionPurpose::AccountService,
                CollectionPurpose::OrganizationSignIn,
                CollectionPurpose::InvitationDelivery,
            ]
        );
        let third: Vec<bool> = sources
            .iter()
            .map(CollectionSource::is_third_party)
            .collect();
        assert_eq!(third, [false, true, true]);
        assert_eq!(
            sources.iter().map(CollectionSource::first_at).sum::<i64>(),
            6
        );
    }

    /// The wire form is the documented one: `kind` beside the fields, in camel case,
    /// and the purpose and the law as their keys.
    #[test]
    fn the_wire_form_is_tagged_by_kind() {
        let notice = CollectionNotice {
            sources: vec![
                CollectionSource::invitation(Some("Acme".to_owned()), 10),
                CollectionSource::oidc(None, None, 20),
            ],
            suspension_right: SuspensionRight {
                law: SuspensionLaw::PipaArticle37,
                privacy_url: Some("https://fvoci.test/privacy".to_owned()),
                suspended_at: None,
            },
        };
        let written = serde_json::to_value(&notice).expect("serialized");
        assert_eq!(
            written,
            json!({
                "sources": [
                    {"kind": "invitation", "purpose": "invitation_delivery",
                     "organization": "Acme", "firstAt": 10},
                    {"kind": "oidc", "purpose": "organization_sign_in", "issuer": null,
                     "organization": null, "firstAt": 20},
                ],
                "suspensionRight": {"law": "pipa_article_37",
                    "privacyUrl": "https://fvoci.test/privacy", "suspendedAt": null},
            })
        );
        let read: CollectionNotice = serde_json::from_value(written).expect("read back");
        assert_eq!(read, notice);
        assert!(read.has_third_party_source());
    }
}
