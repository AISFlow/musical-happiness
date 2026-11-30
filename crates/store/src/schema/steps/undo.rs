//! The statements that take migration 6 away again, for the tests alone
//! ([`super::UNDONE_FOR_TESTS`]): the table of the AI settings goes, and the audit log
//! is made what the baseline made it, its checks taking none of the actions 6 added.
//! What makes it again is the baseline's text, as it is: a test holds each statement
//! against the baseline's file.

/// SQLite's: the audit log is set aside, made again from the baseline's statements,
/// its rows taken over, and the one set aside dropped with its indexes and triggers
/// before the baseline's are made again.
pub(crate) const SQLITE_0006: [&str; 11] = [
    "DROP TABLE IF EXISTS org_ai_settings",
    "ALTER TABLE audit_log RENAME TO audit_log_after_0006",
    BASELINE_SQLITE_AUDIT_LOG[0],
    "INSERT INTO audit_log (id, org_id, workspace_id, actor_id, actor_kind, action, target_id, subject_id, created_at, detail, identity) SELECT id, org_id, workspace_id, actor_id, actor_kind, action, target_id, subject_id, created_at, detail, identity FROM audit_log_after_0006",
    "DROP TABLE audit_log_after_0006",
    BASELINE_SQLITE_AUDIT_LOG[1],
    BASELINE_SQLITE_AUDIT_LOG[2],
    BASELINE_SQLITE_AUDIT_LOG[3],
    BASELINE_SQLITE_AUDIT_LOG[4],
    BASELINE_SQLITE_AUDIT_LOG[5],
    BASELINE_SQLITE_AUDIT_LOG[6],
];

/// PostgreSQL's: the two checks of the audit log are the baseline's again.
pub(crate) const POSTGRES_0006: [&str; 5] = [
    "DROP TABLE IF EXISTS org_ai_settings",
    "ALTER TABLE audit_log DROP CONSTRAINT audit_log_action_check",
    BASELINE_POSTGRES_AUDIT_LOG_CHECKS[0],
    "ALTER TABLE audit_log DROP CONSTRAINT audit_log_place_check",
    BASELINE_POSTGRES_AUDIT_LOG_CHECKS[1],
];

/// The baseline's SQLite statements of the audit log: its table, its four indexes and
/// its two triggers, in the baseline's words.
const BASELINE_SQLITE_AUDIT_LOG: [&str; 7] = [
    r"CREATE TABLE audit_log (
    id TEXT NOT NULL PRIMARY KEY,
    org_id TEXT NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    workspace_id TEXT REFERENCES workspaces (id) ON DELETE CASCADE,
    actor_id TEXT,
    actor_kind TEXT NOT NULL DEFAULT 'person' CHECK (actor_kind IN ('person', 'server_operator', 'server')),
    action TEXT NOT NULL CHECK (action IN ( 'self_added_to_container', 'added_to_container', 'org_admin_joined', 'org_admin_left', 'org_admin_revoked', 'org_admin_granted', 'org_admin_removed', 'org_member_removed', 'workspace_created', 'workspace_renamed', 'workspace_deleted', 'workspace_restored', 'public_links_disabled', 'public_links_enabled', 'container_copied_out', 'copy_out_disabled', 'copy_out_enabled', 'api_tokens_enabled', 'api_tokens_disabled', 'api_token_revoked', 'oidc_provider_configured', 'oidc_provider_removed', 'sso_required', 'sso_released', 'oidc_provider_pending_saved', 'oidc_provider_pending_applied', 'oidc_provider_pending_discarded', 'password_reset_link_made', 'password_set_by_operator', 'oidc_former_provider_kept', 'oidc_former_provider_ended', 'oidc_former_provider_lapsed', 'oidc_identity_bound', 'oidc_identity_carried_over', 'email_verified_by_operator')),
    target_id TEXT NOT NULL,
    subject_id TEXT,
    created_at BIGINT NOT NULL,
    detail TEXT,
    identity TEXT,
    CHECK ((actor_kind = 'person' AND actor_id IS NOT NULL) OR (actor_kind IN ('server_operator', 'server') AND actor_id IS NULL)),
    CHECK (workspace_id IS NOT NULL OR action IN ( 'org_admin_granted', 'org_admin_removed', 'org_member_removed', 'workspace_created', 'workspace_renamed', 'workspace_deleted', 'workspace_restored', 'public_links_disabled', 'public_links_enabled', 'container_copied_out', 'copy_out_disabled', 'copy_out_enabled', 'api_tokens_enabled', 'api_tokens_disabled', 'api_token_revoked', 'oidc_provider_configured', 'oidc_provider_removed', 'sso_required', 'sso_released', 'oidc_provider_pending_saved', 'oidc_provider_pending_applied', 'oidc_provider_pending_discarded', 'password_reset_link_made', 'password_set_by_operator', 'oidc_former_provider_kept', 'oidc_former_provider_ended', 'oidc_former_provider_lapsed', 'oidc_identity_bound', 'oidc_identity_carried_over', 'email_verified_by_operator'))
);",
    r"CREATE INDEX audit_log_workspace_id_idx ON audit_log (workspace_id, created_at);",
    r"CREATE INDEX audit_log_org_idx ON audit_log (org_id, created_at) WHERE workspace_id IS NULL;",
    r"CREATE INDEX audit_log_actor_identity_idx
    ON audit_log (actor_id) WHERE identity IS NOT NULL;",
    r"CREATE INDEX audit_log_subject_identity_idx
    ON audit_log (subject_id) WHERE identity IS NOT NULL;",
    r"CREATE TRIGGER audit_log_unchanged BEFORE UPDATE ON audit_log
