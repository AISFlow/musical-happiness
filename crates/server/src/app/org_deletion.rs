//! An organization's deletion by its administrators, after a step-up and its name typed
//! out: 30 days out of use, in which an administrator takes it back with one more
//! step-up; then the hourly housekeeping removes it for good, or an operator does at
//! once. And whether the organization requires passkeys, an enterprise plan's to switch.
//!
//! What its administrators do here is stepped up with a passkey alone in an organization
//! that requires them ([`StepUpRule::PasskeyOnly`]).

use fvoci_model::org_deletion::{
    ORG_DELETION_GRACE_DAYS, OrgDeletion, OrgPasskeyPolicy, OrgPasskeyPolicyChange,
    PendingOrgDeletionCursor, PendingOrgDeletionPage, ScheduleOrgDeletionRequest,
};
use fvoci_model::passkey::{PASSKEY_PASSWORD_COOLDOWN_MILLIS, PasskeyMadeBy};
use fvoci_model::{Capability, Session};
use fvoci_store::{OrgDeletionAsked, OrgPasskeyRequirement, OrgPurger, SessionTaken, Tenant};

use super::App;
use super::operator_compliance::{AuditTarget, OperatorContext};
use super::sso;
use super::step_up::{StepUpRule, require_step_up};
use crate::auth::now_millis;
use crate::collab::AccessScope;
use crate::error::{AppError, Reason};

/// How long an organization asked to be deleted waits, in milliseconds.
const GRACE_MILLIS: i64 = ORG_DELETION_GRACE_DAYS * 24 * 60 * 60 * 1000;

/// How many organizations one run of the housekeeping removes at the most; the rest
/// are left for the next.
const PURGED_PER_RUN: i64 = 20;

/// The action an operator's removal of an organization is recorded under.
const ORG_PURGED: &str = "org_purged";

impl App {
    /// Whether the handle's organization effectively requires passkeys (both the flag
    /// and the plan entitlement are on), and when the requirement was enabled.
    async fn org_passkey_requirement(&self) -> Result<OrgPasskeyRequirement, AppError> {
        if !self.entitlements().await?.can_manage_enterprise_policies {
            return Ok(OrgPasskeyRequirement::Off);
        }
        Ok(self.store().org_passkey_requirement().await?)
    }

    /// The step-up the handle's organization asks of what its administrators do: a
    /// passkey's where it requires them and its plan lets it.
    async fn org_step_up_rule(&self) -> Result<StepUpRule, AppError> {
        Ok(match self.org_passkey_requirement().await? {
            OrgPasskeyRequirement::Required { .. } => StepUpRule::PasskeyOnly,
            OrgPasskeyRequirement::Off => StepUpRule::Any,
        })
    }

    /// Enforces the organization's step-up requirement: any step-up when passkeys are
    /// not required, or a passkey step-up satisfying the password-minted cooldown when
    /// the organization requires passkeys.
    async fn require_org_step_up(&self, session: &Session, now: i64) -> Result<(), AppError> {
        match self.org_passkey_requirement().await? {
            OrgPasskeyRequirement::Off => {
                require_step_up(session, now, StepUpRule::Any)?;
                Ok(())
            }
            OrgPasskeyRequirement::Required { since } => {
                self.require_mature_passkey_step_up(session, now, since)
                    .await
            }
        }
    }

    /// Requires a recent passkey step-up whose passkey is eligible under an active
    /// `require_passkey` policy: passkeys registered before the policy was enabled, via
    /// `PasskeyOnly`, via passwordless bootstrap, or more than 24 hours ago pass; a
    /// password-minted passkey created after `required_since` is refused for 24 hours.
    async fn require_mature_passkey_step_up(
        &self,
        session: &Session,
        now: i64,
        required_since: Option<i64>,
    ) -> Result<(), AppError> {
        require_step_up(session, now, StepUpRule::PasskeyOnly)?;
        let Some(passkey_id) = session.step_up_passkey_id.as_deref() else {
            return Err(AppError::forbidden(
                "step up with an active passkey: the organization requires passkeys",
            )
            .with_reason(Reason::PasskeyStepUpRequired));
        };
        let Some(standing) = self
            .store()
            .passkey_standing(&session.user_id, passkey_id)
            .await?
        else {
            return Err(AppError::forbidden(
                "step up with an active passkey: the organization requires passkeys",
            )
            .with_reason(Reason::PasskeyStepUpRequired));
        };
        let minted_after_policy = required_since.is_none_or(|since| standing.created_at > since);
        let in_cooldown =
            now.saturating_sub(standing.created_at) < PASSKEY_PASSWORD_COOLDOWN_MILLIS;
        if standing.made_by == PasskeyMadeBy::Password && minted_after_policy && in_cooldown {
            return Err(AppError::forbidden(
                "a passkey registered with a password cannot satisfy this organization's \
                 passkey policy for 24 hours",
            )
            .with_reason(Reason::PasskeyStepUpRequired));
        }
        Ok(())
    }

