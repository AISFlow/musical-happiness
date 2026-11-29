-- What an organization's administrators set of the AI assistant: whether it is on
-- (off until they turn it on), the model, and the organization's own Anthropic API
-- key, sealed with the server's `secret_key` (AES-256-GCM, as the client secrets of
-- the providers are) for this organization and never stored in the clear. `key_hint`
-- is what is shown of the key: its last four characters behind an ellipsis. Without
-- a key of its own the organization uses the server's, if the server has one. One row
-- an organization, behind the wall like every other.
--
-- The audit log takes the record of a change of these settings (`org_ai_updated`),
-- of the organization and of no workspace: both lists of the actions it takes are
-- the baseline's and that one. Every row it holds is in the lists as they were, so
-- the new checks hold for all of them.
--
-- The line first: the words of the keys (`ON DELETE`) count as touching rows.
SELECT set_config('fvoci.system', 'on', true);

CREATE TABLE org_ai_settings (
    org_id uuid DEFAULT (NULLIF(current_setting('fvoci.org'::text, true), ''::text))::uuid NOT NULL,
    enabled boolean DEFAULT false NOT NULL,
    provider text DEFAULT 'anthropic'::text NOT NULL,
    model text DEFAULT ''::text NOT NULL,
    api_key_sealed text,
    key_hint text DEFAULT ''::text NOT NULL,
    updated_at bigint NOT NULL,
    updated_by uuid,
    CONSTRAINT org_ai_settings_provider_check CHECK ((provider = ANY (ARRAY['anthropic'::text])))
);

ALTER TABLE org_ai_settings ADD CONSTRAINT org_ai_settings_pkey PRIMARY KEY (org_id);

CREATE INDEX org_ai_settings_updated_by_idx ON org_ai_settings USING btree (updated_by) WHERE (updated_by IS NOT NULL);

ALTER TABLE org_ai_settings ADD CONSTRAINT org_ai_settings_org_id_fkey FOREIGN KEY (org_id) REFERENCES organizations(id) ON DELETE CASCADE;
ALTER TABLE org_ai_settings ADD CONSTRAINT org_ai_settings_updated_by_fkey FOREIGN KEY (updated_by) REFERENCES users(id) ON DELETE SET NULL;

ALTER TABLE org_ai_settings ENABLE ROW LEVEL SECURITY;
ALTER TABLE org_ai_settings FORCE ROW LEVEL SECURITY;

CREATE POLICY org_wall ON org_ai_settings USING (((org_id = ( SELECT (NULLIF(current_setting('fvoci.org'::text, true), ''::text))::uuid AS "nullif")) OR (( SELECT current_setting('fvoci.system'::text, true) AS current_setting) = 'on'::text)));

ALTER TABLE audit_log DROP CONSTRAINT audit_log_action_check;
ALTER TABLE audit_log ADD CONSTRAINT audit_log_action_check CHECK ((action = ANY (ARRAY['self_added_to_container'::text, 'added_to_container'::text, 'org_admin_joined'::text, 'org_admin_left'::text, 'org_admin_revoked'::text, 'org_admin_granted'::text, 'org_admin_removed'::text, 'org_member_removed'::text, 'workspace_created'::text, 'workspace_renamed'::text, 'workspace_deleted'::text, 'workspace_restored'::text, 'public_links_disabled'::text, 'public_links_enabled'::text, 'container_copied_out'::text, 'copy_out_disabled'::text, 'copy_out_enabled'::text, 'api_tokens_enabled'::text, 'api_tokens_disabled'::text, 'api_token_revoked'::text, 'oidc_provider_configured'::text, 'oidc_provider_removed'::text, 'sso_required'::text, 'sso_released'::text, 'oidc_provider_pending_saved'::text, 'oidc_provider_pending_applied'::text, 'oidc_provider_pending_discarded'::text, 'password_reset_link_made'::text, 'password_set_by_operator'::text, 'oidc_former_provider_kept'::text, 'oidc_former_provider_ended'::text, 'oidc_former_provider_lapsed'::text, 'oidc_identity_bound'::text, 'oidc_identity_carried_over'::text, 'email_verified_by_operator'::text, 'org_ai_updated'::text])));
ALTER TABLE audit_log DROP CONSTRAINT audit_log_place_check;
ALTER TABLE audit_log ADD CONSTRAINT audit_log_place_check CHECK (((workspace_id IS NOT NULL) OR (action = ANY (ARRAY['org_admin_granted'::text, 'org_admin_removed'::text, 'org_member_removed'::text, 'workspace_created'::text, 'workspace_renamed'::text, 'workspace_deleted'::text, 'workspace_restored'::text, 'public_links_disabled'::text, 'public_links_enabled'::text, 'container_copied_out'::text, 'copy_out_disabled'::text, 'copy_out_enabled'::text, 'api_tokens_enabled'::text, 'api_tokens_disabled'::text, 'api_token_revoked'::text, 'oidc_provider_configured'::text, 'oidc_provider_removed'::text, 'sso_required'::text, 'sso_released'::text, 'oidc_provider_pending_saved'::text, 'oidc_provider_pending_applied'::text, 'oidc_provider_pending_discarded'::text, 'password_reset_link_made'::text, 'password_set_by_operator'::text, 'oidc_former_provider_kept'::text, 'oidc_former_provider_ended'::text, 'oidc_former_provider_lapsed'::text, 'oidc_identity_bound'::text, 'oidc_identity_carried_over'::text, 'email_verified_by_operator'::text, 'org_ai_updated'::text]))));