WHEN NOT (
    NEW.identity IS NULL
    AND NEW.id IS OLD.id AND NEW.org_id IS OLD.org_id
    AND NEW.workspace_id IS OLD.workspace_id AND NEW.actor_id IS OLD.actor_id
    AND NEW.actor_kind IS OLD.actor_kind AND NEW.action IS OLD.action
    AND NEW.target_id IS OLD.target_id AND NEW.subject_id IS OLD.subject_id
    AND NEW.created_at IS OLD.created_at AND NEW.detail IS OLD.detail
    AND EXISTS (SELECT 1 FROM users
                WHERE id IN (OLD.actor_id, OLD.subject_id) AND erase_started_at > 0))
BEGIN
    SELECT RAISE(ABORT, 'a record of the audit log is not changed or removed');
END;",
    r"CREATE TRIGGER audit_log_kept BEFORE DELETE ON audit_log
WHEN EXISTS (SELECT 1 FROM organizations WHERE id = OLD.org_id)
    AND (OLD.workspace_id IS NULL
         OR EXISTS (SELECT 1 FROM workspaces WHERE id = OLD.workspace_id))
BEGIN
    SELECT RAISE(ABORT, 'a record of the audit log is not changed or removed');
END;",
];

/// The baseline's checks of the actions of PostgreSQL's audit log, each added as the
/// baseline has it.
const BASELINE_POSTGRES_AUDIT_LOG_CHECKS: [&str; 2] = [
    r"ALTER TABLE audit_log ADD CONSTRAINT audit_log_action_check CHECK ((action = ANY (ARRAY['self_added_to_container'::text, 'added_to_container'::text, 'org_admin_joined'::text, 'org_admin_left'::text, 'org_admin_revoked'::text, 'org_admin_granted'::text, 'org_admin_removed'::text, 'org_member_removed'::text, 'workspace_created'::text, 'workspace_renamed'::text, 'workspace_deleted'::text, 'workspace_restored'::text, 'public_links_disabled'::text, 'public_links_enabled'::text, 'container_copied_out'::text, 'copy_out_disabled'::text, 'copy_out_enabled'::text, 'api_tokens_enabled'::text, 'api_tokens_disabled'::text, 'api_token_revoked'::text, 'oidc_provider_configured'::text, 'oidc_provider_removed'::text, 'sso_required'::text, 'sso_released'::text, 'oidc_provider_pending_saved'::text, 'oidc_provider_pending_applied'::text, 'oidc_provider_pending_discarded'::text, 'password_reset_link_made'::text, 'password_set_by_operator'::text, 'oidc_former_provider_kept'::text, 'oidc_former_provider_ended'::text, 'oidc_former_provider_lapsed'::text, 'oidc_identity_bound'::text, 'oidc_identity_carried_over'::text, 'email_verified_by_operator'::text])))",
    r"ALTER TABLE audit_log ADD CONSTRAINT audit_log_place_check CHECK (((workspace_id IS NOT NULL) OR (action = ANY (ARRAY['org_admin_granted'::text, 'org_admin_removed'::text, 'org_member_removed'::text, 'workspace_created'::text, 'workspace_renamed'::text, 'workspace_deleted'::text, 'workspace_restored'::text, 'public_links_disabled'::text, 'public_links_enabled'::text, 'container_copied_out'::text, 'copy_out_disabled'::text, 'copy_out_enabled'::text, 'api_tokens_enabled'::text, 'api_tokens_disabled'::text, 'api_token_revoked'::text, 'oidc_provider_configured'::text, 'oidc_provider_removed'::text, 'sso_required'::text, 'sso_released'::text, 'oidc_provider_pending_saved'::text, 'oidc_provider_pending_applied'::text, 'oidc_provider_pending_discarded'::text, 'password_reset_link_made'::text, 'password_set_by_operator'::text, 'oidc_former_provider_kept'::text, 'oidc_former_provider_ended'::text, 'oidc_former_provider_lapsed'::text, 'oidc_identity_bound'::text, 'oidc_identity_carried_over'::text, 'email_verified_by_operator'::text]))))",
];

#[cfg(test)]
mod tests {
    use super::*;

    /// Text with its runs of white space made one space, to hold a statement against
    /// a file whose lines it may break elsewhere.
    fn flat(text: &str) -> String {
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn what_makes_the_audit_log_again_is_the_baselines_text() {
        let sqlite = flat(include_str!("../../../schema/sqlite/0001_baseline.sql"));
        for statement in BASELINE_SQLITE_AUDIT_LOG {
            assert!(sqlite.contains(&flat(statement)), "{statement}");
        }
        let postgres = flat(include_str!("../../../schema/postgres/0001_baseline.sql"));
        for (statement, name) in BASELINE_POSTGRES_AUDIT_LOG_CHECKS
            .iter()
            .zip(["audit_log_action_check", "audit_log_place_check"])
        {
            let check = statement
                .split_once(name)
                .map_or_default(|(_, check)| flat(check));
            assert!(
                postgres.contains(&format!("CONSTRAINT {name} {check}")),
                "{statement}"
            );
        }
    }

    #[test]
    fn what_6_widened_takes_one_action_more_than_the_baseline() {
        let widened = flat(include_str!(
            "../../../schema/sqlite/0006_org_ai_settings.sql"
        ));
        let table = flat(BASELINE_SQLITE_AUDIT_LOG[0]).replace(
            "'email_verified_by_operator')",
            "'email_verified_by_operator', 'org_ai_updated')",
        );
        assert!(
            widened.contains(&table),
            "0006 makes the baseline's table with org_ai_updated"
        );
    }
}