    /// Where the handle's organization stands as to its deletion.
    ///
    /// # Errors
    ///
    /// Returns 404 for an organization that is not there, and the store's error.
    pub async fn org_deletion(&self) -> Result<OrgDeletion, AppError> {
        let mut deletion = self
            .store()
            .org_deletion()
            .await?
            .ok_or_else(|| AppError::not_found("organization"))?;
        deletion.require_passkey = self.org_step_up_rule().await? == StepUpRule::PasskeyOnly;
        Ok(deletion)
    }

    /// Asks to delete the organization `org_id` for the session's account, its
    /// administrator, which typed its name out and stepped up: it is out of use for 30
    /// days, then removed for good.
    ///
    /// # Errors
    ///
    /// Returns 404 for an organization the account is no member of, 403
    /// (`admin_required`) for a member who does not administer it, 403
    /// (`step_up_required`, `passkey_step_up_required`), 400 naming `organizationName`
    /// for a name that is not the organization's, 409 (`org_deletion_refused`) for the
    /// server's first organization, 404 for one asked before (it is out of use), 409
    /// for one asked meanwhile, and the store's error.
    pub async fn schedule_org_deletion(
        &self,
        session: &Session,
        org_id: &str,
        request: &ScheduleOrgDeletionRequest,
    ) -> Result<OrgDeletion, AppError> {
        let Some(org) = self.enter_org_as_admin(session, org_id).await? else {
            return Err(
                if self
                    .enter_org_as_member(&session.user_id, org_id)
                    .await?
                    .is_some()
                {
                    AppError::forbidden("only an administrator of the organization deletes it")
                        .with_reason(Reason::AdminRequired)
                } else {
                    AppError::not_found("organization")
                },
            );
        };
        org.schedule_own_deletion(session, request).await
    }

    /// [`App::schedule_org_deletion`] for the handle's organization, which the session's
    /// account administers.
    async fn schedule_own_deletion(
        &self,
        session: &Session,
        request: &ScheduleOrgDeletionRequest,
    ) -> Result<OrgDeletion, AppError> {
        let now = now_millis();
        self.require_org_step_up(session, now).await?;
        self.collab()
            .narrowing_access(self, &AccessScope::organization());
        let asked = self
            .store()
            .ask_org_deletion(
                &session.user_id,
                &request.organization_name,
                now,
                now.saturating_add(GRACE_MILLIS),
            )
            .await?;
        match asked {
            OrgDeletionAsked::Scheduled(scheduled) => {
                match self.store().get_workspaces().await {
                    Ok(workspaces) => {
                        for workspace in workspaces {
                            self.ws().stop_following_workspace(&workspace.id);
                        }
                    }
                    Err(error) => {
                        tracing::warn!(
                            %error,
                            "the workspace subscriptions of a scheduled organization were not ended"
                        );
                    }
                }
                if let Err(error) = self.end_shared_readers(None).await {
                    tracing::warn!(%error, "the readers of a scheduled organization's links were not ended");
                }
                self.collab()
                    .recheck_access(self, AccessScope::organization())
                    .await;
                tracing::info!(
                    user_id = %session.user_id,
                    purge_after = scheduled.purge_after,
                    "an organization was asked to be deleted"
                );
                self.org_deletion().await
            }
            OrgDeletionAsked::NameMismatch => Err(AppError::bad_request(
                "the name typed is not the organization's",
            )
            .with_field("organizationName")),
            OrgDeletionAsked::Refused(_) => Err(AppError::conflict(
                "the server's first organization and an own space are not deleted so",
            )
            .with_reason(Reason::OrgDeletionRefused)),
            OrgDeletionAsked::AskedBefore => Err(AppError::conflict(
                "the organization was asked to be deleted already",
            )),
            OrgDeletionAsked::NotFound => Err(AppError::not_found("organization")),
        }
    }

