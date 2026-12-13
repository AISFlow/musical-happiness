//! Organization and workspace audit log actions, actors, and typed record fields.

use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// What a record of the audit log says was done.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum AuditAction {
    /// An administrator of a workspace made themselves a member of a board whose
    /// content they could not read before. The target is the board.
    SelfAddedToContainer,
    /// An administrator of a workspace who could not read a board made somebody else
    /// (the subject) a member of it. The target is the board.
    AddedToContainer,
    /// An administrator of the organization joined the workspace as its administrator.
    /// The target is the workspace.
    OrgAdminJoined,
    /// An administrator of the organization who had joined the workspace left it.
    OrgAdminLeft,
    /// Who had joined the workspace as the organization's administrator (the subject)
    /// was no administrator of it any more, and was taken out: the actor made them
    /// none.
    OrgAdminRevoked,
    /// A member of the organization (the subject) was made an administrator of it.
    /// The target is the organization.
    OrgAdminGranted,
    /// An administrator of the organization (the subject) was made a member. The
    /// target is the organization.
    OrgAdminRemoved,
    /// A member of the organization (the subject) was taken out of it by an
    /// administrator. The target is the organization.
    OrgMemberRemoved,
    /// A workspace (the target) was made.
    WorkspaceCreated,
    /// A workspace (the target) was renamed.
    WorkspaceRenamed,
    /// A workspace (the target) was put in the trash.
    WorkspaceDeleted,
    /// A workspace (the target) was brought back from the trash.
    WorkspaceRestored,
    /// Public links were turned off for the organization (the target).
    PublicLinksDisabled,
    /// Public links were turned on for the organization (the target).
    PublicLinksEnabled,
    /// The organization's provider settings were stored.
    OidcProviderConfigured,
    /// The organization's provider was removed.
    OidcProviderRemoved,
    /// The organization began requiring its provider's sign-in.
    SsoRequired,
    /// The organization began accepting password sessions again.
    SsoReleased,
    /// Settings of the provider's sign-in were saved aside while the organization
    /// takes no password, to be tried before they are taken.
    OidcProviderPendingSaved,
    /// The pending settings became the provider's, by a sign-in through them that
    /// ended well: the actor is who signed in.
    OidcProviderPendingApplied,
    /// The pending settings were thrown away.
    OidcProviderPendingDiscarded,
    /// The server operator made a link to set the password of a member (the subject)
    /// anew. The target is the organization; one is written in each organization
    /// the person is in.
    PasswordResetLinkMade,
    /// The server operator set the password of a member (the subject). The target is
    /// the organization; one is written in each organization the person is in.
    PasswordSetByOperator,
    /// The provider's issuer changed, and the provider before (`issuer`) is kept for a
    /// while, for its people to carry their accounts over.
    OidcFormerProviderKept,
    /// An administrator ended the keeping of the former provider (`issuer`) before its
    /// time.
    OidcFormerProviderEnded,
    /// The time the former provider (`issuer`) was kept for ran out: the server's own
    /// doing.
    OidcFormerProviderLapsed,
    /// The trial that made the pending settings the provider's tied who the new
    /// issuer (`issuer`) vouches for (`identity`) to the account of the administrator
    /// who tried them (the actor and the subject), who had signed in through the
    /// provider before a moment earlier.
    OidcIdentityBound,
    /// Somebody with a place in the organization (the actor and the subject) carried
    /// their account over: who the new issuer (`issuer`) vouches for (`identity`) is
    /// tied to the account the former provider vouched for.
    OidcIdentityCarriedOver,
    /// The server operator confirmed the email address of a registration made by a
    /// link for members, which made its account (the subject) a member. The target is
    /// the organization it joined.
    EmailVerifiedByOperator,
    /// A member copied a container (the target) out of the organization into another
    /// organization or their own personal space.
    ContainerCopiedOut,
    /// Copying containers out of the organization was disabled.
    CopyOutDisabled,
    /// Copying containers out of the organization was enabled.
    CopyOutEnabled,
    /// The organization, which takes only sessions made through its provider, began
    /// giving its workspaces to personal API tokens (`allowApiTokens`).
    ApiTokensEnabled,
    /// The organization stopped giving its workspaces to personal API tokens.
    ApiTokensDisabled,
    /// An administrator took a personal API token of a member (the subject) out of the
    /// organization (the target): it reaches none of its workspaces any more.
    /// `tokenPrefix` holds the characters the token is shown by.
    ApiTokenRevoked,
    /// An administrator changed the organization's settings of the AI assistant (the
    /// target is the organization). `changes` lists what changed, by typed code and
    /// never the key.
    OrgAiUpdated,
    /// An administrator changed the organization's embeddings for the search (the target
    /// is the organization). `changes` lists what changed, by typed code and never the
    /// key.
    OrgEmbeddingsUpdated,
    /// An administrator changed the organization's Google Maps geo proxy settings (the
    /// target is the organization). `changes` lists what changed, by typed code and
    /// never the key.
    OrgGeoUpdated,
    /// An administrator exported the organization's audit log as JSON Lines.
    OrgAuditExported,
    /// An administrator verified an academic email address and upgraded the organization
    /// to the EDU plan.
    EduVerified,
    /// An administrator hid the "Powered by fvoci" badge on public intake forms.
    FormBadgeHidden,
    /// An administrator re-enabled the "Powered by fvoci" badge on public intake forms.
    FormBadgeShown,
    /// An administrator asked for the organization to be deleted after the wait.
    OrgDeletionScheduled,
    /// An administrator took back the asking to delete the organization.
    OrgDeletionCancelled,
    /// An administrator made the administrators step up with a passkey alone.
    PasskeyRequired,
    /// An administrator let the administrators step up with their password again.
    PasskeyReleased,
}

