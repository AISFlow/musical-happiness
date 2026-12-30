//! A member's role on a board changed: on the word of who asked or as a manager, with
//! the last admin kept and the board's members told.

use fvoci_model::{ContainerMember, ContainerRole};
use fvoci_store::MemberUpdated;

use super::super::{App, ContainerAccess};
use super::{LAST_ADMIN, Word, audit_entry, require_holdable_role, standing};
use crate::collab::AccessScope;
use crate::error::{AppError, OrMissing, Reason};
use crate::permissions::ContainerPermission;

impl App {
    /// Updates `member_user_id`'s direct role on `container_id` on behalf of `actor_id`,
    /// enforcing role-management permission, workspace membership presence, guest role
    /// limits, last-admin protection, and manager-only audit logging.
    ///
    /// # Errors
    ///
    /// Returns [`AppError`] on permission denial, missing member/role, `last_admin`, or
    /// store failure.
    pub async fn update_member(
        &self,
        actor_id: &str,
        container_id: &str,
        member_user_id: &str,
        role: Option<ContainerRole>,
        denial: &str,
    ) -> Result<ContainerMember, AppError> {
        let asker = self.container_access(actor_id, container_id).await?;
        let grant = asker
            .as_ref()
            .map_or(crate::permissions::Grant::NONE, |access| access.grant);
        if !grant.allows(ContainerPermission::ManageRoles) {
            return Err(if grant.hides(ContainerPermission::ManageRoles) {
                AppError::not_found("board")
            } else {
                AppError::forbidden(denial)
            });
        }
        let target = self
            .container_access(member_user_id, container_id)
            .await?
            .ok_or_else(|| AppError::not_found("board"))?;
        let role = role.ok_or_else(|| AppError::bad_request("missing role").with_field("role"))?;
        // Who is no member of the board is not found, and so is who has left its
        // workspace: the role left there opens nothing, and is not to be changed.
        let (Some(_), Some(workspace_role)) = (target.member, target.actor.workspace) else {
            return Err(AppError::not_found("member"));
        };
        require_holdable_role(workspace_role, role)?;
        let member = ContainerMember::new(container_id, member_user_id, role);
        let updated = if grant.manages_only() {
            self.update_member_as_manager(&member, actor_id).await?
        } else {
            let asker = asker.ok_or_else(|| AppError::not_found("board"))?;
            self.update_member_asked(&member, actor_id, &asker).await?
        };
        updated.ok_or_else(|| AppError::not_found("member"))
    }

    /// Replaces the roles of a member of a board and tells the board's members.
    ///
    /// `None` is returned, and nothing is changed, if the board does not exist or the
    /// user is not a member of it.
    ///
    /// # Errors
    ///
    /// Returns a bad request if the change would leave the board without an admin, or
    /// the store's error.
    pub async fn update_container_member(
        &self,
        member: &ContainerMember,
    ) -> Result<Option<ContainerMember>, AppError> {
        self.update_container_member_recorded(member, Word::Unasked)
            .await
    }

    /// Replaces the roles of a member of a board as [`App::update_container_member`] does,
    /// on the word of who asked, as [`App::add_member_asked`] takes it.
    ///
    /// # Errors
    ///
    /// As [`App::update_container_member`]; `None` also if who asked is not what they were.
    pub async fn update_member_asked(
        &self,
        member: &ContainerMember,
        user_id: &str,
        access: &ContainerAccess,
    ) -> Result<Option<ContainerMember>, AppError> {
        let word = Word::Asked(standing(user_id, access));
        self.update_container_member_recorded(member, word).await
    }

    /// Gives a member of a board roles on it, on behalf of `actor_id`, who manages the
    /// board without reading it, as [`App::update_container_member`] does and records in the
    /// organization's audit log in the same step who gave whom the roles, as
    /// [`App::add_member_as_manager`] does.
    ///
    /// # Errors
    ///
    /// As [`App::update_container_member`]; a record that cannot be written is the store's
    /// error, and the membership is not changed then.
    pub async fn update_member_as_manager(
        &self,
        member: &ContainerMember,
        actor_id: &str,
    ) -> Result<Option<ContainerMember>, AppError> {
        self.update_container_member_recorded(member, Word::Manager(actor_id))
            .await
    }

    async fn update_container_member_recorded(
        &self,
        member: &ContainerMember,
        word: Word<'_>,
    ) -> Result<Option<ContainerMember>, AppError> {
        let Some(container) = self
            .store()
            .get_container(&member.container_id)
            .await
            .found()?
        else {
            return Ok(None);
        };
        let scope = AccessScope::container(&container.id).of_user(&member.user_id);
        self.collab().narrowing_access(self, &scope);
        // A board keeps at least one admin. Whether this change would take the last one
        // away is decided where the change is written, so that two admins who step down
        // at once do not both pass.
        let changed = match word {
            Word::Manager(manager_id) => {
                let entry = audit_entry(&container, member, manager_id);
                self.store().change_member_recorded(member, &entry).await
            }
            Word::Asked(asked) => self.store().change_member_asked(member, asked).await,
            Word::Unasked => self.store().change_member(member).await,
        };
        let change = match changed {
            Ok(change) => change,
            // The board, or who asked as they were, is not there any more.
            Err(error) if error.is_not_found() && matches!(word, Word::Asked(_)) => {
                return Ok(None);
            }
            Err(error) => return Err(error.into()),
        };
        let updated = match change {
            MemberUpdated::Done(updated) => updated,
            MemberUpdated::NotAMember => return Ok(None),
            MemberUpdated::LastAdmin => {
                return Err(AppError::conflict(LAST_ADMIN).with_reason(Reason::LastAdmin));
            }
        };
        self.collab().recheck_access(self, scope).await;
        self.broadcast_member_change_in_background(container.workspace_id, updated.clone());
        Ok(Some(updated))
    }
}