    /// The organizations asked to be deleted that the session's account administers.
    ///
    /// # Errors
    ///
    /// Returns the store's error.
    pub async fn my_org_deletions(&self, session: &Session) -> Result<Vec<OrgDeletion>, AppError> {
        let mut deletions = self.store().org_deletions_of_user(&session.user_id).await?;
        // Whether a passkey is asked, as the organization's plan has it.
        for deletion in deletions
            .iter_mut()
            .filter(|deletion| deletion.require_passkey)
        {
            let org = Tenant::org(&deletion.org_id).map(|tenant| self.scoped(tenant));
            deletion.require_passkey = match org {
                Ok(org) => org.org_step_up_rule().await? == StepUpRule::PasskeyOnly,
                Err(_) => false,
            };
        }
        Ok(deletions)
    }

    /// Takes back the asking to delete the organization `org_id`, for the session's
    /// account, its administrator, which stepped up: it is in use again as it was.
    ///
    /// # Errors
    ///
    /// Returns 401 (`sso_required`) for a session the organization does not open, 403
    /// (`step_up_required`, `passkey_step_up_required`), 404 for an organization that
    /// was not asked to be deleted or that the account does not administer, and the
    /// store's error.
    pub async fn cancel_org_deletion(
        &self,
        session: &Session,
        org_id: &str,
    ) -> Result<(), AppError> {
        let not_found = || AppError::not_found("organization");
        let tenant = Tenant::org(org_id).map_err(|_| not_found())?;
        // Whether the account administers an organization that waits, or is a member
        // of one in use, before anything of the organization is read: another's is 404
        // alike, its provider and its policy untold.
        let waits = self
            .store()
            .org_deletions_of_user(&session.user_id)
            .await?
            .iter()
            .any(|deletion| deletion.org_id == org_id);
        if !waits
            && self
                .enter_org_as_member(&session.user_id, org_id)
                .await?
                .is_none()
        {
            return Err(not_found());
        }
        let org = self.scoped(tenant);
        org.require_session_opens_waiting(session, org_id).await?;
        if !waits {
            return Err(not_found());
        }
        org.require_org_step_up(session, now_millis()).await?;
        if org
            .store()
            .cancel_org_deletion(&session.user_id, now_millis())
            .await?
        {
            tracing::info!(user_id = %session.user_id, %org_id, "an organization's deletion was taken back");
            Ok(())
        } else {
            Err(AppError::not_found("organization"))
        }
    }

    /// Refuses a session that the handle's organization `org_id` does not open, as
    /// [`App::enter_org_as_admin`] does one in use: its provider holds while it waits
    /// as well, which the directory no longer answers for it.
    async fn require_session_opens_waiting(
        &self,
        session: &Session,
        org_id: &str,
    ) -> Result<(), AppError> {
        let required = self
            .store()
            .oidc_provider()
            .await?
            .filter(|provider| provider.sso_required)
            .map(|provider| provider.id);
        let takes = SessionTaken::of_organization(required);
        sso::require_session_opens(session.into(), org_id, &takes)
    }

    /// Whether the handle's organization requires passkeys, and whether its plan lets
    /// it.
    ///
    /// # Errors
    ///
    /// Returns the store's error.
    pub async fn org_passkey_policy(&self) -> Result<OrgPasskeyPolicy, AppError> {
        Ok(OrgPasskeyPolicy {
            required: self.store().org_requires_passkey().await?,
            can_require: self.entitlements().await?.can_manage_enterprise_policies,
        })
    }

    /// Makes the handle's organization require passkeys, or not, for the session's
    /// account, its administrator, which stepped up with a passkey: so that who switches
    /// it on has one.
    ///
    /// # Errors
    ///
    /// Returns 403 (`plan_limit`) for switching it on where the plan does not let it,
    /// 403 (`passkey_step_up_required`), 404, and the store's error.
    pub async fn put_org_passkey_policy(
        &self,
        session: &Session,
        change: &OrgPasskeyPolicyChange,
    ) -> Result<OrgPasskeyPolicy, AppError> {
        if change.required && !self.entitlements().await?.can_manage_enterprise_policies {
            return Err(AppError::plan_limit(
                Capability::CanManageEnterprisePolicies,
            ));
        }
        let now = now_millis();
        match self.org_passkey_requirement().await? {
            OrgPasskeyRequirement::Required { since } => {
                self.require_mature_passkey_step_up(session, now, since)
                    .await?;
            }
            OrgPasskeyRequirement::Off => {
                require_step_up(session, now, StepUpRule::PasskeyOnly)?;
            }
        }
        if !self
            .store()
            .set_org_passkey_requirement(&session.user_id, *change, now)
            .await?
        {
            return Err(AppError::not_found("organization"));
        }
        self.org_passkey_policy().await
    }