impl AuditAction {
    /// Every action, in the order of the declaration.
    pub const ALL: [Self; 46] = [
        Self::SelfAddedToContainer,
        Self::AddedToContainer,
        Self::OrgAdminJoined,
        Self::OrgAdminLeft,
        Self::OrgAdminRevoked,
        Self::OrgAdminGranted,
        Self::OrgAdminRemoved,
        Self::OrgMemberRemoved,
        Self::WorkspaceCreated,
        Self::WorkspaceRenamed,
        Self::WorkspaceDeleted,
        Self::WorkspaceRestored,
        Self::PublicLinksDisabled,
        Self::PublicLinksEnabled,
        Self::OidcProviderConfigured,
        Self::OidcProviderRemoved,
        Self::SsoRequired,
        Self::SsoReleased,
        Self::OidcProviderPendingSaved,
        Self::OidcProviderPendingApplied,
        Self::OidcProviderPendingDiscarded,
        Self::PasswordResetLinkMade,
        Self::PasswordSetByOperator,
        Self::OidcFormerProviderKept,
        Self::OidcFormerProviderEnded,
        Self::OidcFormerProviderLapsed,
        Self::OidcIdentityBound,
        Self::OidcIdentityCarriedOver,
        Self::EmailVerifiedByOperator,
        Self::ContainerCopiedOut,
        Self::CopyOutDisabled,
        Self::CopyOutEnabled,
        Self::ApiTokensEnabled,
        Self::ApiTokensDisabled,
        Self::ApiTokenRevoked,
        Self::OrgAiUpdated,
        Self::OrgEmbeddingsUpdated,
        Self::OrgGeoUpdated,
        Self::OrgAuditExported,
        Self::EduVerified,
        Self::FormBadgeHidden,
        Self::FormBadgeShown,
        Self::OrgDeletionScheduled,
        Self::OrgDeletionCancelled,
        Self::PasskeyRequired,
        Self::PasskeyReleased,
    ];

