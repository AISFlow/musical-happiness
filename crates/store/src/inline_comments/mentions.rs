//! `@mention` resolution and `notification_outbox` enqueueing for inline comments.
//!
//! Diaries, templates, and personal organizations are strictly excluded in SQL
//! (`bo.kind <> 'diary' AND o.kind = 'shared' AND bo.is_template = false`).

use std::collections::BTreeSet;

use fvoci_model::inline_comment::INLINE_COMMENT_MENTIONS_PER_MESSAGE_MAX;
use fvoci_model::{ContainerKind, NotificationKind, OrgKind, is_id};

use super::InlineCommentPlace;
use crate::body_versions::AgentOfHandle;
use crate::db::{Id, Noting, OptId, Param, Scope, Time};
use crate::error::StoreError;

/// Upsert tail matching `notification_noting.rs` (`NOTED_AGAIN`): coalesces repeated
/// notifications per `(org_id, recipient_id, kind, source_id)` in deterministic `u.id`
/// order to prevent lock inversions.
const NOTED_AGAIN: &str = " ORDER BY u.id ON CONFLICT (org_id, recipient_id, kind, source_id) \
     DO UPDATE SET seq = CASE WHEN notification_outbox.seq >= excluded.seq \
     THEN notification_outbox.seq + 1 ELSE excluded.seq END, \
     due_at = excluded.due_at, attempts = 0, actor_id = excluded.actor_id, \
     actor_token_name = excluded.actor_token_name, \
     automation_name = excluded.automation_name, block_id = excluded.block_id, \
     container_id = excluded.container_id";

/// Who a message names: users by identifier and by `@handle`, and for an edit the
/// handles of the text it replaces, whose users were told when that was written.
#[derive(Debug, Clone, Copy)]
pub(super) struct Named<'a> {
    /// Users named by identifier.
    pub(super) ids: &'a [String],
    /// `@handle` tokens of the message.
    pub(super) handles: &'a [String],
    /// `@handle` tokens of the text an edit replaces; empty for a new message.
    pub(super) before: &'a [String],
}

/// Inserts `NotificationKind::Mention` rows into `notification_outbox` for explicit
/// mentioned user IDs and `@handle` workspace members, but for those the text before an
/// edit named already: fixing a typo tells nobody again.
pub(super) async fn note_inline_mentions(
    scope: &mut Scope<'_>,
    place: InlineCommentPlace<'_>,
    author_id: &str,
    named: Named<'_>,
    now: i64,
) -> Result<(), StoreError> {
    if !matches!(scope.notes(), Noting::Named) {
        return Ok(());
    }
    let agent = scope.agent().map(AgentOfHandle::of);
    let notify_self = agent.as_ref().is_some_and(|a| a.by().notify_self);
    let token_name = agent.as_ref().map(|a| a.by().token_name.to_owned());

    let mut recipients: BTreeSet<String> =
        named.ids.iter().filter(|id| is_id(id)).cloned().collect();
    recipients.extend(members_of_handles(scope, place, named.handles).await?);
    for told in members_of_handles(scope, place, named.before).await? {
        recipients.remove(&told);
    }
    if !notify_self {
        recipients.remove(author_id);
    }
    let recipients: Vec<String> = recipients
        .into_iter()
        .take(INLINE_COMMENT_MENTIONS_PER_MESSAGE_MAX)
        .collect();
    if recipients.is_empty() {
        return Ok(());
    }
    let mut sql = scope.sql(
        "INSERT INTO notification_outbox (org_id, recipient_id, kind, source_id, \
         block_id, container_id, actor_id, actor_token_name, automation_name, seq, \
         due_at) SELECT w.org_id, u.id, ",
    );
    sql.changing_no_access()
        .bind(NotificationKind::Mention.as_str())
        .push_bind(", ", Id(place.block_id))
        .push_bind(", ", Id(place.block_id))
        .push_bind(", bo.id, ", OptId(author_id))
        .push_bind(", ", Param::OptText(token_name))
        .push(", NULL")
        .push_bind(", ", now)
        .push_bind(", ", Time(now))
        .push(" FROM containers AS bo JOIN workspaces AS w ON w.id = bo.workspace_id")
        .push(&scope.same_organization(&[("w", "bo")]))
        .push(" JOIN organizations AS o ON o.id = w.org_id JOIN users AS u ON u.id IN (")
        .bind_list(recipients.iter().map(|id| Id(id)))
        .push_bind(
            ") WHERE u.erased_at IS NULL AND bo.id = ",
            Id(place.container_id),
        )
        .push_bind(" AND bo.workspace_id = ", Id(place.workspace_id))
        .push_bind(" AND bo.is_template = ", false)
        .push_bind(" AND bo.kind <> ", ContainerKind::Diary.as_str())
        .push_bind(" AND bo.kind <> ", ContainerKind::Trip.as_str())
        .push_bind(" AND o.kind = ", OrgKind::Shared.as_str())
        .push(NOTED_AGAIN);
    scope.execute(sql).await?;
    Ok(())
}

/// The members of the place's workspace whose handles are among `handles`.
async fn members_of_handles(
    scope: &mut Scope<'_>,
    place: InlineCommentPlace<'_>,
    handles: &[String],
) -> Result<Vec<String>, StoreError> {
    if handles.is_empty() {
        return Ok(Vec::new());
    }
    let mut lookup = scope.sql(
        "SELECT DISTINCT u.id FROM workspace_members AS wm \
         JOIN users AS u ON u.id = wm.user_id \
         WHERE wm.workspace_id = ",
    );
    lookup
        .bind(Id(place.workspace_id))
        .push(" AND u.erased_at IS NULL AND lower(u.username) IN (")
        .bind_list(handles.iter().map(String::as_str))
        .push(")");
    scope
        .fetch_all(lookup)
        .await?
        .iter()
        .map(|row| row.id(0))
        .collect()
}