    /// Refuses a session that has not stepped up with an eligible passkey where the
    /// handle's organization requires passkeys: for the secrets of its provider, its AI
    /// assistant, and its map key.
    ///
    /// # Errors
    ///
    /// Returns 403 (`passkey_step_up_required`), and the store's error.
    pub(crate) async fn require_org_passkey_step_up(
        &self,
        session: &Session,
    ) -> Result<(), AppError> {
        if let OrgPasskeyRequirement::Required { since } = self.org_passkey_requirement().await? {
            self.require_mature_passkey_step_up(session, now_millis(), since)
                .await?;
        }
        Ok(())
    }

    /// Cursor-paged list of shared organizations waiting to be deleted, soonest to be
    /// purged first, for an operator of the server.
    ///
    /// # Errors
    ///
    /// Returns the store's error if the list cannot be read.
    pub async fn operator_list_pending_org_deletions(
        &self,
        cursor: Option<&PendingOrgDeletionCursor>,
        limit: u32,
    ) -> Result<PendingOrgDeletionPage, AppError> {
        Ok(self.store().pending_org_deletions(cursor, limit).await?)
    }

    /// Removes for good the organization `org_id`, asked to be deleted, at once, for an
    /// operator of the server (who stepped up: [`App::require_operator_step_up`]), with
    /// `raw_reason`. A refusal is recorded in `operator_audit_log` as well.
    ///
    /// # Errors
    ///
    /// Returns 400 for a blank reason, 404 for an organization that was not asked to be
    /// deleted, and the store's error.
    pub async fn operator_purge_organization(
        &self,
        ctx: &OperatorContext<'_>,
        org_id: &str,
        raw_reason: &str,
    ) -> Result<(), AppError> {
        let target = AuditTarget::org(org_id);
        let reason = self
            .checked_reason(ctx, ORG_PURGED, target, raw_reason)
            .await?;
        let result = self.purge_for_operator(ctx, org_id, &reason).await;
        self.audit_failure(ctx, ORG_PURGED, target, &reason, result)
            .await
    }

    async fn purge_for_operator(
        &self,
        ctx: &OperatorContext<'_>,
        org_id: &str,
        reason: &str,
    ) -> Result<(), AppError> {
        let tenant = Tenant::org(org_id).map_err(|_| AppError::not_found("organization"))?;
        let purger = OrgPurger::Operator {
            actor_user_id: ctx.actor_user_id,
            reason,
            client_ip: ctx.client_ip,
            user_agent: ctx.user_agent,
        };
        let org_app = self.scoped(tenant);
        let removed = org_app
            .store()
            .purge_organization(purger, now_millis())
            .await?
            .ok_or_else(|| AppError::not_found("organization"))?;
        self.ws().close(removed.ended.into_scope());
        org_app.remove_files(&removed.purged.files).await;
        org_app
            .remove_zeroed_blobs(&removed.purged.zeroed_blob_paths)
            .await;
        tracing::info!(operator = %ctx.actor_user_id, %org_id, "an operator removed an organization asked to be deleted");
        Ok(())
    }

    /// Removes for good every organization whose 30 days ran out, a few at a run: what
    /// fails is logged, and asked again at the next.
    pub async fn purge_due_organizations(&self) {
        #[expect(clippy::disallowed_methods, reason = "scheduled organization purge")]
        let app = self.housekeeping();
        if app.require_server_lock().is_err() {
            return;
        }
        let now = now_millis();
        let due = match app.store().org_deletions_due(now, PURGED_PER_RUN).await {
            Ok(due) => due,
            Err(error) => {
                tracing::error!(%error, "unable to read the organizations to remove");
                return;
            }
        };
        for org_id in due {
            let Ok(tenant) = Tenant::org(&org_id) else {
                continue;
            };
            let org_app = app.scoped(tenant);
            match org_app
                .store()
                .purge_organization(OrgPurger::Housekeeping, now)
                .await
            {
                Ok(Some(removed)) => {
                    self.ws().close(removed.ended.into_scope());
                    org_app.remove_files(&removed.purged.files).await;
                    org_app
                        .remove_zeroed_blobs(&removed.purged.zeroed_blob_paths)
                        .await;
                    tracing::info!(%org_id, records = removed.purged.records, "an organization whose deletion was asked 30 days ago was removed");
                }
                Ok(None) => {}
                Err(error) => tracing::error!(%error, %org_id, "unable to remove an organization"),
            }
        }
    }
}