    /// The wire and database form.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SelfAddedToContainer => "self_added_to_container",
            Self::AddedToContainer => "added_to_container",
            Self::OrgAdminJoined => "org_admin_joined",
            Self::OrgAdminLeft => "org_admin_left",
            Self::OrgAdminRevoked => "org_admin_revoked",
            Self::OrgAdminGranted => "org_admin_granted",
            Self::OrgAdminRemoved => "org_admin_removed",
            Self::OrgMemberRemoved => "org_member_removed",
            Self::WorkspaceCreated => "workspace_created",
            Self::WorkspaceRenamed => "workspace_renamed",
            Self::WorkspaceDeleted => "workspace_deleted",
            Self::WorkspaceRestored => "workspace_restored",
            Self::PublicLinksDisabled => "public_links_disabled",
            Self::PublicLinksEnabled => "public_links_enabled",
            Self::OidcProviderConfigured => "oidc_provider_configured",
            Self::OidcProviderRemoved => "oidc_provider_removed",
            Self::SsoRequired => "sso_required",
            Self::SsoReleased => "sso_released",
            Self::OidcProviderPendingSaved => "oidc_provider_pending_saved",
            Self::OidcProviderPendingApplied => "oidc_provider_pending_applied",
            Self::OidcProviderPendingDiscarded => "oidc_provider_pending_discarded",
            Self::PasswordResetLinkMade => "password_reset_link_made",
            Self::PasswordSetByOperator => "password_set_by_operator",
            Self::OidcFormerProviderKept => "oidc_former_provider_kept",
            Self::OidcFormerProviderEnded => "oidc_former_provider_ended",
            Self::OidcFormerProviderLapsed => "oidc_former_provider_lapsed",
            Self::OidcIdentityBound => "oidc_identity_bound",
            Self::OidcIdentityCarriedOver => "oidc_identity_carried_over",
            Self::EmailVerifiedByOperator => "email_verified_by_operator",
            Self::ContainerCopiedOut => "container_copied_out",
            Self::CopyOutDisabled => "copy_out_disabled",
            Self::CopyOutEnabled => "copy_out_enabled",
            Self::ApiTokensEnabled => "api_tokens_enabled",
            Self::ApiTokensDisabled => "api_tokens_disabled",
            Self::ApiTokenRevoked => "api_token_revoked",
            Self::OrgAiUpdated => "org_ai_updated",
            Self::OrgEmbeddingsUpdated => "org_embeddings_updated",
            Self::OrgGeoUpdated => "org_geo_updated",
            Self::OrgAuditExported => "org_audit_exported",
            Self::EduVerified => "edu_verified",
            Self::FormBadgeHidden => "form_badge_hidden",
            Self::FormBadgeShown => "form_badge_shown",
            Self::OrgDeletionScheduled => "org_deletion_scheduled",
            Self::OrgDeletionCancelled => "org_deletion_cancelled",
            Self::PasskeyRequired => "passkey_required",
            Self::PasskeyReleased => "passkey_released",
        }
    }
}

/// Text that names no action of the audit log.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0:?} is no audit action")]
pub struct UnknownAuditAction(pub String);

impl FromStr for AuditAction {
    type Err = UnknownAuditAction;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|action| action.as_str() == text)
            .ok_or_else(|| UnknownAuditAction(text.to_owned()))
    }
}

/// Which setting changed in an `org_ai_updated`, `org_embeddings_updated`, or
/// `org_geo_updated` audit record. Never carries a key or secret value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum AuditSettingChange {
    /// Service enabled or disabled (`org_ai_updated`, `org_geo_updated`).
    Enabled,
    /// Service provider changed (`org_ai_updated`, `org_embeddings_updated`).
    Provider,
    /// Custom AI base URL changed (`org_ai_updated`).
    BaseUrl,
    /// `OpenCode` plan tier changed (`org_ai_updated`).
    OpencodePlan,
    /// Model name changed (`org_ai_updated`, `org_embeddings_updated`).
    Model,
    /// Embeddings endpoint URL changed (`org_embeddings_updated`).
    Endpoint,
    /// Platform embeddings allowed or refused (`org_embeddings_updated`).
    PrivateOnly,
    /// A BYOK API key was stored (`org_ai_updated`, `org_embeddings_updated`, `org_geo_updated`).
    KeySet,
    /// A stored BYOK API key was cleared (`org_ai_updated`, `org_embeddings_updated`, `org_geo_updated`).
    KeyCleared,
    /// Organization map service settings were removed (`org_geo_updated`).
    Deleted,
}

impl AuditSettingChange {
    /// Every setting change, in the order of the declaration.
    pub const ALL: [Self; 10] = [
        Self::Enabled,
        Self::Provider,
        Self::BaseUrl,
        Self::OpencodePlan,
        Self::Model,
        Self::Endpoint,
        Self::PrivateOnly,
        Self::KeySet,
        Self::KeyCleared,
        Self::Deleted,
    ];

