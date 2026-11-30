-- What an organization's administrators set of the AI assistant: whether it is on
-- (off until they turn it on), the model, and the organization's own Anthropic API
-- key, sealed with the server's `secret_key` (AES-256-GCM, as the client secrets of
-- the providers are) for this organization and never stored in the clear. `key_hint`
-- is what is shown of the key: its last four characters behind an ellipsis. Without
-- a key of its own the organization uses the server's, if the server has one.
CREATE TABLE org_ai_settings (
    org_id TEXT NOT NULL PRIMARY KEY REFERENCES organizations (id) ON DELETE CASCADE,
    enabled BOOLEAN NOT NULL DEFAULT false,
    provider TEXT NOT NULL DEFAULT 'anthropic' CHECK (provider IN ('anthropic')),
    model TEXT NOT NULL DEFAULT '',
    api_key_sealed TEXT,
    key_hint TEXT NOT NULL DEFAULT '',
    updated_at BIGINT NOT NULL,
    updated_by TEXT REFERENCES users (id) ON DELETE SET NULL
);

CREATE INDEX org_ai_settings_updated_by_idx ON org_ai_settings (updated_by) WHERE updated_by IS NOT NULL;

-- The audit log takes the record of a change of these settings (`org_ai_updated`),
-- of the organization and of no workspace. SQLite changes no check of a table: the
-- table is made again with the new ones, as it was otherwise, its rows taken over,
-- and its indexes and triggers made again (dropped with the table before, which ran
-- none of its triggers). Nothing else refers to the table.
ALTER TABLE audit_log RENAME TO audit_log_before_0006;

CREATE TABLE audit_log (
    id TEXT NOT NULL PRIMARY KEY,
    org_id TEXT NOT NULL REFERENCES organizations (id) ON DELETE CASCADE,
    workspace_id TEXT REFERENCES workspaces (id) ON DELETE CASCADE,
    actor_id TEXT,
    actor_kind TEXT NOT NULL DEFAULT 'person' CHECK (actor_kind IN ('person', 'server_operator', 'server')),
    action TEXT NOT NULL CHECK (action IN ( 'self_added_to_container', 'added_to_container', 'org_admin_joined', 'org_admin_left', 'org_admin_revoked', 'org_admin_granted', 'org_admin_removed', 'org_member_removed', 'workspace_created', 'workspace_renamed', 'workspace_deleted', 'workspace_restored', 'public_links_disabled', 'public_links_enabled', 'container_copied_out', 'copy_out_disabled', 'copy_out_enabled', 'api_tokens_enabled', 'api_tokens_disabled', 'api_token_revoked', 'oidc_provider_configured', 'oidc_provider_removed', 'sso_required', 'sso_released', 'oidc_provider_pending_saved', 'oidc_provider_pending_applied', 'oidc_provider_pending_discarded', 'password_reset_link_made', 'password_set_by_operator', 'oidc_former_provider_kept', 'oidc_former_provider_ended', 'oidc_former_provider_lapsed', 'oidc_identity_bound', 'oidc_identity_carried_over', 'email_verified_by_operator', 'org_ai_updated')),
    target_id TEXT NOT NULL,
    subject_id TEXT,
    created_at BIGINT NOT NULL,
    detail TEXT,
    identity TEXT,
    CHECK ((actor_kind = 'person' AND actor_id IS NOT NULL) OR (actor_kind IN ('server_operator', 'server') AND actor_id IS NULL)),
    CHECK (workspace_id IS NOT NULL OR action IN ( 'org_admin_granted', 'org_admin_removed', 'org_member_removed', 'workspace_created', 'workspace_renamed', 'workspace_deleted', 'workspace_restored', 'public_links_disabled', 'public_links_enabled', 'container_copied_out', 'copy_out_disabled', 'copy_out_enabled', 'api_tokens_enabled', 'api_tokens_disabled', 'api_token_revoked', 'oidc_provider_configured', 'oidc_provider_removed', 'sso_required', 'sso_released', 'oidc_provider_pending_saved', 'oidc_provider_pending_applied', 'oidc_provider_pending_discarded', 'password_reset_link_made', 'password_set_by_operator', 'oidc_former_provider_kept', 'oidc_former_provider_ended', 'oidc_former_provider_lapsed', 'oidc_identity_bound', 'oidc_identity_carried_over', 'email_verified_by_operator', 'org_ai_updated'))
);

INSERT INTO audit_log (id, org_id, workspace_id, actor_id, actor_kind, action, target_id, subject_id, created_at, detail, identity)
    SELECT id, org_id, workspace_id, actor_id, actor_kind, action, target_id, subject_id, created_at, detail, identity
    FROM audit_log_before_0006;

DROP TABLE audit_log_before_0006;

CREATE INDEX audit_log_workspace_id_idx ON audit_log (workspace_id, created_at);
CREATE INDEX audit_log_org_idx ON audit_log (org_id, created_at) WHERE workspace_id IS NULL;
CREATE INDEX audit_log_actor_identity_idx
    ON audit_log (actor_id) WHERE identity IS NOT NULL;
CREATE INDEX audit_log_subject_identity_idx
    ON audit_log (subject_id) WHERE identity IS NOT NULL;

CREATE TRIGGER audit_log_unchanged BEFORE UPDATE ON audit_log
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
END;

CREATE TRIGGER audit_log_kept BEFORE DELETE ON audit_log
WHEN EXISTS (SELECT 1 FROM organizations WHERE id = OLD.org_id)
    AND (OLD.workspace_id IS NULL
         OR EXISTS (SELECT 1 FROM workspaces WHERE id = OLD.workspace_id))
BEGIN
    SELECT RAISE(ABORT, 'a record of the audit log is not changed or removed');
END;
