//! Actors and write-side entries for [`super`] (`audit_log`).

use std::str::FromStr;

use fvoci_model::{AuditAction, AuditSettingChange};

use crate::error::StoreError;

/// Who did what a record says: a person by their account, the server's operator
/// (through the local administration socket), who has none, or the server itself, for
/// what its timers do. Chosen by the entry point of the change, never taken from what
/// a request says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuditActor {
    /// The user with this identifier, kept when the account goes.
    Person(String),
    /// Who runs the server.
    ServerOperator,
    /// The server itself: what ends when its time runs out.
    Server,
}

impl AuditActor {
    /// The identifier of the person, or `None` for the server and its operator.
    #[must_use]
    pub fn person_id(&self) -> Option<&str> {
        match self {
            Self::Person(id) => Some(id),
            Self::ServerOperator | Self::Server => None,
        }
    }

    /// Which of them it is, as the log stores it.
    pub(super) const fn kind(&self) -> ActorKind {
        match self {
            Self::Person(_) => ActorKind::Person,
            Self::ServerOperator => ActorKind::ServerOperator,
            Self::Server => ActorKind::Server,
        }
    }
}

/// Which of them an actor is, as the column `actor_kind` of the log spells it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ActorKind {
    Person,
    ServerOperator,
    Server,
}

impl ActorKind {
    const ALL: [Self; 3] = [Self::Person, Self::ServerOperator, Self::Server];

    pub(super) const fn as_str(self) -> &'static str {
        match self {
            Self::Person => "person",
            Self::ServerOperator => "server_operator",
            Self::Server => "server",
        }
    }
}

impl FromStr for ActorKind {
    type Err = StoreError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|kind| kind.as_str() == text)
            .ok_or_else(|| StoreError::Corrupt {
                column: "actor_kind",
                reason: format!("{text:?} is no audit actor kind"),
            })
    }
}

/// One record of the audit log as it is written: who did what to what (and whom), in
/// which workspace, and when. The organization is the one of the store's handle, or
/// the one named to `record_entry_in`.
#[derive(Clone, PartialEq, Eq)]
pub struct AuditEntry {
    /// The workspace it was done in; empty for what was done to the organization.
    pub workspace_id: String,
    /// Who did it.
    pub actor: AuditActor,
    /// What was done.
    pub action: AuditAction,
    /// What it was done to: a board, a workspace or the organization.
    pub target_id: String,
    /// Whom it was done to, a user; empty for an action that names nobody.
    pub subject_id: String,
    /// When, in milliseconds since the epoch; set when the record is written.
    pub created_at: i64,
    /// Settings changed by `org_ai_updated`, `org_embeddings_updated`, or
    /// `org_geo_updated`; empty for other actions.
    pub changes: Vec<AuditSettingChange>,
    /// OIDC provider issuer named by `oidc_former_provider_*` or `oidc_identity_*`.
    pub issuer: Option<String>,
    /// Leading characters of the token revoked by `api_token_revoked`.
    pub token_prefix: Option<String>,
    /// Who an identity a record of a move tied is: the email address its provider
    /// gave, or its subject; empty for the others.
    pub identity: String,
}

impl std::fmt::Debug for AuditEntry {
    /// Leaves out who the identity is.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AuditEntry")
            .field("workspace_id", &self.workspace_id)
            .field("actor", &self.actor)
            .field("action", &self.action)
            .field("target_id", &self.target_id)
            .field("subject_id", &self.subject_id)
            .field("created_at", &self.created_at)
            .field("changes", &self.changes)
            .field("issuer", &self.issuer)
            .field("token_prefix", &self.token_prefix)
            .finish_non_exhaustive()
    }
}

impl AuditEntry {
    /// A record of `actor_id` doing `action` to `target_id` in the workspace, to nobody.
    #[must_use]
    pub fn new(workspace_id: &str, actor_id: &str, action: AuditAction, target_id: &str) -> Self {
        Self::by(
            &AuditActor::Person(actor_id.to_owned()),
            workspace_id,
            action,
            target_id,
        )
    }

    /// A record of `actor` doing `action` to `target_id` in the workspace, to nobody.
    pub(crate) fn by(
        actor: &AuditActor,
        workspace_id: &str,
        action: AuditAction,
        target_id: &str,
    ) -> Self {
        Self {
            workspace_id: workspace_id.to_owned(),
            actor: actor.clone(),
            action,
            target_id: target_id.to_owned(),
            subject_id: String::new(),
            created_at: 0,
            changes: Vec::new(),
            issuer: None,
            token_prefix: None,
            identity: String::new(),
        }
    }

    /// The record with whom it was done to.
    #[must_use]
    pub fn with_subject(mut self, subject_id: &str) -> Self {
        subject_id.clone_into(&mut self.subject_id);
        self
    }

    /// The record with the settings it changed (`org_ai_updated`,
    /// `org_embeddings_updated`, `org_geo_updated`).
    #[must_use]
    pub(crate) fn with_changes(mut self, changes: Vec<AuditSettingChange>) -> Self {
        self.changes = changes;
        self
    }

    /// The record with the OIDC issuer it names (`oidc_former_provider_*`,
    /// `oidc_identity_*`).
    #[must_use]
    pub(crate) fn with_issuer(mut self, issuer: &str) -> Self {
        let issuer = issuer.trim();
        debug_assert!(!issuer.is_empty(), "audit issuer must be non-blank");
        self.issuer = (!issuer.is_empty()).then(|| issuer.to_owned());
        self
    }

    /// The record with the leading characters of the revoked token
    /// (`api_token_revoked`).
    #[must_use]
    pub(crate) fn with_token_prefix(mut self, prefix: &str) -> Self {
        let prefix = prefix.trim();
        debug_assert!(!prefix.is_empty(), "audit token prefix must be non-blank");
        self.token_prefix = (!prefix.is_empty()).then(|| prefix.to_owned());
        self
    }

    /// The record with who the identity it tied is: `email`, the address its provider
    /// gave, without the blanks around it, or `oidc_subject`, the identity's subject at
    /// its issuer, where that leaves nothing.
    #[must_use]
    pub(crate) fn with_identity(mut self, email: &str, oidc_subject: &str) -> Self {
        let email = email.trim();
        let shown = if email.is_empty() {
            oidc_subject
        } else {
            email
        };
        shown.clone_into(&mut self.identity);
        self
    }
}