    /// The wire and database form.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Enabled => "enabled",
            Self::Provider => "provider",
            Self::BaseUrl => "base_url",
            Self::OpencodePlan => "opencode_plan",
            Self::Model => "model",
            Self::Endpoint => "endpoint",
            Self::PrivateOnly => "private_only",
            Self::KeySet => "key_set",
            Self::KeyCleared => "key_cleared",
            Self::Deleted => "deleted",
        }
    }
}

/// Text that names no audit setting change.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0:?} is no audit setting change")]
pub struct UnknownAuditSettingChange(pub String);

impl FromStr for AuditSettingChange {
    type Err = UnknownAuditSettingChange;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|change| change.as_str() == text)
            .ok_or_else(|| UnknownAuditSettingChange(text.to_owned()))
    }
}

/// A user as a record of the audit log names them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AuditPerson {
    /// The user's identifier.
    pub id: String,
    /// The user's handle; empty if the account is gone.
    pub username: String,
    /// The name the user shows; empty for none.
    pub display_name: String,
}

/// Who did what a record of the audit log says: a person by their account, named as it
/// is now (an account that is gone by its identifier alone), the server's operator,
/// who acts through the local administration socket without one, or the server
/// itself, for what its timers do. `kind` says which.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AuditRecordActor {
    /// A person, whose identifier stays in the record when the account goes.
    Person(AuditPerson),
    /// The server's operator.
    ServerOperator,
    /// The server itself: what ends when its time runs out.
    Server,
}

/// One record of the audit log: who did what, to what and whom, and when.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AuditRecord {
    /// The record's identifier.
    pub id: String,
    /// What was done.
    pub action: AuditAction,
    /// Who did it.
    pub actor: AuditRecordActor,
    /// Whom it was done to, for an action that names somebody; `null` otherwise.
    pub subject: Option<AuditPerson>,
    /// What it was done to: a board, a workspace or the organization.
    pub target_id: String,
    /// The name of the target, where the reader may know it: the title of a board
    /// they see, the name of a workspace. `null` otherwise.
    pub target_name: Option<String>,
    /// When, in milliseconds since the epoch.
    pub created_at: i64,
    /// Settings changed by `org_ai_updated`, `org_embeddings_updated`, or
    /// `org_geo_updated`, in fixed order; empty for other actions. Never carries a key.
    pub changes: Vec<AuditSettingChange>,
    /// The OIDC issuer named by `oidc_former_provider_*` or `oidc_identity_*`;
    /// `null` for other actions.
    pub issuer: Option<String>,
    /// The leading characters identifying the token revoked by `api_token_revoked`;
    /// `null` for other actions.
    pub token_prefix: Option<String>,
    /// Who the identity a record of `oidc_identity_bound` or
    /// `oidc_identity_carried_over` tied is: the email address its provider gave, or
    /// its subject where it gave none, as it was then. `null` for the others, and in
    /// the records of a workspace: the organization's are read by its administrators
    /// alone.
    pub identity: Option<String>,
}

impl std::fmt::Debug for AuditRecord {
    /// Leaves out who an identity it tied is: an address, kept out of the logs.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AuditRecord")
            .field("id", &self.id)
            .field("action", &self.action)
            .field("actor", &self.actor)
            .field("subject", &self.subject)
            .field("target_id", &self.target_id)
            .field("target_name", &self.target_name)
            .field("created_at", &self.created_at)
            .field("changes", &self.changes)
            .field("issuer", &self.issuer)
            .field("token_prefix", &self.token_prefix)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_action_reads_back_from_its_text_and_nothing_else_does() {
        for action in AuditAction::ALL {
            assert_eq!(action.as_str().parse(), Ok(action), "{action:?}");
            assert_eq!(
                serde_json::to_value(action).expect("an action is JSON"),
                serde_json::Value::from(action.as_str()),
                "{action:?}"
            );
        }
        assert!("joined".parse::<AuditAction>().is_err());
    }

    #[test]
    fn a_setting_change_reads_back_from_its_text_and_nothing_else_does() {
        for change in AuditSettingChange::ALL {
            assert_eq!(change.as_str().parse(), Ok(change), "{change:?}");
            assert_eq!(
                serde_json::to_value(change).expect("a setting change is JSON"),
                serde_json::Value::from(change.as_str()),
                "{change:?}"
            );
        }
        assert!("unknown".parse::<AuditSettingChange>().is_err());
        assert!("".parse::<AuditSettingChange>().is_err());
    }
}
