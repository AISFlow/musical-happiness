-- The schema of a PostgreSQL database. Every table of an organization's rows is behind
-- the wall of row-level security (`org_wall`), enabled and forced; the rows every
-- database starts with are the system organization's, so the statements reach them as
-- the system does. The tables come in ten sections of their domains, each after the
-- sections whose tables its tables refer to. A table comes with its keys, indexes,
-- trigger functions, triggers, wall and rows; a key to a table made after it comes
-- with that table, as the key from an organization to its default workspace closes the
-- circle of the two.
--
-- Identifiers are version 7 UUIDs; times are `timestamptz`, and a time that is not
-- there is NULL, never 0; what is JSON is `jsonb`. The tables of an organization's rows
-- have the organization (`org_id`), which their keys hold. A key from a row of an
-- organization to another begins with the organization, `(org_id, ...)`, and every key
-- has an index its lookup takes: one that begins with its columns, in any order, or
-- with those of them that alone name one row of the parent (a board's identifier,
-- without the organization); a partial one keeps every row where the key's column is
-- not null.
--
-- The functions are the triggers' alone. Each reads the tables of the schema it is made
-- in and nothing a caller's path or temporary schema puts before them: it keeps the path
-- of this file (`SET search_path FROM CURRENT`), which is that schema and then
-- `pg_temp`, last; and nobody but its owner may call it (no EXECUTE for PUBLIC), which a
-- trigger does not ask of whoever fires it. The tables that are written and emptied
-- the most (the queues, the log of a body's updates, the loose objects, the sessions)
-- are vacuumed and analyzed after a fiftieth of their rows changed, not a fifth, and
-- `sessions` keeps a tenth of each page (`fillfactor = 90`) for HOT updates of
-- `last_used_at`. The record of the migrations is written by its owner alone (the end
-- of this file).
--
-- A migration that has been released is never edited: a change is a new file with the
-- next number.

SELECT set_config('fvoci.system', 'on', true);
SELECT set_config('search_path', format('%I, pg_temp', current_schema()), true);

-- ======================================================================================
-- 1. Extensions, helper functions and the trigger functions tables share.
-- ======================================================================================
CREATE EXTENSION IF NOT EXISTS pg_trgm;
CREATE EXTENSION IF NOT EXISTS btree_gin;
-- pgvector, which the images of every major carry (`pgvector/pgvector`): a stock
-- `postgres` image has no `vector`, and the schema is refused there at once rather than
-- run without it. It is no trusted extension: an owner of the tables that is no
-- superuser needs it made first by the database's administrator.
CREATE EXTENSION IF NOT EXISTS vector;

CREATE FUNCTION course_child_of_its_course() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path FROM CURRENT
    AS $$
BEGIN
    IF EXISTS (
        SELECT 1 FROM containers
        WHERE id = NEW.container_id AND org_id = NEW.org_id AND kind = 'course'
    ) THEN
        RETURN NEW;
    END IF;
    -- A course in the trash: its row is kept whole there, a board where it names no kind.
    IF NOT EXISTS (
        SELECT 1 FROM deleted_containers
        WHERE id = NEW.container_id AND org_id = NEW.org_id
          AND COALESCE(container ->> 'kind', 'board') = 'course'
    ) THEN
        RAISE foreign_key_violation USING
            MESSAGE = 'the course of a course record is not a course of its organization';
    END IF;
    RETURN NEW;
END $$;
REVOKE ALL ON FUNCTION course_child_of_its_course() FROM PUBLIC;

CREATE FUNCTION spaces_take_their_owner_alone() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path FROM CURRENT
    AS $$
BEGIN
    IF EXISTS (SELECT 1 FROM organizations AS o
               WHERE o.id = NEW.org_id AND o.kind = 'personal'
                 AND o.owner_id IS DISTINCT FROM NEW.user_id) THEN
        RAISE EXCEPTION 'the space of an account has its owner in it and nobody else'
            USING ERRCODE = 'restrict_violation';
    END IF;
    RETURN NEW;
END $$;
REVOKE ALL ON FUNCTION spaces_take_their_owner_alone() FROM PUBLIC;

-- Immutable ELN revision seals: a SHA-256 digest over a kept body version of a wiki
-- page and the file versions it shows (`wiki_revision_seals`, a row of
-- `wiki_revision_seal_files` for each file version), and the counter-signs of
-- reviewers (`wiki_revision_seal_signoffs`). No row changes or goes, except with its
-- organization. A sealed body version and a sealed file version are never pruned
-- (`forget_past`, `prune_old_versions`), so each page holds a bounded number.

CREATE FUNCTION wiki_revision_seals_are_kept() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path FROM CURRENT
    AS $$
BEGIN
    IF TG_OP = 'DELETE'
       AND NOT EXISTS (SELECT 1 FROM organizations WHERE id = OLD.org_id) THEN
        RETURN OLD;
    END IF;
    RAISE EXCEPTION 'a sealed wiki revision record is immutable and cannot be changed or removed'
        USING ERRCODE = 'restrict_violation';
END $$;
REVOKE ALL ON FUNCTION wiki_revision_seals_are_kept() FROM PUBLIC;

-- ======================================================================================
-- 2. Accounts, sessions, authentication, the API and feed tokens, and operator
-- administration.
-- ======================================================================================

CREATE TABLE instance (
    id smallint NOT NULL,
    bootstrapped boolean NOT NULL DEFAULT false,
    terms_version text NOT NULL DEFAULT '',
    privacy_version text NOT NULL DEFAULT '',
    policy_updated_at timestamptz,
    entitlements_mode text,
    entitlements_mode_changed_at timestamptz,
    signup_valve text NOT NULL DEFAULT 'open',
    signup_valve_updated_at timestamptz,
    own_org_id uuid,
    own_org_pinned_at timestamptz,
    CONSTRAINT instance_pkey PRIMARY KEY (id),
    CONSTRAINT instance_id_check CHECK (id = 1),
    CONSTRAINT instance_entitlements_mode_check
        CHECK (entitlements_mode IS NULL OR entitlements_mode IN ('off', 'on')),
    CONSTRAINT instance_signup_valve_check
        CHECK (signup_valve IN ('open', 'edu_and_invite', 'waitlist')),
    CONSTRAINT instance_own_org_pinned_check
        CHECK (own_org_id IS NULL OR own_org_pinned_at IS NOT NULL)
);
CREATE INDEX instance_own_org_id_idx ON instance (own_org_id) WHERE own_org_id IS NOT NULL;

INSERT INTO instance (id, bootstrapped) VALUES (1, FALSE);

CREATE TABLE users (
    id uuid NOT NULL,
    username text NOT NULL,
    email text NOT NULL,
    password_hash text NOT NULL,
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    deleted_at timestamptz,
    is_admin boolean NOT NULL DEFAULT false,
    display_name text NOT NULL DEFAULT '',
    delete_after timestamptz,
    erase_started_at timestamptz,
    erase_kind text,
    erase_actor_channel text,
    erase_actor_user_id uuid,
    erase_personal_space boolean NOT NULL DEFAULT false,
    erased_at timestamptz,
    first_name text NOT NULL DEFAULT '',
    last_name text NOT NULL DEFAULT '',
    latin_first_name text NOT NULL DEFAULT '',
    latin_last_name text NOT NULL DEFAULT '',
    custom_name text NOT NULL DEFAULT '',
    name_shown text NOT NULL DEFAULT 'custom_name',
    title text NOT NULL DEFAULT '',
    credentials text NOT NULL DEFAULT '',
    welcomed_at timestamptz,
    password_locked_at timestamptz,
    email_verified_at timestamptz,
    terms_version text,
    terms_accepted_at timestamptz,
    privacy_version text,
    privacy_accepted_at timestamptz,
    age_confirmed_at timestamptz,
    processing_suspended_at timestamptz,
    processing_suspended_reason text,
    origin text NOT NULL DEFAULT 'direct',
    origin_org_name text,
    origin_at timestamptz,
    CONSTRAINT users_pkey PRIMARY KEY (id),
    CONSTRAINT users_origin_check CHECK (origin IN ('direct', 'invitation', 'oidc')),
    CONSTRAINT users_origin_org_check CHECK (origin_org_name IS NULL OR origin <> 'direct'),
    CONSTRAINT users_origin_at_check CHECK (origin_at IS NULL OR origin = 'invitation'),
    CONSTRAINT users_check2 CHECK (erased_at IS NULL OR erase_started_at IS NOT NULL),
    CONSTRAINT users_delete_after_check CHECK (delete_after IS NULL OR deleted_at IS NOT NULL),
    CONSTRAINT users_erase_started_at_check CHECK (erase_started_at IS NULL
        OR deleted_at IS NOT NULL),
    CONSTRAINT users_erase_kind_check
        CHECK (erase_kind IN ('account_erased_grace', 'account_erased_operator', 'account_erased_self')),
    CONSTRAINT users_erase_actor_channel_check
        CHECK (erase_actor_channel IN ('housekeeping', 'web_admin', 'unix_socket', 'self_service')),
    CONSTRAINT users_erase_initiator_check CHECK (
        (erase_kind IS NULL) = (erase_actor_channel IS NULL)
        AND (erase_kind IS NULL OR erase_started_at IS NOT NULL)
        AND (erase_actor_user_id IS NULL OR erase_actor_channel = 'web_admin')
    ),
    CONSTRAINT users_erase_actor_user_id_fkey
        FOREIGN KEY (erase_actor_user_id) REFERENCES users (id) ON DELETE RESTRICT,
    CONSTRAINT users_processing_suspended_check CHECK ((processing_suspended_at IS NULL)
        = (processing_suspended_reason IS NULL))
);
CREATE UNIQUE INDEX users_email_key ON users (lower(email)) WHERE email <> '';
CREATE INDEX users_erase_actor_user_idx ON users (erase_actor_user_id)
    WHERE erase_actor_user_id IS NOT NULL;
CREATE INDEX users_leaving_idx ON users (delete_after)
    WHERE deleted_at IS NOT NULL AND erased_at IS NULL;
CREATE UNIQUE INDEX users_username_key ON users (lower(username)) WHERE username <> '';

-- An account's passkeys (WebAuthn credentials: a platform authenticator such as Touch ID,
-- or a security key), the one-time challenges of their ceremonies, the step-up a session
-- made last, and an organization's own deletion with its wait. Accounts are no
-- organization's, so neither are their passkeys nor the challenges: global, as sessions.
CREATE TABLE user_passkeys (
    id uuid NOT NULL,
    user_id uuid NOT NULL,
    credential_id bytea NOT NULL,
    public_key bytea NOT NULL,
    algorithm integer NOT NULL,
    sign_count bigint NOT NULL DEFAULT 0,
    transports jsonb NOT NULL DEFAULT '[]',
    label text NOT NULL,
    backup_eligible boolean NOT NULL,
    backup_state boolean NOT NULL,
    made_by_step_up text NOT NULL DEFAULT 'password',
    created_at timestamptz NOT NULL,
    last_used_at timestamptz,
    CONSTRAINT user_passkeys_pkey PRIMARY KEY (id),
    CONSTRAINT user_passkeys_credential_id_key UNIQUE (credential_id),
    CONSTRAINT user_passkeys_credential_id_check
        CHECK (octet_length(credential_id) BETWEEN 1 AND 1023),
    CONSTRAINT user_passkeys_public_key_check
        CHECK (octet_length(public_key) BETWEEN 1 AND 2048),
    CONSTRAINT user_passkeys_algorithm_check CHECK (algorithm IN (-7, -8, -257)),
    CONSTRAINT user_passkeys_sign_count_check CHECK (sign_count BETWEEN 0 AND 4294967295),
    CONSTRAINT user_passkeys_transports_check CHECK (jsonb_typeof(transports) = 'array'),
    CONSTRAINT user_passkeys_label_check CHECK (char_length(label) BETWEEN 1 AND 64),
    CONSTRAINT user_passkeys_backup_check CHECK (backup_eligible OR NOT backup_state),
    CONSTRAINT user_passkeys_made_by_step_up_check
        CHECK (made_by_step_up IN ('password', 'passkey', 'bootstrap')),
    CONSTRAINT user_passkeys_user_id_fkey
        FOREIGN KEY (user_id) REFERENCES users (id) ON DELETE CASCADE
);
CREATE INDEX user_passkeys_user_id_idx ON user_passkeys (user_id, created_at);

CREATE TABLE sessions (
    id uuid NOT NULL,
    token_hash text NOT NULL,
    user_id uuid NOT NULL,
    created_at timestamptz NOT NULL,
    last_used_at timestamptz NOT NULL,
    expires_at timestamptz NOT NULL,
    user_agent text NOT NULL,
    login_provider_id uuid,
    login_org_id uuid,
    login_issuer text,
    login_revision bigint,
    login_subject text,
    password_confirmed_at timestamptz,
    -- A session made with a passkey names it, and ends with it. What a session showed
    -- last of the account (its password or a passkey), and when, is its step-up: what an
    -- operator's console, an organization's deletion and the like ask to be recent.
    login_passkey_id uuid,
    stepped_up_at timestamptz,
    step_up_method text,
    step_up_passkey_id uuid,
    CONSTRAINT sessions_pkey PRIMARY KEY (id),
    CONSTRAINT sessions_login_origin_check CHECK (
        (login_provider_id IS NULL AND login_org_id IS NULL AND login_issuer IS NULL
            AND login_revision IS NULL AND login_subject IS NULL)
        OR (login_provider_id IS NOT NULL AND login_org_id IS NOT NULL AND login_issuer IS NOT NULL
            AND login_revision IS NOT NULL AND login_subject IS NOT NULL AND login_subject <> '')
    ),
    CONSTRAINT sessions_step_up_check
        CHECK ((stepped_up_at IS NULL) = (step_up_method IS NULL)),
    CONSTRAINT sessions_step_up_method_check
        CHECK (step_up_method IN ('password', 'passkey')),
    CONSTRAINT sessions_step_up_passkey_check
        CHECK (step_up_passkey_id IS NULL OR step_up_method = 'passkey'),
    CONSTRAINT sessions_login_passkey_check
        CHECK (login_passkey_id IS NULL OR login_provider_id IS NULL),
    CONSTRAINT sessions_user_id_fkey
        FOREIGN KEY (user_id) REFERENCES users (id) ON DELETE CASCADE,
    CONSTRAINT sessions_login_passkey_id_fkey
        FOREIGN KEY (login_passkey_id) REFERENCES user_passkeys (id) ON DELETE CASCADE,
    CONSTRAINT sessions_step_up_passkey_id_fkey
        FOREIGN KEY (step_up_passkey_id) REFERENCES user_passkeys (id) ON DELETE SET NULL
) WITH (fillfactor = 90, autovacuum_vacuum_scale_factor = 0.02,
        autovacuum_analyze_scale_factor = 0.02);
CREATE INDEX sessions_login_origin_idx ON sessions (login_org_id, login_issuer)
    WHERE login_issuer IS NOT NULL;
CREATE INDEX sessions_login_passkey_id_idx ON sessions (login_passkey_id)
    WHERE login_passkey_id IS NOT NULL;
CREATE INDEX sessions_step_up_passkey_id_idx ON sessions (step_up_passkey_id)
    WHERE step_up_passkey_id IS NOT NULL;
CREATE UNIQUE INDEX sessions_token_hash_key ON sessions (token_hash);
CREATE INDEX sessions_user_id_idx ON sessions (user_id);


CREATE TABLE user_identities (
    issuer text NOT NULL,
    subject text NOT NULL,
    user_id uuid NOT NULL,
    email text NOT NULL,
    created_at timestamptz NOT NULL,
    org_name text,
    CONSTRAINT user_identities_pkey PRIMARY KEY (issuer, subject),
    CONSTRAINT user_identities_user_id_fkey
        FOREIGN KEY (user_id) REFERENCES users (id) ON DELETE CASCADE
);
CREATE INDEX user_identities_user_id_idx ON user_identities (user_id);

CREATE TABLE user_settings (
    user_id uuid NOT NULL,
    language text NOT NULL DEFAULT 'auto',
    theme text NOT NULL DEFAULT 'auto',
    density text NOT NULL DEFAULT 'auto',
    card_open text NOT NULL DEFAULT 'center',
    haptics boolean NOT NULL DEFAULT true,
    week_start text NOT NULL DEFAULT 'auto',
    hour_cycle text NOT NULL DEFAULT 'auto',
    time_zone text NOT NULL DEFAULT 'auto',
    notify_mentions boolean NOT NULL DEFAULT true,
    notify_assignments boolean NOT NULL DEFAULT true,
    notify_comments boolean NOT NULL DEFAULT true,
    notify_reviews boolean NOT NULL DEFAULT true,
    notify_meetings boolean NOT NULL DEFAULT true,
    notify_due boolean NOT NULL DEFAULT true,
    notify_automations boolean NOT NULL DEFAULT true,
    CONSTRAINT user_settings_pkey PRIMARY KEY (user_id),
    CONSTRAINT user_settings_card_open_check CHECK (card_open IN ('center', 'side', 'full')),
    CONSTRAINT user_settings_density_check
        CHECK (density IN ('auto', 'compact', 'comfortable')),
    CONSTRAINT user_settings_hour_cycle_check CHECK (hour_cycle IN ('auto', 'h12', 'h23')),
    CONSTRAINT user_settings_theme_check CHECK (theme IN ('auto', 'light', 'dark')),
    CONSTRAINT user_settings_week_start_check CHECK (week_start IN (
        'auto', 'sunday', 'monday', 'saturday')),
    CONSTRAINT user_settings_user_id_fkey
        FOREIGN KEY (user_id) REFERENCES users (id) ON DELETE CASCADE
);

CREATE TABLE user_client_state (
    user_id uuid NOT NULL,
    key text NOT NULL,
    value text NOT NULL,
    CONSTRAINT user_client_state_pkey PRIMARY KEY (user_id, key),
    CONSTRAINT user_client_state_user_id_fkey
        FOREIGN KEY (user_id) REFERENCES users (id) ON DELETE CASCADE
);

-- A challenge is taken once (`DELETE ... RETURNING`): a ceremony that is answered twice,
-- or late, finds none. One to sign in is nobody's yet; one to register a passkey or to
-- step up is the session's that asked for it.
CREATE TABLE webauthn_challenges (
    id uuid NOT NULL,
    challenge bytea NOT NULL,
    purpose text NOT NULL,
    user_id uuid,
    session_id uuid,
    created_at timestamptz NOT NULL,
    expires_at timestamptz NOT NULL,
    CONSTRAINT webauthn_challenges_pkey PRIMARY KEY (id),
    CONSTRAINT webauthn_challenges_challenge_key UNIQUE (challenge),
    CONSTRAINT webauthn_challenges_challenge_check CHECK (octet_length(challenge) = 32),
    CONSTRAINT webauthn_challenges_purpose_check
        CHECK (purpose IN ('register', 'login', 'step_up')),
    CONSTRAINT webauthn_challenges_bound_check CHECK ((purpose = 'login') = (session_id IS NULL)
        AND (session_id IS NULL) = (user_id IS NULL)),
    CONSTRAINT webauthn_challenges_expiry_check CHECK (expires_at > created_at
        AND expires_at <= created_at + interval '5 minutes'),
    CONSTRAINT webauthn_challenges_user_id_fkey
        FOREIGN KEY (user_id) REFERENCES users (id) ON DELETE CASCADE,
    CONSTRAINT webauthn_challenges_session_id_fkey
        FOREIGN KEY (session_id) REFERENCES sessions (id) ON DELETE CASCADE
);
CREATE INDEX webauthn_challenges_expires_at_idx ON webauthn_challenges (expires_at);
CREATE INDEX webauthn_challenges_user_id_idx ON webauthn_challenges (user_id)
    WHERE user_id IS NOT NULL;
CREATE INDEX webauthn_challenges_session_id_idx ON webauthn_challenges (session_id)
    WHERE session_id IS NOT NULL;

CREATE TABLE password_resets (
    token_hash text NOT NULL,
    user_id uuid NOT NULL,
    expires_at timestamptz NOT NULL,
    CONSTRAINT password_resets_pkey PRIMARY KEY (token_hash),
    CONSTRAINT password_resets_user_id_fkey
        FOREIGN KEY (user_id) REFERENCES users (id) ON DELETE CASCADE
);
CREATE INDEX password_resets_expires_at_idx ON password_resets (expires_at);
CREATE INDEX password_resets_user_id_idx ON password_resets (user_id);

CREATE TABLE email_changes (
    user_id uuid NOT NULL,
    new_email text NOT NULL,
    token_hash text,
    token_expires_at timestamptz,
    -- The message whose attempt made the link, and when it was queued: an older
    -- message's attempt makes none over it (`mail_outbox::push_no_newer_maker`).
    token_mail_id uuid,
    token_mail_queued_at timestamptz,
    created_at timestamptz NOT NULL,
    expires_at timestamptz NOT NULL,
    CONSTRAINT email_changes_pkey PRIMARY KEY (user_id),
    CONSTRAINT email_changes_check CHECK ((token_hash IS NULL) = (token_expires_at IS NULL)),
    CONSTRAINT email_changes_check1
        CHECK ((token_mail_id IS NULL) = (token_mail_queued_at IS NULL)),
    CONSTRAINT email_changes_user_id_fkey
        FOREIGN KEY (user_id) REFERENCES users (id) ON DELETE CASCADE
);
CREATE INDEX email_changes_expires_at_idx ON email_changes (expires_at);
CREATE UNIQUE INDEX email_changes_token_hash_key ON email_changes (token_hash);

CREATE TABLE email_reverts (
    token_hash text NOT NULL,
    user_id uuid NOT NULL,
    email text NOT NULL,
    created_at timestamptz NOT NULL,
    expires_at timestamptz NOT NULL,
    CONSTRAINT email_reverts_pkey PRIMARY KEY (token_hash),
    CONSTRAINT email_reverts_user_id_fkey
        FOREIGN KEY (user_id) REFERENCES users (id) ON DELETE CASCADE
);
CREATE INDEX email_reverts_email_idx ON email_reverts (lower(email));
CREATE INDEX email_reverts_expires_at_idx ON email_reverts (expires_at);
CREATE INDEX email_reverts_user_id_idx ON email_reverts (user_id, created_at);

-- Wave 27A: bounded waitlist capture (signup valve) and native zero-script in-app feedback.
CREATE TABLE signup_waitlist (
    id uuid NOT NULL,
    email text NOT NULL,
    note text NOT NULL DEFAULT '',
    language text NOT NULL DEFAULT '',
    pipa_consented_at timestamptz NOT NULL,
    created_at timestamptz NOT NULL,
    CONSTRAINT signup_waitlist_pkey PRIMARY KEY (id),
    CONSTRAINT signup_waitlist_email_check CHECK (octet_length(email) BETWEEN 3 AND 254),
    CONSTRAINT signup_waitlist_note_check CHECK (char_length(note) <= 500),
    CONSTRAINT signup_waitlist_language_check CHECK (char_length(language) <= 32)
);
CREATE UNIQUE INDEX signup_waitlist_email_lower_key ON signup_waitlist (lower(email));
CREATE INDEX signup_waitlist_created_at_idx ON signup_waitlist (created_at DESC, id DESC);

CREATE TABLE api_tokens (
    id uuid NOT NULL,
    user_id uuid NOT NULL,
    name text NOT NULL,
    token_prefix text NOT NULL,
    token_hash text NOT NULL,
    scope text NOT NULL,
    allow_personal_space boolean NOT NULL DEFAULT false,
    notify_self boolean NOT NULL DEFAULT true,
    origin_provider_id uuid,
    origin_provider_revision bigint,
    origin_issuer text,
    origin_subject text,
    last_used_at timestamptz,
    last_used_address text,
    created_at timestamptz NOT NULL,
    expires_at timestamptz NOT NULL,
    revoked_at timestamptz,
    CONSTRAINT api_tokens_pkey PRIMARY KEY (id),
    CONSTRAINT api_tokens_check CHECK (expires_at > created_at),
    CONSTRAINT api_tokens_origin_check CHECK (
        (origin_provider_id IS NULL AND origin_provider_revision IS NULL
            AND origin_issuer IS NULL AND origin_subject IS NULL)
        OR (origin_provider_id IS NOT NULL AND origin_provider_revision IS NOT NULL
            AND origin_issuer IS NOT NULL AND origin_subject IS NOT NULL AND origin_subject <> '')
    ),
    CONSTRAINT api_tokens_name_check CHECK (char_length(name) >= 1 AND char_length(name) <= 80),
    CONSTRAINT api_tokens_token_prefix_check CHECK (token_prefix ~ '^fvoci_pat_[A-Za-z0-9_-]{6}$'),
    CONSTRAINT api_tokens_scope_check CHECK (scope IN ('read', 'write')),
    CONSTRAINT api_tokens_user_id_fkey
        FOREIGN KEY (user_id) REFERENCES users (id) ON DELETE CASCADE
);
CREATE INDEX api_tokens_origin_provider_idx ON api_tokens (origin_provider_id)
    WHERE origin_provider_id IS NOT NULL;
CREATE UNIQUE INDEX api_tokens_token_hash_key ON api_tokens (token_hash);
CREATE INDEX api_tokens_user_id_idx ON api_tokens (user_id);

CREATE TABLE calendar_feed_tokens (
    user_id uuid NOT NULL,
    token_hash text NOT NULL,
    created_at timestamptz NOT NULL,
    last_used_at timestamptz,
    CONSTRAINT calendar_feed_tokens_pkey PRIMARY KEY (user_id),
    CONSTRAINT calendar_feed_tokens_user_id_fkey
        FOREIGN KEY (user_id) REFERENCES users (id) ON DELETE CASCADE
);
CREATE UNIQUE INDEX calendar_feed_tokens_token_hash_key ON calendar_feed_tokens (token_hash);

CREATE FUNCTION operator_audit_log_is_kept() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path FROM CURRENT
    AS $$
BEGIN
    IF TG_OP = 'DELETE'
       AND OLD.created_at <= CURRENT_TIMESTAMP - INTERVAL '731 days' THEN
        RETURN OLD;
    END IF;
    IF TG_OP = 'UPDATE'
       AND OLD.inspected_at IS NULL
       AND NEW.inspected_at IS NOT NULL
       AND NEW.inspected_by IS NOT NULL
       AND (NEW.id, NEW.actor_user_id, NEW.actor_channel, NEW.client_ip, NEW.user_agent,
            NEW.action, NEW.subject_user_id, NEW.target_org_id, NEW.reason, NEW.outcome,
            NEW.detail, NEW.created_at)
           IS NOT DISTINCT FROM
           (OLD.id, OLD.actor_user_id, OLD.actor_channel, OLD.client_ip, OLD.user_agent,
            OLD.action, OLD.subject_user_id, OLD.target_org_id, OLD.reason, OLD.outcome,
            OLD.detail, OLD.created_at) THEN
        RETURN NEW;
    END IF;
    RAISE EXCEPTION 'a record of the operator audit log is not changed or removed'
        USING ERRCODE = 'restrict_violation';
END $$;
REVOKE ALL ON FUNCTION operator_audit_log_is_kept() FROM PUBLIC;

CREATE TABLE operator_audit_log (
    id uuid NOT NULL,
    actor_user_id uuid,
    actor_channel text NOT NULL,
    client_ip text NOT NULL DEFAULT '',
    user_agent text NOT NULL DEFAULT '',
    action text NOT NULL,
    subject_user_id uuid,
    target_org_id uuid,
    reason text NOT NULL,
    outcome text NOT NULL,
    detail jsonb NOT NULL DEFAULT '{}',
    created_at timestamptz NOT NULL,
    inspected_at timestamptz,
    inspected_by uuid,
    CONSTRAINT operator_audit_log_pkey PRIMARY KEY (id),
    CONSTRAINT operator_audit_log_actor_channel_check
        CHECK (actor_channel IN ('web_admin', 'unix_socket', 'org_admin', 'housekeeping')),
    CONSTRAINT operator_audit_log_reason_check CHECK (length(btrim(reason)) > 0),
    CONSTRAINT operator_audit_log_outcome_check
        CHECK (outcome IN ('succeeded', 'refused', 'failed')),
    CONSTRAINT operator_audit_log_inspected_check
        CHECK ((inspected_at IS NULL) = (inspected_by IS NULL)),
    CONSTRAINT operator_audit_log_actor_user_id_fkey
        FOREIGN KEY (actor_user_id) REFERENCES users (id) ON DELETE RESTRICT,
    CONSTRAINT operator_audit_log_inspected_by_fkey
        FOREIGN KEY (inspected_by) REFERENCES users (id) ON DELETE RESTRICT
);
CREATE INDEX operator_audit_log_created_at_idx ON operator_audit_log (created_at DESC, id DESC);
CREATE INDEX operator_audit_log_subject_user_idx ON operator_audit_log (subject_user_id, created_at)
    WHERE subject_user_id IS NOT NULL;
CREATE INDEX operator_audit_log_actor_user_idx ON operator_audit_log (actor_user_id)
    WHERE actor_user_id IS NOT NULL;
CREATE INDEX operator_audit_log_inspected_by_idx ON operator_audit_log (inspected_by)
    WHERE inspected_by IS NOT NULL;
CREATE INDEX operator_audit_log_uninspected_idx ON operator_audit_log (created_at)
    WHERE inspected_at IS NULL;
CREATE TRIGGER operator_audit_log_is_kept
    BEFORE DELETE OR UPDATE ON operator_audit_log
    FOR EACH ROW EXECUTE FUNCTION operator_audit_log_is_kept();

CREATE FUNCTION admin_privilege_log_is_kept() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path FROM CURRENT
    AS $$
BEGIN
    IF TG_OP = 'DELETE'
       AND OLD.created_at <= CURRENT_TIMESTAMP - INTERVAL '1096 days' THEN
        RETURN OLD;
    END IF;
    RAISE EXCEPTION 'a record of the admin privilege log is not changed or removed'
        USING ERRCODE = 'restrict_violation';
END $$;
REVOKE ALL ON FUNCTION admin_privilege_log_is_kept() FROM PUBLIC;

CREATE TABLE admin_privilege_log (
    id uuid NOT NULL,
    actor_user_id uuid,
    actor_channel text NOT NULL,
    target_user_id uuid NOT NULL,
    granted boolean NOT NULL,
    reason text NOT NULL,
    client_ip text NOT NULL DEFAULT '',
    created_at timestamptz NOT NULL,
    CONSTRAINT admin_privilege_log_pkey PRIMARY KEY (id),
    CONSTRAINT admin_privilege_log_actor_channel_check
        CHECK (actor_channel IN ('bootstrap', 'web_admin', 'unix_socket', 'erasure')),
    CONSTRAINT admin_privilege_log_reason_check CHECK (length(btrim(reason)) > 0),
    CONSTRAINT admin_privilege_log_actor_user_id_fkey
        FOREIGN KEY (actor_user_id) REFERENCES users (id) ON DELETE RESTRICT
);
CREATE INDEX admin_privilege_log_created_at_idx ON admin_privilege_log (created_at DESC, id DESC);
CREATE INDEX admin_privilege_log_target_user_idx ON admin_privilege_log (target_user_id, created_at);
CREATE INDEX admin_privilege_log_actor_user_idx ON admin_privilege_log (actor_user_id)
    WHERE actor_user_id IS NOT NULL;
CREATE TRIGGER admin_privilege_log_is_kept
    BEFORE DELETE OR UPDATE ON admin_privilege_log
    FOR EACH ROW EXECUTE FUNCTION admin_privilege_log_is_kept();

CREATE FUNCTION privacy_destruction_log_is_kept() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path FROM CURRENT
    AS $$
BEGIN
    IF TG_OP = 'DELETE'
       AND OLD.created_at <= CURRENT_TIMESTAMP - INTERVAL '1096 days' THEN
        RETURN OLD;
    END IF;
    RAISE EXCEPTION 'a record of the privacy destruction log is not changed or removed'
        USING ERRCODE = 'restrict_violation';
END $$;
REVOKE ALL ON FUNCTION privacy_destruction_log_is_kept() FROM PUBLIC;

CREATE TABLE privacy_destruction_log (
    id uuid NOT NULL,
    subject_ref text NOT NULL,
    kind text NOT NULL,
    actor_channel text NOT NULL,
    actor_user_id uuid,
    reason text NOT NULL,
    destroyed_items jsonb NOT NULL,
    created_at timestamptz NOT NULL,
    CONSTRAINT privacy_destruction_log_pkey PRIMARY KEY (id),
    CONSTRAINT privacy_destruction_log_subject_ref_check CHECK (length(btrim(subject_ref)) > 0),
    CONSTRAINT privacy_destruction_log_kind_check
        CHECK (kind IN (
            'account_erased_grace',
            'account_erased_operator',
            'account_erased_self',
            'waitlist_erased',
            'expired_signup_purged',
            'org_purged_grace',
            'org_purged_operator'
        )),
    CONSTRAINT privacy_destruction_log_actor_channel_check
        CHECK (actor_channel IN ('housekeeping', 'web_admin', 'unix_socket', 'self_service')),
    CONSTRAINT privacy_destruction_log_reason_check
        CHECK (reason IN (
            'grace_period_expired',
            'operator_erasure',
            'self_statutory_erasure',
            'waitlist_erasure',
            'expired_signup_purged',
            'org_deletion_grace_expired'
        )),
    CONSTRAINT privacy_destruction_log_actor_user_id_fkey
        FOREIGN KEY (actor_user_id) REFERENCES users (id) ON DELETE RESTRICT
);
CREATE INDEX privacy_destruction_log_created_at_idx
    ON privacy_destruction_log (created_at DESC, id DESC);
CREATE INDEX privacy_destruction_log_actor_user_idx ON privacy_destruction_log (actor_user_id)
    WHERE actor_user_id IS NOT NULL;
CREATE TRIGGER privacy_destruction_log_is_kept
    BEFORE DELETE OR UPDATE ON privacy_destruction_log
    FOR EACH ROW EXECUTE FUNCTION privacy_destruction_log_is_kept();

CREATE FUNCTION user_consent_log_is_kept() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path FROM CURRENT
    AS $$
BEGIN
    IF TG_OP = 'DELETE'
       AND NOT EXISTS (
           SELECT 1 FROM users WHERE id = OLD.user_id AND erase_started_at IS NULL
       ) THEN
        RETURN OLD;
    END IF;
    RAISE EXCEPTION 'a record of the user consent log is not changed or removed'
        USING ERRCODE = 'restrict_violation';
END $$;
REVOKE ALL ON FUNCTION user_consent_log_is_kept() FROM PUBLIC;

CREATE TABLE user_consent_log (
    id uuid NOT NULL,
    user_id uuid NOT NULL,
    terms_version text NOT NULL DEFAULT '',
    privacy_version text NOT NULL DEFAULT '',
    age_confirmed boolean NOT NULL,
    source text NOT NULL,
    created_at timestamptz NOT NULL,
    CONSTRAINT user_consent_log_pkey PRIMARY KEY (id),
    CONSTRAINT user_consent_log_source_check
        CHECK (source IN ('signup', 'invite_accept', 'reconsent')),
    CONSTRAINT user_consent_log_user_id_fkey
        FOREIGN KEY (user_id) REFERENCES users (id) ON DELETE CASCADE
);
CREATE INDEX user_consent_log_user_created_idx
    ON user_consent_log (user_id, created_at DESC, id DESC);
CREATE TRIGGER user_consent_log_is_kept
    BEFORE DELETE OR UPDATE ON user_consent_log
    FOR EACH ROW EXECUTE FUNCTION user_consent_log_is_kept();

-- A notice record may be deleted after three years (nothing in the server does) or
-- with a user row that is deleted. It is changed in three ways only: its delivery's
-- outcome is written once, with the outcome of its message in the outbox; a claim whose
-- message ended unsent (given up, withdrawn) is claimed again, a day after it was made
-- at the soonest; and when its account is erased, its user becomes the digest the
-- privacy destruction log names the account by.
CREATE FUNCTION user_privacy_notice_log_is_kept() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path FROM CURRENT
    AS $$
BEGIN
    IF TG_OP = 'DELETE'
       AND (OLD.claimed_at <= CURRENT_TIMESTAMP - INTERVAL '1096 days'
            OR (OLD.user_id IS NOT NULL
                AND NOT EXISTS (SELECT 1 FROM users WHERE id = OLD.user_id))) THEN
        RETURN OLD;
    END IF;
    IF TG_OP = 'UPDATE' AND (NEW.id, NEW.notice_year) IS NOT DISTINCT FROM (OLD.id, OLD.notice_year) THEN
        IF OLD.user_id IS NOT NULL
           AND NEW.user_id IS NULL
           AND NEW.subject_ref IS NOT NULL
           AND EXISTS (
               SELECT 1 FROM users WHERE id = OLD.user_id AND erase_started_at IS NOT NULL
           )
           AND (NEW.policy_version, NEW.claimed_at, NEW.delivered_at, NEW.refused_at)
               IS NOT DISTINCT FROM
               (OLD.policy_version, OLD.claimed_at, OLD.delivered_at, OLD.refused_at) THEN
            RETURN NEW;
        END IF;
        IF OLD.user_id IS NOT NULL
           AND (NEW.user_id, NEW.subject_ref) IS NOT DISTINCT FROM (OLD.user_id, OLD.subject_ref)
           AND OLD.delivered_at IS NULL AND OLD.refused_at IS NULL THEN
            IF (NEW.policy_version, NEW.claimed_at) IS NOT DISTINCT FROM
                   (OLD.policy_version, OLD.claimed_at)
               AND (NEW.delivered_at IS NOT NULL OR NEW.refused_at IS NOT NULL) THEN
                RETURN NEW;
            END IF;
            IF NEW.delivered_at IS NULL AND NEW.refused_at IS NULL
               AND NEW.claimed_at >= OLD.claimed_at + INTERVAL '24 hours' THEN
                RETURN NEW;
            END IF;
        END IF;
    END IF;
    RAISE EXCEPTION 'a record of the user privacy notice log is not changed or removed'
        USING ERRCODE = 'restrict_violation';
END $$;
REVOKE ALL ON FUNCTION user_privacy_notice_log_is_kept() FROM PUBLIC;

CREATE TABLE user_privacy_notice_log (
    id uuid NOT NULL,
    user_id uuid,
    subject_ref text,
    notice_year smallint NOT NULL,
    policy_version text NOT NULL DEFAULT '',
    claimed_at timestamptz NOT NULL,
    delivered_at timestamptz,
    refused_at timestamptz,
    CONSTRAINT user_privacy_notice_log_pkey PRIMARY KEY (id),
    CONSTRAINT user_privacy_notice_log_outcome_check
        CHECK (delivered_at IS NULL OR refused_at IS NULL),
    CONSTRAINT user_privacy_notice_log_user_year_key UNIQUE (user_id, notice_year),
    CONSTRAINT user_privacy_notice_log_subject_check
        CHECK ((user_id IS NULL) = (subject_ref IS NOT NULL)),
    CONSTRAINT user_privacy_notice_log_subject_ref_check
        CHECK (subject_ref IS NULL OR length(btrim(subject_ref)) > 0),
    CONSTRAINT user_privacy_notice_log_notice_year_check
        CHECK (notice_year BETWEEN 2000 AND 9999),
    CONSTRAINT user_privacy_notice_log_user_id_fkey
        FOREIGN KEY (user_id) REFERENCES users (id) ON DELETE CASCADE
);
CREATE TRIGGER user_privacy_notice_log_is_kept
    BEFORE DELETE OR UPDATE ON user_privacy_notice_log
    FOR EACH ROW EXECUTE FUNCTION user_privacy_notice_log_is_kept();

CREATE TABLE feedback_submissions (
    id uuid NOT NULL,
    user_id uuid,
    category text NOT NULL,
    summary text NOT NULL,
    message text NOT NULL,
    contact_email text NOT NULL DEFAULT '',
    created_at timestamptz NOT NULL,
    CONSTRAINT feedback_submissions_pkey PRIMARY KEY (id),
    CONSTRAINT feedback_submissions_category_check
        CHECK (category IN ('bug', 'feature', 'usability', 'other')),
    CONSTRAINT feedback_submissions_summary_check
        CHECK (char_length(btrim(summary)) BETWEEN 1 AND 200),
    CONSTRAINT feedback_submissions_message_check
        CHECK (char_length(btrim(message)) BETWEEN 1 AND 4000),
    CONSTRAINT feedback_submissions_contact_email_check
        CHECK (octet_length(contact_email) <= 254),
    CONSTRAINT feedback_submissions_user_id_fkey
        FOREIGN KEY (user_id) REFERENCES users (id) ON DELETE SET NULL
);
CREATE INDEX feedback_submissions_created_at_idx
    ON feedback_submissions (created_at DESC, id DESC);
CREATE INDEX feedback_submissions_user_id_idx
    ON feedback_submissions (user_id) WHERE user_id IS NOT NULL;

-- ======================================================================================
-- 3. Organisations, their sign-in providers and domains, entitlement tiers and
-- entitlements, and usage ledgers.
-- ======================================================================================

CREATE FUNCTION organizations_keep_their_kind() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path FROM CURRENT
    AS $$
BEGIN
    RAISE EXCEPTION 'an organization does not change its kind or its owner'
        USING ERRCODE = 'restrict_violation';
END $$;
REVOKE ALL ON FUNCTION organizations_keep_their_kind() FROM PUBLIC;

-- A secret module of an organization (`secret_accounting_enabled`) is the server
-- operator's to turn on or off, in a system transaction: neither an organization's
-- administrators, whose writes run behind its wall, nor anything else may.
CREATE FUNCTION organizations_secret_modules_of_operators() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path FROM CURRENT
    AS $$
BEGIN
    IF (SELECT current_setting('fvoci.system', true)) = 'on' THEN
        RETURN new;
    END IF;
    RAISE EXCEPTION 'only the operator turns a secret module of an organization on or off'
        USING ERRCODE = 'insufficient_privilege';
END $$;
REVOKE ALL ON FUNCTION organizations_secret_modules_of_operators() FROM PUBLIC;

CREATE TABLE organizations (
    id uuid NOT NULL,
    name text NOT NULL,
    is_system boolean NOT NULL DEFAULT false,
    default_workspace_id uuid,
    password_login boolean NOT NULL DEFAULT true,
    settings jsonb NOT NULL,
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    deleted_at timestamptz,
    public_links boolean NOT NULL DEFAULT true,
    kind text NOT NULL DEFAULT 'shared',
    owner_id uuid,
    created_by uuid,
    allow_copy_out boolean NOT NULL DEFAULT true,
    allow_api_tokens boolean NOT NULL DEFAULT false,
    hide_form_badge boolean NOT NULL DEFAULT false,
    secret_accounting_enabled boolean NOT NULL DEFAULT false,
    -- An organization its administrator asked to delete is out of use (`deleted_at`) and
    -- is removed for good once `purge_after` passes, unless the asking is taken back:
    -- never the server's own organization, never an account's own space.
    -- `require_passkey` makes its administrators show a passkey, not a password, for what
    -- changes its security.
    purge_after timestamptz,
    deletion_requested_by uuid,
    require_passkey boolean NOT NULL DEFAULT false,
    require_passkey_at timestamptz,
    CONSTRAINT organizations_pkey PRIMARY KEY (id),
    CONSTRAINT organizations_kind_check CHECK (kind IN ('shared', 'personal')),
    CONSTRAINT organizations_owner_of_personal
        CHECK ((kind = 'personal') = (owner_id IS NOT NULL)),
    CONSTRAINT organizations_system_is_no_ones CHECK ((NOT is_system) OR kind = 'shared'),
    CONSTRAINT organizations_secret_modules_of_shared
        CHECK ((NOT secret_accounting_enabled) OR (kind = 'shared' AND NOT is_system)),
    CONSTRAINT organizations_purge_check CHECK (purge_after IS NULL
        OR (deleted_at IS NOT NULL AND kind = 'shared' AND NOT is_system)),
    CONSTRAINT organizations_require_passkey_at_check
        CHECK (require_passkey OR require_passkey_at IS NULL),
    CONSTRAINT organizations_created_by_fkey
        FOREIGN KEY (created_by) REFERENCES users (id) ON DELETE SET NULL,
    CONSTRAINT organizations_owner_id_fkey FOREIGN KEY (owner_id) REFERENCES users (id),
    CONSTRAINT organizations_deletion_requested_by_fkey
        FOREIGN KEY (deletion_requested_by) REFERENCES users (id) ON DELETE SET NULL
);
CREATE INDEX organizations_created_by_idx ON organizations (created_by)
    WHERE created_by IS NOT NULL;
CREATE INDEX organizations_purge_after_idx ON organizations (purge_after, id)
    WHERE purge_after IS NOT NULL;
CREATE INDEX organizations_deletion_requested_by_idx ON organizations (deletion_requested_by)
    WHERE deletion_requested_by IS NOT NULL;
CREATE INDEX organizations_of_people_idx ON organizations (created_at, id)
    WHERE kind = 'shared';
CREATE UNIQUE INDEX organizations_owner_id_key ON organizations (owner_id)
    WHERE owner_id IS NOT NULL;
CREATE UNIQUE INDEX organizations_system_key ON organizations (is_system) WHERE is_system;
CREATE INDEX organizations_default_workspace_idx ON organizations (default_workspace_id)
    WHERE default_workspace_id IS NOT NULL;
CREATE TRIGGER organizations_keep_their_kind BEFORE UPDATE OF kind, owner_id ON organizations
    FOR EACH ROW
    WHEN (new.kind IS DISTINCT FROM old.kind OR new.owner_id IS DISTINCT FROM old.owner_id)
    EXECUTE FUNCTION organizations_keep_their_kind();
CREATE TRIGGER organizations_secret_modules_made_by_operators BEFORE INSERT ON organizations
    FOR EACH ROW
    WHEN (new.secret_accounting_enabled)
    EXECUTE FUNCTION organizations_secret_modules_of_operators();
CREATE TRIGGER organizations_secret_modules_set_by_operators
    BEFORE UPDATE OF secret_accounting_enabled ON organizations
    FOR EACH ROW
    WHEN (new.secret_accounting_enabled IS DISTINCT FROM old.secret_accounting_enabled)
    EXECUTE FUNCTION organizations_secret_modules_of_operators();
ALTER TABLE organizations ENABLE ROW LEVEL SECURITY;
ALTER TABLE organizations FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON organizations USING (
    id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- The instance's own organization: the first shared one, pinned when it is made. Once it
-- is gone the pin is empty and stays so; no later organization inherits what only the
-- instance's own may do.
ALTER TABLE instance ADD CONSTRAINT instance_own_org_id_fkey
    FOREIGN KEY (own_org_id) REFERENCES organizations (id) ON DELETE SET NULL;

CREATE FUNCTION instance_pins_its_own_organization() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path FROM CURRENT
    AS $$
BEGIN
    UPDATE instance SET own_org_id = NEW.id, own_org_pinned_at = now()
    WHERE id = 1 AND own_org_pinned_at IS NULL;
    RETURN NULL;
END $$;
REVOKE ALL ON FUNCTION instance_pins_its_own_organization() FROM PUBLIC;

CREATE TRIGGER organizations_pin_the_instance_organization AFTER INSERT ON organizations
    FOR EACH ROW
    WHEN (new.kind = 'shared' AND NOT new.is_system)
    EXECUTE FUNCTION instance_pins_its_own_organization();
INSERT INTO organizations (id, name, is_system, default_workspace_id, settings, created_at,
                           updated_at)
    VALUES ('00000000-0000-7000-8000-00000000a000', '', TRUE,
            '00000000-0000-7000-8000-00000000a001', '{}', to_timestamp(0), to_timestamp(0));

CREATE TABLE organization_members (
    org_id uuid NOT NULL,
    user_id uuid NOT NULL,
    role text NOT NULL,
    created_at timestamptz NOT NULL,
    CONSTRAINT organization_members_pkey PRIMARY KEY (org_id, user_id),
    CONSTRAINT organization_members_role_check CHECK (role IN ('admin', 'member')),
    CONSTRAINT organization_members_org_id_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE,
    CONSTRAINT organization_members_user_id_fkey
        FOREIGN KEY (user_id) REFERENCES users (id) ON DELETE CASCADE
);
CREATE INDEX organization_members_user_id_idx ON organization_members (user_id);
CREATE INDEX organization_members_org_id_created_at_idx
    ON organization_members (org_id, created_at, user_id);
CREATE TRIGGER organization_members_of_a_space
    BEFORE INSERT OR UPDATE OF org_id, user_id ON organization_members
    FOR EACH ROW EXECUTE FUNCTION spaces_take_their_owner_alone();
ALTER TABLE organization_members ENABLE ROW LEVEL SECURITY;
ALTER TABLE organization_members FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON organization_members USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE org_ai_settings (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    enabled boolean NOT NULL DEFAULT false,
    provider text NOT NULL DEFAULT 'anthropic',
    base_url text,
    opencode_plan text,
    model text NOT NULL DEFAULT '',
    api_key_sealed text,
    key_hint text NOT NULL DEFAULT '',
    updated_at timestamptz NOT NULL,
    updated_by uuid,
    CONSTRAINT org_ai_settings_pkey PRIMARY KEY (org_id),
    CONSTRAINT org_ai_settings_provider_check
        CHECK (provider IN ('anthropic', 'openai', 'gemini', 'openrouter', 'openai_compatible', 'opencode')),
    CONSTRAINT org_ai_settings_base_url_check CHECK (
        (provider = 'openai_compatible' AND base_url IS NOT NULL AND base_url <> '')
        OR (provider <> 'openai_compatible' AND base_url IS NULL)
    ),
    CONSTRAINT org_ai_settings_opencode_plan_check CHECK (
        (provider = 'opencode' AND opencode_plan IS NOT NULL AND opencode_plan IN ('pay_as_you_go', 'go'))
        OR (provider <> 'opencode' AND opencode_plan IS NULL)
    ),
    CONSTRAINT org_ai_settings_org_id_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE,
    CONSTRAINT org_ai_settings_updated_by_fkey
        FOREIGN KEY (updated_by) REFERENCES users (id) ON DELETE SET NULL
);
CREATE INDEX org_ai_settings_updated_by_idx ON org_ai_settings (updated_by)
    WHERE updated_by IS NOT NULL;
ALTER TABLE org_ai_settings ENABLE ROW LEVEL SECURITY;
ALTER TABLE org_ai_settings FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON org_ai_settings USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE org_opencode_approvals (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    reference text NOT NULL,
    approved_on date NOT NULL,
    expires_on date,
    recorded_by uuid,
    recorded_at timestamptz NOT NULL,
    CONSTRAINT org_opencode_approvals_pkey PRIMARY KEY (org_id),
    CONSTRAINT org_opencode_approvals_reference_check
        CHECK (char_length(btrim(reference)) BETWEEN 1 AND 200),
    CONSTRAINT org_opencode_approvals_dates_check
        CHECK (expires_on IS NULL OR expires_on >= approved_on),
    CONSTRAINT org_opencode_approvals_org_id_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE,
    CONSTRAINT org_opencode_approvals_recorded_by_fkey
        FOREIGN KEY (recorded_by) REFERENCES users (id) ON DELETE SET NULL
);
CREATE INDEX org_opencode_approvals_recorded_by_idx ON org_opencode_approvals (recorded_by)
    WHERE recorded_by IS NOT NULL;
ALTER TABLE org_opencode_approvals ENABLE ROW LEVEL SECURITY;
ALTER TABLE org_opencode_approvals FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON org_opencode_approvals USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE FUNCTION org_opencode_approvals_of_operators() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path FROM CURRENT
    AS $$
BEGIN
    -- The organization is being erased: its approval goes with it, whoever erases it.
    IF TG_OP = 'DELETE' AND NOT EXISTS (SELECT 1 FROM organizations WHERE id = OLD.org_id) THEN
        RETURN OLD;
    END IF;
    IF (SELECT current_setting('fvoci.system', true)) = 'on' THEN
        IF TG_OP = 'DELETE' THEN
            RETURN OLD;
        END IF;
        IF EXISTS (
            SELECT 1 FROM organizations AS o
            WHERE o.id = NEW.org_id
              AND (o.is_system OR o.kind <> 'shared' OR o.deleted_at IS NOT NULL)
        ) THEN
            RAISE EXCEPTION 'only live shared organizations may hold an OpenCode approval'
                USING ERRCODE = 'restrict_violation';
        END IF;
        RETURN NEW;
    END IF;
    RAISE EXCEPTION 'only the operator manages OpenCode approvals'
        USING ERRCODE = 'insufficient_privilege';
END $$;
REVOKE ALL ON FUNCTION org_opencode_approvals_of_operators() FROM PUBLIC;

CREATE TRIGGER org_opencode_approvals_operator_only
    BEFORE INSERT OR UPDATE OR DELETE ON org_opencode_approvals
    FOR EACH ROW EXECUTE FUNCTION org_opencode_approvals_of_operators();

CREATE FUNCTION org_ai_settings_opencode_allowed() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path FROM CURRENT
    AS $$
DECLARE
    today_utc date := (now() AT TIME ZONE 'UTC')::date;
BEGIN
    IF NEW.provider <> 'opencode' THEN
        RETURN NEW;
    END IF;
    IF NOT EXISTS (
        SELECT 1 FROM organizations AS o
        WHERE o.id = NEW.org_id
          AND o.is_system = false
          AND o.kind = 'shared'
          AND o.deleted_at IS NULL
    ) THEN
        RAISE EXCEPTION 'opencode is only allowed for live shared organizations'
            USING ERRCODE = 'restrict_violation';
    END IF;
    IF EXISTS (
        SELECT 1 FROM org_opencode_approvals AS a
        WHERE a.org_id = NEW.org_id
          AND a.approved_on <= today_utc
          AND (a.expires_on IS NULL OR a.expires_on >= today_utc)
    ) THEN
        RETURN NEW;
    END IF;
    IF EXISTS (SELECT 1 FROM instance WHERE id = 1 AND own_org_id = NEW.org_id) THEN
        RETURN NEW;
    END IF;
    RAISE EXCEPTION 'opencode requires the instance organization or an active written approval'
        USING ERRCODE = 'restrict_violation';
END $$;
REVOKE ALL ON FUNCTION org_ai_settings_opencode_allowed() FROM PUBLIC;

CREATE TRIGGER org_ai_settings_opencode_guard
    BEFORE INSERT OR UPDATE ON org_ai_settings
    FOR EACH ROW EXECUTE FUNCTION org_ai_settings_opencode_allowed();

CREATE TABLE org_geo_settings (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    enabled boolean NOT NULL DEFAULT false,
    encrypted_api_key text,
    key_hint text NOT NULL DEFAULT '',
    updated_at timestamptz NOT NULL,
    updated_by uuid,
    CONSTRAINT org_geo_settings_pkey PRIMARY KEY (org_id),
    CONSTRAINT org_geo_settings_org_id_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE,
    CONSTRAINT org_geo_settings_updated_by_fkey
        FOREIGN KEY (updated_by) REFERENCES users (id) ON DELETE SET NULL
);
CREATE INDEX org_geo_settings_updated_by_idx ON org_geo_settings (updated_by)
    WHERE updated_by IS NOT NULL;
ALTER TABLE org_geo_settings ENABLE ROW LEVEL SECURITY;
ALTER TABLE org_geo_settings FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON org_geo_settings USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- Verified email-domain claims for ENTERPRISE OIDC SSO discovery.

CREATE FUNCTION org_verified_domains_of_shared_organizations() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path FROM CURRENT
    AS $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM organizations AS o
                   WHERE o.id = NEW.org_id AND o.kind = 'shared' AND o.is_system = false) THEN
        RAISE EXCEPTION 'a verified domain belongs to a shared organization'
            USING ERRCODE = 'restrict_violation';
    END IF;
    RETURN NEW;
END $$;
REVOKE ALL ON FUNCTION org_verified_domains_of_shared_organizations() FROM PUBLIC;

-- Email domains claimed and verified by shared organizations for OIDC SSO routing.
-- A partial unique index on `(domain) WHERE verified_at IS NOT NULL` guarantees at most
-- one organization owns a verified claim on any domain at a time.
CREATE TABLE org_verified_domains (
    id uuid NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    domain text NOT NULL,
    verification_token text NOT NULL,
    verified_at timestamptz,
    verified_by uuid,
    created_by uuid,
    created_at timestamptz NOT NULL,
    CONSTRAINT org_verified_domains_pkey PRIMARY KEY (org_id, id),
    CONSTRAINT org_verified_domains_org_domain_key UNIQUE (org_id, domain),
    CONSTRAINT org_verified_domains_domain_check
        CHECK (char_length(domain) BETWEEN 3 AND 253 AND domain = lower(domain)),
    CONSTRAINT org_verified_domains_token_check
        CHECK (char_length(verification_token) BETWEEN 16 AND 128),
    CONSTRAINT org_verified_domains_org_id_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE,
    CONSTRAINT org_verified_domains_verified_by_fkey
        FOREIGN KEY (verified_by) REFERENCES users (id) ON DELETE SET NULL,
    CONSTRAINT org_verified_domains_created_by_fkey
        FOREIGN KEY (created_by) REFERENCES users (id) ON DELETE SET NULL
);
CREATE UNIQUE INDEX org_verified_domains_verified_domain_key
    ON org_verified_domains (domain)
    WHERE verified_at IS NOT NULL;
CREATE INDEX org_verified_domains_verified_by_idx
    ON org_verified_domains (verified_by)
    WHERE verified_by IS NOT NULL;
CREATE INDEX org_verified_domains_created_by_idx
    ON org_verified_domains (created_by)
    WHERE created_by IS NOT NULL;
CREATE TRIGGER org_verified_domains_of_shared_organizations
    BEFORE INSERT OR UPDATE OF org_id ON org_verified_domains
    FOR EACH ROW EXECUTE FUNCTION org_verified_domains_of_shared_organizations();
ALTER TABLE org_verified_domains ENABLE ROW LEVEL SECURITY;
ALTER TABLE org_verified_domains FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON org_verified_domains USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE oidc_providers (
    id uuid NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    issuer text NOT NULL,
    client_id text NOT NULL,
    client_secret text NOT NULL,
    auto_join boolean NOT NULL DEFAULT true,
    enabled boolean NOT NULL DEFAULT true,
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    sso_required boolean NOT NULL DEFAULT false,
    revision bigint NOT NULL DEFAULT 1,
    CONSTRAINT oidc_providers_pkey PRIMARY KEY (id),
    CONSTRAINT oidc_providers_id_org_id_key UNIQUE (id, org_id),
    CONSTRAINT oidc_providers_org_id_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE
);
CREATE UNIQUE INDEX oidc_providers_org_id_key ON oidc_providers (org_id);
CREATE INDEX oidc_providers_enabled_issuer_idx ON oidc_providers (issuer) WHERE enabled;
ALTER TABLE oidc_providers ENABLE ROW LEVEL SECURITY;
ALTER TABLE oidc_providers FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON oidc_providers USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE oidc_former_providers (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    issuer text NOT NULL,
    client_id text NOT NULL,
    client_secret text NOT NULL,
    created_at timestamptz NOT NULL,
    expires_at timestamptz NOT NULL,
    CONSTRAINT oidc_former_providers_pkey PRIMARY KEY (org_id),
    CONSTRAINT oidc_former_providers_org_id_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE
);
CREATE INDEX oidc_former_providers_expires_at_idx ON oidc_former_providers (expires_at);
ALTER TABLE oidc_former_providers ENABLE ROW LEVEL SECURITY;
ALTER TABLE oidc_former_providers FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON oidc_former_providers USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE oidc_held_sign_ins (
    held_hash text NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    provider_id uuid NOT NULL,
    revision bigint NOT NULL,
    issuer text NOT NULL,
    subject text NOT NULL,
    email text NOT NULL,
    email_unverified boolean NOT NULL,
    name text NOT NULL,
    preferred_username text NOT NULL,
    created_at timestamptz NOT NULL,
    expires_at timestamptz NOT NULL,
    CONSTRAINT oidc_held_sign_ins_pkey PRIMARY KEY (held_hash),
    CONSTRAINT oidc_held_sign_ins_org_id_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE,
    CONSTRAINT oidc_held_sign_ins_provider_org_fkey
        FOREIGN KEY (org_id, provider_id) REFERENCES oidc_providers (org_id, id)
        ON DELETE CASCADE
);
CREATE INDEX oidc_held_sign_ins_expires_at_idx ON oidc_held_sign_ins (expires_at);
CREATE INDEX oidc_held_sign_ins_org_idx ON oidc_held_sign_ins (org_id);
CREATE INDEX oidc_held_sign_ins_provider_idx ON oidc_held_sign_ins (provider_id);
ALTER TABLE oidc_held_sign_ins ENABLE ROW LEVEL SECURITY;
ALTER TABLE oidc_held_sign_ins FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON oidc_held_sign_ins USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE oidc_login_flows (
    state_hash text NOT NULL,
    browser_hash text NOT NULL,
    nonce text NOT NULL,
    pkce_verifier text NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    provider_id uuid NOT NULL,
    created_at timestamptz NOT NULL,
    expires_at timestamptz NOT NULL,
    link_session_id uuid,
    pending_at timestamptz,
    pending_by uuid,
    held_hash text,
    CONSTRAINT oidc_login_flows_pkey PRIMARY KEY (state_hash),
    CONSTRAINT oidc_login_flows_org_id_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE,
    CONSTRAINT oidc_login_flows_provider_org_fkey
        FOREIGN KEY (org_id, provider_id) REFERENCES oidc_providers (org_id, id)
        ON DELETE CASCADE
);
CREATE INDEX oidc_login_flows_expires_at_idx ON oidc_login_flows (expires_at);
CREATE INDEX oidc_login_flows_org_idx ON oidc_login_flows (org_id);
CREATE INDEX oidc_login_flows_provider_idx ON oidc_login_flows (provider_id);
ALTER TABLE oidc_login_flows ENABLE ROW LEVEL SECURITY;
ALTER TABLE oidc_login_flows FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON oidc_login_flows USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE oidc_pending_providers (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    provider_id uuid NOT NULL,
    issuer text NOT NULL,
    client_id text NOT NULL,
    client_secret text NOT NULL,
    created_at timestamptz NOT NULL,
    CONSTRAINT oidc_pending_providers_pkey PRIMARY KEY (org_id),
    CONSTRAINT oidc_pending_providers_org_id_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE,
    CONSTRAINT oidc_pending_providers_provider_org_fkey
        FOREIGN KEY (org_id, provider_id) REFERENCES oidc_providers (org_id, id)
        ON DELETE CASCADE
);
CREATE INDEX oidc_pending_providers_provider_idx ON oidc_pending_providers (provider_id);
ALTER TABLE oidc_pending_providers ENABLE ROW LEVEL SECURITY;
ALTER TABLE oidc_pending_providers FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON oidc_pending_providers USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- EDU self-service verification, per-day surface activity for aggregate stats,
-- and cookieless de-identified product statistics (`product_daily_stats`).
--
-- Neither `edu_verification_requests` nor `edu_verifications` ever stores an academic
-- email address: only the HMAC-SHA256 keyed digest (`address_digest`, derived from
-- `FVOCI_SECRET_KEY` with purpose `edu-verification-address/v1`) and timestamps.
CREATE TABLE edu_verification_requests (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    user_id uuid NOT NULL,
    address_digest text NOT NULL,
    token_hash text,
    created_at timestamptz NOT NULL,
    expires_at timestamptz NOT NULL,
    token_expires_at timestamptz,
    token_mail_queued_at timestamptz,
    token_mail_id uuid,
    CONSTRAINT edu_verification_requests_pkey PRIMARY KEY (org_id),
    CONSTRAINT edu_verification_requests_digest_check CHECK (address_digest ~ '^[0-9a-f]{64}$'),
    CONSTRAINT edu_verification_requests_token_check
        CHECK ((token_hash IS NULL) = (token_expires_at IS NULL)),
    CONSTRAINT edu_verification_requests_org_id_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE,
    CONSTRAINT edu_verification_requests_user_id_fkey
        FOREIGN KEY (user_id) REFERENCES users (id) ON DELETE CASCADE
);
CREATE UNIQUE INDEX edu_verification_requests_token_hash_key
    ON edu_verification_requests (token_hash) WHERE token_hash IS NOT NULL;
CREATE INDEX edu_verification_requests_user_id_idx ON edu_verification_requests (user_id);
CREATE INDEX edu_verification_requests_expires_at_idx ON edu_verification_requests (expires_at);
ALTER TABLE edu_verification_requests ENABLE ROW LEVEL SECURITY;
ALTER TABLE edu_verification_requests FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON edu_verification_requests USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE edu_verifications (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    user_id uuid,
    address_digest text NOT NULL,
    verified_at timestamptz NOT NULL,
    CONSTRAINT edu_verifications_pkey PRIMARY KEY (org_id),
    CONSTRAINT edu_verifications_digest_check CHECK (address_digest ~ '^[0-9a-f]{64}$'),
    CONSTRAINT edu_verifications_org_id_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE,
    CONSTRAINT edu_verifications_user_id_fkey
        FOREIGN KEY (user_id) REFERENCES users (id) ON DELETE SET NULL
);
CREATE INDEX edu_verifications_user_id_idx ON edu_verifications (user_id)
    WHERE user_id IS NOT NULL;
CREATE INDEX edu_verifications_address_digest_idx ON edu_verifications (address_digest);
CREATE INDEX edu_verifications_verified_at_idx ON edu_verifications (verified_at);
ALTER TABLE edu_verifications ENABLE ROW LEVEL SECURITY;
ALTER TABLE edu_verifications FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON edu_verifications USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- The plans an organization may be on and what each grants (`fvoci_model::Tier`,
-- `Capability`): a row a tier, a column a capability; a number that is NULL is no limit.
-- Global: an organization reads the row its own names. The server's configuration bounds
-- storage and the size of a file apart from these, whatever the tier. Bytes are binary
-- units: 2 GB is 2 GiB.
CREATE TABLE entitlement_tiers (
    tier text NOT NULL,
    max_members bigint,
    max_storage_bytes bigint,
    max_file_bytes bigint,
    form_submissions_per_month bigint,
    workspace_mail_per_month bigint,
    can_require_sso boolean NOT NULL,
    max_api_tokens_per_member bigint,
    max_org_webhooks bigint,
    can_hide_form_badge boolean NOT NULL,
    can_export_audit_log boolean NOT NULL,
    trash_retention_days integer,
    per_seat_break_even_seats integer,
    per_seat_storage_bytes bigint,
    per_seat_mail_per_month bigint,
    per_seat_forms_per_month bigint,
    can_use_byok_embeddings boolean NOT NULL,
    can_use_hosted_embeddings boolean NOT NULL,
    can_enforce_private_embeddings boolean NOT NULL,
    can_use_hwp_rag boolean NOT NULL,
    can_edit_hwp_studio boolean NOT NULL,
    can_ingest_doi_arxiv boolean NOT NULL,
    can_use_fsrs boolean NOT NULL,
    can_seal_revisions boolean NOT NULL,
    can_use_board_automations boolean NOT NULL,
    can_use_org_webhooks boolean NOT NULL,
    can_manage_enterprise_policies boolean NOT NULL,
    CONSTRAINT entitlement_tiers_pkey PRIMARY KEY (tier),
    CONSTRAINT entitlement_tiers_tier_check
        CHECK (tier IN ('free', 'edu', 'edu_pro', 'team', 'team_pro', 'enterprise')),
    CONSTRAINT entitlement_tiers_numbers_check CHECK (max_members >= 1
        AND max_storage_bytes >= 0 AND max_file_bytes >= 0
        AND form_submissions_per_month >= 0 AND workspace_mail_per_month >= 0
        AND max_api_tokens_per_member >= 0 AND max_org_webhooks >= 0
        AND trash_retention_days >= 1),
    CONSTRAINT entitlement_tiers_per_seat_check CHECK (
        (per_seat_break_even_seats IS NULL AND per_seat_storage_bytes IS NULL
            AND per_seat_mail_per_month IS NULL AND per_seat_forms_per_month IS NULL)
        OR (per_seat_break_even_seats IS NOT NULL AND per_seat_break_even_seats >= 2
            AND per_seat_storage_bytes IS NOT NULL AND per_seat_storage_bytes >= 0
            AND per_seat_mail_per_month IS NOT NULL AND per_seat_mail_per_month >= 0
            AND per_seat_forms_per_month IS NOT NULL AND per_seat_forms_per_month >= 0))
);
INSERT INTO entitlement_tiers (
    tier, max_members, max_storage_bytes, max_file_bytes,
    form_submissions_per_month, workspace_mail_per_month, can_require_sso,
    max_api_tokens_per_member, max_org_webhooks, can_hide_form_badge, can_export_audit_log,
    trash_retention_days, per_seat_break_even_seats, per_seat_storage_bytes,
    per_seat_mail_per_month, per_seat_forms_per_month,
    can_use_byok_embeddings, can_use_hosted_embeddings, can_enforce_private_embeddings,
    can_use_hwp_rag, can_edit_hwp_studio, can_ingest_doi_arxiv, can_use_fsrs,
    can_seal_revisions, can_use_board_automations, can_use_org_webhooks,
    can_manage_enterprise_policies
) VALUES
    -- FREE: 3 members, 2 GiB, 50 MiB, 200 forms / 300 mail, 7d trash
    ('free', 3, 2147483648, 52428800, 200, 300, false,
     1, 0, false, false, 7,
     NULL, NULL, NULL, NULL,
     false, false, false, false, false, false, false, false, false, false, false),
    -- EDU: 5 members, 10 GiB, 250 MiB, 1000 forms / 1000 mail, 14d trash
    ('edu', 5, 10737418240, 262144000, 1000, 1000, false,
     2, 0, false, false, 14,
     NULL, NULL, NULL, NULL,
     true, false, false, true, false, true, true, false, false, false, false),
    -- EDU_PRO: flat unlimited members, 300 GiB, 5 GiB, 10k/10k, 180d trash; per-seat break-even 7 (40 GiB, 1500/1500)
    ('edu_pro', NULL, 322122547200, 5368709120, 10000, 10000, false,
     NULL, 0, true, true, 180,
     7, 42949672960, 1500, 1500,
     true, true, false, true, true, true, true, true, false, false, false),
    -- TEAM: flat unlimited members, 500 GiB, 5 GiB, 20k/20k, 90d trash; per-seat break-even 5 (50 GiB, 2500/2500)
    ('team', NULL, 536870912000, 5368709120, 20000, 20000, false,
     NULL, NULL, true, false, 90,
     5, 53687091200, 2500, 2500,
     true, true, false, true, true, true, true, false, true, true, false),
    -- TEAM_PRO: flat unlimited members, 1 TiB, 5 GiB, 50k/50k, 365d trash; per-seat break-even 6 (120 GiB, 6000/6000)
    ('team_pro', NULL, 1099511627776, 5368709120, 50000, 50000, true,
     NULL, NULL, true, true, 365,
     6, 128849018880, 6000, 6000,
     true, true, false, true, true, true, true, true, true, true, false),
    -- ENTERPRISE: unlimited members, 3 TiB (overridable), 5 GiB, unlimited forms/mail, indefinite trash
    ('enterprise', NULL, 3298534883328, 5368709120, NULL, NULL, true,
     NULL, NULL, true, true, NULL,
     NULL, NULL, NULL, NULL,
     true, true, true, true, true, true, true, true, true, true, true);

-- The plan of each organization: its tier, orthogonal billing mode (`flat` | `per_seat`)
-- and licensed seat count, who set it (an operator, `granted_by`), when and why, and for
-- each capability an override that takes the tier's value's place, raising it or lowering
-- it (NULL: the tier's). An organization has its row from when it is made, on FREE flat
-- with no reason; a space (`personal`) stays so. Each change an operator makes is recorded
-- in `operator_audit_log` in its transaction. A member, token, webhook, or automation
-- check against the plan holds the row (`FOR NO KEY UPDATE`), so concurrent checks serialize.
CREATE TABLE org_entitlements (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    tier text NOT NULL DEFAULT 'free',
    billing_mode text NOT NULL DEFAULT 'flat',
    licensed_seats integer,
    alpha_early_adopter boolean NOT NULL DEFAULT false,
    granted_by uuid,
    granted_at timestamptz NOT NULL,
    reason text NOT NULL DEFAULT '',
    max_members bigint,
    max_storage_bytes bigint,
    max_file_bytes bigint,
    form_submissions_per_month bigint,
    workspace_mail_per_month bigint,
    can_require_sso boolean,
    max_api_tokens_per_member bigint,
    max_org_webhooks bigint,
    can_hide_form_badge boolean,
    can_export_audit_log boolean,
    trash_retention_days integer,
    retention_lowered_at timestamptz,
    can_use_byok_embeddings boolean,
    can_use_hosted_embeddings boolean,
    can_enforce_private_embeddings boolean,
    can_use_hwp_rag boolean,
    can_edit_hwp_studio boolean,
    can_ingest_doi_arxiv boolean,
    can_use_fsrs boolean,
    can_seal_revisions boolean,
    can_use_board_automations boolean,
    can_use_org_webhooks boolean,
    can_manage_enterprise_policies boolean,
    CONSTRAINT org_entitlements_pkey PRIMARY KEY (org_id),
    CONSTRAINT org_entitlements_billing_check CHECK (
        (billing_mode = 'flat' AND licensed_seats IS NULL)
        OR (billing_mode = 'per_seat' AND licensed_seats IS NOT NULL AND licensed_seats >= 1
            AND tier IN ('edu_pro', 'team', 'team_pro'))),
    CONSTRAINT org_entitlements_alpha_check
        CHECK (NOT alpha_early_adopter OR tier IN ('edu_pro', 'team', 'team_pro')),
    CONSTRAINT org_entitlements_reason_check CHECK (length(reason) <= 500),
    CONSTRAINT org_entitlements_numbers_check CHECK (max_members >= 1
        AND max_storage_bytes >= 0 AND max_file_bytes >= 0
        AND form_submissions_per_month >= 0 AND workspace_mail_per_month >= 0
        AND max_api_tokens_per_member >= 0 AND max_org_webhooks >= 0
        AND trash_retention_days >= 1),
    CONSTRAINT org_entitlements_org_id_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE,
    CONSTRAINT org_entitlements_tier_fkey FOREIGN KEY (tier) REFERENCES entitlement_tiers (tier),
    CONSTRAINT org_entitlements_granted_by_fkey
        FOREIGN KEY (granted_by) REFERENCES users (id) ON DELETE SET NULL
);
CREATE INDEX org_entitlements_tier_idx ON org_entitlements (tier);
CREATE INDEX org_entitlements_granted_by_idx ON org_entitlements (granted_by)
    WHERE granted_by IS NOT NULL;
ALTER TABLE org_entitlements ENABLE ROW LEVEL SECURITY;
ALTER TABLE org_entitlements FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON org_entitlements USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');
INSERT INTO org_entitlements (org_id, granted_at)
    VALUES ('00000000-0000-7000-8000-00000000a000', to_timestamp(0));

-- What each organization used of its monthly entitlements, a row a calendar month in
-- UTC (`period_ym`, `YYYY-MM`, `fvoci_model::PeriodYm`): the cards its forms took and the
-- messages of its workspaces' mail. Counted in the transaction of what it counts by one
-- upsert that counts nothing past the cap (`INSERT ... ON CONFLICT ... DO UPDATE ...
-- WHERE`), whose row lock has two at once counted one after the other; a new month is a
-- new row, so nothing resets a count. `forms_alerted_at` is when the organization's
-- administrators were told its forms took the month's cap: once a month.
CREATE TABLE org_usage (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    period_ym text NOT NULL,
    form_submissions bigint NOT NULL DEFAULT 0,
    workspace_mail bigint NOT NULL DEFAULT 0,
    forms_alerted_at timestamptz,
    CONSTRAINT org_usage_pkey PRIMARY KEY (org_id, period_ym),
    CONSTRAINT org_usage_period_ym_check CHECK (period_ym ~ '^[0-9]{4}-(0[1-9]|1[0-2])$'),
    CONSTRAINT org_usage_counts_check CHECK (form_submissions >= 0 AND workspace_mail >= 0),
    CONSTRAINT org_usage_org_id_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE
);
ALTER TABLE org_usage ENABLE ROW LEVEL SECURITY;
ALTER TABLE org_usage FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON org_usage USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- ======================================================================================
-- 4. Workspaces, containers, members, teams, blocks, properties, comments and the
-- trash; and what names a workspace: invitations and the sign-ups they bring,
-- webhooks, the workspaces of API tokens.
-- ======================================================================================

CREATE TABLE workspaces (
    id uuid NOT NULL,
    settings jsonb NOT NULL,
    modified_by uuid,
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    org_id uuid NOT NULL,
    name text NOT NULL DEFAULT '',
    is_system boolean NOT NULL DEFAULT false,
    deleted_at timestamptz,
    guest_invitations boolean NOT NULL DEFAULT true,
    welcomed_at timestamptz,
    CONSTRAINT workspaces_pkey PRIMARY KEY (id),
    CONSTRAINT workspaces_modified_by_fkey
        FOREIGN KEY (modified_by) REFERENCES users (id) ON DELETE SET NULL,
    CONSTRAINT workspaces_org_id_fkey FOREIGN KEY (org_id) REFERENCES organizations (id)
);
CREATE INDEX workspaces_deleted_idx ON workspaces (deleted_at) WHERE deleted_at IS NOT NULL;
CREATE UNIQUE INDEX workspaces_name_in_use_key ON workspaces (org_id, name)
    WHERE deleted_at IS NULL AND name <> '';
CREATE INDEX workspaces_org_id_idx ON workspaces (org_id);
CREATE UNIQUE INDEX workspaces_scope_key ON workspaces (id, org_id);
CREATE INDEX workspaces_modified_by_idx ON workspaces (modified_by)
    WHERE modified_by IS NOT NULL;
ALTER TABLE workspaces ENABLE ROW LEVEL SECURITY;
ALTER TABLE workspaces FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON workspaces USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');
INSERT INTO workspaces (id, settings, created_at, updated_at, org_id, name, is_system)
    VALUES ('00000000-0000-7000-8000-00000000a001', '{}', to_timestamp(0), to_timestamp(0),
            '00000000-0000-7000-8000-00000000a000', '', TRUE);

ALTER TABLE organizations ADD CONSTRAINT organizations_default_workspace_org_fkey
    FOREIGN KEY (id, default_workspace_id) REFERENCES workspaces (org_id, id);

CREATE TABLE workspace_members (
    workspace_id uuid NOT NULL,
    user_id uuid NOT NULL,
    role text NOT NULL,
    via_org_admin boolean NOT NULL DEFAULT false,
    prior_role text,
    created_at timestamptz NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    prior_container_roles jsonb,
    CONSTRAINT workspace_members_pkey PRIMARY KEY (workspace_id, user_id),
    CONSTRAINT workspace_members_prior_role_check
        CHECK (prior_role IN ('admin', 'member', 'guest')),
    CONSTRAINT workspace_members_role_check CHECK (role IN ('admin', 'member', 'guest')),
    CONSTRAINT workspace_members_user_id_fkey
        FOREIGN KEY (user_id) REFERENCES users (id) ON DELETE CASCADE,
    CONSTRAINT workspace_members_workspace_org_fkey
        FOREIGN KEY (org_id, workspace_id) REFERENCES workspaces (org_id, id) ON DELETE CASCADE
);
CREATE UNIQUE INDEX workspace_members_scope_key
    ON workspace_members (workspace_id, user_id, org_id);
CREATE INDEX workspace_members_user_id_idx ON workspace_members (user_id);
CREATE TRIGGER workspace_members_of_a_space
    BEFORE INSERT OR UPDATE OF org_id, user_id ON workspace_members
    FOR EACH ROW EXECUTE FUNCTION spaces_take_their_owner_alone();
ALTER TABLE workspace_members ENABLE ROW LEVEL SECURITY;
ALTER TABLE workspace_members FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON workspace_members USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE FUNCTION diaries_are_of_a_space() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path FROM CURRENT
    AS $$
BEGIN
    IF NEW.kind = 'diary'
       AND NOT EXISTS (SELECT 1 FROM organizations AS o
                       WHERE o.id = NEW.org_id AND o.kind = 'personal') THEN
        RAISE EXCEPTION 'a diary is of the space of an account: no other workspace has one'
            USING ERRCODE = 'restrict_violation';
    END IF;
    RETURN NEW;
END $$;
REVOKE ALL ON FUNCTION diaries_are_of_a_space() FROM PUBLIC;

CREATE FUNCTION containers_keep_their_workspace_and_builtin() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path FROM CURRENT
    AS $$
BEGIN
    RAISE EXCEPTION 'a container does not change its workspace or unset is_builtin'
        USING ERRCODE = 'restrict_violation';
END $$;
REVOKE ALL ON FUNCTION containers_keep_their_workspace_and_builtin() FROM PUBLIC;

CREATE TABLE containers (
    id uuid NOT NULL,
    workspace_id uuid NOT NULL,
    created_by uuid,
    modified_by uuid,
    visibility text NOT NULL DEFAULT 'private',
    minimum_role text NOT NULL DEFAULT 'editor',
    title text NOT NULL,
    description text NOT NULL,
    icon text NOT NULL,
    show_description boolean NOT NULL,
    is_template boolean NOT NULL,
    is_builtin boolean NOT NULL DEFAULT false,
    template_version bigint NOT NULL DEFAULT 0,
    properties jsonb NOT NULL,
    card_properties jsonb NOT NULL,
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    kind text NOT NULL DEFAULT 'board',
    next_card_number bigint NOT NULL DEFAULT 1,
    due_date_property_id text,
    done_when jsonb,
    card_id_prefix text,
    CONSTRAINT containers_pkey PRIMARY KEY (id),
    CONSTRAINT containers_id_org_id_key UNIQUE (id, org_id),
    CONSTRAINT containers_kind_check CHECK (kind IN ('board', 'wiki', 'diary', 'course', 'trip', 'journal')),
    CONSTRAINT containers_card_id_prefix_check
        CHECK (card_id_prefix IS NULL OR (kind = 'board' AND card_id_prefix ~ '^[A-Z][A-Z0-9]{1,7}$')),
    CONSTRAINT containers_minimum_role_check
        CHECK (minimum_role IN ('viewer', 'commenter', 'editor')),
    CONSTRAINT containers_visibility_check CHECK (visibility IN ('open', 'private')),
    CONSTRAINT containers_created_by_fkey FOREIGN KEY (created_by) REFERENCES users (id),
    CONSTRAINT containers_modified_by_fkey FOREIGN KEY (modified_by) REFERENCES users (id),
    CONSTRAINT containers_workspace_org_fkey
        FOREIGN KEY (org_id, workspace_id) REFERENCES workspaces (org_id, id)
);
CREATE INDEX containers_created_by_idx ON containers (created_by);
CREATE INDEX containers_workspace_id_is_template_idx ON containers (workspace_id, is_template);
CREATE INDEX containers_workspace_kind_idx
    ON containers (workspace_id, kind, id)
    WHERE is_template = false;
CREATE UNIQUE INDEX containers_workspace_scope_key ON containers (id, workspace_id, org_id);
CREATE INDEX containers_modified_by_idx ON containers (modified_by)
    WHERE modified_by IS NOT NULL;
CREATE UNIQUE INDEX containers_workspace_card_id_prefix_idx
    ON containers (org_id, workspace_id, card_id_prefix)
    WHERE card_id_prefix IS NOT NULL;
CREATE TRIGGER diaries_of_a_space
    BEFORE INSERT OR UPDATE OF org_id, workspace_id, kind ON containers
    FOR EACH ROW EXECUTE FUNCTION diaries_are_of_a_space();
CREATE TRIGGER containers_keep_their_workspace_and_builtin
    BEFORE UPDATE OF workspace_id, is_builtin ON containers
    FOR EACH ROW
    WHEN (
        new.workspace_id IS DISTINCT FROM old.workspace_id
        OR (old.is_builtin AND NOT new.is_builtin)
    )
    EXECUTE FUNCTION containers_keep_their_workspace_and_builtin();
ALTER TABLE containers ENABLE ROW LEVEL SECURITY;
ALTER TABLE containers FORCE ROW LEVEL SECURITY;
CREATE POLICY org_templates ON containers FOR SELECT USING (
    org_id = '00000000-0000-7000-8000-00000000a000'
    AND (SELECT NULLIF(current_setting('fvoci.org', true), '')) IS NOT NULL);
CREATE POLICY org_wall ON containers USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE container_members (
    container_id uuid NOT NULL,
    user_id uuid NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    role text NOT NULL,
    CONSTRAINT container_members_pkey PRIMARY KEY (container_id, user_id),
    CONSTRAINT container_members_role_check CHECK (role IN (
        'admin', 'editor', 'commenter', 'viewer')),
    CONSTRAINT container_members_container_org_fkey
        FOREIGN KEY (org_id, container_id) REFERENCES containers (org_id, id) ON DELETE CASCADE,
    CONSTRAINT container_members_user_id_fkey
        FOREIGN KEY (user_id) REFERENCES users (id) ON DELETE CASCADE
);
CREATE INDEX container_members_user_id_idx ON container_members (user_id);
ALTER TABLE container_members ENABLE ROW LEVEL SECURITY;
ALTER TABLE container_members FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON container_members USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE teams (
    id uuid NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    workspace_id uuid NOT NULL,
    name text NOT NULL,
    name_key text NOT NULL,
    CONSTRAINT teams_pkey PRIMARY KEY (id, org_id),
    CONSTRAINT teams_id_workspace_id_org_id_key UNIQUE (id, workspace_id, org_id),
    CONSTRAINT teams_workspace_id_name_key_org_id_key UNIQUE (workspace_id, name_key, org_id),
    CONSTRAINT teams_name_check CHECK (length(name) > 0),
    CONSTRAINT teams_name_key_check CHECK (length(name_key) > 0),
    CONSTRAINT teams_org_id_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE,
    CONSTRAINT teams_workspace_org_fkey
        FOREIGN KEY (org_id, workspace_id) REFERENCES workspaces (org_id, id) ON DELETE CASCADE
);
CREATE INDEX teams_org_idx ON teams (org_id);
ALTER TABLE teams ENABLE ROW LEVEL SECURITY;
ALTER TABLE teams FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON teams USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE team_members (
    team_id uuid NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    workspace_id uuid NOT NULL,
    user_id uuid NOT NULL,
    CONSTRAINT team_members_pkey PRIMARY KEY (team_id, user_id, org_id),
    CONSTRAINT team_members_team_org_fkey
        FOREIGN KEY (org_id, team_id, workspace_id) REFERENCES teams (org_id, id, workspace_id)
        ON DELETE CASCADE,
    CONSTRAINT team_members_member_org_fkey
        FOREIGN KEY (org_id, workspace_id, user_id)
        REFERENCES workspace_members (org_id, workspace_id, user_id)
        ON DELETE CASCADE
);
CREATE INDEX team_members_user_idx ON team_members (user_id, workspace_id, org_id);
CREATE INDEX team_members_team_idx ON team_members (team_id, workspace_id, org_id);
ALTER TABLE team_members ENABLE ROW LEVEL SECURITY;
ALTER TABLE team_members FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON team_members USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE container_teams (
    container_id uuid NOT NULL,
    team_id uuid NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    workspace_id uuid NOT NULL,
    role text NOT NULL,
    CONSTRAINT container_teams_pkey PRIMARY KEY (container_id, team_id, org_id),
    CONSTRAINT container_teams_role_check CHECK (role IN ('viewer', 'commenter', 'editor')),
    CONSTRAINT container_teams_container_org_fkey
        FOREIGN KEY (org_id, container_id, workspace_id)
        REFERENCES containers (org_id, id, workspace_id)
        ON DELETE CASCADE,
    CONSTRAINT container_teams_team_org_fkey
        FOREIGN KEY (org_id, team_id, workspace_id) REFERENCES teams (org_id, id, workspace_id)
        ON DELETE CASCADE
);
CREATE INDEX container_teams_team_idx ON container_teams (team_id, org_id);
ALTER TABLE container_teams ENABLE ROW LEVEL SECURITY;
ALTER TABLE container_teams FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON container_teams USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE api_token_workspaces (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    token_id uuid NOT NULL,
    workspace_id uuid NOT NULL,
    CONSTRAINT api_token_workspaces_pkey PRIMARY KEY (token_id, workspace_id),
    CONSTRAINT api_token_workspaces_org_id_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE,
    CONSTRAINT api_token_workspaces_token_id_fkey
        FOREIGN KEY (token_id) REFERENCES api_tokens (id) ON DELETE CASCADE,
    CONSTRAINT api_token_workspaces_workspace_org_fkey
        FOREIGN KEY (org_id, workspace_id) REFERENCES workspaces (org_id, id) ON DELETE CASCADE
);
CREATE INDEX api_token_workspaces_workspace_idx ON api_token_workspaces (org_id, workspace_id);
ALTER TABLE api_token_workspaces ENABLE ROW LEVEL SECURITY;
ALTER TABLE api_token_workspaces FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON api_token_workspaces USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE FUNCTION spaces_have_no_invitations() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path FROM CURRENT
    AS $$
BEGIN
    IF EXISTS (SELECT 1 FROM organizations AS o
               WHERE o.id = NEW.org_id AND o.kind = 'personal') THEN
        RAISE EXCEPTION 'nobody is invited into the space of an account'
            USING ERRCODE = 'restrict_violation';
    END IF;
    RETURN NEW;
END $$;
REVOKE ALL ON FUNCTION spaces_have_no_invitations() FROM PUBLIC;

CREATE TABLE invitations (
    id uuid NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    workspace_id uuid NOT NULL,
    role text NOT NULL,
    container_id uuid,
    container_role text,
    token_hash text NOT NULL,
    created_by uuid NOT NULL,
    created_at timestamptz NOT NULL,
    expires_at timestamptz NOT NULL,
    max_uses bigint,
    uses bigint NOT NULL DEFAULT 0,
    revoked_at timestamptz,
    parent_id uuid,
    recipient text,
    CONSTRAINT invitations_pkey PRIMARY KEY (id, org_id),
    CONSTRAINT invitations_check CHECK ((role = 'guest') = (container_id IS NOT NULL)),
    CONSTRAINT invitations_check1 CHECK ((role = 'guest') = (container_role IS NOT NULL)),
    CONSTRAINT invitations_container_role_check
        CHECK (container_role IN ('viewer', 'commenter', 'editor')),
    CONSTRAINT invitations_max_uses_check CHECK (max_uses > 0),
    CONSTRAINT invitations_role_check CHECK (role IN ('member', 'guest')),
    CONSTRAINT invitations_container_org_fkey
        FOREIGN KEY (org_id, container_id) REFERENCES containers (org_id, id) ON DELETE CASCADE,
    CONSTRAINT invitations_parent_org_fkey
        FOREIGN KEY (org_id, parent_id) REFERENCES invitations (org_id, id) ON DELETE CASCADE,
    CONSTRAINT invitations_workspace_org_fkey
        FOREIGN KEY (org_id, workspace_id) REFERENCES workspaces (org_id, id) ON DELETE CASCADE
);
CREATE INDEX invitations_created_by_idx ON invitations (created_by);
CREATE INDEX invitations_parent_id_idx ON invitations (parent_id, org_id)
    WHERE parent_id IS NOT NULL;
CREATE UNIQUE INDEX invitations_token_hash_key ON invitations (token_hash);
CREATE INDEX invitations_workspace_id_idx ON invitations (workspace_id, created_at);
CREATE INDEX invitations_container_idx ON invitations (container_id, org_id)
    WHERE container_id IS NOT NULL;
CREATE INDEX invitations_org_idx ON invitations (org_id);
CREATE TRIGGER invitations_of_a_space BEFORE INSERT OR UPDATE OF org_id ON invitations
    FOR EACH ROW EXECUTE FUNCTION spaces_have_no_invitations();
ALTER TABLE invitations ENABLE ROW LEVEL SECURITY;
ALTER TABLE invitations FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON invitations USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE signups (
    id uuid NOT NULL,
    username text NOT NULL,
    email text NOT NULL,
    display_name text NOT NULL DEFAULT '',
    password_hash text NOT NULL,
    language text NOT NULL DEFAULT '',
    organization_name text,
    invitation_id uuid,
    invitation_org_id uuid,
    token_hash text,
    token_expires_at timestamptz,
    -- The message whose attempt made the link, and when it was queued: an older
    -- message's attempt makes none over it (`mail_outbox::push_no_newer_maker`).
    token_mail_id uuid,
    token_mail_queued_at timestamptz,
    created_at timestamptz NOT NULL,
    expires_at timestamptz NOT NULL,
    browser_hash text,
    terms_version text,
    privacy_version text,
    consented_at timestamptz,
    age_confirmed boolean NOT NULL DEFAULT false,
    CONSTRAINT signups_pkey PRIMARY KEY (id),
    CONSTRAINT signups_check CHECK ((organization_name IS NULL) <> (invitation_id IS NULL)),
    CONSTRAINT signups_check1 CHECK ((invitation_id IS NULL) = (invitation_org_id IS NULL)),
    CONSTRAINT signups_check2 CHECK ((token_hash IS NULL) = (token_expires_at IS NULL)),
    CONSTRAINT signups_check3 CHECK ((token_mail_id IS NULL) = (token_mail_queued_at IS NULL)),
    CONSTRAINT signups_invitation_org_fkey
        FOREIGN KEY (invitation_org_id, invitation_id) REFERENCES invitations (org_id, id)
        ON DELETE CASCADE
);
CREATE UNIQUE INDEX signups_browser_hash_key ON signups (browser_hash);
CREATE UNIQUE INDEX signups_email_key ON signups (lower(email));
CREATE INDEX signups_expires_at_idx ON signups (expires_at);
CREATE INDEX signups_invitation_idx ON signups (invitation_id, invitation_org_id)
    WHERE invitation_id IS NOT NULL;
CREATE UNIQUE INDEX signups_token_hash_key ON signups (token_hash);
CREATE UNIQUE INDEX signups_username_key ON signups (lower(username));

-- The webhooks of an organization people work in together: the endpoints its
-- administrators register (`webhook_endpoints`), and what each is to be posted
-- (`webhook_deliveries`), noted in the transaction of the write it tells of and posted
-- afterwards by the server that holds the lock. A delivery names what happened by
-- identifiers alone. The secret an endpoint signs with is sealed with the server's key;
-- the one it replaced (`previous_secret_sealed`) signs beside it for a while after.
CREATE FUNCTION webhook_endpoints_of_shared_organizations() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path FROM CURRENT
    AS $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM organizations AS o
                   WHERE o.id = NEW.org_id AND o.kind = 'shared' AND o.is_system = false) THEN
        RAISE EXCEPTION 'a webhook endpoint is of an organization people work in together'
            USING ERRCODE = 'restrict_violation';
    END IF;
    RETURN NEW;
END $$;
REVOKE ALL ON FUNCTION webhook_endpoints_of_shared_organizations() FROM PUBLIC;

CREATE TABLE webhook_endpoints (
    id uuid NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    workspace_id uuid,
    url text NOT NULL,
    description text NOT NULL DEFAULT '',
    events jsonb NOT NULL,
    secret_sealed text NOT NULL,
    previous_secret_sealed text,
    enabled boolean NOT NULL DEFAULT true,
    disabled_reason text,
    disabled_at timestamptz,
    failures bigint NOT NULL DEFAULT 0,
    created_by uuid,
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    secret_rotated_at timestamptz NOT NULL,
    -- When the drain last claimed a row of it: the organization whose endpoints were
    -- served the longest ago has its turn first. NULL before the first.
    served_at timestamptz,
    -- The payload's preset: `fvoci` native JSON, Slack Block Kit or Discord Embeds.
    payload_format text NOT NULL DEFAULT 'fvoci',
    CONSTRAINT webhook_endpoints_pkey PRIMARY KEY (org_id, id),
    CONSTRAINT webhook_endpoints_url_check CHECK (char_length(url) BETWEEN 1 AND 2048),
    CONSTRAINT webhook_endpoints_description_check CHECK (char_length(description) <= 500),
    CONSTRAINT webhook_endpoints_events_check CHECK (
        jsonb_typeof(events) = 'array' AND jsonb_array_length(events) > 0
        AND events <@ '["card.created", "card.updated", "card.deleted", "comment.added",
                        "form.submitted", "member.joined", "member.left"]'::jsonb),
    CONSTRAINT webhook_endpoints_disabled_check CHECK (
        (enabled AND disabled_reason IS NULL AND disabled_at IS NULL)
        OR (NOT enabled AND disabled_reason IN ('manual', 'failing')
            AND disabled_at IS NOT NULL)),
    CONSTRAINT webhook_endpoints_failures_check CHECK (failures >= 0),
    CONSTRAINT webhook_endpoints_payload_format_check
        CHECK (payload_format IN ('fvoci', 'slack', 'discord')),
    CONSTRAINT webhook_endpoints_org_id_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE,
    CONSTRAINT webhook_endpoints_workspace_org_fkey
        FOREIGN KEY (org_id, workspace_id) REFERENCES workspaces (org_id, id) ON DELETE CASCADE,
    CONSTRAINT webhook_endpoints_created_by_fkey
        FOREIGN KEY (created_by) REFERENCES users (id) ON DELETE SET NULL
);
CREATE INDEX webhook_endpoints_workspace_idx ON webhook_endpoints (org_id, workspace_id)
    WHERE workspace_id IS NOT NULL;
-- The secrets that rotations replaced, forgotten a day after.
CREATE INDEX webhook_endpoints_rotated_idx ON webhook_endpoints (secret_rotated_at)
    WHERE previous_secret_sealed IS NOT NULL;
CREATE INDEX webhook_endpoints_created_by_idx ON webhook_endpoints (created_by)
    WHERE created_by IS NOT NULL;
CREATE TRIGGER webhook_endpoints_of_shared_organizations
    BEFORE INSERT OR UPDATE OF org_id ON webhook_endpoints
    FOR EACH ROW EXECUTE FUNCTION webhook_endpoints_of_shared_organizations();
ALTER TABLE webhook_endpoints ENABLE ROW LEVEL SECURITY;
ALTER TABLE webhook_endpoints FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON webhook_endpoints USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- One row an endpoint and an event: the event's identifier is the same in every row of
-- it, and in every attempt (`fvoci-event-id`). What happened is named by the columns of
-- its type alone; `actor_id` only where the doer is a member of the organization.
-- `claim` counts the claims of the row and the times it was asked for again: an attempt
-- is settled only under the claim it was made under, and a row asked for again has more
-- claims than attempts. `leased_until` is how long the post of a claimed row may take:
-- set while it is under way. `settled_at` is when it was delivered or failed for good,
-- from which the retention counts. A row still to be posted to an endpoint that is off
-- is due at no time (`due_at` NULL), out of the drain's index, until the endpoint is on.
CREATE TABLE webhook_deliveries (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    endpoint_id uuid NOT NULL,
    event_id uuid NOT NULL,
    event_type text NOT NULL,
    workspace_id uuid,
    board_id uuid,
    card_id uuid,
    comment_id uuid,
    form_id uuid,
    member_id uuid,
    member_role text,
    actor_id uuid,
    created_at timestamptz NOT NULL,
    state text NOT NULL DEFAULT 'pending',
    attempts bigint NOT NULL DEFAULT 0,
    claim bigint NOT NULL DEFAULT 0,
    due_at timestamptz,
    leased_until timestamptz,
    last_attempt_at timestamptz,
    last_status bigint,
    last_latency_ms bigint,
    last_error text,
    delivered_at timestamptz,
    settled_at timestamptz,
    CONSTRAINT webhook_deliveries_pkey PRIMARY KEY (org_id, endpoint_id, event_id),
    CONSTRAINT webhook_deliveries_state_check
        CHECK (state IN ('pending', 'delivered', 'failed')),
    CONSTRAINT webhook_deliveries_delivered_check
        CHECK ((state = 'delivered') = (delivered_at IS NOT NULL)),
    CONSTRAINT webhook_deliveries_settled_check
        CHECK ((state = 'pending') = (settled_at IS NULL)),
    CONSTRAINT webhook_deliveries_lease_check CHECK (leased_until IS NULL OR state = 'pending'),
    CONSTRAINT webhook_deliveries_attempts_check CHECK (attempts >= 0),
    CONSTRAINT webhook_deliveries_claim_check CHECK (claim >= 0),
    CONSTRAINT webhook_deliveries_status_check
        CHECK (last_status IS NULL OR last_status BETWEEN 100 AND 999),
    CONSTRAINT webhook_deliveries_latency_check
        CHECK (last_latency_ms IS NULL OR last_latency_ms >= 0),
    CONSTRAINT webhook_deliveries_error_check CHECK (last_error IS NULL OR last_error IN (
        'timeout', 'unreachable', 'refused_address', 'status', 'redirect',
        'secret_unreadable')),
    CONSTRAINT webhook_deliveries_member_role_check
        CHECK (member_role IS NULL OR member_role IN ('admin', 'member')),
    CONSTRAINT webhook_deliveries_subject_check CHECK (CASE event_type
        WHEN 'card.created' THEN board_id IS NOT NULL AND card_id IS NOT NULL
        WHEN 'card.updated' THEN board_id IS NOT NULL AND card_id IS NOT NULL
        WHEN 'card.deleted' THEN board_id IS NOT NULL AND card_id IS NOT NULL
        WHEN 'comment.added' THEN board_id IS NOT NULL AND card_id IS NOT NULL
            AND comment_id IS NOT NULL
        WHEN 'form.submitted' THEN board_id IS NOT NULL AND card_id IS NOT NULL
            AND form_id IS NOT NULL
        WHEN 'member.joined' THEN member_id IS NOT NULL AND member_role IS NOT NULL
        WHEN 'member.left' THEN member_id IS NOT NULL
        WHEN 'webhook.test' THEN true
        ELSE false END),
    CONSTRAINT webhook_deliveries_endpoint_fkey FOREIGN KEY (org_id, endpoint_id)
        REFERENCES webhook_endpoints (org_id, id) ON DELETE CASCADE
) WITH (autovacuum_vacuum_scale_factor = 0.02, autovacuum_analyze_scale_factor = 0.02);
-- What is due, an endpoint's together: the claim goes from endpoint to endpoint.
CREATE INDEX webhook_deliveries_due_idx
    ON webhook_deliveries (org_id, endpoint_id, due_at, event_id)
    WHERE state = 'pending' AND due_at IS NOT NULL;
-- The posts under way, a few in the whole server: how many more a claim may take.
CREATE INDEX webhook_deliveries_leased_idx
    ON webhook_deliveries (leased_until, org_id, endpoint_id)
    WHERE leased_until IS NOT NULL;
-- The rows asked for again and not yet settled, an organization's together: those
-- parked under an endpoint that is off wait for no post, and are not among them.
CREATE INDEX webhook_deliveries_redelivered_idx ON webhook_deliveries (org_id)
    WHERE state = 'pending' AND claim > attempts AND due_at IS NOT NULL;
-- An endpoint's log, the newest first.
CREATE INDEX webhook_deliveries_log_idx
    ON webhook_deliveries (org_id, endpoint_id, created_at DESC, event_id DESC);
-- What the retention takes away: rows that are settled, the longest settled first.
CREATE INDEX webhook_deliveries_settled_idx ON webhook_deliveries (settled_at)
    WHERE settled_at IS NOT NULL;
-- A card changed again before its change was first tried is told of once.
CREATE UNIQUE INDEX webhook_deliveries_unsent_change_key
    ON webhook_deliveries (org_id, endpoint_id, card_id)
    WHERE event_type = 'card.updated' AND state = 'pending' AND last_attempt_at IS NULL;
-- An endpoint has one test at most still to be posted.
CREATE UNIQUE INDEX webhook_deliveries_pending_test_key
    ON webhook_deliveries (org_id, endpoint_id)
    WHERE event_type = 'webhook.test' AND state = 'pending';
CREATE INDEX webhook_deliveries_actor_idx ON webhook_deliveries (actor_id)
    WHERE actor_id IS NOT NULL;
CREATE INDEX webhook_deliveries_member_idx ON webhook_deliveries (member_id)
    WHERE member_id IS NOT NULL;
ALTER TABLE webhook_deliveries ENABLE ROW LEVEL SECURITY;
ALTER TABLE webhook_deliveries FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON webhook_deliveries USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE FUNCTION categories_keep_their_workspace() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path FROM CURRENT
    AS $$
BEGIN
    RAISE EXCEPTION 'a category does not change its workspace'
        USING ERRCODE = 'restrict_violation';
END $$;
REVOKE ALL ON FUNCTION categories_keep_their_workspace() FROM PUBLIC;

CREATE TABLE categories (
    id uuid NOT NULL,
    name text NOT NULL,
    user_id uuid NOT NULL,
    workspace_id uuid NOT NULL,
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    type text NOT NULL,
    sort_order bigint NOT NULL DEFAULT 0,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    CONSTRAINT categories_pkey PRIMARY KEY (id),
    CONSTRAINT categories_id_org_id_key UNIQUE (id, org_id),
    CONSTRAINT categories_type_check CHECK (type IN ('system', 'custom')),
    CONSTRAINT categories_user_id_fkey
        FOREIGN KEY (user_id) REFERENCES users (id) ON DELETE CASCADE,
    CONSTRAINT categories_workspace_org_fkey
        FOREIGN KEY (org_id, workspace_id) REFERENCES workspaces (org_id, id)
);
CREATE INDEX categories_user_id_workspace_id_idx ON categories (user_id, workspace_id);
CREATE INDEX categories_workspace_idx ON categories (workspace_id, org_id);
CREATE TRIGGER categories_keep_their_workspace
    BEFORE UPDATE OF workspace_id ON categories
    FOR EACH ROW
    WHEN (new.workspace_id IS DISTINCT FROM old.workspace_id)
    EXECUTE FUNCTION categories_keep_their_workspace();
ALTER TABLE categories ENABLE ROW LEVEL SECURITY;
ALTER TABLE categories FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON categories USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE FUNCTION category_containers_container_of_its_organization() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path FROM CURRENT
    AS $$
BEGIN
    -- A row of no organization is refused by its column, which takes no NULL.
    IF NEW.org_id IS NULL THEN
        RETURN NEW;
    END IF;
    IF NOT EXISTS (
        SELECT 1
        FROM categories AS cat
        JOIN containers AS c ON c.id = NEW.container_id
        WHERE cat.id = NEW.category_id
          AND cat.org_id = NEW.org_id
          AND (
              (c.org_id = NEW.org_id AND c.workspace_id = cat.workspace_id)
              OR (c.org_id = '00000000-0000-7000-8000-00000000a000' AND c.is_builtin)
          )
    ) THEN
        RAISE foreign_key_violation USING
            MESSAGE = 'the board of a category is neither of its workspace nor a built-in template';
    END IF;
    RETURN NEW;
END $$;
REVOKE ALL ON FUNCTION category_containers_container_of_its_organization() FROM PUBLIC;

CREATE TABLE category_containers (
    id uuid NOT NULL,
    user_id uuid NOT NULL,
    category_id uuid NOT NULL,
    container_id uuid NOT NULL,
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    sort_order bigint NOT NULL DEFAULT 0,
    hidden boolean NOT NULL DEFAULT false,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    CONSTRAINT category_containers_pkey PRIMARY KEY (id),
    CONSTRAINT category_containers_user_id_container_id_org_id_key
        UNIQUE (user_id, container_id, org_id),
    CONSTRAINT category_containers_category_org_fkey
        FOREIGN KEY (org_id, category_id) REFERENCES categories (org_id, id) ON DELETE CASCADE,
    CONSTRAINT category_containers_container_id_fkey
        FOREIGN KEY (container_id) REFERENCES containers (id) ON DELETE CASCADE,
    CONSTRAINT category_containers_user_id_fkey
        FOREIGN KEY (user_id) REFERENCES users (id) ON DELETE CASCADE
);
CREATE INDEX category_containers_category_id_idx ON category_containers (category_id);
CREATE INDEX category_containers_container_id_idx ON category_containers (container_id);
CREATE TRIGGER category_containers_container_of_its_organization
    BEFORE INSERT OR UPDATE OF category_id, container_id, org_id ON category_containers
    FOR EACH ROW EXECUTE FUNCTION category_containers_container_of_its_organization();
ALTER TABLE category_containers ENABLE ROW LEVEL SECURITY;
ALTER TABLE category_containers FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON category_containers USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE favorites (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    workspace_id uuid NOT NULL,
    user_id uuid NOT NULL,
    target_id uuid NOT NULL,
    target_kind text NOT NULL,
    sort_order bigint NOT NULL DEFAULT 0,
    created_at timestamptz NOT NULL,
    CONSTRAINT favorites_pkey PRIMARY KEY (org_id, user_id, target_id),
    CONSTRAINT favorites_target_kind_check CHECK (target_kind IN (
        'container', 'card', 'page', 'unit', 'journal_entry')),
    CONSTRAINT favorites_user_id_fkey
        FOREIGN KEY (user_id) REFERENCES users (id) ON DELETE CASCADE,
    CONSTRAINT favorites_workspace_org_fkey
        FOREIGN KEY (org_id, workspace_id) REFERENCES workspaces (org_id, id) ON DELETE CASCADE
);
CREATE INDEX favorites_target_idx ON favorites (target_id);
CREATE INDEX favorites_user_workspace_idx ON favorites (user_id, workspace_id, sort_order);
CREATE INDEX favorites_workspace_idx ON favorites (workspace_id, org_id);
ALTER TABLE favorites ENABLE ROW LEVEL SECURITY;
ALTER TABLE favorites FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON favorites USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE blocks (
    id uuid NOT NULL,
    container_id uuid NOT NULL,
    parent_id uuid,
    created_by uuid,
    modified_by uuid,
    type text NOT NULL,
    title text NOT NULL,
    fields jsonb NOT NULL,
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    body jsonb,
    body_version bigint,
    body_text text,
    body_tasks_total bigint NOT NULL DEFAULT 0,
    body_tasks_done bigint NOT NULL DEFAULT 0,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    number bigint,
    body_first_image text,
    -- A card's deadline, from its date property: the day, `YYYY-MM-DD` (a year of four
    -- digits, so that the text orders as the days do), and for a time of day the
    -- instant too, whose day in UTC the day is. A deadline of a whole day has no
    -- instant (`due_at` NULL): it is that day wherever one is.
    due_date text,
    due_at timestamptz,
    is_done boolean NOT NULL DEFAULT false,
    CONSTRAINT blocks_pkey PRIMARY KEY (id),
    CONSTRAINT blocks_container_id_id_key UNIQUE (container_id, id),
    CONSTRAINT blocks_id_org_id_key UNIQUE (id, org_id),
    CONSTRAINT blocks_type_check CHECK (type IN (
        'card', 'view', 'comment', 'attachment', 'page', 'entry', 'unit', 'chapter',
        'journal_entry')),
    CONSTRAINT blocks_template_unnumbered_check CHECK (
        number IS NULL OR NOT (fields @> '{"isTemplate": true}'::jsonb)),
    CONSTRAINT blocks_container_id_parent_id_fkey
        FOREIGN KEY (container_id, parent_id) REFERENCES blocks (container_id, id),
    CONSTRAINT blocks_container_org_fkey
        FOREIGN KEY (org_id, container_id) REFERENCES containers (org_id, id),
    CONSTRAINT blocks_created_by_fkey FOREIGN KEY (created_by) REFERENCES users (id),
    CONSTRAINT blocks_modified_by_fkey FOREIGN KEY (modified_by) REFERENCES users (id)
);
CREATE UNIQUE INDEX blocks_container_id_number_idx ON blocks (container_id, number);
CREATE INDEX blocks_container_id_parent_id_idx ON blocks (container_id, parent_id);
-- The titled blocks of a board, the latest first: the list is the store's
-- `blocks::TITLED_BLOCK_TYPES_SQL`, which its statements name for this index to serve them.
CREATE INDEX blocks_container_titled_updated_at_idx
    ON blocks (container_id, updated_at DESC, id)
    WHERE type IN ('card', 'page', 'unit', 'journal_entry');
CREATE INDEX blocks_container_type_created_at_idx
    ON blocks (container_id, type, created_at, id);
CREATE INDEX blocks_created_by_idx ON blocks (created_by);
CREATE INDEX blocks_due_date_idx ON blocks (container_id, due_date)
    WHERE due_date IS NOT NULL AND is_done = false;
CREATE INDEX blocks_modified_by_idx ON blocks (modified_by);
CREATE INDEX blocks_parent_type_created_at_idx ON blocks (parent_id, type, created_at);
ALTER TABLE blocks ENABLE ROW LEVEL SECURITY;
ALTER TABLE blocks FORCE ROW LEVEL SECURITY;
CREATE POLICY org_templates ON blocks FOR SELECT USING (
    org_id = '00000000-0000-7000-8000-00000000a000'
    AND (SELECT NULLIF(current_setting('fvoci.org', true), '')) IS NOT NULL);
CREATE POLICY org_wall ON blocks USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- The front matter of a page as a question of the notes reads it, made from the page's
-- field `frontmatter` with every write of the page and never written otherwise: its
-- other names and tags as the page keeps them, and its properties by their names in
-- lower case (`properties`), as a rule names one. A row goes with its page, also into
-- the trash, and is made again when the page comes back; a page without front matter
-- has none. `workspace_id` is its wiki's, which the key keeps so.
CREATE TABLE page_properties (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    block_id uuid NOT NULL,
    workspace_id uuid NOT NULL,
    container_id uuid NOT NULL,
    aliases jsonb NOT NULL DEFAULT '[]',
    tags jsonb NOT NULL DEFAULT '[]',
    properties jsonb NOT NULL DEFAULT '{}',
    updated_at timestamptz NOT NULL,
    CONSTRAINT page_properties_pkey PRIMARY KEY (org_id, block_id),
    CONSTRAINT page_properties_aliases_check
        CHECK (jsonb_typeof(aliases) = 'array' AND jsonb_array_length(aliases) <= 20),
    CONSTRAINT page_properties_tags_check
        CHECK (jsonb_typeof(tags) = 'array' AND jsonb_array_length(tags) <= 30),
    CONSTRAINT page_properties_properties_check CHECK (jsonb_typeof(properties) = 'object'),
    CONSTRAINT page_properties_block_org_fkey
        FOREIGN KEY (org_id, block_id) REFERENCES blocks (org_id, id) ON DELETE CASCADE,
    CONSTRAINT page_properties_container_fkey
        FOREIGN KEY (org_id, container_id, workspace_id)
        REFERENCES containers (org_id, id, workspace_id) ON DELETE CASCADE
);
CREATE INDEX page_properties_container_idx ON page_properties (org_id, container_id);
ALTER TABLE page_properties ENABLE ROW LEVEL SECURITY;
ALTER TABLE page_properties FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON page_properties USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- The tags of the pages, a row a tag, made with the page's `page_properties`: `tag` in
-- lower case, its levels divided by `/`. A question of a tag and the tags below it
-- reads the index by bounds the store binds (from `$1` up to `$10`, `0` following `/`,
-- then `tag = $1` or from `$1/`), whose operators are leakproof, so the wall lets the
-- plan use them;
-- the wall's own condition names no organization, so the store binds `org_id` too.
CREATE TABLE page_tags (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    workspace_id uuid NOT NULL,
    container_id uuid NOT NULL,
    block_id uuid NOT NULL,
    tag text NOT NULL,
    CONSTRAINT page_tags_pkey PRIMARY KEY (org_id, block_id, tag),
    CONSTRAINT page_tags_tag_check CHECK (char_length(tag) BETWEEN 1 AND 100),
    CONSTRAINT page_tags_page_fkey
        FOREIGN KEY (org_id, block_id) REFERENCES page_properties (org_id, block_id)
        ON DELETE CASCADE,
    CONSTRAINT page_tags_container_fkey
        FOREIGN KEY (org_id, container_id, workspace_id)
        REFERENCES containers (org_id, id, workspace_id) ON DELETE CASCADE
);
CREATE INDEX page_tags_tag_idx ON page_tags (org_id, workspace_id, tag text_pattern_ops, block_id);
CREATE INDEX page_tags_container_idx ON page_tags (org_id, container_id);
ALTER TABLE page_tags ENABLE ROW LEVEL SECURITY;
ALTER TABLE page_tags FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON page_tags USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- The other names of the pages, a row a name, made with the page's `page_properties`:
-- what a link by title and a search for what a reference may name look a page up by,
-- `alias_lower` being the name in lower case as the server folds it (every letter, not
-- the ASCII ones alone as `lower()` does under the collation `C`).
CREATE TABLE page_aliases (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    workspace_id uuid NOT NULL,
    container_id uuid NOT NULL,
    block_id uuid NOT NULL,
    alias_lower text NOT NULL,
    alias text NOT NULL,
    CONSTRAINT page_aliases_pkey PRIMARY KEY (org_id, block_id, alias_lower),
    CONSTRAINT page_aliases_alias_check CHECK (char_length(alias) BETWEEN 1 AND 120),
    CONSTRAINT page_aliases_page_fkey
        FOREIGN KEY (org_id, block_id) REFERENCES page_properties (org_id, block_id)
        ON DELETE CASCADE,
    CONSTRAINT page_aliases_container_fkey
        FOREIGN KEY (org_id, container_id, workspace_id)
        REFERENCES containers (org_id, id, workspace_id) ON DELETE CASCADE
);
CREATE INDEX page_aliases_container_idx ON page_aliases (org_id, container_id, alias_lower);
ALTER TABLE page_aliases ENABLE ROW LEVEL SECURITY;
ALTER TABLE page_aliases FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON page_aliases USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- The links by title (`[[Title]]`) of a page's body that name no page of its wiki, by
-- title or by another name: made from the body with every write of the page, and taken
-- away when a page of the wiki comes to be called so (made, renamed, or given the name
-- as another). `target_title_lower` is folded as `page_aliases.alias_lower` is. A row
-- goes with the page whose body holds the link.
CREATE TABLE unresolved_wiki_links (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    workspace_id uuid NOT NULL,
    container_id uuid NOT NULL,
    source_block_id uuid NOT NULL,
    target_title_lower text NOT NULL,
    target_title text NOT NULL,
    CONSTRAINT unresolved_wiki_links_pkey
        PRIMARY KEY (org_id, source_block_id, target_title_lower),
    CONSTRAINT unresolved_wiki_links_title_check
        CHECK (char_length(target_title) BETWEEN 1 AND 200),
    CONSTRAINT unresolved_wiki_links_source_org_fkey
        FOREIGN KEY (org_id, source_block_id) REFERENCES blocks (org_id, id) ON DELETE CASCADE,
    CONSTRAINT unresolved_wiki_links_container_fkey
        FOREIGN KEY (org_id, container_id, workspace_id)
        REFERENCES containers (org_id, id, workspace_id) ON DELETE CASCADE
);
CREATE INDEX unresolved_wiki_links_container_title_idx
    ON unresolved_wiki_links (org_id, container_id, target_title_lower);
ALTER TABLE unresolved_wiki_links ENABLE ROW LEVEL SECURITY;
ALTER TABLE unresolved_wiki_links FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON unresolved_wiki_links USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE body_docs (
    block_id uuid NOT NULL,
    state bytea NOT NULL,
    state_seq bigint NOT NULL,
    log_end bigint NOT NULL,
    projected_seq bigint NOT NULL,
    body_digest bytea NOT NULL,
    epoch bigint NOT NULL,
    last_writer uuid,
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    agent_token_id uuid,
    agent_token_name text,
    CONSTRAINT body_docs_pkey PRIMARY KEY (block_id, org_id)
);
ALTER TABLE body_docs ENABLE ROW LEVEL SECURITY;
ALTER TABLE body_docs FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON body_docs USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE body_links (
    source_id uuid NOT NULL,
    target_id uuid NOT NULL,
    container_id uuid NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    CONSTRAINT body_links_pkey PRIMARY KEY (source_id, org_id, target_id)
);
CREATE INDEX body_links_target_idx ON body_links (target_id, org_id);
ALTER TABLE body_links ENABLE ROW LEVEL SECURITY;
ALTER TABLE body_links FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON body_links USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE body_updates (
    block_id uuid NOT NULL,
    seq bigint NOT NULL,
    bytes bytea NOT NULL,
    written_by uuid,
    written_at timestamptz NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    actor_token_id uuid,
    CONSTRAINT body_updates_pkey PRIMARY KEY (block_id, org_id, seq),
    CONSTRAINT body_updates_block_org_fkey
        FOREIGN KEY (org_id, block_id) REFERENCES body_docs (org_id, block_id) ON DELETE CASCADE
) WITH (autovacuum_vacuum_scale_factor = 0.02, autovacuum_analyze_scale_factor = 0.02);
ALTER TABLE body_updates ENABLE ROW LEVEL SECURITY;
ALTER TABLE body_updates FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON body_updates USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE comment_versions (
    block_id uuid NOT NULL,
    version bigint NOT NULL,
    body jsonb,
    files jsonb NOT NULL,
    written_by uuid,
    written_at timestamptz NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    CONSTRAINT comment_versions_pkey PRIMARY KEY (block_id, org_id, version)
);
CREATE INDEX comment_versions_written_by_idx ON comment_versions (written_by);
ALTER TABLE comment_versions ENABLE ROW LEVEL SECURITY;
ALTER TABLE comment_versions FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON comment_versions USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- Anchored inline text-range comment threads on live Wiki pages, Board cards, and Course
-- units (`inline_comment_threads`) and their ordered messages (`inline_comment_messages`).
-- Threads stay bounded (<= 300 per block, <= 100 messages per thread). Like body versions
-- they name their block and container without a key: a thread waits in the trash with its
-- block or container and comes back with it, and goes when the block is gone for good
-- (`block_derived::forget_gone_blocks`, `forget_block`) or with its workspace. Erased
-- accounts leave NULL actor IDs.
CREATE TABLE inline_comment_threads (
    id uuid NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    workspace_id uuid NOT NULL,
    container_id uuid NOT NULL,
    block_id uuid NOT NULL,
    anchor_quote text NOT NULL,
    status text NOT NULL DEFAULT 'open',
    created_by uuid,
    resolved_by uuid,
    resolved_at timestamptz,
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    CONSTRAINT inline_comment_threads_pkey PRIMARY KEY (org_id, id),
    CONSTRAINT inline_comment_threads_anchor_quote_check
        CHECK (char_length(anchor_quote) <= 500),
    CONSTRAINT inline_comment_threads_status_check
        CHECK (status IN ('open', 'resolved')),
    CONSTRAINT inline_comment_threads_resolved_state_check
        CHECK ((status = 'open' AND resolved_at IS NULL AND resolved_by IS NULL)
            OR (status = 'resolved' AND resolved_at IS NOT NULL)),
    CONSTRAINT inline_comment_threads_workspace_org_fkey
        FOREIGN KEY (org_id, workspace_id) REFERENCES workspaces (org_id, id) ON DELETE CASCADE,
    CONSTRAINT inline_comment_threads_created_by_fkey
        FOREIGN KEY (created_by) REFERENCES users (id) ON DELETE SET NULL,
    CONSTRAINT inline_comment_threads_resolved_by_fkey
        FOREIGN KEY (resolved_by) REFERENCES users (id) ON DELETE SET NULL
);
CREATE INDEX inline_comment_threads_block_status_idx
    ON inline_comment_threads (org_id, block_id, status, created_at ASC, id ASC);
CREATE INDEX inline_comment_threads_workspace_idx
    ON inline_comment_threads (org_id, workspace_id);
CREATE INDEX inline_comment_threads_created_by_idx
    ON inline_comment_threads (created_by)
    WHERE created_by IS NOT NULL;
CREATE INDEX inline_comment_threads_resolved_by_idx
    ON inline_comment_threads (resolved_by)
    WHERE resolved_by IS NOT NULL;
ALTER TABLE inline_comment_threads ENABLE ROW LEVEL SECURITY;
ALTER TABLE inline_comment_threads FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON inline_comment_threads USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE inline_comment_messages (
    id uuid NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    thread_id uuid NOT NULL,
    author_id uuid,
    body text NOT NULL,
    edited_at timestamptz,
    created_at timestamptz NOT NULL,
    CONSTRAINT inline_comment_messages_pkey PRIMARY KEY (org_id, id),
    CONSTRAINT inline_comment_messages_body_check
        CHECK (char_length(body) BETWEEN 1 AND 4000),
    CONSTRAINT inline_comment_messages_thread_org_fkey
        FOREIGN KEY (org_id, thread_id) REFERENCES inline_comment_threads (org_id, id)
        ON DELETE CASCADE,
    CONSTRAINT inline_comment_messages_author_id_fkey
        FOREIGN KEY (author_id) REFERENCES users (id) ON DELETE SET NULL
);
CREATE INDEX inline_comment_messages_thread_idx
    ON inline_comment_messages (org_id, thread_id, created_at ASC, id ASC);
CREATE INDEX inline_comment_messages_author_id_idx
    ON inline_comment_messages (author_id)
    WHERE author_id IS NOT NULL;
ALTER TABLE inline_comment_messages ENABLE ROW LEVEL SECURITY;
ALTER TABLE inline_comment_messages FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON inline_comment_messages USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE reactions (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    block_id uuid NOT NULL,
    user_id uuid NOT NULL,
    emoji text NOT NULL,
    created_at timestamptz NOT NULL,
    CONSTRAINT reactions_pkey PRIMARY KEY (block_id, org_id, user_id, emoji),
    CONSTRAINT reactions_emoji_check CHECK (char_length(emoji) >= 1
        AND char_length(emoji) <= 16),
    CONSTRAINT reactions_block_org_fkey
        FOREIGN KEY (org_id, block_id) REFERENCES blocks (org_id, id) ON DELETE CASCADE,
    CONSTRAINT reactions_user_id_fkey
        FOREIGN KEY (user_id) REFERENCES users (id) ON DELETE CASCADE
);
CREATE INDEX reactions_user_id_idx ON reactions (user_id);
ALTER TABLE reactions ENABLE ROW LEVEL SECURITY;
ALTER TABLE reactions FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON reactions USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE subscriptions (
    block_type text NOT NULL,
    block_id uuid NOT NULL,
    user_id uuid NOT NULL,
    notified_at timestamptz NOT NULL,
    created_at timestamptz NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    CONSTRAINT subscriptions_pkey PRIMARY KEY (block_id, user_id),
    CONSTRAINT subscriptions_block_org_fkey
        FOREIGN KEY (org_id, block_id) REFERENCES blocks (org_id, id) ON DELETE CASCADE,
    CONSTRAINT subscriptions_user_id_fkey
        FOREIGN KEY (user_id) REFERENCES users (id) ON DELETE CASCADE
);
CREATE INDEX subscriptions_user_id_idx ON subscriptions (user_id);
ALTER TABLE subscriptions ENABLE ROW LEVEL SECURITY;
ALTER TABLE subscriptions FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON subscriptions USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE card_assignees (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    container_id uuid NOT NULL,
    card_id uuid NOT NULL,
    user_id uuid NOT NULL,
    CONSTRAINT card_assignees_pkey PRIMARY KEY (org_id, card_id, user_id),
    CONSTRAINT card_assignees_container_id_card_id_fkey
        FOREIGN KEY (container_id, card_id) REFERENCES blocks (container_id, id)
        ON DELETE CASCADE,
    CONSTRAINT card_assignees_container_org_fkey
        FOREIGN KEY (org_id, container_id) REFERENCES containers (org_id, id) ON DELETE CASCADE,
    CONSTRAINT card_assignees_user_id_fkey
        FOREIGN KEY (user_id) REFERENCES users (id) ON DELETE CASCADE
);
CREATE INDEX card_assignees_container_idx ON card_assignees (container_id);
CREATE INDEX card_assignees_user_container_idx
    ON card_assignees (org_id, user_id, container_id);
CREATE INDEX card_assignees_user_idx ON card_assignees (user_id);
CREATE INDEX card_assignees_card_idx ON card_assignees (card_id);
ALTER TABLE card_assignees ENABLE ROW LEVEL SECURITY;
ALTER TABLE card_assignees FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON card_assignees USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE card_events (
    id uuid NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    container_id uuid NOT NULL,
    card_id uuid NOT NULL,
    actor_id uuid,
    actor_token_name text,
    automation_id uuid,
    automation_name text,
    kind text NOT NULL,
    property_id text,
    before_value jsonb,
    after_value jsonb,
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    CONSTRAINT card_events_pkey PRIMARY KEY (org_id, id),
    CONSTRAINT card_events_kind_check CHECK (kind IN (
        'created', 'title', 'property', 'parent', 'template', 'restored')),
    CONSTRAINT card_events_actor_id_fkey
        FOREIGN KEY (actor_id) REFERENCES users (id) ON DELETE SET NULL,
    CONSTRAINT card_events_org_id_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE
);
CREATE INDEX card_events_actor_idx ON card_events (actor_id) WHERE actor_id IS NOT NULL;
CREATE INDEX card_events_card_idx ON card_events (card_id, updated_at DESC, id DESC);
ALTER TABLE card_events ENABLE ROW LEVEL SECURITY;
ALTER TABLE card_events FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON card_events USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE FUNCTION diaries_have_no_link() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path FROM CURRENT
    AS $$
BEGIN
    IF EXISTS (SELECT 1 FROM containers AS c
               WHERE c.id = NEW.container_id AND c.org_id = NEW.org_id AND c.kind = 'diary') THEN
        RAISE EXCEPTION 'a diary has no link' USING ERRCODE = 'restrict_violation';
    END IF;
    RETURN NEW;
END $$;
REVOKE ALL ON FUNCTION diaries_have_no_link() FROM PUBLIC;

CREATE TABLE public_links (
    container_id uuid NOT NULL,
    enabled boolean NOT NULL,
    token text,
    modified_by uuid,
    updated_at timestamptz NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    CONSTRAINT public_links_pkey PRIMARY KEY (container_id),
    CONSTRAINT public_links_token_key UNIQUE (token),
    CONSTRAINT public_links_container_org_fkey
        FOREIGN KEY (org_id, container_id) REFERENCES containers (org_id, id) ON DELETE CASCADE,
    CONSTRAINT public_links_modified_by_fkey
        FOREIGN KEY (modified_by) REFERENCES users (id) ON DELETE SET NULL
);
CREATE INDEX public_links_modified_by_idx ON public_links (modified_by)
    WHERE modified_by IS NOT NULL;
CREATE TRIGGER public_links_of_no_diary
    BEFORE INSERT OR UPDATE OF org_id, container_id ON public_links
    FOR EACH ROW EXECUTE FUNCTION diaries_have_no_link();
ALTER TABLE public_links ENABLE ROW LEVEL SECURITY;
ALTER TABLE public_links FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON public_links USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- A public site is a board or a wiki of an organization that people work in together,
-- published to anyone: never a diary, a course or a trip, nor anything of the space of
-- one account.
CREATE FUNCTION public_sites_of_shared_containers() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path FROM CURRENT
    AS $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM containers AS c
                   JOIN organizations AS o ON o.id = c.org_id
                   WHERE c.id = NEW.container_id AND c.org_id = NEW.org_id
                     AND c.kind IN ('board', 'wiki') AND o.kind = 'shared') THEN
        RAISE EXCEPTION 'a public site is a board or a wiki of a shared organization'
            USING ERRCODE = 'restrict_violation';
    END IF;
    RETURN NEW;
END $$;
REVOKE ALL ON FUNCTION public_sites_of_shared_containers() FROM PUBLIC;

-- A board or a wiki published as a site at `/s/{slug}`. The slug is one address over
-- the whole server, whichever organization holds it; it is read before the
-- organization is known. A site is shown while `enabled` and its organization has its
-- public links on; it is indexed by search engines only with `allow_indexing`.
-- `modified_by` is the admin who last kept its settings, as for a public link. A site
-- that came back from the trash after another site took its address has none (`slug`
-- NULL), and is not shown until it is given one.
CREATE TABLE public_sites (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    container_id uuid NOT NULL,
    slug text,
    enabled boolean NOT NULL DEFAULT false,
    site_title text NOT NULL DEFAULT '',
    site_description text NOT NULL DEFAULT '',
    allow_search boolean NOT NULL DEFAULT true,
    allow_template_clone boolean NOT NULL DEFAULT false,
    allow_indexing boolean NOT NULL DEFAULT false,
    modified_by uuid,
    updated_at timestamptz NOT NULL,
    CONSTRAINT public_sites_pkey PRIMARY KEY (org_id, container_id),
    CONSTRAINT public_sites_slug_check CHECK (slug ~ '^[a-z0-9][a-z0-9-]{2,62}[a-z0-9]$'),
    CONSTRAINT public_sites_enabled_slug_check CHECK (slug IS NOT NULL OR NOT enabled),
    CONSTRAINT public_sites_site_title_check CHECK (char_length(site_title) <= 120),
    CONSTRAINT public_sites_site_description_check CHECK (char_length(site_description) <= 300),
    CONSTRAINT public_sites_container_org_fkey
        FOREIGN KEY (org_id, container_id) REFERENCES containers (org_id, id) ON DELETE CASCADE,
    CONSTRAINT public_sites_modified_by_fkey
        FOREIGN KEY (modified_by) REFERENCES users (id) ON DELETE SET NULL
);
CREATE UNIQUE INDEX public_sites_slug_key ON public_sites (slug);
CREATE INDEX public_sites_modified_by_idx ON public_sites (modified_by)
    WHERE modified_by IS NOT NULL;
CREATE TRIGGER public_sites_of_shared_containers
    BEFORE INSERT OR UPDATE OF org_id, container_id ON public_sites
    FOR EACH ROW EXECUTE FUNCTION public_sites_of_shared_containers();
ALTER TABLE public_sites ENABLE ROW LEVEL SECURITY;
ALTER TABLE public_sites FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON public_sites USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE deleted_blocks (
    id uuid NOT NULL,
    container_id uuid NOT NULL,
    parent_id uuid,
    deleted_at timestamptz NOT NULL,
    deleted_by uuid,
    deletion_id uuid NOT NULL,
    block jsonb NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    block_type text NOT NULL DEFAULT '',
    CONSTRAINT deleted_blocks_pkey PRIMARY KEY (id, org_id),
    CONSTRAINT deleted_blocks_template_unnumbered_check CHECK (
        (block -> 'number') IS NULL
        OR (block -> 'number') = 'null'::jsonb
        OR NOT ((block -> 'fields') @> '{"isTemplate": true}'::jsonb))
);
CREATE INDEX deleted_blocks_container_deleted_at_idx
    ON deleted_blocks (container_id, deleted_at DESC, id);
CREATE INDEX deleted_blocks_container_type_deleted_at_idx
    ON deleted_blocks (container_id, block_type, deleted_at DESC, id);
CREATE INDEX deleted_blocks_deleted_at_idx ON deleted_blocks (deleted_at);
CREATE INDEX deleted_blocks_deletion_id_idx ON deleted_blocks (deletion_id);
ALTER TABLE deleted_blocks ENABLE ROW LEVEL SECURITY;
ALTER TABLE deleted_blocks FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON deleted_blocks USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE deleted_containers (
    id uuid NOT NULL,
    workspace_id uuid NOT NULL,
    deleted_at timestamptz NOT NULL,
    deleted_by uuid,
    deletion_id uuid NOT NULL,
    container jsonb NOT NULL,
    members jsonb NOT NULL,
    files jsonb NOT NULL,
    places jsonb NOT NULL DEFAULT '[]',
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    team_roles jsonb NOT NULL DEFAULT '[]',
    next_card_number bigint NOT NULL DEFAULT 1,
    trip_snapshot jsonb,
    -- The container's synced blocks with the blocks that embedded them; NULL for none.
    synced_blocks jsonb,
    card_templates jsonb NOT NULL DEFAULT '[]',
    -- The container's intake forms, its site and its public link, each as its row was
    -- (`to_jsonb`), made again turned off when it comes back (`trash::published`); NULL
    -- for no site, no link.
    board_forms jsonb NOT NULL DEFAULT '[]',
    public_site jsonb,
    public_link jsonb,
    CONSTRAINT deleted_containers_pkey PRIMARY KEY (id, org_id),
    CONSTRAINT deleted_containers_board_forms_check CHECK (jsonb_typeof(board_forms) = 'array')
);
CREATE INDEX deleted_containers_deleted_at_idx ON deleted_containers (deleted_at);
CREATE INDEX deleted_containers_workspace_id_idx
    ON deleted_containers (workspace_id, deleted_at);
ALTER TABLE deleted_containers ENABLE ROW LEVEL SECURITY;
ALTER TABLE deleted_containers FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON deleted_containers USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE diary_days (
    container_id uuid NOT NULL,
    day text NOT NULL,
    month_day text NOT NULL,
    entry_id uuid NOT NULL,
    mood text,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    CONSTRAINT diary_days_pkey PRIMARY KEY (container_id, day, org_id),
    CONSTRAINT diary_days_entry_id_org_id_key UNIQUE (entry_id, org_id),
    CONSTRAINT diary_days_entry_org_fkey
        FOREIGN KEY (org_id, entry_id) REFERENCES blocks (org_id, id) ON DELETE CASCADE
);
CREATE INDEX diary_days_month_day_idx ON diary_days (container_id, month_day);
ALTER TABLE diary_days ENABLE ROW LEVEL SECURITY;
ALTER TABLE diary_days FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON diary_days USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE journal_entries (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    container_id uuid NOT NULL,
    entry_id uuid NOT NULL,
    recorded_at timestamptz NOT NULL,
    CONSTRAINT journal_entries_pkey PRIMARY KEY (org_id, entry_id),
    CONSTRAINT journal_entries_container_org_fkey
        FOREIGN KEY (org_id, container_id) REFERENCES containers (org_id, id) ON DELETE CASCADE,
    CONSTRAINT journal_entries_entry_org_fkey
        FOREIGN KEY (org_id, entry_id) REFERENCES blocks (org_id, id) ON DELETE CASCADE
);
CREATE INDEX journal_entries_timeline_idx
    ON journal_entries (org_id, container_id, recorded_at DESC, entry_id DESC);
ALTER TABLE journal_entries ENABLE ROW LEVEL SECURITY;
ALTER TABLE journal_entries FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON journal_entries USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE journal_entry_tags (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    container_id uuid NOT NULL,
    entry_id uuid NOT NULL,
    tag text NOT NULL,
    CONSTRAINT journal_entry_tags_pkey PRIMARY KEY (org_id, entry_id, tag),
    CONSTRAINT journal_entry_tags_tag_check CHECK (char_length(tag) BETWEEN 1 AND 40),
    CONSTRAINT journal_entry_tags_container_org_fkey
        FOREIGN KEY (org_id, container_id) REFERENCES containers (org_id, id) ON DELETE CASCADE,
    CONSTRAINT journal_entry_tags_entry_org_fkey
        FOREIGN KEY (org_id, entry_id) REFERENCES journal_entries (org_id, entry_id)
        ON DELETE CASCADE
);
CREATE INDEX journal_entry_tags_container_tag_idx
    ON journal_entry_tags (org_id, container_id, tag, entry_id);
ALTER TABLE journal_entry_tags ENABLE ROW LEVEL SECURITY;
ALTER TABLE journal_entry_tags FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON journal_entry_tags USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- Synced blocks: content that the cards, pages and units of one workspace embed
-- (`syncedBlock` nodes), owned by a container whose permissions govern who reads and
-- edits it (`synced_blocks`), never a diary. Which blocks' bodies embed which synced
-- block (`synced_block_usages`) is put down again with every write of a body, as
-- `body_links` is: a row stays while its block is in the trash. A synced block goes into
-- the trash with its container (`deleted_containers.synced_blocks`) and comes back with
-- it.

CREATE FUNCTION synced_blocks_of_no_diary() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path FROM CURRENT
    AS $$
DECLARE
    source_kind text;
    source_workspace uuid;
BEGIN
    SELECT c.kind, c.workspace_id
      INTO source_kind, source_workspace
      FROM containers AS c
     WHERE c.id = NEW.source_container_id AND c.org_id = NEW.org_id;
    IF NOT FOUND THEN
        RAISE EXCEPTION 'synced block source container not found'
            USING ERRCODE = 'foreign_key_violation';
    END IF;
    IF source_kind = 'diary' THEN
        RAISE EXCEPTION 'a diary cannot own a synced block'
            USING ERRCODE = 'restrict_violation';
    END IF;
    IF source_workspace <> NEW.workspace_id THEN
        RAISE EXCEPTION 'synced block source container must belong to the same workspace'
            USING ERRCODE = 'restrict_violation';
    END IF;
    RETURN NEW;
END $$;
REVOKE ALL ON FUNCTION synced_blocks_of_no_diary() FROM PUBLIC;

CREATE TABLE synced_blocks (
    id uuid NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    workspace_id uuid NOT NULL,
    source_container_id uuid NOT NULL,
    title text NOT NULL DEFAULT '',
    -- NULL for an empty synced block, as `blocks.body`.
    body_json jsonb,
    version bigint NOT NULL DEFAULT 1,
    created_by uuid,
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    CONSTRAINT synced_blocks_pkey PRIMARY KEY (org_id, id),
    CONSTRAINT synced_blocks_title_len_check CHECK (char_length(title) <= 120),
    CONSTRAINT synced_blocks_version_check CHECK (version >= 1),
    CONSTRAINT synced_blocks_workspace_org_fkey
        FOREIGN KEY (org_id, workspace_id) REFERENCES workspaces (org_id, id) ON DELETE CASCADE,
    -- The trash keeps a container's synced blocks before the container's row goes.
    CONSTRAINT synced_blocks_source_container_org_fkey
        FOREIGN KEY (org_id, source_container_id) REFERENCES containers (org_id, id) ON DELETE CASCADE,
    CONSTRAINT synced_blocks_created_by_fkey
        FOREIGN KEY (created_by) REFERENCES users (id) ON DELETE SET NULL
);
CREATE INDEX synced_blocks_workspace_idx
    ON synced_blocks (org_id, workspace_id, updated_at DESC, id);
CREATE INDEX synced_blocks_source_container_idx
    ON synced_blocks (org_id, source_container_id);
CREATE INDEX synced_blocks_created_by_idx
    ON synced_blocks (created_by)
    WHERE created_by IS NOT NULL;
CREATE TRIGGER synced_blocks_no_diary
    BEFORE INSERT OR UPDATE OF workspace_id, source_container_id ON synced_blocks
    FOR EACH ROW EXECUTE FUNCTION synced_blocks_of_no_diary();
ALTER TABLE synced_blocks ENABLE ROW LEVEL SECURITY;
ALTER TABLE synced_blocks FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON synced_blocks USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE FUNCTION synced_block_usages_of_no_diary() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path FROM CURRENT
    AS $$
DECLARE
    host_kind text;
    host_workspace uuid;
    synced_workspace uuid;
BEGIN
    SELECT c.kind, c.workspace_id
      INTO host_kind, host_workspace
      FROM blocks AS b
      JOIN containers AS c ON c.id = b.container_id AND c.org_id = b.org_id
     WHERE b.id = NEW.block_id AND b.org_id = NEW.org_id;
    IF NOT FOUND THEN
        RAISE EXCEPTION 'synced block usage host block not found'
            USING ERRCODE = 'foreign_key_violation';
    END IF;
    IF host_kind = 'diary' THEN
        RAISE EXCEPTION 'a diary cannot embed a synced block'
            USING ERRCODE = 'restrict_violation';
    END IF;
    SELECT sb.workspace_id
      INTO synced_workspace
      FROM synced_blocks AS sb
     WHERE sb.id = NEW.synced_block_id AND sb.org_id = NEW.org_id;
    IF NOT FOUND OR synced_workspace <> host_workspace THEN
        RAISE EXCEPTION 'synced block usage must belong to the same workspace'
            USING ERRCODE = 'restrict_violation';
    END IF;
    RETURN NEW;
END $$;
REVOKE ALL ON FUNCTION synced_block_usages_of_no_diary() FROM PUBLIC;

-- No key to `blocks`: a row stays while its block is in the trash, and goes when the
-- block is gone for good (`block_derived::forget_gone_blocks`).
CREATE TABLE synced_block_usages (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    synced_block_id uuid NOT NULL,
    block_id uuid NOT NULL,
    embedded_at timestamptz NOT NULL,
    CONSTRAINT synced_block_usages_pkey PRIMARY KEY (org_id, synced_block_id, block_id),
    CONSTRAINT synced_block_usages_synced_block_org_fkey
        FOREIGN KEY (org_id, synced_block_id) REFERENCES synced_blocks (org_id, id) ON DELETE CASCADE
);
CREATE INDEX synced_block_usages_block_idx
    ON synced_block_usages (org_id, block_id);
CREATE TRIGGER synced_block_usages_no_diary
    BEFORE INSERT OR UPDATE ON synced_block_usages
    FOR EACH ROW EXECUTE FUNCTION synced_block_usages_of_no_diary();
ALTER TABLE synced_block_usages ENABLE ROW LEVEL SECURITY;
ALTER TABLE synced_block_usages FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON synced_block_usages USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- An automation runs on the cards of a board that people work on together: never on a
-- diary, a page tree or a template, nor in the space of one account.
CREATE FUNCTION board_automations_of_shared_boards() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path FROM CURRENT
    AS $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM containers AS c
                   JOIN organizations AS o ON o.id = c.org_id
                   WHERE c.id = NEW.container_id AND c.org_id = NEW.org_id
                     AND c.kind = 'board' AND NOT c.is_template AND o.kind = 'shared') THEN
        RAISE EXCEPTION 'an automation is of a board of a shared organization'
            USING ERRCODE = 'restrict_violation';
    END IF;
    RETURN NEW;
END $$;
REVOKE ALL ON FUNCTION board_automations_of_shared_boards() FROM PUBLIC;

-- The rules of a board's automations: when something happens to a card (`trigger`), if
-- the card is so (`conditions`), do this (`actions`), each one of a closed set the
-- server checks (`fvoci_model::AutomationSettings`). A rule runs with the rights of its
-- owner, whoever last saved it or turned it on, checked each time it runs: where they
-- lost them, or their account is gone (`owner_id` emptied), it pauses (`paused_reason`)
-- until an admin saves it again. A rule goes with its board, also into the trash, and
-- does not come back with it.
CREATE TABLE board_automations (
    id uuid NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    container_id uuid NOT NULL,
    name text NOT NULL,
    enabled boolean NOT NULL DEFAULT true,
    trigger jsonb NOT NULL,
    conditions jsonb NOT NULL DEFAULT '[]',
    actions jsonb NOT NULL,
    time_zone text NOT NULL DEFAULT 'auto',
    owner_id uuid,
    paused_reason text,
    created_by uuid,
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    CONSTRAINT board_automations_pkey PRIMARY KEY (id),
    CONSTRAINT board_automations_org_id_id_key UNIQUE (org_id, id),
    CONSTRAINT board_automations_name_check CHECK (char_length(name) BETWEEN 1 AND 100),
    CONSTRAINT board_automations_trigger_check CHECK (jsonb_typeof(trigger) = 'object'),
    CONSTRAINT board_automations_conditions_check CHECK (jsonb_typeof(conditions) = 'array'),
    CONSTRAINT board_automations_actions_check CHECK (jsonb_typeof(actions) = 'array'),
    CONSTRAINT board_automations_paused_reason_check
        CHECK (paused_reason IN ('ownerLostAccess', 'staleSettings')),
    CONSTRAINT board_automations_container_org_fkey
        FOREIGN KEY (org_id, container_id) REFERENCES containers (org_id, id) ON DELETE CASCADE,
    CONSTRAINT board_automations_owner_id_fkey
        FOREIGN KEY (owner_id) REFERENCES users (id) ON DELETE SET NULL,
    CONSTRAINT board_automations_created_by_fkey
        FOREIGN KEY (created_by) REFERENCES users (id) ON DELETE SET NULL
);
CREATE INDEX board_automations_container_id_idx
    ON board_automations (container_id, created_at, id);
CREATE INDEX board_automations_owner_id_idx ON board_automations (owner_id)
    WHERE owner_id IS NOT NULL;
CREATE INDEX board_automations_created_by_idx ON board_automations (created_by)
    WHERE created_by IS NOT NULL;
-- What the sweep of deadlines reads first: the boards that have a rule of `dueReached`
-- that runs.
CREATE INDEX board_automations_due_idx ON board_automations (container_id)
    WHERE enabled AND paused_reason IS NULL AND trigger ->> 'type' = 'dueReached';
CREATE TRIGGER board_automations_of_shared_boards
    BEFORE INSERT OR UPDATE OF org_id, container_id ON board_automations
    FOR EACH ROW EXECUTE FUNCTION board_automations_of_shared_boards();
ALTER TABLE board_automations ENABLE ROW LEVEL SECURITY;
ALTER TABLE board_automations FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON board_automations USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- The log of a rule's runs, the newest 100 a rule (`fvoci_model::AUTOMATION_RUNS_KEPT`),
-- written in the transaction of the write that fired it: what it did to which card
-- (`effects`), or why it did nothing. A line hangs on its card by no key: it outlives
-- the card, and goes with its rule.
CREATE TABLE board_automation_runs (
    id uuid NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    automation_id uuid NOT NULL,
    card_id uuid NOT NULL,
    outcome text NOT NULL,
    reason text,
    effects jsonb NOT NULL DEFAULT '[]',
    created_at timestamptz NOT NULL,
    CONSTRAINT board_automation_runs_pkey PRIMARY KEY (org_id, id),
    CONSTRAINT board_automation_runs_outcome_check
        CHECK (outcome IN ('applied', 'skipped', 'paused')),
    CONSTRAINT board_automation_runs_reason_check
        CHECK (reason IN ('ownerLostAccess', 'staleSettings', 'actionCap', 'completesRepeating',
        'cardRefused', 'writeFailed')),
    -- A run that did nothing says why; one that applied has nothing to say.
    CONSTRAINT board_automation_runs_reason_outcome_check
        CHECK ((outcome = 'applied') = (reason IS NULL)),
    CONSTRAINT board_automation_runs_effects_check CHECK (jsonb_typeof(effects) = 'array'),
    CONSTRAINT board_automation_runs_automation_org_fkey
        FOREIGN KEY (org_id, automation_id) REFERENCES board_automations (org_id, id)
        ON DELETE CASCADE
);
CREATE INDEX board_automation_runs_automation_idx
    ON board_automation_runs (automation_id, created_at DESC, id DESC);
ALTER TABLE board_automation_runs ENABLE ROW LEVEL SECURITY;
ALTER TABLE board_automation_runs FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON board_automation_runs USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- The deadlines a rule of `dueReached` fired on: a card fires it once a deadline
-- (`due_key`, the day or the time it was due), whatever the sweep that finds it again.
-- Kept 30 days, as `due_reminder_sent` is.
CREATE TABLE board_automation_due_fired (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    automation_id uuid NOT NULL,
    card_id uuid NOT NULL,
    due_key text NOT NULL,
    fired_at timestamptz NOT NULL,
    CONSTRAINT board_automation_due_fired_pkey
        PRIMARY KEY (org_id, automation_id, card_id, due_key),
    CONSTRAINT board_automation_due_fired_automation_org_fkey
        FOREIGN KEY (org_id, automation_id) REFERENCES board_automations (org_id, id)
        ON DELETE CASCADE
);
-- What the sweep asks of each card it may choose: whether a rule took its deadline. The
-- key cannot serve it: the wall's condition holds an OR, and names no organization the
-- planner can look up by.
CREATE INDEX board_automation_due_fired_automation_card_idx
    ON board_automation_due_fired (automation_id, card_id, due_key);
CREATE INDEX board_automation_due_fired_fired_at_idx ON board_automation_due_fired (fired_at);
ALTER TABLE board_automation_due_fired ENABLE ROW LEVEL SECURITY;
ALTER TABLE board_automation_due_fired FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON board_automation_due_fired USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE time_entries (
    id uuid NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    user_id uuid NOT NULL,
    workspace_id uuid,
    container_id uuid,
    block_id uuid,
    target_kind text,
    target_title text,
    kind text NOT NULL,
    started_at timestamptz NOT NULL,
    ended_at timestamptz,
    note text NOT NULL DEFAULT '',
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    CONSTRAINT time_entries_pkey PRIMARY KEY (id),
    CONSTRAINT time_entries_check CHECK (ended_at IS NULL OR ended_at >= started_at),
    CONSTRAINT time_entries_kind_check CHECK (kind IN ('lecture', 'study', 'work', 'other')),
    CONSTRAINT time_entries_target_kind_check CHECK (target_kind IS NULL OR target_kind IN (
        'card', 'unit', 'board', 'course'))
);
CREATE UNIQUE INDEX time_entries_one_active_per_user ON time_entries (user_id)
    WHERE ended_at IS NULL;
CREATE INDEX time_entries_org_user_started_idx
    ON time_entries (org_id, user_id, started_at DESC);
CREATE INDEX time_entries_user_block_started_idx
    ON time_entries (user_id, block_id, started_at DESC, id DESC) WHERE block_id IS NOT NULL;
CREATE INDEX time_entries_user_container_started_idx
    ON time_entries (user_id, container_id, started_at DESC, id DESC) WHERE container_id IS NOT NULL;
CREATE INDEX time_entries_user_started_idx ON time_entries (user_id, started_at DESC, id DESC);
ALTER TABLE time_entries ENABLE ROW LEVEL SECURITY;
ALTER TABLE time_entries FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON time_entries USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- The objectives of a workspace (`/w/{workspaceId}/goals`): a year's goal and the
-- quarter's goals under it, one level deep, which the store keeps to one workspace, two
-- levels and no cycle. Dates are calendar days (`YYYY-MM-DD`), compared as text.
CREATE TABLE goals (
    id uuid NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    workspace_id uuid NOT NULL,
    parent_goal_id uuid,
    owner_user_id uuid NOT NULL,
    created_by uuid NOT NULL,
    title text NOT NULL,
    description text NOT NULL DEFAULT '',
    period_label text NOT NULL DEFAULT '',
    start_date text,
    due_date text,
    status text NOT NULL DEFAULT 'on_track',
    sort_order bigint NOT NULL DEFAULT 0,
    archived_at timestamptz,
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    CONSTRAINT goals_pkey PRIMARY KEY (org_id, id),
    CONSTRAINT goals_status_check
        CHECK (status IN ('on_track', 'at_risk', 'off_track', 'achieved', 'dropped')),
    CONSTRAINT goals_parent_check CHECK (parent_goal_id IS NULL OR parent_goal_id <> id),
    CONSTRAINT goals_title_check CHECK (char_length(title) BETWEEN 1 AND 200),
    CONSTRAINT goals_description_check CHECK (char_length(description) <= 4000),
    CONSTRAINT goals_period_label_check CHECK (char_length(period_label) <= 40),
    CONSTRAINT goals_dates_check CHECK (
        (start_date IS NULL OR start_date ~ '^[0-9]{4}-[0-9]{2}-[0-9]{2}$')
        AND (due_date IS NULL OR due_date ~ '^[0-9]{4}-[0-9]{2}-[0-9]{2}$')
        AND (start_date IS NULL OR due_date IS NULL OR start_date <= due_date)
    ),
    CONSTRAINT goals_workspace_org_fkey
        FOREIGN KEY (org_id, workspace_id) REFERENCES workspaces (org_id, id) ON DELETE CASCADE,
    CONSTRAINT goals_parent_org_fkey
        FOREIGN KEY (org_id, parent_goal_id) REFERENCES goals (org_id, id)
        ON DELETE SET NULL (parent_goal_id),
    CONSTRAINT goals_owner_user_id_fkey FOREIGN KEY (owner_user_id) REFERENCES users (id),
    CONSTRAINT goals_created_by_fkey FOREIGN KEY (created_by) REFERENCES users (id)
);
CREATE INDEX goals_workspace_idx ON goals (org_id, workspace_id, sort_order, id);
CREATE INDEX goals_parent_idx ON goals (org_id, parent_goal_id)
    WHERE parent_goal_id IS NOT NULL;
CREATE INDEX goals_owner_idx ON goals (owner_user_id, workspace_id);
CREATE INDEX goals_owner_active_idx
    ON goals (org_id, workspace_id, owner_user_id, id)
    WHERE archived_at IS NULL AND status IN ('on_track', 'at_risk', 'off_track');
CREATE INDEX goals_created_by_idx ON goals (created_by);
ALTER TABLE goals ENABLE ROW LEVEL SECURITY;
ALTER TABLE goals FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON goals USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- The key results of a goal, each measured by hand or read live from a board (cards
-- done, or done of all) or from the goal owner's time entries. `current_value` is the
-- value last synced by someone who could read the source: what is shown to a reader
-- who cannot. A board that goes (to the trash, or for good) leaves the key result
-- with its last value and no source, and a restore does not link it again.
-- `source_whole_workspace` is the owner's hours of the whole workspace chosen
-- (`time_hours` with no board): a board gone sets `source_container_id` to NULL and
-- leaves it false, so that the hours of a board are never read as the workspace's.
CREATE TABLE goal_key_results (
    id uuid NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    workspace_id uuid NOT NULL,
    goal_id uuid NOT NULL,
    title text NOT NULL,
    unit text NOT NULL DEFAULT '',
    start_value double precision NOT NULL DEFAULT 0,
    current_value double precision NOT NULL DEFAULT 0,
    target_value double precision NOT NULL DEFAULT 100,
    weight double precision NOT NULL DEFAULT 1,
    source_kind text NOT NULL DEFAULT 'manual',
    source_container_id uuid,
    synced_at timestamptz,
    sort_order bigint NOT NULL DEFAULT 0,
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    source_whole_workspace boolean NOT NULL DEFAULT false,
    CONSTRAINT goal_key_results_pkey PRIMARY KEY (org_id, id),
    CONSTRAINT goal_key_results_title_check CHECK (char_length(title) BETWEEN 1 AND 200),
    CONSTRAINT goal_key_results_unit_check CHECK (char_length(unit) <= 24),
    CONSTRAINT goal_key_results_values_check CHECK (
        start_value BETWEEN -1e12 AND 1e12
        AND current_value BETWEEN -1e12 AND 1e12
        AND target_value BETWEEN -1e12 AND 1e12
        AND target_value <> start_value
    ),
    CONSTRAINT goal_key_results_weight_check CHECK (weight > 0 AND weight <= 100),
    CONSTRAINT goal_key_results_source_kind_check CHECK (source_kind IN (
        'manual', 'board_cards_done', 'board_cards_percent', 'time_hours')),
    CONSTRAINT goal_key_results_manual_check
        CHECK (source_kind <> 'manual' OR source_container_id IS NULL),
    CONSTRAINT goal_key_results_whole_workspace_check CHECK (
        NOT source_whole_workspace
        OR (source_kind = 'time_hours' AND source_container_id IS NULL)
    ),
    CONSTRAINT goal_key_results_workspace_org_fkey
        FOREIGN KEY (org_id, workspace_id) REFERENCES workspaces (org_id, id) ON DELETE CASCADE,
    CONSTRAINT goal_key_results_goal_org_fkey
        FOREIGN KEY (org_id, goal_id) REFERENCES goals (org_id, id) ON DELETE CASCADE,
    CONSTRAINT goal_key_results_source_container_org_fkey
        FOREIGN KEY (org_id, source_container_id) REFERENCES containers (org_id, id)
        ON DELETE SET NULL (source_container_id)
);
CREATE INDEX goal_key_results_goal_idx ON goal_key_results (org_id, goal_id, sort_order, id);
CREATE INDEX goal_key_results_workspace_idx ON goal_key_results (org_id, workspace_id);
CREATE INDEX goal_key_results_source_idx ON goal_key_results (org_id, source_container_id)
    WHERE source_container_id IS NOT NULL;
ALTER TABLE goal_key_results ENABLE ROW LEVEL SECURITY;
ALTER TABLE goal_key_results FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON goal_key_results USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- The weekly check-ins of a goal: a traffic light, three short lines and the progress
-- the goal had when it was posted, as its poster could read it. Read newest first by
-- keyset (`created_at DESC, id DESC`).
CREATE TABLE goal_checkins (
    id uuid NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    workspace_id uuid NOT NULL,
    goal_id uuid NOT NULL,
    author_id uuid NOT NULL,
    status text NOT NULL,
    progress_percent smallint NOT NULL,
    progress_note text NOT NULL DEFAULT '',
    blockers_note text NOT NULL DEFAULT '',
    next_focus_note text NOT NULL DEFAULT '',
    created_at timestamptz NOT NULL,
    CONSTRAINT goal_checkins_pkey PRIMARY KEY (org_id, id),
    CONSTRAINT goal_checkins_status_check
        CHECK (status IN ('on_track', 'at_risk', 'off_track', 'achieved')),
    CONSTRAINT goal_checkins_progress_check CHECK (progress_percent BETWEEN 0 AND 100),
    CONSTRAINT goal_checkins_notes_check CHECK (
        char_length(progress_note) <= 2000
        AND char_length(blockers_note) <= 2000
        AND char_length(next_focus_note) <= 2000
    ),
    CONSTRAINT goal_checkins_workspace_org_fkey
        FOREIGN KEY (org_id, workspace_id) REFERENCES workspaces (org_id, id) ON DELETE CASCADE,
    CONSTRAINT goal_checkins_goal_org_fkey
        FOREIGN KEY (org_id, goal_id) REFERENCES goals (org_id, id) ON DELETE CASCADE,
    CONSTRAINT goal_checkins_author_id_fkey FOREIGN KEY (author_id) REFERENCES users (id)
);
CREATE INDEX goal_checkins_goal_created_idx
    ON goal_checkins (org_id, goal_id, created_at DESC, id DESC);
CREATE INDEX goal_checkins_workspace_idx ON goal_checkins (org_id, workspace_id);
CREATE INDEX goal_checkins_author_idx ON goal_checkins (author_id);
ALTER TABLE goal_checkins ENABLE ROW LEVEL SECURITY;
ALTER TABLE goal_checkins FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON goal_checkins USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- Daily routines of a workspace: a habit checked off (`check`) or a quantity logged
-- (`metric`) toward `target_value` on `target_days_per_week` days of each ISO week. In a
-- shared workspace every member sees them and logs their own days; in a user's own space
-- they are the owner's. At most 100 are active (`archived_at IS NULL`) per workspace and
-- 500 in all, held by the store under the workspace's row lock.
CREATE TABLE routines (
    id uuid NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    workspace_id uuid NOT NULL,
    created_by uuid,
    title text NOT NULL,
    icon text NOT NULL DEFAULT '',
    color text NOT NULL DEFAULT 'green',
    kind text NOT NULL,
    unit text NOT NULL DEFAULT '',
    target_value double precision NOT NULL DEFAULT 1,
    target_days_per_week smallint NOT NULL DEFAULT 5,
    sort_order integer NOT NULL DEFAULT 0,
    archived_at timestamptz,
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    CONSTRAINT routines_pkey PRIMARY KEY (org_id, id),
    CONSTRAINT routines_title_check CHECK (char_length(title) BETWEEN 1 AND 80),
    CONSTRAINT routines_icon_check CHECK (char_length(icon) <= 16),
    CONSTRAINT routines_color_check CHECK (color IN (
        'green', 'teal', 'blue', 'violet', 'rose', 'amber', 'slate')),
    CONSTRAINT routines_kind_check CHECK (kind IN ('check', 'metric')),
    CONSTRAINT routines_unit_check CHECK (char_length(unit) <= 24),
    CONSTRAINT routines_target_value_check CHECK (target_value > 0 AND target_value <= 1000000),
    CONSTRAINT routines_target_days_check CHECK (target_days_per_week BETWEEN 1 AND 7),
    CONSTRAINT routines_check_target_check CHECK (kind = 'metric' OR target_value = 1),
    CONSTRAINT routines_workspace_org_fkey
        FOREIGN KEY (org_id, workspace_id) REFERENCES workspaces (org_id, id) ON DELETE CASCADE,
    CONSTRAINT routines_created_by_fkey
        FOREIGN KEY (created_by) REFERENCES users (id) ON DELETE SET NULL
);
CREATE INDEX routines_workspace_order_idx
    ON routines (org_id, workspace_id, sort_order, created_at, id);
CREATE INDEX routines_created_by_idx ON routines (created_by) WHERE created_by IS NOT NULL;
ALTER TABLE routines ENABLE ROW LEVEL SECURITY;
ALTER TABLE routines FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON routines USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- One member's day of a routine (`log_date` `YYYY-MM-DD` in their time zone): the value
-- (`1` for a habit checked off) and a short note. A value of 0 is no row: unchecking
-- deletes it. `workspace_id` is the routine's, copied in by the one statement that
-- writes a row. Each member reads and writes only their own; teammates see values,
-- never notes.
CREATE TABLE routine_logs (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    routine_id uuid NOT NULL,
    workspace_id uuid NOT NULL,
    user_id uuid NOT NULL,
    log_date text NOT NULL,
    value double precision NOT NULL,
    note text NOT NULL DEFAULT '',
    updated_at timestamptz NOT NULL,
    CONSTRAINT routine_logs_pkey PRIMARY KEY (org_id, routine_id, user_id, log_date),
    CONSTRAINT routine_logs_date_check CHECK (log_date ~ '^[0-9]{4}-[0-9]{2}-[0-9]{2}$'),
    CONSTRAINT routine_logs_value_check CHECK (value >= 0 AND value <= 1000000),
    CONSTRAINT routine_logs_note_check CHECK (char_length(note) <= 280),
    CONSTRAINT routine_logs_routine_org_fkey
        FOREIGN KEY (org_id, routine_id) REFERENCES routines (org_id, id) ON DELETE CASCADE,
    CONSTRAINT routine_logs_workspace_org_fkey
        FOREIGN KEY (org_id, workspace_id) REFERENCES workspaces (org_id, id) ON DELETE CASCADE,
    CONSTRAINT routine_logs_user_id_fkey
        FOREIGN KEY (user_id) REFERENCES users (id) ON DELETE CASCADE
);
CREATE INDEX routine_logs_workspace_user_date_idx
    ON routine_logs (org_id, workspace_id, user_id, log_date DESC);
CREATE INDEX routine_logs_routine_date_idx
    ON routine_logs (org_id, routine_id, log_date DESC);
CREATE INDEX routine_logs_user_idx ON routine_logs (user_id);
ALTER TABLE routine_logs ENABLE ROW LEVEL SECURITY;
ALTER TABLE routine_logs FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON routine_logs USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- ======================================================================================
-- 5. Files, versions, blobs, upload sessions and WebDAV (RFC 4918, 4331 and 5689); and
-- what holds a blob: the appearances of pages and containers (icons, gradient covers
-- and the covers of blobs, counted), and catalogs.
-- ======================================================================================

-- Per-organization logical storage byte counters (`used_bytes`, `reserved_bytes`),
-- updated inside the same transactions that create or delete files and versions or
-- open, settle, or release upload reservations.
CREATE TABLE org_storage (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    used_bytes bigint NOT NULL DEFAULT 0,
    reserved_bytes bigint NOT NULL DEFAULT 0,
    updated_at timestamptz NOT NULL DEFAULT CURRENT_TIMESTAMP,
    CONSTRAINT org_storage_pkey PRIMARY KEY (org_id),
    CONSTRAINT org_storage_non_negative_check CHECK (used_bytes >= 0 AND reserved_bytes >= 0),
    CONSTRAINT org_storage_org_id_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE
) WITH (fillfactor = 90, autovacuum_vacuum_scale_factor = 0.02, autovacuum_analyze_scale_factor = 0.02);
ALTER TABLE org_storage ENABLE ROW LEVEL SECURITY;
ALTER TABLE org_storage FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON org_storage USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

INSERT INTO org_storage (org_id, used_bytes, reserved_bytes, updated_at)
VALUES ('00000000-0000-7000-8000-00000000a000', 0, 0, CURRENT_TIMESTAMP);

-- Active logical-byte reservations held by in-flight uploads, TUS sessions, WebDAV
-- PUTs, and file copies. Each row matches its share of `org_storage.reserved_bytes` so
-- crashes and timeouts can be reaped cleanly and drift reconciliation stays exact.
CREATE TABLE storage_reservations (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    id uuid NOT NULL,
    bytes bigint NOT NULL,
    created_at timestamptz NOT NULL,
    expires_at timestamptz NOT NULL,
    CONSTRAINT storage_reservations_pkey PRIMARY KEY (org_id, id),
    CONSTRAINT storage_reservations_bytes_check CHECK (bytes >= 0),
    CONSTRAINT storage_reservations_org_id_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE
) WITH (autovacuum_vacuum_scale_factor = 0.02, autovacuum_analyze_scale_factor = 0.02);
CREATE INDEX storage_reservations_expires_at_idx ON storage_reservations (expires_at);
ALTER TABLE storage_reservations ENABLE ROW LEVEL SECURITY;
ALTER TABLE storage_reservations FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON storage_reservations USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- Organization-scoped content-addressed blob catalog. Every stored object is keyed by
-- UUID (`blobs/{blob_id}`), never by digest. `ref_count` is updated under
-- `SELECT ... FOR UPDATE` on `(org_id, sha256)`.
CREATE TABLE blobs (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    blob_id uuid NOT NULL,
    sha256 bytea NOT NULL,
    size bigint NOT NULL,
    ref_count bigint NOT NULL DEFAULT 1,
    created_at timestamptz NOT NULL,
    CONSTRAINT blobs_pkey PRIMARY KEY (org_id, blob_id),
    CONSTRAINT blobs_org_sha256_key UNIQUE (org_id, sha256),
    CONSTRAINT blobs_sha256_len_check CHECK (octet_length(sha256) = 32),
    CONSTRAINT blobs_size_check CHECK (size >= 0),
    CONSTRAINT blobs_ref_count_check CHECK (ref_count >= 0),
    CONSTRAINT blobs_org_id_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE
) WITH (fillfactor = 90, autovacuum_vacuum_scale_factor = 0.02, autovacuum_analyze_scale_factor = 0.02);
ALTER TABLE blobs ENABLE ROW LEVEL SECURITY;
ALTER TABLE blobs FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON blobs USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE loose_objects (
    path text NOT NULL,
    state text NOT NULL,
    created_at timestamptz NOT NULL,
    retry_at timestamptz NOT NULL,
    attempts bigint NOT NULL DEFAULT 0,
    last_attempt_at timestamptz,
    last_error text NOT NULL DEFAULT '',
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    CONSTRAINT loose_objects_pkey PRIMARY KEY (org_id, path),
    CONSTRAINT loose_objects_state_check CHECK (state IN ('writing', 'doomed')),
    CONSTRAINT loose_objects_path_check CHECK (
        path <> ''
        AND path NOT LIKE '/%'
        AND path NOT LIKE '%/'
        AND path NOT LIKE '%//%'
        AND path !~ '(^|/)[.][.]?(/|$)'
        AND strpos(path, chr(92)) = 0)
) WITH (autovacuum_vacuum_scale_factor = 0.02, autovacuum_analyze_scale_factor = 0.02);
CREATE INDEX loose_objects_path_idx ON loose_objects (path);
CREATE INDEX loose_objects_state_retry_at_idx ON loose_objects (state, retry_at);
ALTER TABLE loose_objects ENABLE ROW LEVEL SECURITY;
ALTER TABLE loose_objects FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON loose_objects USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE files (
    id uuid NOT NULL,
    container_id uuid NOT NULL,
    name text NOT NULL,
    original_name text NOT NULL,
    extension text NOT NULL,
    size bigint NOT NULL,
    path text NOT NULL,
    created_at timestamptz NOT NULL,
    updated_at timestamptz,
    unreferenced_at timestamptz,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    version bigint NOT NULL DEFAULT 1,
    created_by uuid,
    search_text text NOT NULL DEFAULT '',
    search_text_extracted boolean NOT NULL DEFAULT false,
    search_text_truncated boolean NOT NULL DEFAULT false,
    search_vector tsvector,
    analyzer_version integer NOT NULL DEFAULT 0,
    blob_id uuid,
    CONSTRAINT files_pkey PRIMARY KEY (id),
    CONSTRAINT files_analyzer_version_check CHECK (analyzer_version >= 0),
    CONSTRAINT files_path_check CHECK (
        path <> ''
        AND path NOT LIKE '/%'
        AND path NOT LIKE '%/'
        AND path NOT LIKE '%//%'
        AND path !~ '(^|/)[.][.]?(/|$)'
        AND strpos(path, chr(92)) = 0),
    CONSTRAINT files_container_id_name_key UNIQUE (container_id, name),
    CONSTRAINT files_org_id_id_key UNIQUE (org_id, id),
    CONSTRAINT files_container_org_fkey
        FOREIGN KEY (org_id, container_id) REFERENCES containers (org_id, id) ON DELETE CASCADE,
    CONSTRAINT files_blob_org_fkey
        FOREIGN KEY (org_id, blob_id) REFERENCES blobs (org_id, blob_id)
);
CREATE INDEX files_blob_id_idx ON files (org_id, blob_id) WHERE blob_id IS NOT NULL;
CREATE INDEX files_created_by_idx ON files (created_by);
CREATE INDEX files_path_idx ON files (path);
CREATE INDEX files_unreferenced_at_idx ON files (unreferenced_at);
-- The workspace search (Wave 26A): the analyzed name and text, the name's trigrams for a
-- typo or a part of it, and the files the index job is still to analyze (version 0,
-- or an older analyzer's).
CREATE INDEX files_search_vector_gin_idx ON files USING gin (org_id, search_vector);
CREATE INDEX files_original_name_trgm_gin_idx ON files USING gin (org_id, original_name gin_trgm_ops);
CREATE INDEX files_analyzer_version_idx ON files (analyzer_version, org_id, id);
ALTER TABLE files ENABLE ROW LEVEL SECURITY;
ALTER TABLE files FORCE ROW LEVEL SECURITY;
CREATE POLICY org_templates ON files FOR SELECT USING (
    org_id = '00000000-0000-7000-8000-00000000a000'
    AND (SELECT NULLIF(current_setting('fvoci.org', true), '')) IS NOT NULL);
CREATE POLICY org_wall ON files USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');


CREATE TABLE file_versions (
    file_id uuid NOT NULL,
    version bigint NOT NULL,
    path text NOT NULL,
    size bigint NOT NULL,
    created_at timestamptz NOT NULL,
    created_by uuid,
    restored_from bigint,
    search_text text,
    search_text_truncated boolean NOT NULL DEFAULT false,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    blob_id uuid,
    CONSTRAINT file_versions_pkey PRIMARY KEY (file_id, org_id, version),
    CONSTRAINT file_versions_path_check CHECK (
        path <> ''
        AND path NOT LIKE '/%'
        AND path NOT LIKE '%/'
        AND path NOT LIKE '%//%'
        AND path !~ '(^|/)[.][.]?(/|$)'
        AND strpos(path, chr(92)) = 0),
    CONSTRAINT file_versions_blob_org_fkey
        FOREIGN KEY (org_id, blob_id) REFERENCES blobs (org_id, blob_id)
);
CREATE INDEX file_versions_blob_id_idx ON file_versions (org_id, blob_id) WHERE blob_id IS NOT NULL;
CREATE INDEX file_versions_created_by_idx ON file_versions (created_by);
CREATE INDEX file_versions_path_idx ON file_versions (path);
ALTER TABLE file_versions ENABLE ROW LEVEL SECURITY;
ALTER TABLE file_versions FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON file_versions USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE file_refs (
    block_id uuid NOT NULL,
    container_id uuid NOT NULL,
    name text NOT NULL,
    in_block boolean NOT NULL DEFAULT true,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    CONSTRAINT file_refs_pkey PRIMARY KEY (block_id, org_id, name)
);
CREATE INDEX file_refs_container_id_name_idx ON file_refs (container_id, name);
ALTER TABLE file_refs ENABLE ROW LEVEL SECURITY;
ALTER TABLE file_refs FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON file_refs USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- A reference to a blob, and its bytes in `org_storage.used_bytes`, counted for a file
-- an import has yet to record (`file_id`). The transaction that records the file takes
-- the row off, and fails if it is gone; the import gives back what it still lists when
-- it fails, and the housekeeping what is still listed at `release_after`.
CREATE TABLE staged_blob_refs (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    file_id uuid NOT NULL,
    blob_id uuid NOT NULL,
    release_after timestamptz NOT NULL,
    CONSTRAINT staged_blob_refs_pkey PRIMARY KEY (org_id, file_id),
    CONSTRAINT staged_blob_refs_org_id_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE,
    CONSTRAINT staged_blob_refs_blob_org_fkey
        FOREIGN KEY (org_id, blob_id) REFERENCES blobs (org_id, blob_id) ON DELETE CASCADE
);
CREATE INDEX staged_blob_refs_blob_idx ON staged_blob_refs (org_id, blob_id);
CREATE INDEX staged_blob_refs_release_after_idx ON staged_blob_refs (release_after);
ALTER TABLE staged_blob_refs ENABLE ROW LEVEL SECURITY;
ALTER TABLE staged_blob_refs FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON staged_blob_refs USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE FUNCTION uploads_target_of_its_organization() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path FROM CURRENT
    AS $$
BEGIN
    -- A row of no organization is refused by its column, which takes no NULL.
    IF NEW.org_id IS NULL THEN
        RETURN NEW;
    END IF;
    IF NEW.purpose = 'import' THEN
        IF NOT EXISTS (
            SELECT 1 FROM workspaces WHERE id = NEW.container_id AND org_id = NEW.org_id
        ) THEN
            RAISE foreign_key_violation USING
                MESSAGE = 'the workspace of an import is not one of its organization';
        END IF;
    ELSIF NEW.purpose = 'dav' THEN
        IF (TG_OP = 'INSERT'
            OR NEW.org_id IS DISTINCT FROM OLD.org_id
            OR NEW.container_id IS DISTINCT FROM OLD.container_id
            OR NEW.purpose IS DISTINCT FROM OLD.purpose)
           AND NOT EXISTS (
            SELECT 1 FROM dav_nodes
            WHERE id = NEW.container_id AND org_id = NEW.org_id
              AND kind = 'collection' AND deleted_at IS NULL
        ) THEN
            RAISE foreign_key_violation USING
                MESSAGE = 'the WebDAV collection of an upload is not one of its organization';
        END IF;
    ELSIF NOT EXISTS (
        SELECT 1 FROM containers WHERE id = NEW.container_id AND org_id = NEW.org_id
    ) THEN
        RAISE foreign_key_violation USING
            MESSAGE = 'the board of an upload is not one of its organization';
    END IF;
    RETURN NEW;
END $$;
REVOKE ALL ON FUNCTION uploads_target_of_its_organization() FROM PUBLIC;

CREATE TABLE uploads (
    id uuid NOT NULL,
    user_id uuid NOT NULL,
    container_id uuid NOT NULL,
    name text NOT NULL,
    size bigint NOT NULL,
    content_type text NOT NULL,
    created_at timestamptz NOT NULL,
    expires_at timestamptz NOT NULL,
    closed_at timestamptz,
    multipart_id text NOT NULL,
    path text NOT NULL DEFAULT '',
    purpose text NOT NULL DEFAULT 'file',
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    upload_offset bigint NOT NULL DEFAULT 0,
    sha256_state bytea,
    blob_id uuid,
    reservation_id uuid,
    part_etags jsonb NOT NULL DEFAULT '[]'::jsonb,
    staged_tail_bytes bigint NOT NULL DEFAULT 0,
    patching boolean NOT NULL DEFAULT false,
    patching_since timestamptz,
    patch_lease uuid,
    tail_lease uuid,
    tail_sha256 bytea,
    completed_file_id text NOT NULL DEFAULT '',
    client_mtime timestamptz,
    CONSTRAINT uploads_pkey PRIMARY KEY (id),
    CONSTRAINT uploads_id_org_id_key UNIQUE (id, org_id),
    CONSTRAINT uploads_purpose_check CHECK (purpose IN ('file', 'import', 'dav')),
    CONSTRAINT uploads_offset_check CHECK (upload_offset >= 0 AND upload_offset <= size),
    CONSTRAINT uploads_staged_tail_check
        CHECK (staged_tail_bytes >= 0 AND staged_tail_bytes < 10485760),
    CONSTRAINT uploads_tail_lease_check CHECK (staged_tail_bytes = 0 OR tail_lease IS NOT NULL),
    CONSTRAINT uploads_tail_sha256_check
        CHECK (tail_sha256 IS NULL OR octet_length(tail_sha256) = 32),
    CONSTRAINT uploads_user_id_fkey
        FOREIGN KEY (user_id) REFERENCES users (id) ON DELETE CASCADE,
    CONSTRAINT uploads_reservation_org_fkey
        FOREIGN KEY (org_id, reservation_id) REFERENCES storage_reservations (org_id, id)
        ON DELETE SET NULL (reservation_id)
);
CREATE INDEX uploads_reservation_id_idx ON uploads (org_id, reservation_id)
    WHERE reservation_id IS NOT NULL;
CREATE INDEX uploads_expires_at_idx ON uploads (expires_at);
CREATE INDEX uploads_path_idx ON uploads (path);
CREATE INDEX uploads_user_id_idx ON uploads (user_id);
CREATE TRIGGER uploads_target_of_its_organization
    BEFORE INSERT OR UPDATE OF container_id, purpose, org_id ON uploads
    FOR EACH ROW EXECUTE FUNCTION uploads_target_of_its_organization();
ALTER TABLE uploads ENABLE ROW LEVEL SECURITY;
ALTER TABLE uploads FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON uploads USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- A file a browser sends to the bucket itself on URLs the server signs, until the server
-- makes it a file (`completed_file_id`) or gives it up. `path` is the fresh key of its
-- object, listed as being written (`loose_objects`) from the start and held while the
-- row is open; closing the row empties it. No URL is signed after `expires_at`, and none
-- is good after `signed_until`. The sweep takes the row from `sweep_after`, and moves a
-- row it fails on further. Like `uploads`, it names its board without a key, so that the
-- board's Trash leaves it alone; a trigger holds the board to the row's organization.
CREATE TABLE signed_uploads (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    id uuid NOT NULL,
    user_id uuid NOT NULL,
    container_id uuid NOT NULL,
    -- The workspace and the kind of the board when the upload was asked for: what a
    -- request must reach to give it up, also once the board is gone.
    workspace_id uuid NOT NULL,
    container_kind text NOT NULL,
    name text NOT NULL,
    size bigint NOT NULL,
    content_type text NOT NULL,
    blob_id uuid NOT NULL,
    path text NOT NULL,
    -- The upload in parts the server opened for a file of more than one part; '' for one
    -- sent whole, and for a longer one until the store has opened its upload.
    multipart_id text NOT NULL DEFAULT '',
    -- The ETags of the parts, in order, that the first commit named; NULL until one begins.
    manifest jsonb,
    reservation_id uuid,
    created_at timestamptz NOT NULL,
    expires_at timestamptz NOT NULL,
    signed_until timestamptz NOT NULL,
    sweep_after timestamptz NOT NULL,
    -- The commit that holds the row, and since when: one at a time.
    commit_lease uuid,
    committing_since timestamptz,
    closed_at timestamptz,
    completed_file_id text NOT NULL DEFAULT '',
    CONSTRAINT signed_uploads_pkey PRIMARY KEY (org_id, id),
    CONSTRAINT signed_uploads_size_check CHECK (size >= 0),
    CONSTRAINT signed_uploads_container_kind_check
        CHECK (container_kind IN ('board', 'wiki', 'diary', 'course', 'trip', 'journal')),
    CONSTRAINT signed_uploads_manifest_check
        CHECK (manifest IS NULL OR jsonb_typeof(manifest) = 'array'),
    CONSTRAINT signed_uploads_content_type_check CHECK (char_length(content_type) <= 255),
    CONSTRAINT signed_uploads_signed_until_check CHECK (signed_until <= expires_at + interval '5 minutes'),
    CONSTRAINT signed_uploads_lease_check CHECK ((commit_lease IS NULL) = (committing_since IS NULL)),
    CONSTRAINT signed_uploads_completed_check CHECK (completed_file_id = '' OR closed_at IS NOT NULL),
    CONSTRAINT signed_uploads_path_check CHECK (
        (closed_at IS NOT NULL AND path = '')
        OR (
            path <> ''
            AND path NOT LIKE '/%'
            AND path NOT LIKE '%/'
            AND path NOT LIKE '%//%'
            AND path !~ '(^|/)[.][.]?(/|$)'
            AND strpos(path, chr(92)) = 0)),
    CONSTRAINT signed_uploads_org_id_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE,
    CONSTRAINT signed_uploads_user_id_fkey
        FOREIGN KEY (user_id) REFERENCES users (id) ON DELETE CASCADE,
    CONSTRAINT signed_uploads_reservation_org_fkey
        FOREIGN KEY (org_id, reservation_id) REFERENCES storage_reservations (org_id, id)
        ON DELETE SET NULL (reservation_id)
) WITH (autovacuum_vacuum_scale_factor = 0.02, autovacuum_analyze_scale_factor = 0.02);
CREATE INDEX signed_uploads_sweep_after_idx ON signed_uploads (sweep_after);
CREATE INDEX signed_uploads_path_idx ON signed_uploads (path);
CREATE INDEX signed_uploads_user_id_idx ON signed_uploads (user_id);
CREATE INDEX signed_uploads_reservation_id_idx
    ON signed_uploads (org_id, reservation_id) WHERE reservation_id IS NOT NULL;
CREATE FUNCTION signed_uploads_target_of_its_organization() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path FROM CURRENT
    AS $$
BEGIN
    IF NOT EXISTS (
        SELECT 1 FROM containers
        WHERE id = NEW.container_id AND org_id = NEW.org_id
          AND workspace_id = NEW.workspace_id AND kind = NEW.container_kind
    ) THEN
        RAISE foreign_key_violation USING
            MESSAGE = 'the board of a signed upload is not one of its organization, workspace and kind';
    END IF;
    RETURN NEW;
END $$;
REVOKE ALL ON FUNCTION signed_uploads_target_of_its_organization() FROM PUBLIC;
CREATE TRIGGER signed_uploads_target_of_its_organization
    BEFORE INSERT OR UPDATE OF container_id, org_id, workspace_id, container_kind ON signed_uploads
    FOR EACH ROW EXECUTE FUNCTION signed_uploads_target_of_its_organization();
ALTER TABLE signed_uploads ENABLE ROW LEVEL SECURITY;
ALTER TABLE signed_uploads FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON signed_uploads USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- Per-user, organization-scoped WebDAV and library-sync device tokens.
-- Stored as raw 32-byte SHA-256 digests and compared in constant time; never accepts
-- browser session cookies on `/dav/**`.
CREATE TABLE dav_tokens (
    id uuid NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    user_id uuid NOT NULL,
    workspace_id uuid,
    name text NOT NULL,
    token_prefix text NOT NULL,
    token_hash bytea NOT NULL,
    scopes jsonb NOT NULL,
    access text NOT NULL DEFAULT 'read_write',
    origin_provider_id uuid,
    origin_provider_revision bigint,
    origin_issuer text,
    origin_subject text,
    created_at timestamptz NOT NULL,
    last_used_at timestamptz,
    expires_at timestamptz,
    revoked_at timestamptz,
    CONSTRAINT dav_tokens_pkey PRIMARY KEY (org_id, id),
    CONSTRAINT dav_tokens_id_key UNIQUE (id),
    CONSTRAINT dav_tokens_hash_key UNIQUE (token_hash),
    CONSTRAINT dav_tokens_hash_len_check CHECK (octet_length(token_hash) = 32),
    CONSTRAINT dav_tokens_name_check CHECK (char_length(btrim(name)) BETWEEN 1 AND 80),
    CONSTRAINT dav_tokens_scopes_check CHECK (
        jsonb_typeof(scopes) = 'array' AND jsonb_array_length(scopes) > 0
        AND scopes <@ '["dav", "library_sync"]'::jsonb),
    CONSTRAINT dav_tokens_access_check CHECK (access IN ('read_only', 'read_write')),
    CONSTRAINT dav_tokens_origin_check CHECK (
        (origin_provider_id IS NULL AND origin_provider_revision IS NULL
            AND origin_issuer IS NULL AND origin_subject IS NULL)
        OR (origin_provider_id IS NOT NULL AND origin_provider_revision IS NOT NULL
            AND origin_issuer IS NOT NULL AND origin_subject IS NOT NULL AND origin_subject <> '')
    ),
    CONSTRAINT dav_tokens_org_id_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE,
    CONSTRAINT dav_tokens_user_id_fkey
        FOREIGN KEY (user_id) REFERENCES users (id) ON DELETE CASCADE,
    CONSTRAINT dav_tokens_workspace_org_fkey
        FOREIGN KEY (org_id, workspace_id) REFERENCES workspaces (org_id, id) ON DELETE CASCADE
);
CREATE INDEX dav_tokens_origin_provider_idx ON dav_tokens (origin_provider_id)
    WHERE origin_provider_id IS NOT NULL;
CREATE INDEX dav_tokens_user_id_idx ON dav_tokens (user_id, created_at DESC);
CREATE INDEX dav_tokens_workspace_idx ON dav_tokens (org_id, workspace_id)
    WHERE workspace_id IS NOT NULL;
ALTER TABLE dav_tokens ENABLE ROW LEVEL SECURITY;
ALTER TABLE dav_tokens FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON dav_tokens USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- Hierarchical WebDAV tree (collections and resources) backed by the organization's
-- content-addressed `blobs` table. Root rows (`parent_id IS NULL`) anchor each member's
-- private personal root and each shared workspace root.
CREATE TABLE dav_nodes (
    id uuid NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    root_kind text NOT NULL,
    owner_id uuid,
    workspace_id uuid,
    parent_id uuid,
    name text NOT NULL,
    kind text NOT NULL,
    blob_id uuid,
    size bigint NOT NULL DEFAULT 0,
    etag text NOT NULL,
    content_type text NOT NULL DEFAULT 'application/octet-stream',
    display_name text,
    is_metadata_hidden boolean NOT NULL DEFAULT false,
    created_by uuid,
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    deleted_at timestamptz,
    deleted_by uuid,
    deletion_id uuid,
    CONSTRAINT dav_nodes_pkey PRIMARY KEY (org_id, id),
    CONSTRAINT dav_nodes_root_kind_check CHECK (
        (root_kind = 'personal' AND owner_id IS NOT NULL AND workspace_id IS NULL)
        OR (root_kind = 'workspace' AND owner_id IS NULL AND workspace_id IS NOT NULL)),
    CONSTRAINT dav_nodes_kind_check CHECK (
        (kind = 'collection' AND blob_id IS NULL AND size = 0)
        OR (kind = 'resource' AND parent_id IS NOT NULL AND blob_id IS NOT NULL AND size >= 0)),
    CONSTRAINT dav_nodes_name_check CHECK (
        (parent_id IS NULL AND name = '')
        OR (parent_id IS NOT NULL AND octet_length(name) BETWEEN 1 AND 255)),
    CONSTRAINT dav_nodes_root_not_deleted_check CHECK (
        parent_id IS NOT NULL OR deleted_at IS NULL),
    CONSTRAINT dav_nodes_deleted_shape_check CHECK (
        (deleted_at IS NULL AND deleted_by IS NULL AND deletion_id IS NULL)
        OR (deleted_at IS NOT NULL AND deletion_id IS NOT NULL)),
    -- `starts_with`, not `LIKE '._%'`: in a pattern `_` is any character, which would
    -- take every dotfile (`.gitignore`, `.env`) for Finder's AppleDouble chatter.
    CONSTRAINT dav_nodes_metadata_hidden_check CHECK (
        is_metadata_hidden = (parent_id IS NOT NULL
            AND (name = '.DS_Store' OR starts_with(name, '._')))),
    CONSTRAINT dav_nodes_etag_check CHECK (char_length(etag) BETWEEN 1 AND 128),
    CONSTRAINT dav_nodes_org_id_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE,
    CONSTRAINT dav_nodes_parent_org_fkey
        FOREIGN KEY (org_id, parent_id) REFERENCES dav_nodes (org_id, id) ON DELETE CASCADE,
    CONSTRAINT dav_nodes_workspace_org_fkey
        FOREIGN KEY (org_id, workspace_id) REFERENCES workspaces (org_id, id) ON DELETE CASCADE,
    CONSTRAINT dav_nodes_blob_org_fkey
        FOREIGN KEY (org_id, blob_id) REFERENCES blobs (org_id, blob_id),
    CONSTRAINT dav_nodes_owner_id_fkey
        FOREIGN KEY (owner_id) REFERENCES users (id) ON DELETE CASCADE,
    CONSTRAINT dav_nodes_created_by_fkey
        FOREIGN KEY (created_by) REFERENCES users (id) ON DELETE SET NULL,
    CONSTRAINT dav_nodes_deleted_by_fkey
        FOREIGN KEY (deleted_by) REFERENCES users (id) ON DELETE SET NULL
);
CREATE UNIQUE INDEX dav_nodes_parent_name_live_key
    ON dav_nodes (org_id, parent_id, name)
    WHERE deleted_at IS NULL;
CREATE INDEX dav_nodes_parent_idx
    ON dav_nodes (org_id, parent_id)
    WHERE parent_id IS NOT NULL;
CREATE UNIQUE INDEX dav_nodes_personal_root_key
    ON dav_nodes (org_id, owner_id)
    WHERE parent_id IS NULL AND root_kind = 'personal';
CREATE UNIQUE INDEX dav_nodes_workspace_root_key
    ON dav_nodes (org_id, workspace_id)
    WHERE parent_id IS NULL AND root_kind = 'workspace';
CREATE INDEX dav_nodes_blob_idx ON dav_nodes (org_id, blob_id) WHERE blob_id IS NOT NULL;
CREATE INDEX dav_nodes_workspace_idx ON dav_nodes (org_id, workspace_id)
    WHERE workspace_id IS NOT NULL;
CREATE INDEX dav_nodes_owner_idx ON dav_nodes (owner_id) WHERE owner_id IS NOT NULL;
CREATE INDEX dav_nodes_created_by_idx ON dav_nodes (created_by) WHERE created_by IS NOT NULL;
CREATE INDEX dav_nodes_deleted_by_idx ON dav_nodes (deleted_by) WHERE deleted_by IS NOT NULL;
CREATE INDEX dav_nodes_deleted_at_idx ON dav_nodes (org_id, deleted_at, id)
    WHERE deleted_at IS NOT NULL;
CREATE INDEX dav_nodes_deletion_id_idx ON dav_nodes (org_id, deletion_id)
    WHERE deletion_id IS NOT NULL;
CREATE INDEX dav_nodes_trash_workspace_idx
    ON dav_nodes (org_id, workspace_id, deleted_at DESC, id DESC)
    WHERE deleted_at IS NOT NULL AND root_kind = 'workspace';
CREATE INDEX dav_nodes_trash_personal_idx
    ON dav_nodes (org_id, owner_id, deleted_at DESC, id DESC)
    WHERE deleted_at IS NOT NULL AND root_kind = 'personal';
ALTER TABLE dav_nodes ENABLE ROW LEVEL SECURITY;
ALTER TABLE dav_nodes FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON dav_nodes USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- Namespaced dead properties on WebDAV nodes (at most 16 KiB per property and 64 KiB
-- total per node, enforced atomically during PROPPATCH and extended MKCOL).
CREATE TABLE dav_props (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    node_id uuid NOT NULL,
    namespace text NOT NULL,
    local_name text NOT NULL,
    value_xml text NOT NULL,
    updated_at timestamptz NOT NULL,
    CONSTRAINT dav_props_pkey PRIMARY KEY (org_id, node_id, namespace, local_name),
    CONSTRAINT dav_props_value_len_check CHECK (octet_length(value_xml) BETWEEN 1 AND 16384),
    CONSTRAINT dav_props_local_name_check CHECK (char_length(local_name) BETWEEN 1 AND 255),
    CONSTRAINT dav_props_org_id_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE,
    CONSTRAINT dav_props_node_org_fkey
        FOREIGN KEY (org_id, node_id) REFERENCES dav_nodes (org_id, id) ON DELETE CASCADE
);
ALTER TABLE dav_props ENABLE ROW LEVEL SECURITY;
ALTER TABLE dav_props FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON dav_props USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- RFC 4918 Class 2 write locks (exclusive and shared, Depth 0 or infinity).
CREATE TABLE dav_locks (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    token uuid NOT NULL,
    node_id uuid NOT NULL,
    owner_user_id uuid NOT NULL,
    scope text NOT NULL,
    depth text NOT NULL,
    owner_xml text,
    timeout_secs integer NOT NULL,
    created_at timestamptz NOT NULL,
    expires_at timestamptz NOT NULL,
    CONSTRAINT dav_locks_pkey PRIMARY KEY (org_id, token),
    CONSTRAINT dav_locks_scope_check CHECK (scope IN ('exclusive', 'shared')),
    CONSTRAINT dav_locks_depth_check CHECK (depth IN ('0', 'infinity')),
    CONSTRAINT dav_locks_owner_xml_len_check
        CHECK (owner_xml IS NULL OR octet_length(owner_xml) BETWEEN 1 AND 16384),
    CONSTRAINT dav_locks_timeout_check CHECK (timeout_secs BETWEEN 1 AND 86400),
    CONSTRAINT dav_locks_org_id_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE,
    CONSTRAINT dav_locks_node_org_fkey
        FOREIGN KEY (org_id, node_id) REFERENCES dav_nodes (org_id, id) ON DELETE CASCADE,
    CONSTRAINT dav_locks_owner_user_fkey
        FOREIGN KEY (owner_user_id) REFERENCES users (id) ON DELETE CASCADE
) WITH (autovacuum_vacuum_scale_factor = 0.02, autovacuum_analyze_scale_factor = 0.02);
CREATE INDEX dav_locks_node_idx ON dav_locks (org_id, node_id, expires_at);
CREATE INDEX dav_locks_expires_at_idx ON dav_locks (expires_at);
CREATE INDEX dav_locks_owner_user_idx ON dav_locks (owner_user_id);
ALTER TABLE dav_locks ENABLE ROW LEVEL SECURITY;
ALTER TABLE dav_locks FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON dav_locks USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- A node that leaves the space of a library item that names it, or is renamed to Finder
-- metadata, backs that item no more: the link is cleared and the item stays.
CREATE FUNCTION dav_nodes_release_library_items() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path FROM CURRENT
    AS $$
BEGIN
    UPDATE library_items AS li SET dav_node_id = NULL
    WHERE li.org_id = NEW.org_id AND li.dav_node_id = NEW.id
      AND (NEW.is_metadata_hidden
        OR NOT ((li.visibility = 'owner' AND NEW.root_kind = 'personal'
                 AND NEW.owner_id = li.owner_id)
             OR (li.visibility = 'workspace' AND NEW.root_kind = 'workspace'
                 AND NEW.workspace_id = li.workspace_id)));
    RETURN NULL;
END $$;
REVOKE ALL ON FUNCTION dav_nodes_release_library_items() FROM PUBLIC;
CREATE TRIGGER dav_nodes_release_library_items
    AFTER UPDATE OF root_kind, owner_id, workspace_id, is_metadata_hidden ON dav_nodes
    FOR EACH ROW EXECUTE FUNCTION dav_nodes_release_library_items();

CREATE TABLE page_appearances (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    target_kind text NOT NULL,
    target_id uuid NOT NULL,
    workspace_id uuid NOT NULL,
    icon text,
    cover_kind text NOT NULL DEFAULT 'none',
    cover_preset text,
    cover_blob_id uuid,
    cover_size bigint NOT NULL DEFAULT 0,
    cover_mime text,
    cover_position smallint NOT NULL DEFAULT 50,
    updated_at timestamptz NOT NULL,
    CONSTRAINT page_appearances_pkey PRIMARY KEY (org_id, target_kind, target_id),
    CONSTRAINT page_appearances_target_kind_check CHECK (target_kind IN ('container', 'block')),
    CONSTRAINT page_appearances_icon_check
        CHECK (icon IS NULL OR (char_length(icon) BETWEEN 1 AND 32)),
    CONSTRAINT page_appearances_cover_kind_check
        CHECK (cover_kind IN ('none', 'gradient', 'blob')),
    CONSTRAINT page_appearances_cover_preset_check CHECK (
        cover_preset IS NULL
        OR cover_preset IN (
            'slate', 'sand', 'sunset', 'amber', 'sage',
            'forest', 'ocean', 'indigo', 'plum', 'rose'
        )
    ),
    CONSTRAINT page_appearances_cover_mime_check CHECK (
        cover_mime IS NULL
        OR cover_mime IN (
            'image/png', 'image/jpeg', 'image/webp', 'image/gif', 'image/avif'
        )
    ),
    CONSTRAINT page_appearances_cover_shape_check CHECK (
        (cover_kind = 'none'
            AND cover_preset IS NULL
            AND cover_blob_id IS NULL
            AND cover_size = 0
            AND cover_mime IS NULL)
        OR (cover_kind = 'gradient'
            AND cover_preset IS NOT NULL
            AND cover_blob_id IS NULL
            AND cover_size = 0
            AND cover_mime IS NULL)
        OR (cover_kind = 'blob'
            AND cover_preset IS NULL
            AND cover_blob_id IS NOT NULL
            AND cover_size BETWEEN 1 AND 5242880
            AND cover_mime IS NOT NULL)
    ),
    CONSTRAINT page_appearances_cover_position_check
        CHECK (cover_position BETWEEN 0 AND 100),
    CONSTRAINT page_appearances_org_id_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE,
    CONSTRAINT page_appearances_workspace_org_fkey
        FOREIGN KEY (org_id, workspace_id) REFERENCES workspaces (org_id, id) ON DELETE CASCADE,
    CONSTRAINT page_appearances_cover_blob_fkey
        FOREIGN KEY (org_id, cover_blob_id) REFERENCES blobs (org_id, blob_id)
);
CREATE INDEX page_appearances_workspace_idx ON page_appearances (org_id, workspace_id);
CREATE INDEX page_appearances_cover_blob_idx
    ON page_appearances (org_id, cover_blob_id)
    WHERE cover_blob_id IS NOT NULL;
ALTER TABLE page_appearances ENABLE ROW LEVEL SECURITY;
ALTER TABLE page_appearances FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON page_appearances USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- Taste and place catalogs of a workspace (`/w/{workspaceId}/catalog`): a team's or one
-- person's collections of restaurants, cafes, books, films and exhibitions. Each entry has
-- a half-star rating (`rating_half` 1..=10 is 0.5..=5.0), a one-line review, an optional
-- place and an optional cover photo, a counted reference of `blobs`: whatever removes an
-- entry, or its cover, gives the reference back (the store never lets a cascade do it).
CREATE TABLE catalogs (
    id uuid NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    workspace_id uuid NOT NULL,
    created_by uuid NOT NULL,
    title text NOT NULL,
    icon text NOT NULL DEFAULT '',
    category text NOT NULL,
    description text NOT NULL DEFAULT '',
    sort_order bigint NOT NULL DEFAULT 0,
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    CONSTRAINT catalogs_pkey PRIMARY KEY (org_id, id),
    CONSTRAINT catalogs_title_check CHECK (char_length(title) BETWEEN 1 AND 100),
    CONSTRAINT catalogs_icon_check CHECK (char_length(icon) <= 16),
    CONSTRAINT catalogs_category_check
        CHECK (category IN ('dining', 'cafe_drink', 'book', 'film', 'exhibition', 'other')),
    CONSTRAINT catalogs_description_check CHECK (char_length(description) <= 1000),
    CONSTRAINT catalogs_workspace_org_fkey
        FOREIGN KEY (org_id, workspace_id) REFERENCES workspaces (org_id, id) ON DELETE CASCADE,
    CONSTRAINT catalogs_created_by_fkey FOREIGN KEY (created_by) REFERENCES users (id)
);
CREATE INDEX catalogs_workspace_idx ON catalogs (workspace_id, sort_order, created_at, id);
CREATE INDEX catalogs_created_by_idx ON catalogs (created_by);
ALTER TABLE catalogs ENABLE ROW LEVEL SECURITY;
ALTER TABLE catalogs FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON catalogs USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE catalog_entries (
    id uuid NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    workspace_id uuid NOT NULL,
    catalog_id uuid NOT NULL,
    created_by uuid NOT NULL,
    title text NOT NULL,
    subtitle text NOT NULL DEFAULT '',
    rating_half smallint,
    one_liner text NOT NULL DEFAULT '',
    notes text NOT NULL DEFAULT '',
    experienced_on text NOT NULL DEFAULT '',
    tags_json jsonb NOT NULL DEFAULT '[]',
    cover_blob_id uuid,
    cover_content_type text,
    place_name text NOT NULL DEFAULT '',
    region text NOT NULL DEFAULT '',
    formatted_address text NOT NULL DEFAULT '',
    maps_url text NOT NULL DEFAULT '',
    lat double precision,
    lng double precision,
    country_code text,
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    CONSTRAINT catalog_entries_pkey PRIMARY KEY (org_id, id),
    CONSTRAINT catalog_entries_title_check CHECK (char_length(title) BETWEEN 1 AND 200),
    CONSTRAINT catalog_entries_subtitle_check CHECK (char_length(subtitle) <= 200),
    CONSTRAINT catalog_entries_rating_half_check
        CHECK (rating_half IS NULL OR (rating_half >= 1 AND rating_half <= 10)),
    CONSTRAINT catalog_entries_one_liner_check CHECK (char_length(one_liner) <= 300),
    CONSTRAINT catalog_entries_notes_check CHECK (char_length(notes) <= 10000),
    CONSTRAINT catalog_entries_experienced_on_check
        CHECK (experienced_on = '' OR experienced_on ~ '^[0-9]{4}-[0-9]{2}-[0-9]{2}$'),
    CONSTRAINT catalog_entries_tags_check
        CHECK (jsonb_typeof(tags_json) = 'array' AND jsonb_array_length(tags_json) <= 10),
    CONSTRAINT catalog_entries_cover_pair_check
        CHECK ((cover_blob_id IS NULL) = (cover_content_type IS NULL)),
    CONSTRAINT catalog_entries_cover_type_check CHECK (cover_content_type IS NULL
        OR cover_content_type IN ('image/jpeg', 'image/png', 'image/webp', 'image/gif', 'image/avif')),
    CONSTRAINT catalog_entries_place_check CHECK (
        char_length(place_name) <= 200 AND char_length(region) <= 100
        AND char_length(formatted_address) <= 500 AND char_length(maps_url) <= 2048),
    CONSTRAINT catalog_entries_lat_check CHECK (lat IS NULL OR (lat >= -90 AND lat <= 90)),
    CONSTRAINT catalog_entries_lng_check CHECK (lng IS NULL OR (lng >= -180 AND lng <= 180)),
    CONSTRAINT catalog_entries_coords_pair_check CHECK ((lat IS NULL) = (lng IS NULL)),
    CONSTRAINT catalog_entries_country_code_check
        CHECK (country_code IS NULL OR country_code ~ '^[A-Z]{2}$'),
    CONSTRAINT catalog_entries_workspace_org_fkey
        FOREIGN KEY (org_id, workspace_id) REFERENCES workspaces (org_id, id) ON DELETE CASCADE,
    CONSTRAINT catalog_entries_catalog_org_fkey
        FOREIGN KEY (org_id, catalog_id) REFERENCES catalogs (org_id, id) ON DELETE CASCADE,
    CONSTRAINT catalog_entries_cover_org_fkey
        FOREIGN KEY (org_id, cover_blob_id) REFERENCES blobs (org_id, blob_id),
    CONSTRAINT catalog_entries_created_by_fkey FOREIGN KEY (created_by) REFERENCES users (id)
);
-- The keyset pages of a catalog and of every catalog of a workspace, newest first. A
-- catalog is named by its organization too: the first serves the key to `catalogs`.
CREATE INDEX catalog_entries_catalog_keyset_idx
    ON catalog_entries (org_id, catalog_id, experienced_on DESC, created_at DESC, id DESC);
CREATE INDEX catalog_entries_workspace_keyset_idx
    ON catalog_entries (workspace_id, experienced_on DESC, created_at DESC, id DESC);
CREATE INDEX catalog_entries_placed_idx
    ON catalog_entries (workspace_id, lat, lng) WHERE lat IS NOT NULL;
CREATE INDEX catalog_entries_cover_idx
    ON catalog_entries (org_id, cover_blob_id) WHERE cover_blob_id IS NOT NULL;
CREATE INDEX catalog_entries_created_by_idx ON catalog_entries (created_by);
ALTER TABLE catalog_entries ENABLE ROW LEVEL SECURITY;
ALTER TABLE catalog_entries FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON catalog_entries USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- ======================================================================================
-- 6. Wiki revisions, ELN seals and sign-offs, and templates.
-- ======================================================================================

CREATE TABLE body_versions (
    block_id uuid NOT NULL,
    version bigint NOT NULL,
    body jsonb,
    body_digest bytea NOT NULL,
    files jsonb NOT NULL,
    kept_at timestamptz NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    cause text NOT NULL DEFAULT 'auto',
    body_bytes bigint NOT NULL DEFAULT 0,
    actor_token_id uuid,
    actor_token_name text,
    CONSTRAINT body_versions_pkey PRIMARY KEY (block_id, org_id, version),
    CONSTRAINT body_versions_body_bytes_check CHECK (body_bytes >= 0),
    CONSTRAINT body_versions_cause_check CHECK (cause IN (
        'auto', 'manual', 'restored', 'agent'))
);
ALTER TABLE body_versions ENABLE ROW LEVEL SECURITY;
ALTER TABLE body_versions FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON body_versions USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE body_version_editors (
    block_id uuid NOT NULL,
    version bigint NOT NULL,
    user_id uuid NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    CONSTRAINT body_version_editors_pkey PRIMARY KEY (block_id, org_id, version, user_id)
);
CREATE INDEX body_version_editors_user_id_idx ON body_version_editors (user_id);
ALTER TABLE body_version_editors ENABLE ROW LEVEL SECURITY;
ALTER TABLE body_version_editors FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON body_version_editors USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE wiki_revision_seals (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    id uuid NOT NULL,
    wiki_id uuid NOT NULL,
    block_id uuid NOT NULL,
    version bigint NOT NULL,
    content_sha256 text NOT NULL,
    attachments jsonb NOT NULL DEFAULT '[]'::jsonb,
    sealed_by uuid NOT NULL,
    sealed_at timestamptz NOT NULL,
    note text NOT NULL DEFAULT '',
    CONSTRAINT wiki_revision_seals_pkey PRIMARY KEY (org_id, id),
    CONSTRAINT wiki_revision_seals_block_version_key UNIQUE (org_id, block_id, version),
    CONSTRAINT wiki_revision_seals_sha256_check CHECK (content_sha256 ~ '^[0-9a-f]{64}$'),
    CONSTRAINT wiki_revision_seals_note_len_check CHECK (char_length(note) <= 500),
    CONSTRAINT wiki_revision_seals_org_id_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE,
    CONSTRAINT wiki_revision_seals_sealed_by_fkey
        FOREIGN KEY (sealed_by) REFERENCES users (id) ON DELETE RESTRICT
);
CREATE INDEX wiki_revision_seals_sealed_by_idx
    ON wiki_revision_seals (sealed_by);
CREATE TRIGGER wiki_revision_seals_are_kept
    BEFORE UPDATE OR DELETE ON wiki_revision_seals
    FOR EACH ROW EXECUTE FUNCTION wiki_revision_seals_are_kept();
ALTER TABLE wiki_revision_seals ENABLE ROW LEVEL SECURITY;
ALTER TABLE wiki_revision_seals FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON wiki_revision_seals USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- The file versions a seal names, a row each. Every write of a file's versions asks
-- whether a version it would prune is sealed, by equality on the primary key: behind
-- the wall an index serves only a leakproof operator, and no operator of jsonb is one,
-- so the seal's own `attachments` cannot answer it without reading every seal.
CREATE TABLE wiki_revision_seal_files (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    seal_id uuid NOT NULL,
    file_id uuid NOT NULL,
    file_version bigint NOT NULL,
    CONSTRAINT wiki_revision_seal_files_pkey
        PRIMARY KEY (org_id, file_id, file_version, seal_id),
    CONSTRAINT wiki_revision_seal_files_seal_org_fkey
        FOREIGN KEY (org_id, seal_id) REFERENCES wiki_revision_seals (org_id, id)
        ON DELETE CASCADE
);
CREATE INDEX wiki_revision_seal_files_seal_idx
    ON wiki_revision_seal_files (org_id, seal_id);
CREATE TRIGGER wiki_revision_seal_files_are_kept
    BEFORE UPDATE OR DELETE ON wiki_revision_seal_files
    FOR EACH ROW EXECUTE FUNCTION wiki_revision_seals_are_kept();
ALTER TABLE wiki_revision_seal_files ENABLE ROW LEVEL SECURITY;
ALTER TABLE wiki_revision_seal_files FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON wiki_revision_seal_files USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE FUNCTION wiki_revision_seal_signoffs_are_kept() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path FROM CURRENT
    AS $$
BEGIN
    IF TG_OP = 'DELETE'
       AND NOT EXISTS (SELECT 1 FROM organizations WHERE id = OLD.org_id) THEN
        RETURN OLD;
    END IF;
    RAISE EXCEPTION 'a wiki revision seal counter-sign record is immutable and cannot be changed or removed'
        USING ERRCODE = 'restrict_violation';
END $$;
REVOKE ALL ON FUNCTION wiki_revision_seal_signoffs_are_kept() FROM PUBLIC;

CREATE TABLE wiki_revision_seal_signoffs (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    id uuid NOT NULL,
    seal_id uuid NOT NULL,
    reviewer_id uuid NOT NULL,
    signed_at timestamptz NOT NULL,
    note text NOT NULL DEFAULT '',
    CONSTRAINT wiki_revision_seal_signoffs_pkey PRIMARY KEY (org_id, id),
    CONSTRAINT wiki_revision_seal_signoffs_seal_reviewer_key
        UNIQUE (org_id, seal_id, reviewer_id),
    CONSTRAINT wiki_revision_seal_signoffs_note_len_check CHECK (char_length(note) <= 500),
    CONSTRAINT wiki_revision_seal_signoffs_org_id_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE,
    CONSTRAINT wiki_revision_seal_signoffs_seal_org_fkey
        FOREIGN KEY (org_id, seal_id) REFERENCES wiki_revision_seals (org_id, id)
        ON DELETE CASCADE,
    CONSTRAINT wiki_revision_seal_signoffs_reviewer_id_fkey
        FOREIGN KEY (reviewer_id) REFERENCES users (id) ON DELETE RESTRICT
);
CREATE INDEX wiki_revision_seal_signoffs_seal_idx
    ON wiki_revision_seal_signoffs (org_id, seal_id, signed_at);
CREATE INDEX wiki_revision_seal_signoffs_reviewer_idx
    ON wiki_revision_seal_signoffs (reviewer_id);
CREATE TRIGGER wiki_revision_seal_signoffs_are_kept
    BEFORE UPDATE OR DELETE ON wiki_revision_seal_signoffs
    FOR EACH ROW EXECUTE FUNCTION wiki_revision_seal_signoffs_are_kept();
ALTER TABLE wiki_revision_seal_signoffs ENABLE ROW LEVEL SECURITY;
ALTER TABLE wiki_revision_seal_signoffs FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON wiki_revision_seal_signoffs USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- A database card template belongs to a non-template board in the same workspace: never
-- to a diary, wiki, course, trip, or board template.
CREATE FUNCTION board_card_templates_of_boards() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path FROM CURRENT
    AS $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM containers AS c
                   WHERE c.id = NEW.board_id AND c.org_id = NEW.org_id
                     AND c.workspace_id = NEW.workspace_id
                     AND c.kind = 'board' AND NOT c.is_template) THEN
        RAISE EXCEPTION 'a card template belongs to a non-template board in the same workspace'
            USING ERRCODE = 'restrict_violation';
    END IF;
    RETURN NEW;
END $$;
REVOKE ALL ON FUNCTION board_card_templates_of_boards() FROM PUBLIC;

-- Reusable database card templates on a board, with optional scheduled recurring card
-- creation (`next_run_at`). Bounded to 30 templates per board by the store and never
-- allowed on diaries, wikis, courses, trips, or board templates.
CREATE TABLE board_card_templates (
    id uuid NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    workspace_id uuid NOT NULL,
    board_id uuid NOT NULL,
    name text NOT NULL,
    icon text NOT NULL DEFAULT '',
    title_pattern text NOT NULL DEFAULT '',
    default_properties jsonb NOT NULL DEFAULT '{}',
    body_markdown text NOT NULL DEFAULT '',
    is_default boolean NOT NULL DEFAULT false,
    recurrence_kind text,
    recurrence_day smallint,
    recurrence_time text,
    recurrence_tz text,
    next_run_at timestamptz,
    created_by uuid,
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    skipped_at timestamptz,
    skip_reason text,
    CONSTRAINT board_card_templates_pkey PRIMARY KEY (org_id, id),
    CONSTRAINT board_card_templates_name_check CHECK (char_length(name) BETWEEN 1 AND 120),
    CONSTRAINT board_card_templates_icon_check CHECK (char_length(icon) <= 32),
    CONSTRAINT board_card_templates_title_pattern_check
        CHECK (char_length(title_pattern) <= 200),
    CONSTRAINT board_card_templates_default_properties_check
        CHECK (jsonb_typeof(default_properties) = 'object'),
    CONSTRAINT board_card_templates_body_markdown_check
        CHECK (octet_length(body_markdown) <= 65536),
    CONSTRAINT board_card_templates_recurrence_kind_check
        CHECK (recurrence_kind IS NULL OR recurrence_kind IN ('daily', 'weekly', 'monthly')),
    CONSTRAINT board_card_templates_recurrence_day_check CHECK (
        (recurrence_kind IS NULL AND recurrence_day IS NULL)
        OR (recurrence_kind = 'daily' AND recurrence_day IS NULL)
        OR (recurrence_kind = 'weekly' AND recurrence_day BETWEEN 1 AND 7)
        OR (recurrence_kind = 'monthly' AND recurrence_day BETWEEN 1 AND 31)
    ),
    CONSTRAINT board_card_templates_recurrence_time_check CHECK (
        (recurrence_kind IS NULL AND recurrence_time IS NULL)
        OR (recurrence_kind IS NOT NULL AND recurrence_time ~ '^([01][0-9]|2[0-3]):[0-5][0-9]$')
    ),
    CONSTRAINT board_card_templates_recurrence_tz_check CHECK (
        (recurrence_kind IS NULL AND recurrence_tz IS NULL)
        OR (recurrence_kind IS NOT NULL AND char_length(recurrence_tz) BETWEEN 1 AND 64)
    ),
    CONSTRAINT board_card_templates_next_run_at_check CHECK (
        (recurrence_kind IS NULL AND next_run_at IS NULL)
        OR (recurrence_kind IS NOT NULL AND next_run_at IS NOT NULL)
    ),
    CONSTRAINT board_card_templates_skip_check CHECK (
        (skipped_at IS NULL) = (skip_reason IS NULL) AND char_length(skip_reason) <= 300
    ),
    CONSTRAINT board_card_templates_board_org_fkey
        FOREIGN KEY (org_id, board_id) REFERENCES containers (org_id, id) ON DELETE CASCADE,
    CONSTRAINT board_card_templates_workspace_org_fkey
        FOREIGN KEY (org_id, workspace_id) REFERENCES workspaces (org_id, id) ON DELETE CASCADE,
    CONSTRAINT board_card_templates_created_by_fkey
        FOREIGN KEY (created_by) REFERENCES users (id) ON DELETE SET NULL
);
CREATE INDEX board_card_templates_board_id_idx
    ON board_card_templates (org_id, board_id, created_at, id);
CREATE INDEX board_card_templates_workspace_id_idx
    ON board_card_templates (org_id, workspace_id);
CREATE INDEX board_card_templates_created_by_idx ON board_card_templates (created_by)
    WHERE created_by IS NOT NULL;
CREATE UNIQUE INDEX board_card_templates_one_default_idx
    ON board_card_templates (org_id, board_id) WHERE is_default;
CREATE INDEX board_card_templates_next_run_at_idx
    ON board_card_templates (next_run_at) WHERE next_run_at IS NOT NULL;
CREATE TRIGGER board_card_templates_of_boards
    BEFORE INSERT OR UPDATE OF org_id, workspace_id, board_id ON board_card_templates
    FOR EACH ROW EXECUTE FUNCTION board_card_templates_of_boards();
ALTER TABLE board_card_templates ENABLE ROW LEVEL SECURITY;
ALTER TABLE board_card_templates FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON board_card_templates USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- ======================================================================================
-- 7. Library items, pages, lexical search and vectors, citations and annotations. The
-- search runs on PostgreSQL alone, with no search server: the vectors of what it
-- finds (pgvector `halfvec(1024)`) are joined to the lexical ranking by reciprocal
-- rank fusion in the server (`search::fuse`).
-- ======================================================================================

-- The file of a library item is a resource of the item's own space: of its owner's
-- personal root for an item of its owner, of the workspace's root for an item shared
-- with a workspace. A Finder AppleDouble (`._*`) or `.DS_Store` node never backs one.
CREATE FUNCTION library_items_check_dav_node() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path FROM CURRENT
    AS $$
BEGIN
    IF NEW.dav_node_id IS NOT NULL AND NOT EXISTS (
        SELECT 1 FROM dav_nodes AS n
        WHERE n.org_id = NEW.org_id AND n.id = NEW.dav_node_id
          AND n.deleted_at IS NULL
          AND n.kind = 'resource' AND NOT n.is_metadata_hidden
          AND ((NEW.visibility = 'owner' AND n.root_kind = 'personal'
                AND n.owner_id = NEW.owner_id)
            OR (NEW.visibility = 'workspace' AND n.root_kind = 'workspace'
                AND n.workspace_id = NEW.workspace_id))
    ) THEN
        RAISE EXCEPTION 'the file of a library item is a resource of its own space'
            USING ERRCODE = 'check_violation';
    END IF;
    RETURN NEW;
END $$;
REVOKE ALL ON FUNCTION library_items_check_dav_node() FROM PUBLIC;

-- A member's bibliographic items, as a Zotero library holds them: an item key is unique
-- within its library (`users/<id>` or `groups/<id>`), so the key names the library too.
-- The item is its owner's, or shared with a workspace of the organization; its file,
-- if any, is a WebDAV resource of that space (`library_items_check_dav_node`).
CREATE TABLE library_items (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    owner_id uuid NOT NULL,
    library_id text NOT NULL,
    item_key text NOT NULL,
    visibility text NOT NULL DEFAULT 'owner',
    workspace_id uuid,
    title text,
    authors jsonb,
    year integer,
    doi text,
    venue text,
    citekey text,
    dav_node_id uuid,
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    -- Where an item's key came from: 'source' only for the key a bibliography's entry gave
    -- (BibTeX's key, RIS's `ID` or `LB`, EndNote's `%F`), stored as given; 'generated' for
    -- any other: made from the work's author, year and title, settled to another
    -- candidate, or written by one that does not say. An import matches an item by its key
    -- only when both keys are their sources', as two works may generate one key.
    citekey_origin text NOT NULL DEFAULT 'generated',
    CONSTRAINT library_items_pkey PRIMARY KEY (org_id, owner_id, library_id, item_key),
    CONSTRAINT library_items_library_check
        CHECK (library_id ~ '^(users|groups)/[1-9][0-9]{0,18}$'),
    CONSTRAINT library_items_key_check CHECK (item_key ~ '^[A-Z0-9]{8}$'),
    CONSTRAINT library_items_visibility_check CHECK (
        (visibility = 'owner' AND workspace_id IS NULL)
        OR (visibility = 'workspace' AND workspace_id IS NOT NULL)),
    CONSTRAINT library_items_authors_check CHECK (
        authors IS NULL OR (jsonb_typeof(authors) = 'array' AND jsonb_array_length(authors) <= 500)),
    CONSTRAINT library_items_text_len_check CHECK (
        (title IS NULL OR char_length(title) <= 2000)
        AND (doi IS NULL OR char_length(doi) <= 256)
        AND (venue IS NULL OR char_length(venue) <= 1000)
        AND (citekey IS NULL OR char_length(citekey) <= 256)),
    CONSTRAINT library_items_year_check CHECK (year IS NULL OR year BETWEEN 0 AND 9999),
    -- A citation key is what `\cite{…}`, `@article{…,` and `[@…]` take verbatim: ASCII
    -- letters, digits and `_`, with `:` `.` `+` `-` inside it, at most 100 characters.
    CONSTRAINT library_items_citekey_check CHECK (
        citekey IS NULL OR (char_length(citekey) <= 100
            AND citekey ~ '^[A-Za-z0-9_]([A-Za-z0-9_:.+-]*[A-Za-z0-9_])?$')),
    CONSTRAINT library_items_citekey_origin_check CHECK (
        citekey_origin = 'generated' OR (citekey_origin = 'source' AND citekey IS NOT NULL)),
    CONSTRAINT library_items_org_id_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE,
    CONSTRAINT library_items_owner_id_fkey
        FOREIGN KEY (owner_id) REFERENCES users (id) ON DELETE CASCADE,
    CONSTRAINT library_items_workspace_org_fkey
        FOREIGN KEY (org_id, workspace_id) REFERENCES workspaces (org_id, id) ON DELETE CASCADE,
    CONSTRAINT library_items_dav_node_org_fkey
        FOREIGN KEY (org_id, dav_node_id) REFERENCES dav_nodes (org_id, id)
        ON DELETE SET NULL (dav_node_id)
);
CREATE INDEX library_items_owner_idx ON library_items (owner_id, updated_at DESC);
CREATE INDEX library_items_workspace_idx ON library_items (org_id, workspace_id, updated_at DESC)
    WHERE workspace_id IS NOT NULL;
CREATE INDEX library_items_dav_node_idx ON library_items (org_id, dav_node_id)
    WHERE dav_node_id IS NOT NULL;
CREATE TRIGGER library_items_dav_node_of_its_space
    BEFORE INSERT OR UPDATE OF org_id, owner_id, visibility, workspace_id, dav_node_id
    ON library_items
    FOR EACH ROW EXECUTE FUNCTION library_items_check_dav_node();
ALTER TABLE library_items ENABLE ROW LEVEL SECURITY;
ALTER TABLE library_items FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON library_items USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- One member's keys of library items differ in more than case, as BibTeX reads
-- `Kim2026` and `kim2026` as one (the store gives `-b`, `-c`… to a key taken,
-- `fvoci_store::paper::citekeys`).
CREATE UNIQUE INDEX library_items_owner_citekey_key
    ON library_items (org_id, owner_id, lower(citekey)) WHERE citekey IS NOT NULL;
-- The items shared into one workspace differ in their keys too, so that `[@key]` names one
-- paper for everyone who reads the workspace: a share whose key is taken there is given
-- the next free one, under the workspace's turn.
CREATE UNIQUE INDEX library_items_workspace_citekey_key
    ON library_items (org_id, workspace_id, lower(citekey))
    WHERE visibility = 'workspace' AND citekey IS NOT NULL;

CREATE TABLE library_item_sync (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    owner_id uuid NOT NULL,
    library_id text NOT NULL,
    item_key text NOT NULL,
    item_version bigint NOT NULL DEFAULT 0,
    attachment_key text,
    collections jsonb NOT NULL DEFAULT '[]'::jsonb,
    tags jsonb NOT NULL DEFAULT '[]'::jsonb,
    updated_at timestamptz NOT NULL,
    CONSTRAINT library_item_sync_pkey PRIMARY KEY (org_id, owner_id, library_id, item_key),
    CONSTRAINT library_item_sync_library_check
        CHECK (library_id ~ '^(users|groups)/[1-9][0-9]{0,18}$'),
    CONSTRAINT library_item_sync_key_check CHECK (item_key ~ '^[A-Z0-9]{8}$'),
    CONSTRAINT library_item_sync_version_check CHECK (item_version >= 0),
    CONSTRAINT library_item_sync_attachment_key_check
        CHECK (attachment_key IS NULL OR attachment_key ~ '^[A-Z0-9]{8}$'),
    CONSTRAINT library_item_sync_collections_check
        CHECK (jsonb_typeof(collections) = 'array' AND jsonb_array_length(collections) <= 100),
    CONSTRAINT library_item_sync_tags_check
        CHECK (jsonb_typeof(tags) = 'array' AND jsonb_array_length(tags) <= 200),
    CONSTRAINT library_item_sync_org_id_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE,
    CONSTRAINT library_item_sync_owner_id_fkey
        FOREIGN KEY (owner_id) REFERENCES users (id) ON DELETE CASCADE,
    CONSTRAINT library_item_sync_item_org_fkey
        FOREIGN KEY (org_id, owner_id, library_id, item_key)
        REFERENCES library_items (org_id, owner_id, library_id, item_key) ON DELETE CASCADE
);
CREATE INDEX library_item_sync_owner_idx ON library_item_sync (owner_id);
CREATE INDEX library_item_sync_attachment_idx
    ON library_item_sync (org_id, owner_id, library_id, attachment_key)
    WHERE attachment_key IS NOT NULL;
ALTER TABLE library_item_sync ENABLE ROW LEVEL SECURITY;
ALTER TABLE library_item_sync FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON library_item_sync USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- Zotero library incremental sync cursor, companion sync metadata, and PDF annotations.
-- Bibliographic columns remain in `library_items` (owned by 25A); these tables hold the
-- monotonic per-library sync cursor, parent/attachment key pairing, collections/tags, and
-- owner-private annotations that follow their parent item's visibility behind `org_wall`.
CREATE TABLE library_sync_cursors (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    owner_id uuid NOT NULL,
    library_id text NOT NULL,
    cursor_version bigint NOT NULL DEFAULT 0,
    updated_at timestamptz NOT NULL,
    CONSTRAINT library_sync_cursors_pkey PRIMARY KEY (org_id, owner_id, library_id),
    CONSTRAINT library_sync_cursors_library_check
        CHECK (library_id ~ '^(users|groups)/[1-9][0-9]{0,18}$'),
    CONSTRAINT library_sync_cursors_version_check CHECK (cursor_version >= 0),
    CONSTRAINT library_sync_cursors_org_id_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE,
    CONSTRAINT library_sync_cursors_owner_id_fkey
        FOREIGN KEY (owner_id) REFERENCES users (id) ON DELETE CASCADE
);
CREATE INDEX library_sync_cursors_owner_idx ON library_sync_cursors (owner_id);
ALTER TABLE library_sync_cursors ENABLE ROW LEVEL SECURITY;
ALTER TABLE library_sync_cursors FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON library_sync_cursors USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE library_annotations (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    owner_id uuid NOT NULL,
    library_id text NOT NULL,
    item_key text NOT NULL,
    annotation_key text NOT NULL,
    attachment_key text,
    annotation_type text NOT NULL,
    text text,
    comment text,
    color text,
    page_label text,
    sort_index text,
    position jsonb NOT NULL,
    item_version bigint NOT NULL DEFAULT 0,
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    CONSTRAINT library_annotations_pkey PRIMARY KEY (org_id, owner_id, library_id, annotation_key),
    CONSTRAINT library_annotations_library_check
        CHECK (library_id ~ '^(users|groups)/[1-9][0-9]{0,18}$'),
    CONSTRAINT library_annotations_item_key_check CHECK (item_key ~ '^[A-Z0-9]{8}$'),
    CONSTRAINT library_annotations_key_check CHECK (annotation_key ~ '^[A-Z0-9]{8}$'),
    CONSTRAINT library_annotations_attachment_key_check
        CHECK (attachment_key IS NULL OR attachment_key ~ '^[A-Z0-9]{8}$'),
    CONSTRAINT library_annotations_type_check
        CHECK (annotation_type IN ('highlight', 'note', 'image', 'ink', 'underline')),
    CONSTRAINT library_annotations_text_len_check
        CHECK ((text IS NULL OR char_length(text) <= 20000)
            AND (comment IS NULL OR char_length(comment) <= 20000)
            AND (page_label IS NULL OR char_length(page_label) <= 64)
            AND (sort_index IS NULL OR char_length(sort_index) <= 64)),
    CONSTRAINT library_annotations_color_check
        CHECK (color IS NULL OR color ~ '^#[0-9a-fA-F]{6}$'),
    CONSTRAINT library_annotations_position_check CHECK (jsonb_typeof(position) = 'object'),
    CONSTRAINT library_annotations_version_check CHECK (item_version >= 0),
    CONSTRAINT library_annotations_org_id_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE,
    CONSTRAINT library_annotations_owner_id_fkey
        FOREIGN KEY (owner_id) REFERENCES users (id) ON DELETE CASCADE,
    CONSTRAINT library_annotations_item_org_fkey
        FOREIGN KEY (org_id, owner_id, library_id, item_key)
        REFERENCES library_items (org_id, owner_id, library_id, item_key) ON DELETE CASCADE
);
CREATE INDEX library_annotations_owner_idx ON library_annotations (owner_id);
CREATE INDEX library_annotations_item_idx
    ON library_annotations (org_id, owner_id, library_id, item_key, sort_index, annotation_key);
CREATE INDEX library_annotations_attachment_idx
    ON library_annotations (org_id, owner_id, library_id, attachment_key)
    WHERE attachment_key IS NOT NULL;
ALTER TABLE library_annotations ENABLE ROW LEVEL SECURITY;
ALTER TABLE library_annotations FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON library_annotations USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- Page-level NFC text and analyzed full-text vectors for WebDAV documents and Zotero
-- attachments. Hangs off `dav_nodes` with `ON DELETE CASCADE`; overwrites purge stale
-- pages in the same transaction as the node's new blob/etag.
CREATE TABLE library_pages (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    dav_node_id uuid NOT NULL,
    page_number integer NOT NULL,
    content_text text NOT NULL,
    search_vector tsvector NOT NULL,
    analyzer_version integer NOT NULL,
    source_etag text NOT NULL,
    updated_at timestamptz NOT NULL,
    CONSTRAINT library_pages_pkey PRIMARY KEY (org_id, dav_node_id, page_number),
    CONSTRAINT library_pages_page_number_check CHECK (page_number BETWEEN 1 AND 100000),
    CONSTRAINT library_pages_analyzer_version_check CHECK (analyzer_version >= 1),
    CONSTRAINT library_pages_etag_check CHECK (char_length(source_etag) BETWEEN 1 AND 128),
    CONSTRAINT library_pages_org_id_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE,
    CONSTRAINT library_pages_dav_node_org_fkey
        FOREIGN KEY (org_id, dav_node_id) REFERENCES dav_nodes (org_id, id) ON DELETE CASCADE
);
CREATE INDEX library_pages_search_vector_gin_idx
    ON library_pages USING gin (org_id, search_vector);
CREATE INDEX library_pages_content_trgm_gin_idx
    ON library_pages USING gin (org_id, content_text gin_trgm_ops);
CREATE INDEX library_pages_analyzer_version_idx
    ON library_pages (org_id, analyzer_version, dav_node_id);
ALTER TABLE library_pages ENABLE ROW LEVEL SECURITY;
ALTER TABLE library_pages FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON library_pages USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- Analyzed full-text & trigram search index for bibliographic metadata of `library_items`
-- (title, authors, venue, DOI, citekey), kept 1:1 with `library_items` without changing
-- `library_items`' table shape.
CREATE TABLE library_item_search (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    owner_id uuid NOT NULL,
    library_id text NOT NULL,
    item_key text NOT NULL,
    search_text text NOT NULL,
    search_vector tsvector NOT NULL,
    analyzer_version integer NOT NULL,
    updated_at timestamptz NOT NULL,
    CONSTRAINT library_item_search_pkey PRIMARY KEY (org_id, owner_id, library_id, item_key),
    CONSTRAINT library_item_search_analyzer_version_check CHECK (analyzer_version >= 1),
    CONSTRAINT library_item_search_org_id_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE,
    CONSTRAINT library_item_search_item_org_fkey
        FOREIGN KEY (org_id, owner_id, library_id, item_key)
        REFERENCES library_items (org_id, owner_id, library_id, item_key) ON DELETE CASCADE
);
CREATE INDEX library_item_search_vector_gin_idx
    ON library_item_search USING gin (org_id, search_vector);
CREATE INDEX library_item_search_text_trgm_gin_idx
    ON library_item_search USING gin (org_id, search_text gin_trgm_ops);
CREATE INDEX library_item_search_analyzer_version_idx
    ON library_item_search (org_id, analyzer_version);
ALTER TABLE library_item_search ENABLE ROW LEVEL SECURITY;
ALTER TABLE library_item_search FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON library_item_search USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- Hardened tenant-scoped search helpers for `library_pages` and `library_item_search`.
-- Under `FORCE ROW LEVEL SECURITY` and a `NOBYPASSRLS` server role, PostgreSQL treats
-- non-leakproof `@@` and `ILIKE` as security-barrier filters rather than GIN index quals.
-- These `SECURITY DEFINER` helpers bind `org_id` fail-closed from `fvoci.org` and filter
-- visibility and limits inside the function so PG17-19 executes a composite GIN
-- `Bitmap Index Scan` scoped strictly to the active organization without materializing
-- unbounded `content_text`.
--
-- Every helper is bounded before it ranks (#220, R2-F8): the rows that match and that
-- the caller may see are taken off the index up to a fixed number (400 for the analyzed
-- vectors, four times the limit for trigrams), in the order the index gives them, and
-- only those are ranked. One more is taken to tell whether more matched: then each row
-- says so (`cut`), and the search answers that it was cut, since the best of what
-- matched may be among those not ranked. Ranking every match would read every one, the
-- cost the bound is there to stop. `ts_rank` weighs them against `p_rank_tsquery`, at
-- most 32 lexemes of the query any of which may match
-- (`fvoci_analyzer::Query::rank_tsquery`), never `ts_rank_cd` and never the whole
-- query: at the analyzer's 1,024-character bound against a text written to match,
-- `ts_rank` of the whole query took 0.65 s a row and `ts_rank_cd` 70 s. The trigram
-- helpers look for nothing without three letters or digits in a row: the index has no
-- trigram for fewer (`...`, `a.b`), and pg_trgm would read every row of the
-- organization's index instead.
--
-- The pages' helpers look each matching page's node up from the page (`LATERAL`,
-- `OFFSET 0`): the pages come off their index first and stop at the bound, whatever
-- the planner thinks of the nodes a caller may see. It took them for few and started
-- from them, and a query that matched none of their pages read every one (10,000
-- papers of 20 pages: 87 ms by words, 200 ms by letters).
CREATE FUNCTION paper_search_pages_fts(
    p_caller_id uuid,
    p_workspace_id uuid,
    p_scope text,
    p_tsquery tsquery,
    p_rank_tsquery tsquery,
    p_trgm_query text,
    p_limit integer
) RETURNS TABLE (
    owner_id uuid,
    library_id text,
    item_key text,
    dav_node_id uuid,
    visibility text,
    title text,
    authors jsonb,
    year bigint,
    doi text,
    venue text,
    citekey text,
    page_number bigint,
    content_text text,
    score double precision,
    cut boolean
)
    LANGUAGE plpgsql
    STABLE
    SECURITY DEFINER
    SET search_path FROM CURRENT
    AS $$
DECLARE
    v_org uuid := (NULLIF(current_setting('fvoci.org', true), ''))::uuid;
    v_lim integer := LEAST(GREATEST(COALESCE(p_limit, 20), 1), 100);
BEGIN
    IF v_org IS NULL OR p_tsquery IS NULL OR p_rank_tsquery IS NULL
       OR p_scope NOT IN ('all', 'mine', 'shared') THEN
        RETURN;
    END IF;
    RETURN QUERY
    WITH candidates AS MATERIALIZED (
        SELECT
            p.org_id,
            p.dav_node_id,
            p.page_number,
            COALESCE(li.owner_id, n.owner_id) AS owner_id,
            li.library_id,
            li.item_key,
            CASE WHEN li.item_key IS NOT NULL THEN li.visibility
                 WHEN n.root_kind = 'workspace' THEN 'workspace'
                 ELSE 'owner' END AS visibility,
            COALESCE(NULLIF(li.title, ''), n.name) AS title,
            li.authors,
            li.year::bigint AS year,
            li.doi,
            li.venue,
            li.citekey
        FROM library_pages AS p
        JOIN LATERAL (
            SELECT * FROM dav_nodes AS d
            WHERE d.org_id = p.org_id AND d.id = p.dav_node_id
            OFFSET 0
        ) AS n ON true
        LEFT JOIN library_items AS li ON li.org_id = n.org_id AND li.dav_node_id = n.id
        WHERE p.org_id = v_org
          AND p.search_vector @@ p_tsquery
          AND n.deleted_at IS NULL
          AND NOT n.is_metadata_hidden
          AND n.kind = 'resource'
          AND (
              (n.root_kind = 'personal' AND n.owner_id = p_caller_id)
              OR (n.root_kind = 'workspace' AND n.workspace_id = p_workspace_id)
          )
          AND (
              (p_scope = 'all' AND (
                  (li.item_key IS NOT NULL AND (
                      (li.owner_id = p_caller_id AND (li.visibility = 'owner' OR li.workspace_id = p_workspace_id))
                      OR (li.visibility = 'workspace' AND li.workspace_id = p_workspace_id)
                  ))
                  OR (li.item_key IS NULL AND (
                      (n.root_kind = 'personal' AND n.owner_id = p_caller_id
                       AND NOT EXISTS (
                           SELECT 1 FROM library_items AS sh
                           JOIN dav_nodes AS sn ON sn.org_id = sh.org_id AND sn.id = sh.dav_node_id
                           WHERE sh.org_id = v_org
                             AND sh.owner_id = p_caller_id
                             AND (sh.visibility = 'owner' OR sh.workspace_id = p_workspace_id)
                             AND sn.blob_id = n.blob_id
                             AND sn.id <> n.id
                             AND sn.deleted_at IS NULL
                       ))
                      OR (n.root_kind = 'workspace' AND n.workspace_id = p_workspace_id)
                  ))
              ))
              OR (p_scope = 'mine' AND (
                  (li.item_key IS NOT NULL
                   AND li.owner_id = p_caller_id
                   AND (li.visibility = 'owner' OR li.workspace_id = p_workspace_id))
                  OR (li.item_key IS NULL AND n.root_kind = 'personal' AND n.owner_id = p_caller_id
                      AND NOT EXISTS (
                          SELECT 1 FROM library_items AS sh
                          JOIN dav_nodes AS sn ON sn.org_id = sh.org_id AND sn.id = sh.dav_node_id
                          WHERE sh.org_id = v_org
                            AND sh.owner_id = p_caller_id
                            AND (sh.visibility = 'owner' OR sh.workspace_id = p_workspace_id)
                            AND sn.blob_id = n.blob_id
                            AND sn.id <> n.id
                            AND sn.deleted_at IS NULL
                      ))
              ))
              OR (p_scope = 'shared' AND (
                  (li.item_key IS NOT NULL AND li.visibility = 'workspace' AND li.workspace_id = p_workspace_id)
                  OR (li.item_key IS NULL AND n.root_kind = 'workspace' AND n.workspace_id = p_workspace_id)
              ))
          )
        LIMIT 401
    ),
    ranked AS (
        SELECT
            c.*,
            ts_rank('{0.1, 0.2, 0.4, 1.0}', p.search_vector, p_rank_tsquery, 32)::double precision AS fts_rank
        FROM (SELECT * FROM candidates LIMIT 400) AS c
        JOIN library_pages AS p
          ON p.org_id = c.org_id AND p.dav_node_id = c.dav_node_id AND p.page_number = c.page_number
        ORDER BY fts_rank DESC, c.page_number ASC
        LIMIT v_lim * 4
    )
    SELECT
        r.owner_id,
        r.library_id,
        r.item_key,
        r.dav_node_id,
        r.visibility,
        r.title,
        r.authors,
        r.year,
        r.doi,
        r.venue,
        r.citekey,
        r.page_number::bigint,
        p.content_text,
        (1.0 + r.fts_rank + 0.05 * word_similarity(p_trgm_query, left(p.content_text, 4096))::double precision) AS score,
        (SELECT count(*) > 400 FROM candidates) AS cut
    FROM ranked AS r
    JOIN library_pages AS p
      ON p.org_id = r.org_id AND p.dav_node_id = r.dav_node_id AND p.page_number = r.page_number
    ORDER BY score DESC, r.page_number ASC
    LIMIT v_lim;
END $$;
REVOKE ALL ON FUNCTION paper_search_pages_fts(uuid, uuid, text, tsquery, tsquery, text, integer) FROM PUBLIC;

CREATE FUNCTION paper_search_pages_trgm(
    p_caller_id uuid,
    p_workspace_id uuid,
    p_scope text,
    p_like_pattern text,
    p_trgm_query text,
    p_limit integer
) RETURNS TABLE (
    owner_id uuid,
    library_id text,
    item_key text,
    dav_node_id uuid,
    visibility text,
    title text,
    authors jsonb,
    year bigint,
    doi text,
    venue text,
    citekey text,
    page_number bigint,
    content_text text,
    score double precision,
    cut boolean
)
    LANGUAGE plpgsql
    STABLE
    SECURITY DEFINER
    SET search_path FROM CURRENT
    AS $$
DECLARE
    v_org uuid := (NULLIF(current_setting('fvoci.org', true), ''))::uuid;
    v_lim integer := LEAST(GREATEST(COALESCE(p_limit, 20), 1), 100);
BEGIN
    IF v_org IS NULL OR p_like_pattern IS NULL OR p_scope NOT IN ('all', 'mine', 'shared')
       OR p_trgm_query IS NULL OR p_trgm_query !~ '[[:alnum:]]{3}' THEN
        RETURN;
    END IF;
    RETURN QUERY
    WITH candidates AS MATERIALIZED (
        SELECT
            p.org_id,
            p.dav_node_id,
            p.page_number,
            COALESCE(li.owner_id, n.owner_id) AS owner_id,
            li.library_id,
            li.item_key,
            CASE WHEN li.item_key IS NOT NULL THEN li.visibility
                 WHEN n.root_kind = 'workspace' THEN 'workspace'
                 ELSE 'owner' END AS visibility,
            COALESCE(NULLIF(li.title, ''), n.name) AS title,
            li.authors,
            li.year::bigint AS year,
            li.doi,
            li.venue,
            li.citekey
        FROM library_pages AS p
        JOIN LATERAL (
            SELECT * FROM dav_nodes AS d
            WHERE d.org_id = p.org_id AND d.id = p.dav_node_id
            OFFSET 0
        ) AS n ON true
        LEFT JOIN library_items AS li ON li.org_id = n.org_id AND li.dav_node_id = n.id
        WHERE p.org_id = v_org
          AND p.content_text ILIKE p_like_pattern
          AND n.deleted_at IS NULL
          AND NOT n.is_metadata_hidden
          AND n.kind = 'resource'
          AND (
              (n.root_kind = 'personal' AND n.owner_id = p_caller_id)
              OR (n.root_kind = 'workspace' AND n.workspace_id = p_workspace_id)
          )
          AND (
              (p_scope = 'all' AND (
                  (li.item_key IS NOT NULL AND (
                      (li.owner_id = p_caller_id AND (li.visibility = 'owner' OR li.workspace_id = p_workspace_id))
                      OR (li.visibility = 'workspace' AND li.workspace_id = p_workspace_id)
                  ))
                  OR (li.item_key IS NULL AND (
                      (n.root_kind = 'personal' AND n.owner_id = p_caller_id
                       AND NOT EXISTS (
                           SELECT 1 FROM library_items AS sh
                           JOIN dav_nodes AS sn ON sn.org_id = sh.org_id AND sn.id = sh.dav_node_id
                           WHERE sh.org_id = v_org
                             AND sh.owner_id = p_caller_id
                             AND (sh.visibility = 'owner' OR sh.workspace_id = p_workspace_id)
                             AND sn.blob_id = n.blob_id
                             AND sn.id <> n.id
                             AND sn.deleted_at IS NULL
                       ))
                      OR (n.root_kind = 'workspace' AND n.workspace_id = p_workspace_id)
                  ))
              ))
              OR (p_scope = 'mine' AND (
                  (li.item_key IS NOT NULL
                   AND li.owner_id = p_caller_id
                   AND (li.visibility = 'owner' OR li.workspace_id = p_workspace_id))
                  OR (li.item_key IS NULL AND n.root_kind = 'personal' AND n.owner_id = p_caller_id
                      AND NOT EXISTS (
                          SELECT 1 FROM library_items AS sh
                          JOIN dav_nodes AS sn ON sn.org_id = sh.org_id AND sn.id = sh.dav_node_id
                          WHERE sh.org_id = v_org
                            AND sh.owner_id = p_caller_id
                            AND (sh.visibility = 'owner' OR sh.workspace_id = p_workspace_id)
                            AND sn.blob_id = n.blob_id
                            AND sn.id <> n.id
                            AND sn.deleted_at IS NULL
                      ))
              ))
              OR (p_scope = 'shared' AND (
                  (li.item_key IS NOT NULL AND li.visibility = 'workspace' AND li.workspace_id = p_workspace_id)
                  OR (li.item_key IS NULL AND n.root_kind = 'workspace' AND n.workspace_id = p_workspace_id)
              ))
          )
        LIMIT v_lim * 4 + 1
    )
    SELECT
        c.owner_id,
        c.library_id,
        c.item_key,
        c.dav_node_id,
        c.visibility,
        c.title,
        c.authors,
        c.year,
        c.doi,
        c.venue,
        c.citekey,
        c.page_number::bigint,
        p.content_text,
        (0.25 * GREATEST(word_similarity(p_trgm_query, left(p.content_text, 4096))::double precision, 0.01)) AS score,
        (SELECT count(*) > v_lim * 4 FROM candidates) AS cut
    FROM (SELECT * FROM candidates LIMIT v_lim * 4) AS c
    JOIN library_pages AS p
      ON p.org_id = c.org_id AND p.dav_node_id = c.dav_node_id AND p.page_number = c.page_number
    ORDER BY score DESC, c.page_number ASC
    LIMIT v_lim;
END $$;
REVOKE ALL ON FUNCTION paper_search_pages_trgm(uuid, uuid, text, text, text, integer) FROM PUBLIC;

CREATE FUNCTION paper_search_items_fts(
    p_caller_id uuid,
    p_workspace_id uuid,
    p_scope text,
    p_tsquery tsquery,
    p_rank_tsquery tsquery,
    p_trgm_query text,
    p_limit integer
) RETURNS TABLE (
    owner_id uuid,
    library_id text,
    item_key text,
    dav_node_id uuid,
    visibility text,
    title text,
    authors jsonb,
    year bigint,
    doi text,
    venue text,
    citekey text,
    page_number bigint,
    search_text text,
    score double precision,
    cut boolean
)
    LANGUAGE plpgsql
    STABLE
    SECURITY DEFINER
    SET search_path FROM CURRENT
    AS $$
DECLARE
    v_org uuid := (NULLIF(current_setting('fvoci.org', true), ''))::uuid;
    v_lim integer := LEAST(GREATEST(COALESCE(p_limit, 20), 1), 100);
BEGIN
    IF v_org IS NULL OR p_tsquery IS NULL OR p_rank_tsquery IS NULL
       OR p_scope NOT IN ('all', 'mine', 'shared') THEN
        RETURN;
    END IF;
    RETURN QUERY
    WITH candidates AS MATERIALIZED (
        SELECT
            s.org_id,
            li.owner_id,
            li.library_id,
            li.item_key,
            li.dav_node_id,
            li.visibility,
            COALESCE(NULLIF(li.title, ''), li.citekey, li.item_key) AS title,
            li.authors,
            li.year::bigint AS year,
            li.doi,
            li.venue,
            li.citekey,
            li.updated_at
        FROM library_item_search AS s
        JOIN library_items AS li
          ON li.org_id = s.org_id AND li.owner_id = s.owner_id
         AND li.library_id = s.library_id AND li.item_key = s.item_key
        WHERE s.org_id = v_org
          AND s.search_vector @@ p_tsquery
          AND (
              (p_scope = 'all' AND (
                  (li.owner_id = p_caller_id AND (li.visibility = 'owner' OR li.workspace_id = p_workspace_id))
                  OR (li.visibility = 'workspace' AND li.workspace_id = p_workspace_id)
              ))
              OR (p_scope = 'mine'
                  AND li.owner_id = p_caller_id
                  AND (li.visibility = 'owner' OR li.workspace_id = p_workspace_id))
              OR (p_scope = 'shared'
                  AND li.visibility = 'workspace'
                  AND li.workspace_id = p_workspace_id)
          )
        LIMIT 401
    ),
    ranked AS (
        SELECT
            c.*,
            ts_rank('{0.1, 0.2, 0.4, 1.0}', s.search_vector, p_rank_tsquery, 32)::double precision AS fts_rank
        FROM (SELECT * FROM candidates LIMIT 400) AS c
        JOIN library_item_search AS s
          ON s.org_id = c.org_id AND s.owner_id = c.owner_id
         AND s.library_id = c.library_id AND s.item_key = c.item_key
        ORDER BY fts_rank DESC, c.updated_at DESC
        LIMIT v_lim * 4
    )
    SELECT
        r.owner_id,
        r.library_id,
        r.item_key,
        dn.id,
        r.visibility,
        r.title,
        r.authors,
        r.year,
        r.doi,
        r.venue,
        r.citekey,
        NULL::bigint,
        s.search_text,
        (1.0 + 1.15 * r.fts_rank + 0.05 * word_similarity(p_trgm_query, s.search_text)::double precision) AS score,
        (SELECT count(*) > 400 FROM candidates) AS cut
    FROM ranked AS r
    JOIN library_item_search AS s
      ON s.org_id = r.org_id AND s.owner_id = r.owner_id
     AND s.library_id = r.library_id AND s.item_key = r.item_key
    -- A paper whose file is in the Trash is found with no file, as every read of
    -- library items shows it: the hit opens no file that would answer 404.
    LEFT JOIN dav_nodes AS dn
      ON dn.org_id = r.org_id AND dn.id = r.dav_node_id AND dn.deleted_at IS NULL
    ORDER BY score DESC, r.updated_at DESC
    LIMIT v_lim;
END $$;
REVOKE ALL ON FUNCTION paper_search_items_fts(uuid, uuid, text, tsquery, tsquery, text, integer) FROM PUBLIC;

CREATE FUNCTION paper_search_items_trgm(
    p_caller_id uuid,
    p_workspace_id uuid,
    p_scope text,
    p_like_pattern text,
    p_trgm_query text,
    p_limit integer
) RETURNS TABLE (
    owner_id uuid,
    library_id text,
    item_key text,
    dav_node_id uuid,
    visibility text,
    title text,
    authors jsonb,
    year bigint,
    doi text,
    venue text,
    citekey text,
    page_number bigint,
    search_text text,
    score double precision,
    cut boolean
)
    LANGUAGE plpgsql
    STABLE
    SECURITY DEFINER
    SET search_path FROM CURRENT
    AS $$
DECLARE
    v_org uuid := (NULLIF(current_setting('fvoci.org', true), ''))::uuid;
    v_lim integer := LEAST(GREATEST(COALESCE(p_limit, 20), 1), 100);
BEGIN
    IF v_org IS NULL OR p_like_pattern IS NULL OR p_scope NOT IN ('all', 'mine', 'shared')
       OR p_trgm_query IS NULL OR p_trgm_query !~ '[[:alnum:]]{3}' THEN
        RETURN;
    END IF;
    RETURN QUERY
    WITH candidates AS MATERIALIZED (
        SELECT
            s.org_id,
            li.owner_id,
            li.library_id,
            li.item_key,
            li.dav_node_id,
            li.visibility,
            COALESCE(NULLIF(li.title, ''), li.citekey, li.item_key) AS title,
            li.authors,
            li.year::bigint AS year,
            li.doi,
            li.venue,
            li.citekey,
            li.updated_at
        FROM library_item_search AS s
        JOIN library_items AS li
          ON li.org_id = s.org_id AND li.owner_id = s.owner_id
         AND li.library_id = s.library_id AND li.item_key = s.item_key
        WHERE s.org_id = v_org
          AND s.search_text ILIKE p_like_pattern
          AND (
              (p_scope = 'all' AND (
                  (li.owner_id = p_caller_id AND (li.visibility = 'owner' OR li.workspace_id = p_workspace_id))
                  OR (li.visibility = 'workspace' AND li.workspace_id = p_workspace_id)
              ))
              OR (p_scope = 'mine'
                  AND li.owner_id = p_caller_id
                  AND (li.visibility = 'owner' OR li.workspace_id = p_workspace_id))
              OR (p_scope = 'shared'
                  AND li.visibility = 'workspace'
                  AND li.workspace_id = p_workspace_id)
          )
        LIMIT v_lim * 4 + 1
    )
    SELECT
        c.owner_id,
        c.library_id,
        c.item_key,
        dn.id,
        c.visibility,
        c.title,
        c.authors,
        c.year,
        c.doi,
        c.venue,
        c.citekey,
        NULL::bigint,
        s.search_text,
        (0.25 * GREATEST(word_similarity(p_trgm_query, s.search_text)::double precision, 0.01)) AS score,
        (SELECT count(*) > v_lim * 4 FROM candidates) AS cut
    FROM (SELECT * FROM candidates LIMIT v_lim * 4) AS c
    JOIN library_item_search AS s
      ON s.org_id = c.org_id AND s.owner_id = c.owner_id
     AND s.library_id = c.library_id AND s.item_key = c.item_key
    -- A file in the Trash is none, as in `paper_search_items_fts`.
    LEFT JOIN dav_nodes AS dn
      ON dn.org_id = c.org_id AND dn.id = c.dav_node_id AND dn.deleted_at IS NULL
    ORDER BY score DESC, c.updated_at DESC
    LIMIT v_lim;
END $$;
REVOKE ALL ON FUNCTION paper_search_items_trgm(uuid, uuid, text, text, text, integer) FROM PUBLIC;

-- Grant EXECUTE on the four hardened paper search helpers only to the non-owner server
-- role(s) holding SELECT on `library_pages` (and `fvoci` if present), never to PUBLIC.
DO $$
DECLARE
    tbl regclass := to_regclass(format('%I.library_pages', current_schema()));
    grantee text;
BEGIN
    FOR grantee IN
        SELECT DISTINCT quote_ident(r.rolname)
        FROM pg_class AS c
        CROSS JOIN LATERAL aclexplode(c.relacl) AS a
        JOIN pg_roles AS r ON r.oid = a.grantee
        WHERE c.oid = tbl AND a.grantee <> c.relowner AND a.grantee <> 0
          AND a.privilege_type = 'SELECT'
        UNION
        SELECT quote_ident(r.rolname)
        FROM pg_roles AS r
        WHERE r.rolname = 'fvoci' AND r.rolname <> current_user
    LOOP
        EXECUTE format(
            'GRANT EXECUTE ON FUNCTION %I.paper_search_pages_fts(uuid, uuid, text, tsquery, tsquery, text, integer) TO %s',
            current_schema(), grantee
        );
        EXECUTE format(
            'GRANT EXECUTE ON FUNCTION %I.paper_search_pages_trgm(uuid, uuid, text, text, text, integer) TO %s',
            current_schema(), grantee
        );
        EXECUTE format(
            'GRANT EXECUTE ON FUNCTION %I.paper_search_items_fts(uuid, uuid, text, tsquery, tsquery, text, integer) TO %s',
            current_schema(), grantee
        );
        EXECUTE format(
            'GRANT EXECUTE ON FUNCTION %I.paper_search_items_trgm(uuid, uuid, text, text, text, integer) TO %s',
            current_schema(), grantee
        );
    END LOOP;
END $$;

-- Bounded, durable PostgreSQL job queue for PDF / Zotero archive extraction and analyzer
-- version reindexing (at most one active row per WebDAV node).
CREATE TABLE library_ingest_jobs (
    id uuid NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    dav_node_id uuid NOT NULL,
    node_etag text NOT NULL,
    job_kind text NOT NULL DEFAULT 'extract',
    status text NOT NULL DEFAULT 'pending',
    attempts integer NOT NULL DEFAULT 0,
    max_attempts integer NOT NULL DEFAULT 5,
    next_attempt_at timestamptz NOT NULL,
    leased_until timestamptz,
    skip_reason text,
    dead_letter_reason text,
    page_count integer,
    -- What the pieces read are, told by the file's bytes: the pages of a PDF, or the
    -- passages of an office document; and whether a bound cut the text kept.
    piece_kind text,
    truncated boolean NOT NULL DEFAULT false,
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    CONSTRAINT library_ingest_jobs_pkey PRIMARY KEY (org_id, id),
    CONSTRAINT library_ingest_jobs_node_unique UNIQUE (org_id, dav_node_id),
    CONSTRAINT library_ingest_jobs_kind_check CHECK (job_kind IN ('extract', 'reindex')),
    CONSTRAINT library_ingest_jobs_status_check
        CHECK (status IN ('pending', 'running', 'done', 'skipped', 'dead_letter')),
    CONSTRAINT library_ingest_jobs_skip_reason_check CHECK (
        skip_reason IS NULL OR skip_reason IN (
            'encrypted', 'scanned_no_text', 'over_size', 'unsupported_format',
            'os_junk', 'empty_file', 'not_a_pdf', 'plan_limit'
        )),
    CONSTRAINT library_ingest_jobs_attempts_check
        CHECK (attempts >= 0 AND max_attempts BETWEEN 1 AND 20),
    CONSTRAINT library_ingest_jobs_etag_check CHECK (char_length(node_etag) BETWEEN 1 AND 128),
    CONSTRAINT library_ingest_jobs_dead_letter_len_check
        CHECK (dead_letter_reason IS NULL OR char_length(dead_letter_reason) <= 1000),
    CONSTRAINT library_ingest_jobs_page_count_check
        CHECK (page_count IS NULL OR page_count >= 0),
    CONSTRAINT library_ingest_jobs_piece_kind_check
        CHECK (piece_kind IS NULL OR piece_kind IN ('page', 'passage')),
    CONSTRAINT library_ingest_jobs_org_id_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE,
    CONSTRAINT library_ingest_jobs_dav_node_org_fkey
        FOREIGN KEY (org_id, dav_node_id) REFERENCES dav_nodes (org_id, id) ON DELETE CASCADE
) WITH (autovacuum_vacuum_scale_factor = 0.02, autovacuum_analyze_scale_factor = 0.02);
CREATE INDEX library_ingest_jobs_due_idx
    ON library_ingest_jobs (next_attempt_at, id)
    WHERE status IN ('pending', 'running');
ALTER TABLE library_ingest_jobs ENABLE ROW LEVEL SECURITY;
ALTER TABLE library_ingest_jobs FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON library_ingest_jobs USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- Links board cards and wiki pages to library items or DAV files with optional page and
-- bounded quote, storing a bibliographic snapshot so card readers see citation metadata
-- without opening a private item or file they cannot read. Powers Lab Citation Backlinks.
CREATE TABLE paper_citations (
    id uuid NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    container_id uuid NOT NULL,
    block_id uuid NOT NULL,
    target_kind text NOT NULL,
    item_owner_id uuid,
    item_library_id text,
    item_key text,
    dav_node_id uuid,
    page_number integer,
    quote text,
    snapshot_title text NOT NULL,
    snapshot_authors jsonb,
    snapshot_year integer,
    snapshot_doi text,
    snapshot_venue text,
    snapshot_citekey text,
    created_by uuid,
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    CONSTRAINT paper_citations_pkey PRIMARY KEY (org_id, id),
    CONSTRAINT paper_citations_target_kind_check CHECK (target_kind IN ('card', 'wiki_page')),
    CONSTRAINT paper_citations_item_ref_check CHECK (
        (item_owner_id IS NULL AND item_library_id IS NULL AND item_key IS NULL)
        OR (item_owner_id IS NOT NULL AND item_library_id IS NOT NULL AND item_key IS NOT NULL)),
    CONSTRAINT paper_citations_page_number_check
        CHECK (page_number IS NULL OR page_number BETWEEN 1 AND 100000),
    CONSTRAINT paper_citations_quote_len_check
        CHECK (quote IS NULL OR char_length(quote) <= 2000),
    CONSTRAINT paper_citations_authors_check CHECK (
        snapshot_authors IS NULL
        OR (jsonb_typeof(snapshot_authors) = 'array' AND jsonb_array_length(snapshot_authors) <= 500)),
    CONSTRAINT paper_citations_text_len_check CHECK (
        (char_length(snapshot_title) BETWEEN 1 AND 2000)
        AND (snapshot_doi IS NULL OR char_length(snapshot_doi) <= 256)
        AND (snapshot_venue IS NULL OR char_length(snapshot_venue) <= 1000)
        AND (snapshot_citekey IS NULL OR char_length(snapshot_citekey) <= 256)),
    CONSTRAINT paper_citations_year_check
        CHECK (snapshot_year IS NULL OR snapshot_year BETWEEN 0 AND 9999),
    CONSTRAINT paper_citations_org_id_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE,
    CONSTRAINT paper_citations_container_org_fkey
        FOREIGN KEY (org_id, container_id) REFERENCES containers (org_id, id) ON DELETE CASCADE,
    CONSTRAINT paper_citations_block_org_fkey
        FOREIGN KEY (org_id, block_id) REFERENCES blocks (org_id, id) ON DELETE CASCADE,
    CONSTRAINT paper_citations_item_org_fkey
        FOREIGN KEY (org_id, item_owner_id, item_library_id, item_key)
        REFERENCES library_items (org_id, owner_id, library_id, item_key)
        ON DELETE SET NULL (item_owner_id, item_library_id, item_key),
    CONSTRAINT paper_citations_dav_node_org_fkey
        FOREIGN KEY (org_id, dav_node_id) REFERENCES dav_nodes (org_id, id)
        ON DELETE SET NULL (dav_node_id),
    CONSTRAINT paper_citations_created_by_fkey
        FOREIGN KEY (created_by) REFERENCES users (id) ON DELETE SET NULL
);
CREATE INDEX paper_citations_container_idx
    ON paper_citations (org_id, container_id);
CREATE INDEX paper_citations_block_idx
    ON paper_citations (org_id, block_id, created_at);
CREATE INDEX paper_citations_item_idx
    ON paper_citations (org_id, item_owner_id, item_library_id, item_key)
    WHERE item_key IS NOT NULL;
CREATE INDEX paper_citations_dav_node_idx
    ON paper_citations (org_id, dav_node_id)
    WHERE dav_node_id IS NOT NULL;
CREATE INDEX paper_citations_created_by_idx
    ON paper_citations (created_by)
    WHERE created_by IS NOT NULL;
ALTER TABLE paper_citations ENABLE ROW LEVEL SECURITY;
ALTER TABLE paper_citations FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON paper_citations USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- The keys the body of a card or a wiki page cites (`[@key]`), put down again with every
-- write of the body, as `body_links` are: a row says what the body says. Which item a key
-- names is decided for each reader as they read, among the items they see, so that a
-- private paper of one member is never named to another. A diary's entry never cites.
-- The rows stay while the block is in the trash and come back with it; a board or a wiki
-- in the trash takes them, and each block that comes back puts them down again.
CREATE TABLE body_citations (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    source_id uuid NOT NULL,
    container_id uuid NOT NULL,
    citekey text NOT NULL,
    CONSTRAINT body_citations_pkey PRIMARY KEY (org_id, source_id, citekey),
    CONSTRAINT body_citations_citekey_check CHECK (char_length(citekey) <= 100
        AND citekey ~ '^[A-Za-z0-9_]([A-Za-z0-9_:.+-]*[A-Za-z0-9_])?$'),
    CONSTRAINT body_citations_org_id_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE,
    CONSTRAINT body_citations_container_org_fkey
        FOREIGN KEY (org_id, container_id) REFERENCES containers (org_id, id) ON DELETE CASCADE
);
CREATE INDEX body_citations_key_idx ON body_citations (org_id, lower(citekey), container_id);
CREATE INDEX body_citations_container_idx ON body_citations (org_id, container_id);
ALTER TABLE body_citations ENABLE ROW LEVEL SECURITY;
ALTER TABLE body_citations FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON body_citations USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- The analyzed text of each block a workspace search finds: the cards, pages, diary
-- entries and course units that are no template (`search_docs::select_documents`
-- says which). A write of a block writes its row in the same transaction
-- (`search_index`): analyzed there while the transaction's budget for it lasts, and
-- otherwise with an empty vector and version 0, which the server's index job analyzes
-- within seconds, as it does every row of an older analyzer. `title` and `body` are
-- the text as written, the body cut at 64 KiB: what the substring search reads. A
-- block that goes (the trash, or for good) takes its row with it.
CREATE TABLE search_blocks (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    block_id uuid NOT NULL,
    title text NOT NULL,
    body text NOT NULL,
    search_vector tsvector NOT NULL,
    analyzer_version integer NOT NULL,
    updated_at timestamptz NOT NULL,
    CONSTRAINT search_blocks_pkey PRIMARY KEY (org_id, block_id),
    CONSTRAINT search_blocks_analyzer_version_check CHECK (analyzer_version >= 0),
    CONSTRAINT search_blocks_org_id_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE,
    CONSTRAINT search_blocks_block_org_fkey
        FOREIGN KEY (org_id, block_id) REFERENCES blocks (org_id, id) ON DELETE CASCADE
);
CREATE INDEX search_blocks_vector_gin_idx ON search_blocks USING gin (org_id, search_vector);
CREATE INDEX search_blocks_title_trgm_gin_idx ON search_blocks USING gin (org_id, title gin_trgm_ops);
CREATE INDEX search_blocks_body_trgm_gin_idx ON search_blocks USING gin (org_id, body gin_trgm_ops);
CREATE INDEX search_blocks_analyzer_version_idx ON search_blocks (analyzer_version, org_id, block_id);
ALTER TABLE search_blocks ENABLE ROW LEVEL SECURITY;
ALTER TABLE search_blocks FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON search_blocks USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- The two searches of a workspace, as 25B's paper helpers are: `SECURITY DEFINER`,
-- the organization bound fail-closed from `fvoci.org`, so that the GIN indexes are
-- used (under the wall `@@` and `ILIKE` are no index conditions: they are not
-- leakproof). Each is bounded before it ranks (#220, R2-F8): the rows that match and
-- that the asker's containers, kinds and the exclusions of templates and trips let
-- through are taken off the index, at most 400 of the blocks' own text and 400 of the
-- files they show, in no order; only those are ranked, by `ts_rank` against at most 32
-- lexemes (`fvoci_analyzer::Query::rank_tsquery`), the title above the body and the
-- files below both. `p_own` false looks at the files alone (the scope `files`). Each
-- block found comes with the name of the best file of it that matched where its own
-- text did not (`file_name`, NULL where it did). What the server asks for it checks
-- again, one by one, against what the reader reads. A plan is made for each call
-- (`plan_cache_mode`): how many rows a query matches is what decides the plan, and a
-- generic plan knows no query.
CREATE FUNCTION workspace_search_fts(
    p_workspace_id uuid,
    p_containers uuid[],
    p_types text[],
    p_own boolean,
    p_tsquery tsquery,
    p_rank_tsquery tsquery,
    p_limit integer
) RETURNS TABLE (block_id uuid, score double precision, file_name text)
    LANGUAGE plpgsql
    STABLE
    SECURITY DEFINER
    SET search_path FROM CURRENT
    SET plan_cache_mode = force_custom_plan
    AS $$
DECLARE
    v_org uuid := (NULLIF(current_setting('fvoci.org', true), ''))::uuid;
    v_lim integer := LEAST(GREATEST(COALESCE(p_limit, 20), 1), 400);
BEGIN
    IF v_org IS NULL OR p_workspace_id IS NULL OR p_types IS NULL OR p_own IS NULL
       OR p_tsquery IS NULL OR p_rank_tsquery IS NULL THEN
        RETURN;
    END IF;
    RETURN QUERY
    WITH own AS MATERIALIZED (
        SELECT s.block_id AS id, b.updated_at, s.search_vector AS v
        FROM search_blocks AS s
        JOIN blocks AS b ON b.org_id = s.org_id AND b.id = s.block_id
        JOIN containers AS c ON c.org_id = b.org_id AND c.id = b.container_id
        WHERE p_own
          AND s.org_id = v_org
          AND s.search_vector @@ p_tsquery
          AND c.workspace_id = p_workspace_id
          AND (p_containers IS NULL OR b.container_id = ANY (p_containers))
          AND b.type = ANY (p_types)
          AND NOT c.is_template AND NOT c.is_builtin AND c.kind <> 'trip'
          AND (b.fields -> 'isTemplate')::text IS DISTINCT FROM 'true'
        LIMIT 400
    ),
    shown AS MATERIALIZED (
        SELECT b.id, b.updated_at, f.search_vector AS v, f.original_name AS file_name
        FROM files AS f
        JOIN file_refs AS r
          ON r.org_id = f.org_id AND r.container_id = f.container_id AND r.name = f.name
        JOIN blocks AS holder ON holder.org_id = r.org_id AND holder.id = r.block_id
        JOIN blocks AS b
          ON b.org_id = holder.org_id AND b.container_id = holder.container_id
         AND b.id = CASE WHEN holder.type = 'attachment' THEN holder.parent_id ELSE holder.id END
        JOIN containers AS c ON c.org_id = b.org_id AND c.id = b.container_id
        WHERE f.org_id = v_org
          AND f.search_vector @@ p_tsquery
          AND r.in_block
          AND c.workspace_id = p_workspace_id
          AND (p_containers IS NULL OR b.container_id = ANY (p_containers))
          AND b.type = ANY (p_types)
          AND NOT c.is_template AND NOT c.is_builtin AND c.kind <> 'trip'
          AND (b.fields -> 'isTemplate')::text IS DISTINCT FROM 'true'
        LIMIT 400
    ),
    ranked AS (
        SELECT o.id, o.updated_at,
               ts_rank('{0.1, 0.2, 0.4, 1.0}', o.v, p_rank_tsquery, 32)::double precision AS rank,
               NULL::text AS file_name
        FROM own AS o
        UNION ALL
        SELECT h.id, h.updated_at,
               0.5 * ts_rank('{0.1, 0.2, 0.4, 1.0}', h.v, p_rank_tsquery, 32)::double precision,
               h.file_name
        FROM shown AS h
    )
    SELECT r.id, max(r.rank),
           CASE WHEN bool_or(r.file_name IS NULL) THEN NULL
                ELSE (array_agg(r.file_name ORDER BY r.rank DESC, r.file_name))[1] END
    FROM ranked AS r
    GROUP BY r.id
    ORDER BY max(r.rank) DESC, max(r.updated_at) DESC, r.id
    LIMIT v_lim;
END $$;
REVOKE ALL ON FUNCTION workspace_search_fts(uuid, uuid[], text[], boolean, tsquery, tsquery, integer) FROM PUBLIC;

-- What the analysis does not find: a part of a word (`port` of `report`) in a title or
-- a body, and a file's name by a part or a typo (`quartely` for `quarterly.pdf`), by
-- trigrams. At least three letters or digits in a row, of the first 256 characters:
-- fewer make no trigram (`...`, `a.b`), and the index would be read whole. Bounded as
-- `workspace_search_fts` is, a title above a body and a name below both, and `p_own`
-- and `file_name` the same.
CREATE FUNCTION workspace_search_trgm(
    p_workspace_id uuid,
    p_containers uuid[],
    p_types text[],
    p_own boolean,
    p_text text,
    p_limit integer
) RETURNS TABLE (block_id uuid, score double precision, file_name text)
    LANGUAGE plpgsql
    STABLE
    SECURITY DEFINER
    SET search_path FROM CURRENT
    SET plan_cache_mode = force_custom_plan
    SET pg_trgm.word_similarity_threshold = 0.5
    AS $$
DECLARE
    v_org uuid := (NULLIF(current_setting('fvoci.org', true), ''))::uuid;
    v_lim integer := LEAST(GREATEST(COALESCE(p_limit, 20), 1), 400);
    v_text text := lower(btrim(left(COALESCE(p_text, ''), 256)));
    v_like text;
BEGIN
    IF v_org IS NULL OR p_workspace_id IS NULL OR p_types IS NULL OR p_own IS NULL
       OR v_text !~ '[[:alnum:]]{3}' THEN
        RETURN;
    END IF;
    v_like := '%' || replace(replace(replace(v_text, '\', '\\'), '%', '\%'), '_', '\_') || '%';
    RETURN QUERY
    WITH own AS MATERIALIZED (
        SELECT s.block_id AS id, b.updated_at,
               CASE WHEN s.title ILIKE v_like THEN 1.0 ELSE 0.4 END::double precision AS rank
        FROM search_blocks AS s
        JOIN blocks AS b ON b.org_id = s.org_id AND b.id = s.block_id
        JOIN containers AS c ON c.org_id = b.org_id AND c.id = b.container_id
        WHERE p_own
          AND s.org_id = v_org
          AND (s.title ILIKE v_like OR s.body ILIKE v_like)
          AND c.workspace_id = p_workspace_id
          AND (p_containers IS NULL OR b.container_id = ANY (p_containers))
          AND b.type = ANY (p_types)
          AND NOT c.is_template AND NOT c.is_builtin AND c.kind <> 'trip'
          AND (b.fields -> 'isTemplate')::text IS DISTINCT FROM 'true'
        LIMIT 400
    ),
    named AS MATERIALIZED (
        SELECT b.id, b.updated_at,
               (0.3 * word_similarity(v_text, lower(f.original_name)))::double precision AS rank,
               f.original_name AS file_name
        FROM files AS f
        JOIN file_refs AS r
          ON r.org_id = f.org_id AND r.container_id = f.container_id AND r.name = f.name
        JOIN blocks AS holder ON holder.org_id = r.org_id AND holder.id = r.block_id
        JOIN blocks AS b
          ON b.org_id = holder.org_id AND b.container_id = holder.container_id
         AND b.id = CASE WHEN holder.type = 'attachment' THEN holder.parent_id ELSE holder.id END
        JOIN containers AS c ON c.org_id = b.org_id AND c.id = b.container_id
        WHERE f.org_id = v_org
          AND (f.original_name ILIKE v_like OR v_text <% f.original_name)
          AND r.in_block
          AND c.workspace_id = p_workspace_id
          AND (p_containers IS NULL OR b.container_id = ANY (p_containers))
          AND b.type = ANY (p_types)
          AND NOT c.is_template AND NOT c.is_builtin AND c.kind <> 'trip'
          AND (b.fields -> 'isTemplate')::text IS DISTINCT FROM 'true'
        LIMIT 400
    ),
    ranked AS (
        SELECT o.id, o.updated_at, o.rank, NULL::text AS file_name FROM own AS o
        UNION ALL
        SELECT n.id, n.updated_at, n.rank, n.file_name FROM named AS n
    )
    SELECT r.id, max(r.rank),
           CASE WHEN bool_or(r.file_name IS NULL) THEN NULL
                ELSE (array_agg(r.file_name ORDER BY r.rank DESC, r.file_name))[1] END
    FROM ranked AS r
    GROUP BY r.id
    ORDER BY max(r.rank) DESC, max(r.updated_at) DESC, r.id
    LIMIT v_lim;
END $$;
REVOKE ALL ON FUNCTION workspace_search_trgm(uuid, uuid[], text[], boolean, text, integer) FROM PUBLIC;

-- EXECUTE on the two helpers only to the server role(s) that read `search_blocks`
-- (and `fvoci` if there is one), never to PUBLIC, as for the paper helpers.
DO $$
DECLARE
    tbl regclass := to_regclass(format('%I.search_blocks', current_schema()));
    grantee text;
BEGIN
    FOR grantee IN
        SELECT DISTINCT quote_ident(r.rolname)
        FROM pg_class AS c
        CROSS JOIN LATERAL aclexplode(c.relacl) AS a
        JOIN pg_roles AS r ON r.oid = a.grantee
        WHERE c.oid = tbl AND a.grantee <> c.relowner AND a.grantee <> 0
          AND a.privilege_type = 'SELECT'
        UNION
        SELECT quote_ident(r.rolname)
        FROM pg_roles AS r
        WHERE r.rolname = 'fvoci' AND r.rolname <> current_user
    LOOP
        EXECUTE format(
            'GRANT EXECUTE ON FUNCTION %I.workspace_search_fts(uuid, uuid[], text[], boolean, tsquery, tsquery, integer) TO %s',
            current_schema(), grantee
        );
        EXECUTE format(
            'GRANT EXECUTE ON FUNCTION %I.workspace_search_trgm(uuid, uuid[], text[], boolean, text, integer) TO %s',
            current_schema(), grantee
        );
    END LOOP;
END $$;

-- What an organization's administrators chose for its embeddings, and the model whose
-- vectors its rows are now. The choice: the platform's hosted model (`hosted`, where the
-- plan lets it), or a provider of the organization's own key (`openai`, `gemini`,
-- `voyage`, or `custom`, an HTTPS endpoint of its own, `endpoint`), the key sealed by the
-- server for the organization (`api_key_sealed`, AES-256-GCM, never readable here), and
-- whether the hosted lane is refused to it (`private_only`). The server resolves the
-- choice against the plan and its own lanes into the active model (`active_*`, all three
-- or none: none is lexical search alone): what every vector of the organization is
-- compared under. A change of the active model leaves the rows of the former model to
-- the embedding job to delete (`purge_pending`), and the text to embed again from the
-- start (`backfill_stage`, `backfill_after`, `backfill_page`: a cursor over the blocks,
-- then the files, then the pages of the library). The job takes the organization that
-- it served the longest ago first (`served_at`), and leaves one whose provider refuses
-- or fails alone until `paused_until`, saying why (`pause_reason`). It resolves an
-- organization with nothing to do again, the one resolved the longest ago first
-- (`resolved_at`; a plan written again forgets it, below), so that one left lexical
-- comes to a model once its plan or the server's lanes let it. A change of endpoint
-- takes the active model away and purges all: two endpoints may serve two models under
-- one name. No index of `resolved_at`: its few reads go over the organizations, and
-- each turn writes it. A personal space has no row that is ever active: the server
-- refuses it, and nothing of it is queued.
CREATE TABLE org_embeddings (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    provider text NOT NULL DEFAULT 'hosted',
    model text NOT NULL DEFAULT '',
    endpoint text,
    api_key_sealed text,
    key_hint text NOT NULL DEFAULT '',
    private_only boolean NOT NULL DEFAULT false,
    active_provider text,
    active_model text,
    active_dimensions smallint,
    activated_at timestamptz,
    purge_pending boolean NOT NULL DEFAULT false,
    backfill_stage text,
    backfill_after uuid,
    backfill_page integer,
    served_at timestamptz,
    resolved_at timestamptz,
    paused_until timestamptz,
    pause_reason text,
    revision bigint NOT NULL DEFAULT 0,
    updated_at timestamptz,
    updated_by uuid,
    CONSTRAINT org_embeddings_pkey PRIMARY KEY (org_id),
    CONSTRAINT org_embeddings_provider_check
        CHECK (provider IN ('hosted', 'openai', 'gemini', 'voyage', 'custom')),
    CONSTRAINT org_embeddings_model_check CHECK (char_length(model) <= 128),
    CONSTRAINT org_embeddings_endpoint_check
        CHECK ((provider = 'custom') = (endpoint IS NOT NULL) AND char_length(endpoint) <= 512),
    CONSTRAINT org_embeddings_key_hint_check CHECK (char_length(key_hint) <= 16),
    CONSTRAINT org_embeddings_active_check
        CHECK (num_nulls(active_provider, active_model, active_dimensions) IN (0, 3)),
    CONSTRAINT org_embeddings_active_provider_check
        CHECK (active_provider IN ('hosted', 'openai', 'gemini', 'voyage', 'custom')),
    CONSTRAINT org_embeddings_active_model_check CHECK (char_length(active_model) BETWEEN 1 AND 128),
    CONSTRAINT org_embeddings_dimensions_check CHECK (active_dimensions = 1024),
    CONSTRAINT org_embeddings_backfill_check
        CHECK (backfill_stage IN ('blocks', 'files', 'pages')
               AND (backfill_page IS NULL OR backfill_stage = 'pages')),
    CONSTRAINT org_embeddings_pause_reason_check CHECK (char_length(pause_reason) <= 200),
    CONSTRAINT org_embeddings_org_id_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE,
    CONSTRAINT org_embeddings_updated_by_fkey
        FOREIGN KEY (updated_by) REFERENCES users (id) ON DELETE SET NULL
);
CREATE INDEX org_embeddings_updated_by_idx ON org_embeddings (updated_by)
    WHERE updated_by IS NOT NULL;
ALTER TABLE org_embeddings ENABLE ROW LEVEL SECURITY;
ALTER TABLE org_embeddings FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON org_embeddings USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- The vectors of one source, a chunk of at most 512 tokens of its text each (`chunk`,
-- from 0), L2-normalized and of 1,024 dimensions, each with the model that made it
-- (`provider`, `model`, `dimensions`): vectors of two models are never compared, and a
-- search reads the rows of the organization's active model alone. A row hangs off the
-- search's own row of its source, with its key, so that an edit or a removal of the
-- source (the trash too) takes its vectors in the same transaction; a block back from
-- the trash is queued again. The index is HNSW over the cosine distance: `m = 16`, the
-- default, keeps each tuple's neighbour lists to about a tenth of its 2 KiB vector;
-- `ef_construction = 128`, twice the default, builds a graph whose recall holds at a
-- small `hnsw.ef_search`, for about twice the time of an insert, which is little next
-- to the call that made the vector. The second index is the organization's rows by
-- model: the purge of a former model, and the exact scan the planner takes for an
-- organization of few rows.
CREATE TABLE block_vectors (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    block_id uuid NOT NULL,
    chunk smallint NOT NULL,
    provider text NOT NULL,
    model text NOT NULL,
    dimensions smallint NOT NULL,
    embedding halfvec(1024) NOT NULL,
    CONSTRAINT block_vectors_pkey PRIMARY KEY (org_id, block_id, chunk),
    CONSTRAINT block_vectors_chunk_check CHECK (chunk BETWEEN 0 AND 63),
    CONSTRAINT block_vectors_dimensions_check CHECK (dimensions = 1024),
    CONSTRAINT block_vectors_org_id_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE,
    CONSTRAINT block_vectors_source_fkey
        FOREIGN KEY (org_id, block_id) REFERENCES search_blocks (org_id, block_id) ON DELETE CASCADE
);
CREATE INDEX block_vectors_embedding_idx ON block_vectors
    USING hnsw (embedding halfvec_cosine_ops) WITH (m = 16, ef_construction = 128);
CREATE INDEX block_vectors_model_idx ON block_vectors (org_id, provider, model, dimensions);
ALTER TABLE block_vectors ENABLE ROW LEVEL SECURITY;
ALTER TABLE block_vectors FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON block_vectors USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- The same, of a file's name and text (what 26A analyzes of it), found through the
-- blocks that show it as the lexical search finds them.
CREATE TABLE file_vectors (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    file_id uuid NOT NULL,
    chunk smallint NOT NULL,
    provider text NOT NULL,
    model text NOT NULL,
    dimensions smallint NOT NULL,
    embedding halfvec(1024) NOT NULL,
    CONSTRAINT file_vectors_pkey PRIMARY KEY (org_id, file_id, chunk),
    CONSTRAINT file_vectors_chunk_check CHECK (chunk BETWEEN 0 AND 63),
    CONSTRAINT file_vectors_dimensions_check CHECK (dimensions = 1024),
    CONSTRAINT file_vectors_org_id_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE,
    CONSTRAINT file_vectors_source_fkey
        FOREIGN KEY (org_id, file_id) REFERENCES files (org_id, id) ON DELETE CASCADE
);
CREATE INDEX file_vectors_embedding_idx ON file_vectors
    USING hnsw (embedding halfvec_cosine_ops) WITH (m = 16, ef_construction = 128);
CREATE INDEX file_vectors_model_idx ON file_vectors (org_id, provider, model, dimensions);
ALTER TABLE file_vectors ENABLE ROW LEVEL SECURITY;
ALTER TABLE file_vectors FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON file_vectors USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- The same, of a page of the library (`library_pages`): the papers' search and the
-- papers like one. A page whose file is in the trash keeps its rows, as it keeps its
-- text, and is no hit while it is there (`dav_nodes.deleted_at`).
CREATE TABLE page_vectors (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    dav_node_id uuid NOT NULL,
    page_number integer NOT NULL,
    chunk smallint NOT NULL,
    provider text NOT NULL,
    model text NOT NULL,
    dimensions smallint NOT NULL,
    embedding halfvec(1024) NOT NULL,
    CONSTRAINT page_vectors_pkey PRIMARY KEY (org_id, dav_node_id, page_number, chunk),
    CONSTRAINT page_vectors_chunk_check CHECK (chunk BETWEEN 0 AND 63),
    CONSTRAINT page_vectors_dimensions_check CHECK (dimensions = 1024),
    CONSTRAINT page_vectors_org_id_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE,
    CONSTRAINT page_vectors_source_fkey
        FOREIGN KEY (org_id, dav_node_id, page_number)
        REFERENCES library_pages (org_id, dav_node_id, page_number) ON DELETE CASCADE
);
CREATE INDEX page_vectors_embedding_idx ON page_vectors
    USING hnsw (embedding halfvec_cosine_ops) WITH (m = 16, ef_construction = 128);
CREATE INDEX page_vectors_model_idx ON page_vectors (org_id, provider, model, dimensions);
ALTER TABLE page_vectors ENABLE ROW LEVEL SECURITY;
ALTER TABLE page_vectors FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON page_vectors USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- What is owed an embedding: one row a source (a block's row of the search, a file, or a
-- page of the library), queued by the triggers below in the transaction that wrote the
-- source, and by the backfill of an organization whose model changed. Its source is the
-- one key of the three that is set (`source_id`, with `page` 0 for a block or a file).
-- `due_at` NULL is owed now; the job's backoff sets it later after a failure, and past
-- the most attempts it gives the row up (`dead_at`, the dead letter) with why. The job
-- takes a retry whose time came before what is owed since (`due_at` before NULLs): a
-- large import, or writes that never stop, never keep it waiting.
-- (`failure`). A write of the source again gives the row a new `generation`, so that a
-- vector made of the text as it was is not written over the new one, and owes it anew;
-- the generations come from one sequence, so that a source removed and written again
-- at the same key (a page of the library replaced) never has a generation it had before.
-- The source's removal takes the row with it.
CREATE SEQUENCE embedding_job_generations AS bigint;
CREATE TABLE embedding_jobs (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    block_id uuid,
    file_id uuid,
    dav_node_id uuid,
    page_number integer,
    source_id uuid GENERATED ALWAYS AS (COALESCE(block_id, file_id, dav_node_id)) STORED,
    page integer GENERATED ALWAYS AS (COALESCE(page_number, 0)) STORED,
    generation bigint NOT NULL DEFAULT nextval('embedding_job_generations'),
    claim_token bigint NOT NULL DEFAULT 0,
    attempts smallint NOT NULL DEFAULT 0,
    due_at timestamptz,
    failure text,
    dead_at timestamptz,
    CONSTRAINT embedding_jobs_pkey PRIMARY KEY (org_id, source_id, page),
    CONSTRAINT embedding_jobs_source_check
        CHECK (num_nonnulls(block_id, file_id, dav_node_id) = 1
               AND (dav_node_id IS NULL) = (page_number IS NULL)),
    CONSTRAINT embedding_jobs_attempts_check CHECK (attempts BETWEEN 0 AND 100),
    CONSTRAINT embedding_jobs_failure_check CHECK (char_length(failure) <= 200),
    CONSTRAINT embedding_jobs_dead_check CHECK (dead_at IS NULL OR failure IS NOT NULL),
    CONSTRAINT embedding_jobs_org_id_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE,
    CONSTRAINT embedding_jobs_block_fkey
        FOREIGN KEY (org_id, block_id) REFERENCES search_blocks (org_id, block_id) ON DELETE CASCADE,
    CONSTRAINT embedding_jobs_file_fkey
        FOREIGN KEY (org_id, file_id) REFERENCES files (org_id, id) ON DELETE CASCADE,
    CONSTRAINT embedding_jobs_page_fkey
        FOREIGN KEY (org_id, dav_node_id, page_number)
        REFERENCES library_pages (org_id, dav_node_id, page_number) ON DELETE CASCADE
) WITH (autovacuum_vacuum_scale_factor = 0.02, autovacuum_analyze_scale_factor = 0.02);
ALTER SEQUENCE embedding_job_generations OWNED BY embedding_jobs.generation;
CREATE INDEX embedding_jobs_due_idx ON embedding_jobs (org_id, due_at, source_id, page)
    WHERE dead_at IS NULL;
CREATE INDEX embedding_jobs_block_idx ON embedding_jobs (org_id, block_id)
    WHERE block_id IS NOT NULL;
CREATE INDEX embedding_jobs_file_idx ON embedding_jobs (org_id, file_id)
    WHERE file_id IS NOT NULL;
CREATE INDEX embedding_jobs_page_idx ON embedding_jobs (org_id, dav_node_id, page_number)
    WHERE dav_node_id IS NOT NULL;
ALTER TABLE embedding_jobs ENABLE ROW LEVEL SECURITY;
ALTER TABLE embedding_jobs FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON embedding_jobs USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- The text of a block's row of the search changed, or the row came (a new block, one
-- back from the trash): it is owed again, and its vectors go in this transaction, where
-- the organization is shared (a personal space sends nothing out) and has an active
-- model, and the container is no diary (a diary is never embedded, whatever
-- organization it were in). The predicate is the one of the job's reading of the text
-- and of the backfill (`fvoci_store::embeddings`), written in each trigger: a trigger's
-- function runs as whoever fired it, who calls no function of the schema.
CREATE FUNCTION search_blocks_owe_embedding() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path FROM CURRENT
    AS $$
BEGIN
    -- Shared lock serializes with `activate_embeddings` (exclusive) so an uncommitted
    -- write never misses both this trigger and the first backfill pass.
    PERFORM pg_advisory_xact_lock_shared(hashtext('org_embeddings_active'), hashtext(NEW.org_id::text));
    IF EXISTS (SELECT 1 FROM org_embeddings AS e
               JOIN organizations AS o ON o.id = e.org_id
               WHERE e.org_id = NEW.org_id AND e.active_model IS NOT NULL
                 AND o.kind = 'shared')
       AND NOT EXISTS (SELECT 1 FROM containers AS c
                       WHERE c.org_id = NEW.org_id AND c.id = (SELECT b.container_id FROM blocks AS b
                                    WHERE b.org_id = NEW.org_id AND b.id = NEW.block_id)
                         AND c.kind = 'diary') THEN
        INSERT INTO embedding_jobs (org_id, block_id) VALUES (NEW.org_id, NEW.block_id)
        ON CONFLICT (org_id, source_id, page) DO UPDATE
            SET generation = nextval('embedding_job_generations'), attempts = 0, due_at = NULL,
                failure = NULL, dead_at = NULL;
    END IF;
    -- After the queue's row: the job holds it, then the vectors.
    IF TG_OP = 'UPDATE' THEN
        DELETE FROM block_vectors WHERE org_id = NEW.org_id AND block_id = NEW.block_id;
    END IF;
    RETURN NULL;
END $$;
REVOKE ALL ON FUNCTION search_blocks_owe_embedding() FROM PUBLIC;
CREATE TRIGGER search_blocks_owe_embedding
    AFTER INSERT ON search_blocks
    FOR EACH ROW EXECUTE FUNCTION search_blocks_owe_embedding();
CREATE TRIGGER search_blocks_text_owes_embedding
    AFTER UPDATE OF title, body ON search_blocks
    FOR EACH ROW
    WHEN (OLD.title IS DISTINCT FROM NEW.title OR OLD.body IS DISTINCT FROM NEW.body)
    EXECUTE FUNCTION search_blocks_owe_embedding();

-- The same of a page of the library whose text changed, or that came: the files of
-- WebDAV and of Zotero's sync, and the office documents, all write their pages here. A
-- library is in no container: the organization alone decides.
CREATE FUNCTION library_pages_owe_embedding() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path FROM CURRENT
    AS $$
BEGIN
    PERFORM pg_advisory_xact_lock_shared(hashtext('org_embeddings_active'), hashtext(NEW.org_id::text));
    IF EXISTS (SELECT 1 FROM org_embeddings AS e
               JOIN organizations AS o ON o.id = e.org_id
               WHERE e.org_id = NEW.org_id AND e.active_model IS NOT NULL
                 AND o.kind = 'shared') THEN
        INSERT INTO embedding_jobs (org_id, dav_node_id, page_number)
        VALUES (NEW.org_id, NEW.dav_node_id, NEW.page_number)
        ON CONFLICT (org_id, source_id, page) DO UPDATE
            SET generation = nextval('embedding_job_generations'), attempts = 0, due_at = NULL,
                failure = NULL, dead_at = NULL;
    END IF;
    -- After the queue's row: the job holds it, then the vectors.
    IF TG_OP = 'UPDATE' THEN
        DELETE FROM page_vectors WHERE org_id = NEW.org_id AND dav_node_id = NEW.dav_node_id
            AND page_number = NEW.page_number;
    END IF;
    RETURN NULL;
END $$;
REVOKE ALL ON FUNCTION library_pages_owe_embedding() FROM PUBLIC;
CREATE TRIGGER library_pages_owe_embedding
    AFTER INSERT ON library_pages
    FOR EACH ROW EXECUTE FUNCTION library_pages_owe_embedding();
CREATE TRIGGER library_pages_text_owes_embedding
    AFTER UPDATE OF content_text ON library_pages
    FOR EACH ROW
    WHEN (OLD.content_text IS DISTINCT FROM NEW.content_text)
    EXECUTE FUNCTION library_pages_owe_embedding();

-- The blocks of a workspace nearest a query's vector, the search's list ranked by
-- vectors (26B), under the same predicate as `workspace_search_fts`: the asker's
-- containers and kinds, no template and no trip, a block's own text (`p_own`) and the
-- files it shows. Only the vectors of `p_provider`'s `p_model` are read: the
-- organization's active model, as the server passes it. `SECURITY DEFINER` as the other
-- search helpers are, the organization bound fail-closed from `fvoci.org`. The
-- index scan goes on past `hnsw.ef_search` until enough rows pass the filter
-- (`hnsw.iterative_scan`), up to `hnsw.max_scan_tuples`: the rows of another
-- organization, or of another workspace, never starve this one's of their places, and
-- an organization of few rows is read exactly through its key. `relaxed_order` gives
-- the rows nearly in order; the last step orders them. A block comes once, at its
-- nearest chunk of its own or of a file it shows, and the limit counts blocks: where the
-- rows read (four a block asked) are of fewer blocks, one long card's chunks or one shown
-- file's, the window is read again four times as wide, until it holds enough blocks or
-- every row there is, up to 32 rows a block asked: a source's most chunks, so that k
-- long cards never hide the k + 1st; a file a block shows many times counts each time.
CREATE FUNCTION workspace_search_nearest(
    p_workspace_id uuid,
    p_containers uuid[],
    p_types text[],
    p_own boolean,
    p_provider text,
    p_model text,
    p_embedding halfvec(1024),
    p_limit integer
) RETURNS TABLE (block_id uuid, distance double precision)
    LANGUAGE plpgsql
    STABLE
    SECURITY DEFINER
    SET search_path FROM CURRENT
    SET plan_cache_mode = force_custom_plan
    SET hnsw.iterative_scan = 'relaxed_order'
    SET hnsw.ef_search = 100
    SET hnsw.max_scan_tuples = 20000
    AS $$
DECLARE
    v_org uuid := (NULLIF(current_setting('fvoci.org', true), ''))::uuid;
    v_lim integer := LEAST(GREATEST(COALESCE(p_limit, 20), 1), 100);
    v_window integer := v_lim * 4;
    v_exact_cap CONSTANT integer := 20000;
    v_own_read integer;
    v_shown_read integer;
    v_own_max double precision;
    v_shown_max double precision;
    v_kth_d double precision;
    v_ids uuid[];
    v_ds double precision[];
BEGIN
    IF v_org IS NULL OR p_workspace_id IS NULL OR p_types IS NULL OR p_own IS NULL
       OR p_provider IS NULL OR p_model IS NULL OR p_embedding IS NULL THEN
        RETURN;
    END IF;
    LOOP
        WITH own AS MATERIALIZED (
            SELECT v.block_id AS id, (v.embedding <=> p_embedding)::double precision AS d
            FROM block_vectors AS v
            JOIN blocks AS b ON b.org_id = v.org_id AND b.id = v.block_id
            JOIN containers AS c ON c.org_id = b.org_id AND c.id = b.container_id
            WHERE p_own
              AND v.org_id = v_org
              AND v.provider = p_provider AND v.model = p_model AND v.dimensions = 1024
              AND c.workspace_id = p_workspace_id
              AND (p_containers IS NULL OR b.container_id = ANY (p_containers))
              AND b.type = ANY (p_types)
              AND NOT c.is_template AND NOT c.is_builtin AND c.kind <> 'trip'
              AND (b.fields -> 'isTemplate')::text IS DISTINCT FROM 'true'
            ORDER BY v.embedding <=> p_embedding
            LIMIT v_window
        ),
        shown AS MATERIALIZED (
            SELECT b.id, (v.embedding <=> p_embedding)::double precision AS d
            FROM file_vectors AS v
            JOIN files AS f ON f.org_id = v.org_id AND f.id = v.file_id
            JOIN file_refs AS r
              ON r.org_id = f.org_id AND r.container_id = f.container_id AND r.name = f.name
            JOIN blocks AS holder ON holder.org_id = r.org_id AND holder.id = r.block_id
            JOIN blocks AS b
              ON b.org_id = holder.org_id AND b.container_id = holder.container_id
             AND b.id = CASE WHEN holder.type = 'attachment' THEN holder.parent_id ELSE holder.id END
            JOIN containers AS c ON c.org_id = b.org_id AND c.id = b.container_id
            WHERE v.org_id = v_org
              AND v.provider = p_provider AND v.model = p_model AND v.dimensions = 1024
              AND r.in_block
              AND c.workspace_id = p_workspace_id
              AND (p_containers IS NULL OR b.container_id = ANY (p_containers))
              AND b.type = ANY (p_types)
              AND NOT c.is_template AND NOT c.is_builtin AND c.kind <> 'trip'
              AND (b.fields -> 'isTemplate')::text IS DISTINCT FROM 'true'
            ORDER BY v.embedding <=> p_embedding
            LIMIT v_window
        ),
        near AS MATERIALIZED (
            SELECT n.id, min(n.d) AS d
            FROM (SELECT * FROM own UNION ALL SELECT * FROM shown) AS n
            GROUP BY n.id
            ORDER BY min(n.d), n.id
            LIMIT v_lim
        )
        SELECT (SELECT count(*) FROM own)::integer,
               (SELECT count(*) FROM shown)::integer,
               (SELECT max(own.d) FROM own),
               (SELECT max(shown.d) FROM shown),
               (SELECT max(near.d) FROM near),
               (SELECT array_agg(near.id ORDER BY near.d, near.id) FROM near),
               (SELECT array_agg(near.d ORDER BY near.d, near.id) FROM near)
        INTO v_own_read, v_shown_read, v_own_max, v_shown_max, v_kth_d, v_ids, v_ds;
        EXIT WHEN v_window >= v_lim * 32
            OR (v_own_read < v_window AND v_shown_read < v_window)
            OR (COALESCE(cardinality(v_ids), 0) >= v_lim
                AND (v_own_read < v_window OR v_own_max >= v_kth_d)
                AND (v_shown_read < v_window OR v_shown_max >= v_kth_d));
        v_window := LEAST(v_window * 4, v_lim * 32);
    END LOOP;
    -- When the global HNSW scan ends short (past max_scan_tuples for a small workspace,
    -- or file fan-out crowding a small window), scan this workspace's own vectors
    -- exactly through `(org_id, block_id, chunk)` and `(org_id, file_id, chunk)`,
    -- bounded by `v_exact_cap`, and merge both results.
    IF COALESCE(cardinality(v_ids), 0) < v_lim THEN
        WITH exact_own AS MATERIALIZED (
            SELECT b.id, (v.embedding <=> p_embedding)::double precision AS d
            FROM containers AS c
            JOIN blocks AS b ON b.org_id = c.org_id AND b.container_id = c.id
            -- Each block's vectors through its key: as a plain join, the planner read
            -- every vector of the organization for a small workspace of a large one.
            CROSS JOIN LATERAL (
                SELECT bv.embedding
                FROM block_vectors AS bv
                WHERE bv.org_id = b.org_id AND bv.block_id = b.id
                  AND bv.provider = p_provider AND bv.model = p_model
                  AND bv.dimensions = 1024
                OFFSET 0
            ) AS v
            WHERE p_own
              AND c.org_id = v_org AND c.workspace_id = p_workspace_id
              AND (p_containers IS NULL OR c.id = ANY (p_containers))
              AND NOT c.is_template AND NOT c.is_builtin AND c.kind <> 'trip'
              AND b.type = ANY (p_types)
              AND (b.fields -> 'isTemplate')::text IS DISTINCT FROM 'true'
            LIMIT v_exact_cap
        ),
        exact_shown AS MATERIALIZED (
            SELECT b.id, (v.embedding <=> p_embedding)::double precision AS d
            FROM containers AS c
            JOIN files AS f ON f.org_id = c.org_id AND f.container_id = c.id
            JOIN file_vectors AS v ON v.org_id = f.org_id AND v.file_id = f.id
            JOIN file_refs AS r
              ON r.org_id = f.org_id AND r.container_id = f.container_id AND r.name = f.name
            JOIN blocks AS holder ON holder.org_id = r.org_id AND holder.id = r.block_id
            JOIN blocks AS b
              ON b.org_id = holder.org_id AND b.container_id = holder.container_id
             AND b.id = CASE WHEN holder.type = 'attachment' THEN holder.parent_id ELSE holder.id END
            WHERE c.org_id = v_org AND c.workspace_id = p_workspace_id
              AND (p_containers IS NULL OR c.id = ANY (p_containers))
              AND NOT c.is_template AND NOT c.is_builtin AND c.kind <> 'trip'
              AND v.provider = p_provider AND v.model = p_model AND v.dimensions = 1024
              AND r.in_block
              AND b.type = ANY (p_types)
              AND (b.fields -> 'isTemplate')::text IS DISTINCT FROM 'true'
            LIMIT v_exact_cap
        ),
        merged AS MATERIALIZED (
            SELECT n.id, min(n.d) AS d
            FROM (
                SELECT u.id, u.d
                FROM unnest(COALESCE(v_ids, ARRAY[]::uuid[]),
                            COALESCE(v_ds, ARRAY[]::double precision[])) AS u(id, d)
                UNION ALL
                SELECT exact_own.id, exact_own.d FROM exact_own
                UNION ALL
                SELECT exact_shown.id, exact_shown.d FROM exact_shown
            ) AS n
            GROUP BY n.id
            ORDER BY min(n.d), n.id
            LIMIT v_lim
        )
        SELECT (SELECT array_agg(merged.id ORDER BY merged.d, merged.id) FROM merged),
               (SELECT array_agg(merged.d ORDER BY merged.d, merged.id) FROM merged)
        INTO v_ids, v_ds;
    END IF;
    RETURN QUERY
    SELECT u.id, u.d
    FROM unnest(COALESCE(v_ids, ARRAY[]::uuid[]),
                COALESCE(v_ds, ARRAY[]::double precision[])) WITH ORDINALITY AS u(id, d, o)
    ORDER BY u.o;
END $$;
REVOKE ALL ON FUNCTION workspace_search_nearest(uuid, uuid[], text[], boolean, text, text, halfvec, integer) FROM PUBLIC;

-- Whether the file of the library `p_node_id` of `p_org` is one `p_caller_id` reads in
-- `p_workspace_id` under the scope `p_scope` (`all`, `mine`, `shared`): the predicate of
-- `paper_search_pages_fts`, word for word, of one file. The searches by vectors of the
-- papers filter by it, row by row, as the index gives them; their owner alone calls it.
CREATE FUNCTION paper_node_is_read(
    p_org uuid,
    p_node_id uuid,
    p_caller_id uuid,
    p_workspace_id uuid,
    p_scope text
) RETURNS boolean
    LANGUAGE sql
    STABLE
    SET search_path FROM CURRENT
    AS $$
    SELECT EXISTS (
        SELECT 1
        FROM dav_nodes AS n
        LEFT JOIN library_items AS li ON li.org_id = n.org_id AND li.dav_node_id = n.id
        WHERE n.org_id = p_org
          AND n.id = p_node_id
          AND n.deleted_at IS NULL
          AND NOT n.is_metadata_hidden
          AND n.kind = 'resource'
          AND (
              (n.root_kind = 'personal' AND n.owner_id = p_caller_id)
              OR (n.root_kind = 'workspace' AND n.workspace_id = p_workspace_id)
          )
          AND (
              (p_scope = 'all' AND (
                  (li.item_key IS NOT NULL AND (
                      (li.owner_id = p_caller_id AND (li.visibility = 'owner' OR li.workspace_id = p_workspace_id))
                      OR (li.visibility = 'workspace' AND li.workspace_id = p_workspace_id)
                  ))
                  OR (li.item_key IS NULL AND (
                      (n.root_kind = 'personal' AND n.owner_id = p_caller_id
                       AND NOT EXISTS (
                           SELECT 1 FROM library_items AS sh
                           JOIN dav_nodes AS sn ON sn.org_id = sh.org_id AND sn.id = sh.dav_node_id
                           WHERE sh.org_id = p_org
                             AND sh.owner_id = p_caller_id
                             AND (sh.visibility = 'owner' OR sh.workspace_id = p_workspace_id)
                             AND sn.blob_id = n.blob_id
                             AND sn.id <> n.id
                             AND sn.deleted_at IS NULL
                       ))
                      OR (n.root_kind = 'workspace' AND n.workspace_id = p_workspace_id)
                  ))
              ))
              OR (p_scope = 'mine' AND (
                  (li.item_key IS NOT NULL
                   AND li.owner_id = p_caller_id
                   AND (li.visibility = 'owner' OR li.workspace_id = p_workspace_id))
                  OR (li.item_key IS NULL AND n.root_kind = 'personal' AND n.owner_id = p_caller_id
                      AND NOT EXISTS (
                          SELECT 1 FROM library_items AS sh
                          JOIN dav_nodes AS sn ON sn.org_id = sh.org_id AND sn.id = sh.dav_node_id
                          WHERE sh.org_id = p_org
                            AND sh.owner_id = p_caller_id
                            AND (sh.visibility = 'owner' OR sh.workspace_id = p_workspace_id)
                            AND sn.blob_id = n.blob_id
                            AND sn.id <> n.id
                            AND sn.deleted_at IS NULL
                      ))
              ))
              OR (p_scope = 'shared' AND (
                  (li.item_key IS NOT NULL AND li.visibility = 'workspace' AND li.workspace_id = p_workspace_id)
                  OR (li.item_key IS NULL AND n.root_kind = 'workspace' AND n.workspace_id = p_workspace_id)
              ))
          )
    )
$$;
REVOKE ALL ON FUNCTION paper_node_is_read(uuid, uuid, uuid, uuid, text) FROM PUBLIC;

-- The pages of the library nearest a vector that `p_caller_id` reads in
-- `p_workspace_id` under `p_scope` (`paper_node_is_read`), in the columns of
-- `paper_search_pages_fts`, the cosine similarity for a score. Bound and set as
-- `workspace_search_nearest` is, and read as it is: a page comes once, at its nearest
-- chunk, and the limit counts pages, the window widened while its chunks are of fewer.
-- Asked for the papers like the file `p_like_node_id`, none of it or of a copy of its
-- blob is read (before the window, which they would fill otherwise), a file comes once,
-- at its nearest page, and the limit counts files; the window widens up to 2,048
-- chunks, past which a few long PDFs nearer than all else may still fill the list.
CREATE FUNCTION paper_search_pages_nearest(
    p_caller_id uuid,
    p_workspace_id uuid,
    p_scope text,
    p_provider text,
    p_model text,
    p_embedding halfvec(1024),
    p_like_node_id uuid,
    p_limit integer
) RETURNS TABLE (
    owner_id uuid,
    library_id text,
    item_key text,
    dav_node_id uuid,
    visibility text,
    title text,
    authors jsonb,
    year bigint,
    doi text,
    venue text,
    citekey text,
    page_number bigint,
    content_text text,
    score double precision,
    cut boolean
)
    LANGUAGE plpgsql
    STABLE
    SECURITY DEFINER
    SET search_path FROM CURRENT
    SET plan_cache_mode = force_custom_plan
    SET hnsw.iterative_scan = 'relaxed_order'
    SET hnsw.ef_search = 100
    SET hnsw.max_scan_tuples = 20000
    AS $$
DECLARE
    v_org uuid := (NULLIF(current_setting('fvoci.org', true), ''))::uuid;
    v_lim integer := LEAST(GREATEST(COALESCE(p_limit, 20), 1), 100);
    v_window integer := v_lim * 4;
    v_cap integer := CASE WHEN p_like_node_id IS NULL THEN v_lim * 32 ELSE 2048 END;
    v_exact_cap CONSTANT integer := 20000;
    v_like_blob uuid;
    v_read integer;
    v_nodes uuid[];
    v_pages integer[];
    v_ds double precision[];
BEGIN
    IF v_org IS NULL OR p_caller_id IS NULL OR p_provider IS NULL OR p_model IS NULL
       OR p_embedding IS NULL OR p_scope NOT IN ('all', 'mine', 'shared') THEN
        RETURN;
    END IF;
    SELECT d.blob_id INTO v_like_blob FROM dav_nodes AS d
    WHERE d.org_id = v_org AND d.id = p_like_node_id;
    LOOP
        WITH chunks AS MATERIALIZED (
            SELECT v.dav_node_id, v.page_number,
                   (v.embedding <=> p_embedding)::double precision AS d
            FROM page_vectors AS v
            WHERE v.org_id = v_org
              AND v.provider = p_provider AND v.model = p_model AND v.dimensions = 1024
              AND v.dav_node_id IS DISTINCT FROM p_like_node_id
              AND (v_like_blob IS NULL OR NOT EXISTS (
                  SELECT 1 FROM dav_nodes AS twin
                  WHERE twin.org_id = v.org_id AND twin.id = v.dav_node_id
                    AND twin.blob_id = v_like_blob))
              AND paper_node_is_read(v_org, v.dav_node_id, p_caller_id, p_workspace_id, p_scope)
            ORDER BY v.embedding <=> p_embedding
            LIMIT v_window
        ),
        near AS MATERIALIZED (
            SELECT DISTINCT ON (c.dav_node_id,
                                CASE WHEN p_like_node_id IS NULL THEN c.page_number END)
                   c.dav_node_id, c.page_number, c.d
            FROM chunks AS c
            ORDER BY c.dav_node_id, CASE WHEN p_like_node_id IS NULL THEN c.page_number END,
                     c.d, c.page_number
        ),
        kept AS MATERIALIZED (
            SELECT * FROM near ORDER BY near.d, near.dav_node_id, near.page_number LIMIT v_lim
        )
        SELECT (SELECT count(*) FROM chunks)::integer,
               (SELECT array_agg(k.dav_node_id ORDER BY k.d, k.dav_node_id, k.page_number) FROM kept AS k),
               (SELECT array_agg(k.page_number ORDER BY k.d, k.dav_node_id, k.page_number) FROM kept AS k),
               (SELECT array_agg(k.d ORDER BY k.d, k.dav_node_id, k.page_number) FROM kept AS k)
        INTO v_read, v_nodes, v_pages, v_ds;
        EXIT WHEN COALESCE(cardinality(v_nodes), 0) >= v_lim OR v_read < v_window
            OR v_window >= v_cap;
        v_window := LEAST(v_window * 4, v_cap);
    END LOOP;
    -- Small-tenant / long-PDF exact fallback via readable `dav_nodes` and
    -- `page_vectors_pkey (org_id, dav_node_id, page_number, chunk)`, bounded by `v_exact_cap`.
    IF COALESCE(cardinality(v_nodes), 0) < v_lim THEN
        WITH readable_nodes AS MATERIALIZED (
            SELECT n.id
            FROM dav_nodes AS n
            WHERE n.org_id = v_org
              AND n.deleted_at IS NULL
              AND NOT n.is_metadata_hidden
              AND n.kind = 'resource'
              AND (
                  (n.root_kind = 'personal' AND n.owner_id = p_caller_id)
                  OR (n.root_kind = 'workspace' AND n.workspace_id = p_workspace_id)
              )
              AND n.id IS DISTINCT FROM p_like_node_id
              AND (v_like_blob IS NULL OR n.blob_id IS DISTINCT FROM v_like_blob)
              AND paper_node_is_read(v_org, n.id, p_caller_id, p_workspace_id, p_scope)
        ),
        exact_chunks AS MATERIALIZED (
            SELECT v.dav_node_id, v.page_number,
                   (v.embedding <=> p_embedding)::double precision AS d
            FROM readable_nodes AS rn
            JOIN page_vectors AS v
              ON v.org_id = v_org AND v.dav_node_id = rn.id
            WHERE v.provider = p_provider AND v.model = p_model AND v.dimensions = 1024
            LIMIT v_exact_cap
        ),
        combined AS (
            SELECT u.dav_node_id, u.page_number, u.d
            FROM unnest(COALESCE(v_nodes, ARRAY[]::uuid[]),
                        COALESCE(v_pages, ARRAY[]::integer[]),
                        COALESCE(v_ds, ARRAY[]::double precision[]))
                AS u(dav_node_id, page_number, d)
            UNION ALL
            SELECT exact_chunks.dav_node_id, exact_chunks.page_number, exact_chunks.d
            FROM exact_chunks
        ),
        near AS MATERIALIZED (
            SELECT DISTINCT ON (c.dav_node_id,
                                CASE WHEN p_like_node_id IS NULL THEN c.page_number END)
                   c.dav_node_id, c.page_number, c.d
            FROM combined AS c
            ORDER BY c.dav_node_id, CASE WHEN p_like_node_id IS NULL THEN c.page_number END,
                     c.d, c.page_number
        ),
        kept AS MATERIALIZED (
            SELECT * FROM near ORDER BY near.d, near.dav_node_id, near.page_number LIMIT v_lim
        )
        SELECT (SELECT array_agg(k.dav_node_id ORDER BY k.d, k.dav_node_id, k.page_number) FROM kept AS k),
               (SELECT array_agg(k.page_number ORDER BY k.d, k.dav_node_id, k.page_number) FROM kept AS k),
               (SELECT array_agg(k.d ORDER BY k.d, k.dav_node_id, k.page_number) FROM kept AS k)
        INTO v_nodes, v_pages, v_ds;
    END IF;
    RETURN QUERY
    SELECT
        COALESCE(li.owner_id, n.owner_id),
        li.library_id,
        li.item_key,
        n.id,
        CASE WHEN li.item_key IS NOT NULL THEN li.visibility
             WHEN n.root_kind = 'workspace' THEN 'workspace'
             ELSE 'owner' END,
        COALESCE(NULLIF(li.title, ''), n.name),
        li.authors,
        li.year::bigint,
        li.doi,
        li.venue,
        li.citekey,
        g.page_number::bigint,
        p.content_text,
        1.0 - g.d,
        false
    FROM unnest(COALESCE(v_nodes, ARRAY[]::uuid[]),
                COALESCE(v_pages, ARRAY[]::integer[]),
                COALESCE(v_ds, ARRAY[]::double precision[]))
        WITH ORDINALITY AS g(dav_node_id, page_number, d, o)
    JOIN dav_nodes AS n ON n.org_id = v_org AND n.id = g.dav_node_id
    JOIN library_pages AS p
      ON p.org_id = v_org AND p.dav_node_id = g.dav_node_id AND p.page_number = g.page_number
    LEFT JOIN LATERAL (
        SELECT item.*
        FROM library_items AS item
        WHERE item.org_id = n.org_id AND item.dav_node_id = n.id
          AND (
              (p_scope = 'all' AND (
                  (item.owner_id = p_caller_id
                   AND (item.visibility = 'owner' OR item.workspace_id = p_workspace_id))
                  OR (item.visibility = 'workspace' AND item.workspace_id = p_workspace_id)
              ))
              OR (p_scope = 'mine' AND item.owner_id = p_caller_id
                  AND (item.visibility = 'owner' OR item.workspace_id = p_workspace_id))
              OR (p_scope = 'shared'
                  AND item.visibility = 'workspace' AND item.workspace_id = p_workspace_id)
          )
        ORDER BY (item.owner_id = p_caller_id) DESC, item.updated_at DESC,
                 item.owner_id, item.library_id, item.item_key
        LIMIT CASE WHEN p_like_node_id IS NOT NULL THEN 1 ELSE NULL END
    ) AS li ON true
    ORDER BY g.o;
END $$;
REVOKE ALL ON FUNCTION paper_search_pages_nearest(uuid, uuid, text, text, text, halfvec, uuid, integer) FROM PUBLIC;

-- The papers like the file of the library `p_node_id`, each at its nearest page, nearest
-- first, as `paper_search_pages_nearest` answers them: nearest to the paper's own vector, the
-- mean of its first 256 chunks' vectors of the active model, normalized. Vectors
-- already made, nothing asked of a provider. None where `p_caller_id` does not read
-- the paper in `p_workspace_id`, or it has no vector of the model.
CREATE FUNCTION paper_search_similar(
    p_caller_id uuid,
    p_workspace_id uuid,
    p_node_id uuid,
    p_provider text,
    p_model text,
    p_limit integer
) RETURNS TABLE (
    owner_id uuid,
    library_id text,
    item_key text,
    dav_node_id uuid,
    visibility text,
    title text,
    authors jsonb,
    year bigint,
    doi text,
    venue text,
    citekey text,
    page_number bigint,
    content_text text,
    score double precision,
    cut boolean
)
    LANGUAGE plpgsql
    STABLE
    SECURITY DEFINER
    SET search_path FROM CURRENT
    AS $$
DECLARE
    v_org uuid := (NULLIF(current_setting('fvoci.org', true), ''))::uuid;
    v_vector halfvec(1024);
BEGIN
    IF v_org IS NULL OR p_caller_id IS NULL OR p_node_id IS NULL
       OR NOT paper_node_is_read(v_org, p_node_id, p_caller_id, p_workspace_id, 'all') THEN
        RETURN;
    END IF;
    SELECT l2_normalize(avg(c.embedding)) INTO v_vector
    FROM (
        SELECT v.embedding FROM page_vectors AS v
        WHERE v.org_id = v_org AND v.dav_node_id = p_node_id
          AND v.provider = p_provider AND v.model = p_model AND v.dimensions = 1024
        ORDER BY v.page_number, v.chunk
        LIMIT 256
    ) AS c;
    IF v_vector IS NULL OR l2_norm(v_vector) = 0 THEN
        RETURN;
    END IF;
    RETURN QUERY SELECT * FROM paper_search_pages_nearest(
        p_caller_id, p_workspace_id, 'all', p_provider, p_model, v_vector, p_node_id, p_limit);
END $$;
REVOKE ALL ON FUNCTION paper_search_similar(uuid, uuid, uuid, text, text, integer) FROM PUBLIC;

-- Whether the file of the library `p_node_id`, read by `p_caller_id` in `p_workspace_id`
-- as `paper_search_similar` reads it, still has an embedding job owed and no vector of
-- the model: the paper is being indexed. False where the caller does not read it, as
-- for a file that is not there, so that the answer tells nothing of another's files.
CREATE FUNCTION paper_seed_pending(
    p_caller_id uuid,
    p_workspace_id uuid,
    p_node_id uuid,
    p_provider text,
    p_model text
) RETURNS boolean
    LANGUAGE plpgsql
    STABLE
    SECURITY DEFINER
    SET search_path FROM CURRENT
    AS $$
DECLARE
    v_org uuid := (NULLIF(current_setting('fvoci.org', true), ''))::uuid;
BEGIN
    IF v_org IS NULL OR p_caller_id IS NULL OR p_node_id IS NULL
       OR NOT paper_node_is_read(v_org, p_node_id, p_caller_id, p_workspace_id, 'all') THEN
        RETURN false;
    END IF;
    RETURN EXISTS (
        SELECT 1 FROM embedding_jobs AS j
        WHERE j.org_id = v_org AND j.dav_node_id = p_node_id AND j.dead_at IS NULL
    ) AND NOT EXISTS (
        SELECT 1 FROM page_vectors AS v
        WHERE v.org_id = v_org AND v.dav_node_id = p_node_id
          AND v.provider = p_provider AND v.model = p_model AND v.dimensions = 1024
    );
END $$;
REVOKE ALL ON FUNCTION paper_seed_pending(uuid, uuid, uuid, text, text) FROM PUBLIC;

-- EXECUTE on the three helpers by vectors only to the server role(s) that read
-- `search_blocks` (and `fvoci` if there is one), never to PUBLIC, as for the others; and
-- to them the queue's sequence of generations, as the roles' default privileges would.
DO $$
DECLARE
    tbl regclass := to_regclass(format('%I.search_blocks', current_schema()));
    grantee text;
BEGIN
    FOR grantee IN
        SELECT DISTINCT quote_ident(r.rolname)
        FROM pg_class AS c
        CROSS JOIN LATERAL aclexplode(c.relacl) AS a
        JOIN pg_roles AS r ON r.oid = a.grantee
        WHERE c.oid = tbl AND a.grantee <> c.relowner AND a.grantee <> 0
          AND a.privilege_type = 'SELECT'
        UNION
        SELECT quote_ident(r.rolname)
        FROM pg_roles AS r
        WHERE r.rolname = 'fvoci' AND r.rolname <> current_user
    LOOP
        EXECUTE format(
            'GRANT EXECUTE ON FUNCTION %I.workspace_search_nearest(uuid, uuid[], text[], boolean, text, text, halfvec, integer) TO %s',
            current_schema(), grantee
        );
        EXECUTE format(
            'GRANT EXECUTE ON FUNCTION %I.paper_search_pages_nearest(uuid, uuid, text, text, text, halfvec, uuid, integer) TO %s',
            current_schema(), grantee
        );
        EXECUTE format(
            'GRANT EXECUTE ON FUNCTION %I.paper_search_similar(uuid, uuid, uuid, text, text, integer) TO %s',
            current_schema(), grantee
        );
        EXECUTE format(
            'GRANT EXECUTE ON FUNCTION %I.paper_seed_pending(uuid, uuid, uuid, text, text) TO %s',
            current_schema(), grantee
        );
        -- The triggers that owe an embedding draw the queue's generations as the writer.
        EXECUTE format(
            'GRANT USAGE ON SEQUENCE %I.embedding_job_generations TO %s',
            current_schema(), grantee
        );
    END LOOP;
END $$;

-- ======================================================================================
-- 8. Learning, forms and consents, calendar and meetings, trips and maps.
-- ======================================================================================

-- Personal per-user FSRS spaced-repetition flashcards (Q/A and `{{cloze}}`) with optional
-- typed source anchors (`wiki`, `card`, `unit`, `file`, forward-compatible `paper`, and
-- `reader`: a reader item, its highlight named by `source_section_anchor` `hl-<id>`).
-- Strictly per-user (`user_id`), org-walled (`org_wall`), never broadcast or shared.
CREATE TABLE fsrs_cards (
    id uuid NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    workspace_id uuid NOT NULL,
    user_id uuid NOT NULL,
    deck_container_id uuid,
    card_kind text NOT NULL,
    front text NOT NULL,
    back text NOT NULL DEFAULT '',
    cloze_index integer NOT NULL DEFAULT 1,
    tags jsonb NOT NULL DEFAULT '[]',
    source_kind text,
    source_container_id uuid,
    source_target_id text,
    source_page_number integer,
    source_section_anchor text NOT NULL DEFAULT '',
    source_quote text NOT NULL DEFAULT '',
    state smallint NOT NULL DEFAULT 0,
    stability double precision NOT NULL DEFAULT 0,
    difficulty double precision NOT NULL DEFAULT 0,
    elapsed_days double precision NOT NULL DEFAULT 0,
    scheduled_days double precision NOT NULL DEFAULT 0,
    reps integer NOT NULL DEFAULT 0,
    lapses integer NOT NULL DEFAULT 0,
    due_at timestamptz NOT NULL,
    last_review_at timestamptz,
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    CONSTRAINT fsrs_cards_pkey PRIMARY KEY (org_id, id),
    CONSTRAINT fsrs_cards_kind_check CHECK (card_kind IN ('qa', 'cloze')),
    CONSTRAINT fsrs_cards_front_check CHECK (char_length(front) BETWEEN 1 AND 10000),
    CONSTRAINT fsrs_cards_back_check CHECK (char_length(back) <= 10000),
    CONSTRAINT fsrs_cards_cloze_index_check CHECK (cloze_index BETWEEN 1 AND 50),
    CONSTRAINT fsrs_cards_tags_check CHECK (jsonb_typeof(tags) = 'array'),
    CONSTRAINT fsrs_cards_source_kind_check
        CHECK (source_kind IS NULL
            OR source_kind IN ('wiki', 'card', 'unit', 'file', 'paper', 'reader')),
    CONSTRAINT fsrs_cards_source_shape_check CHECK (
        (source_kind IS NULL
            AND source_container_id IS NULL
            AND source_target_id IS NULL
            AND source_page_number IS NULL
            AND source_section_anchor = ''
            AND source_quote = '')
        OR (source_kind IN ('wiki', 'card', 'unit', 'file')
            AND source_container_id IS NOT NULL
            AND source_target_id IS NOT NULL
            AND char_length(source_target_id) BETWEEN 1 AND 255)
        OR (source_kind = 'paper'
            AND source_target_id IS NOT NULL
            AND char_length(source_target_id) BETWEEN 1 AND 255)
        OR (source_kind = 'reader'
            AND source_container_id IS NULL
            AND source_target_id IS NOT NULL
            AND char_length(source_target_id) BETWEEN 1 AND 255)
    ),
    CONSTRAINT fsrs_cards_source_page_check
        CHECK (source_page_number IS NULL OR source_page_number BETWEEN 1 AND 100000),
    CONSTRAINT fsrs_cards_source_section_check CHECK (char_length(source_section_anchor) <= 256),
    CONSTRAINT fsrs_cards_source_quote_check CHECK (char_length(source_quote) <= 500),
    CONSTRAINT fsrs_cards_state_check CHECK (state BETWEEN 0 AND 3),
    CONSTRAINT fsrs_cards_metrics_check CHECK (
        stability >= 0 AND difficulty >= 0 AND difficulty <= 10
        AND elapsed_days >= 0 AND scheduled_days >= 0
        AND reps >= 0 AND lapses >= 0
    ),
    CONSTRAINT fsrs_cards_workspace_org_fkey
        FOREIGN KEY (org_id, workspace_id) REFERENCES workspaces (org_id, id) ON DELETE CASCADE,
    CONSTRAINT fsrs_cards_user_id_fkey
        FOREIGN KEY (user_id) REFERENCES users (id) ON DELETE CASCADE,
    CONSTRAINT fsrs_cards_deck_container_org_fkey
        FOREIGN KEY (org_id, deck_container_id) REFERENCES containers (org_id, id)
        ON DELETE SET NULL (deck_container_id)
);
CREATE INDEX fsrs_cards_user_due_idx
    ON fsrs_cards (org_id, workspace_id, user_id, due_at, id);
CREATE INDEX fsrs_cards_user_idx ON fsrs_cards (user_id);
CREATE INDEX fsrs_cards_deck_container_idx
    ON fsrs_cards (org_id, deck_container_id)
    WHERE deck_container_id IS NOT NULL;
CREATE INDEX fsrs_cards_source_idx
    ON fsrs_cards (org_id, workspace_id, user_id, source_kind, source_target_id)
    WHERE source_kind IS NOT NULL;
ALTER TABLE fsrs_cards ENABLE ROW LEVEL SECURITY;
ALTER TABLE fsrs_cards FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON fsrs_cards USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- Immutable per-user FSRS review log capturing each rating transition on an `fsrs_cards` row.
CREATE TABLE fsrs_review_logs (
    id uuid NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    card_id uuid NOT NULL,
    user_id uuid NOT NULL,
    rating smallint NOT NULL,
    state_before smallint NOT NULL,
    state_after smallint NOT NULL,
    stability_before double precision NOT NULL,
    stability_after double precision NOT NULL,
    difficulty_before double precision NOT NULL,
    difficulty_after double precision NOT NULL,
    elapsed_days double precision NOT NULL,
    scheduled_days double precision NOT NULL,
    reviewed_at timestamptz NOT NULL,
    CONSTRAINT fsrs_review_logs_pkey PRIMARY KEY (org_id, id),
    CONSTRAINT fsrs_review_logs_rating_check CHECK (rating BETWEEN 1 AND 4),
    CONSTRAINT fsrs_review_logs_state_check
        CHECK (state_before BETWEEN 0 AND 3 AND state_after BETWEEN 0 AND 3),
    CONSTRAINT fsrs_review_logs_metrics_check CHECK (
        stability_before >= 0 AND stability_after >= 0
        AND difficulty_before >= 0 AND difficulty_before <= 10
        AND difficulty_after >= 0 AND difficulty_after <= 10
        AND elapsed_days >= 0 AND scheduled_days >= 0
    ),
    CONSTRAINT fsrs_review_logs_card_org_fkey
        FOREIGN KEY (org_id, card_id) REFERENCES fsrs_cards (org_id, id) ON DELETE CASCADE,
    CONSTRAINT fsrs_review_logs_user_id_fkey
        FOREIGN KEY (user_id) REFERENCES users (id) ON DELETE CASCADE
);
CREATE INDEX fsrs_review_logs_card_idx
    ON fsrs_review_logs (org_id, card_id, reviewed_at DESC);
CREATE INDEX fsrs_review_logs_user_idx
    ON fsrs_review_logs (user_id, reviewed_at DESC);
ALTER TABLE fsrs_review_logs ENABLE ROW LEVEL SECURITY;
ALTER TABLE fsrs_review_logs FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON fsrs_review_logs USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- The reader of a workspace: the feeds its members subscribe to (RSS 2.0 and Atom 1.0),
-- read by the server through the guard of the addresses people name, at most 200 for a
-- workspace (`fvoci_model::reader::MAX_FEEDS`). `etag` and `last_modified` are the
-- validators of the feed's last answer, sent back to ask whether it changed;
-- `last_error` is the code of the last refresh that failed, empty after one that did
-- not; `refresh_claimed_at` is when a refresh last began, which a refresh within the
-- cooldown does not take (compare-and-set, no transaction over the fetch).
CREATE TABLE reader_feeds (
    id uuid NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    workspace_id uuid NOT NULL,
    created_by uuid,
    title text NOT NULL DEFAULT '',
    feed_url text NOT NULL,
    site_url text NOT NULL DEFAULT '',
    folder text NOT NULL DEFAULT '',
    etag text NOT NULL DEFAULT '',
    last_modified text NOT NULL DEFAULT '',
    last_fetched_at timestamptz,
    last_error text NOT NULL DEFAULT '',
    refresh_claimed_at timestamptz,
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    CONSTRAINT reader_feeds_pkey PRIMARY KEY (org_id, id),
    CONSTRAINT reader_feeds_url_key UNIQUE (org_id, workspace_id, feed_url),
    CONSTRAINT reader_feeds_title_check CHECK (char_length(title) <= 300),
    CONSTRAINT reader_feeds_feed_url_check
        CHECK (char_length(feed_url) BETWEEN 1 AND 2048 AND feed_url ~ '^https?://'),
    CONSTRAINT reader_feeds_site_url_check CHECK (
        site_url = '' OR (char_length(site_url) <= 2048 AND site_url ~ '^https?://')),
    CONSTRAINT reader_feeds_folder_check CHECK (char_length(folder) <= 60),
    CONSTRAINT reader_feeds_validators_check
        CHECK (char_length(etag) <= 256 AND char_length(last_modified) <= 64),
    CONSTRAINT reader_feeds_last_error_check CHECK (char_length(last_error) <= 64),
    CONSTRAINT reader_feeds_workspace_org_fkey
        FOREIGN KEY (org_id, workspace_id) REFERENCES workspaces (org_id, id) ON DELETE CASCADE,
    CONSTRAINT reader_feeds_created_by_fkey
        FOREIGN KEY (created_by) REFERENCES users (id) ON DELETE SET NULL
);
CREATE INDEX reader_feeds_created_by_idx ON reader_feeds (created_by);
ALTER TABLE reader_feeds ENABLE ROW LEVEL SECURITY;
ALTER TABLE reader_feeds FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON reader_feeds USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- What the reader of a workspace keeps: a page clipped from its address (`clip`) or an
-- entry of a feed (`rss`), once per address in a workspace, at most 20,000 for a
-- workspace (`fvoci_model::reader::MAX_ITEMS`). `content_markdown` is the page as the
-- server read it then, Markdown with no HTML, kept when the address no longer answers;
-- an entry keeps its feed's text of it. An entry stays when its feed goes (`feed_id`
-- NULL). The marks (`is_read`, `is_starred`, `is_archived`) and the tags are the
-- workspace's: a shared workspace triages its reading room together.
CREATE TABLE reader_items (
    id uuid NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    workspace_id uuid NOT NULL,
    feed_id uuid,
    saved_by uuid,
    source_kind text NOT NULL,
    url text NOT NULL,
    canonical_url text NOT NULL DEFAULT '',
    title text NOT NULL,
    site_name text NOT NULL DEFAULT '',
    author text NOT NULL DEFAULT '',
    excerpt text NOT NULL DEFAULT '',
    content_markdown text NOT NULL DEFAULT '',
    reading_minutes integer NOT NULL DEFAULT 0,
    published_at timestamptz,
    is_read boolean NOT NULL DEFAULT false,
    is_starred boolean NOT NULL DEFAULT false,
    is_archived boolean NOT NULL DEFAULT false,
    tags_json jsonb NOT NULL DEFAULT '[]',
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    CONSTRAINT reader_items_pkey PRIMARY KEY (org_id, id),
    CONSTRAINT reader_items_url_key UNIQUE (org_id, workspace_id, url),
    CONSTRAINT reader_items_source_kind_check CHECK (source_kind IN ('clip', 'rss')),
    CONSTRAINT reader_items_clip_has_no_feed_check
        CHECK (source_kind = 'rss' OR feed_id IS NULL),
    CONSTRAINT reader_items_url_check
        CHECK (char_length(url) BETWEEN 1 AND 2048 AND url ~ '^https?://'),
    CONSTRAINT reader_items_canonical_url_check CHECK (
        canonical_url = ''
        OR (char_length(canonical_url) <= 2048 AND canonical_url ~ '^https?://')),
    CONSTRAINT reader_items_text_check CHECK (
        char_length(title) BETWEEN 1 AND 500
        AND char_length(site_name) <= 200
        AND char_length(author) <= 200
        AND char_length(excerpt) <= 1000),
    CONSTRAINT reader_items_content_check CHECK (char_length(content_markdown) <= 100000),
    CONSTRAINT reader_items_reading_minutes_check CHECK (reading_minutes BETWEEN 0 AND 10000),
    CONSTRAINT reader_items_tags_check
        CHECK (jsonb_typeof(tags_json) = 'array' AND jsonb_array_length(tags_json) <= 10),
    CONSTRAINT reader_items_workspace_org_fkey
        FOREIGN KEY (org_id, workspace_id) REFERENCES workspaces (org_id, id) ON DELETE CASCADE,
    CONSTRAINT reader_items_feed_org_fkey
        FOREIGN KEY (org_id, feed_id) REFERENCES reader_feeds (org_id, id)
        ON DELETE SET NULL (feed_id),
    CONSTRAINT reader_items_saved_by_fkey
        FOREIGN KEY (saved_by) REFERENCES users (id) ON DELETE SET NULL
);
CREATE INDEX reader_items_list_idx
    ON reader_items (org_id, workspace_id, is_archived, created_at DESC, id DESC);
CREATE INDEX reader_items_starred_idx
    ON reader_items (org_id, workspace_id, created_at DESC, id DESC)
    WHERE is_starred;
CREATE INDEX reader_items_feed_idx
    ON reader_items (org_id, feed_id, created_at DESC, id DESC)
    WHERE feed_id IS NOT NULL;
CREATE INDEX reader_items_saved_by_idx ON reader_items (saved_by);
ALTER TABLE reader_items ENABLE ROW LEVEL SECURITY;
ALTER TABLE reader_items FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON reader_items USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- A passage of a reader item that a member marked, with a note and a color: seen by the
-- workspace, changed by its author alone, gone with the item and with its author's
-- account. Offsets are UTF-16 code units of the item's rendered text (up to 200,000,
-- matching 2 * 100,000 scalar values). `fsrs_card_id` is
-- the author's own FSRS card made from it (the card's source names it back), NULL once
-- that card is gone; nobody else is told of it.
CREATE TABLE reader_highlights (
    id uuid NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    workspace_id uuid NOT NULL,
    item_id uuid NOT NULL,
    created_by uuid NOT NULL,
    quote_text text NOT NULL,
    note text NOT NULL DEFAULT '',
    color text NOT NULL DEFAULT 'yellow',
    start_offset integer NOT NULL,
    end_offset integer NOT NULL,
    fsrs_card_id uuid,
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    CONSTRAINT reader_highlights_pkey PRIMARY KEY (org_id, id),
    CONSTRAINT reader_highlights_quote_check CHECK (char_length(quote_text) BETWEEN 1 AND 4000),
    CONSTRAINT reader_highlights_note_check CHECK (char_length(note) <= 2000),
    CONSTRAINT reader_highlights_color_check
        CHECK (color IN ('yellow', 'green', 'blue', 'pink')),
    CONSTRAINT reader_highlights_offsets_check
        CHECK (start_offset >= 0 AND end_offset > start_offset AND end_offset <= 200000),
    CONSTRAINT reader_highlights_workspace_org_fkey
        FOREIGN KEY (org_id, workspace_id) REFERENCES workspaces (org_id, id) ON DELETE CASCADE,
    CONSTRAINT reader_highlights_item_org_fkey
        FOREIGN KEY (org_id, item_id) REFERENCES reader_items (org_id, id) ON DELETE CASCADE,
    CONSTRAINT reader_highlights_created_by_fkey
        FOREIGN KEY (created_by) REFERENCES users (id) ON DELETE CASCADE,
    CONSTRAINT reader_highlights_fsrs_card_org_fkey
        FOREIGN KEY (org_id, fsrs_card_id) REFERENCES fsrs_cards (org_id, id)
        ON DELETE SET NULL (fsrs_card_id)
);
CREATE INDEX reader_highlights_item_idx
    ON reader_highlights (org_id, item_id, start_offset, id);
CREATE INDEX reader_highlights_workspace_idx ON reader_highlights (org_id, workspace_id);
CREATE INDEX reader_highlights_created_by_idx ON reader_highlights (created_by);
CREATE INDEX reader_highlights_fsrs_card_idx
    ON reader_highlights (org_id, fsrs_card_id)
    WHERE fsrs_card_id IS NOT NULL;
ALTER TABLE reader_highlights ENABLE ROW LEVEL SECURITY;
ALTER TABLE reader_highlights FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON reader_highlights USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE course_exams (
    id uuid NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    container_id uuid NOT NULL,
    title text NOT NULL,
    exam_date text,
    max_score double precision NOT NULL,
    description text NOT NULL DEFAULT '',
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    results_published_at timestamptz,
    published_average_score double precision,
    published_score_bucket bigint,
    published_submission_count bigint,
    -- The day of a course's exam ends where its course says (`local`: wherever one is;
    -- `utc`; `aoe`: Anywhere on Earth, UTC-12), as a board's due property's days do.
    deadline_tz_mode text NOT NULL DEFAULT 'local'
        CONSTRAINT course_exams_deadline_tz_mode_check
            CHECK (deadline_tz_mode IN ('local', 'utc', 'aoe')),
    CONSTRAINT course_exams_pkey PRIMARY KEY (org_id, id),
    CONSTRAINT course_exams_max_score_check CHECK ((max_score > (0)::double precision)
        AND (max_score <= (1000000000)::double precision))
);
CREATE INDEX course_exams_container_idx
    ON course_exams (org_id, container_id, exam_date, created_at, id);
CREATE TRIGGER course_exams_course_of_its_organization
    BEFORE INSERT OR UPDATE OF container_id, org_id ON course_exams
    FOR EACH ROW EXECUTE FUNCTION course_child_of_its_course();
ALTER TABLE course_exams ENABLE ROW LEVEL SECURITY;
ALTER TABLE course_exams FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON course_exams USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE course_meetings (
    id uuid NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    container_id uuid NOT NULL,
    title text NOT NULL,
    starts_at timestamptz NOT NULL,
    location text NOT NULL DEFAULT '',
    unit_ids jsonb NOT NULL DEFAULT '[]',
    presenter_id uuid,
    host_id uuid,
    notes text NOT NULL DEFAULT '',
    notified_at timestamptz,
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    CONSTRAINT course_meetings_pkey PRIMARY KEY (org_id, id)
);
CREATE INDEX course_meetings_container_idx
    ON course_meetings (org_id, container_id, starts_at, id);
CREATE INDEX course_meetings_org_starts_at_idx
    ON course_meetings (org_id, starts_at, id);
CREATE INDEX course_meetings_upcoming_idx ON course_meetings (starts_at)
    WHERE notified_at IS NULL;
CREATE TRIGGER course_meetings_course_of_its_organization
    BEFORE INSERT OR UPDATE OF container_id, org_id ON course_meetings
    FOR EACH ROW EXECUTE FUNCTION course_child_of_its_course();
ALTER TABLE course_meetings ENABLE ROW LEVEL SECURITY;
ALTER TABLE course_meetings FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON course_meetings USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE course_schedules (
    container_id uuid NOT NULL,
    start_date text NOT NULL,
    target_date text NOT NULL,
    study_days smallint NOT NULL,
    updated_at timestamptz NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    CONSTRAINT course_schedules_pkey PRIMARY KEY (container_id, org_id),
    CONSTRAINT course_schedules_study_days_check CHECK (study_days >= 1 AND study_days <= 127)
);
ALTER TABLE course_schedules ENABLE ROW LEVEL SECURITY;
ALTER TABLE course_schedules FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON course_schedules USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE exam_scores (
    exam_id uuid NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    container_id uuid NOT NULL,
    user_id uuid NOT NULL,
    score double precision NOT NULL,
    note text NOT NULL DEFAULT '',
    updated_at timestamptz NOT NULL,
    CONSTRAINT exam_scores_pkey PRIMARY KEY (exam_id, org_id, user_id),
    CONSTRAINT exam_scores_score_check CHECK ((score >= (0)::double precision)
        AND (score <= (1000000000)::double precision))
);
CREATE INDEX exam_scores_container_user_idx ON exam_scores (org_id, container_id, user_id);
CREATE INDEX exam_scores_user_idx ON exam_scores (user_id);
CREATE TRIGGER exam_scores_course_of_its_organization
    BEFORE INSERT OR UPDATE OF container_id, org_id ON exam_scores
    FOR EACH ROW EXECUTE FUNCTION course_child_of_its_course();
ALTER TABLE exam_scores ENABLE ROW LEVEL SECURITY;
ALTER TABLE exam_scores FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON exam_scores USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE unit_notes (
    id uuid NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    unit_id uuid NOT NULL,
    container_id uuid NOT NULL,
    user_id uuid NOT NULL,
    kind text NOT NULL,
    content text NOT NULL,
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    CONSTRAINT unit_notes_pkey PRIMARY KEY (org_id, id),
    CONSTRAINT unit_notes_kind_check CHECK (kind IN ('question', 'mistake', 'review'))
);
CREATE INDEX unit_notes_container_user_unit_created_idx
    ON unit_notes (org_id, container_id, user_id, unit_id, created_at DESC);
CREATE INDEX unit_notes_user_idx ON unit_notes (user_id);
CREATE TRIGGER unit_notes_course_of_its_organization
    BEFORE INSERT OR UPDATE OF container_id, org_id ON unit_notes
    FOR EACH ROW EXECUTE FUNCTION course_child_of_its_course();
ALTER TABLE unit_notes ENABLE ROW LEVEL SECURITY;
ALTER TABLE unit_notes FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON unit_notes USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE unit_progress (
    unit_id uuid NOT NULL,
    container_id uuid NOT NULL,
    user_id uuid NOT NULL,
    completed_at timestamptz,
    planned_date text,
    last_position text,
    updated_at timestamptz NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    CONSTRAINT unit_progress_pkey PRIMARY KEY (unit_id, org_id, user_id)
);
CREATE INDEX unit_progress_container_completed_idx
    ON unit_progress (org_id, container_id, completed_at);
CREATE INDEX unit_progress_container_user_idx ON unit_progress (org_id, container_id, user_id);
CREATE INDEX unit_progress_user_idx ON unit_progress (user_id);
CREATE TRIGGER unit_progress_course_of_its_organization
    BEFORE INSERT OR UPDATE OF container_id, org_id ON unit_progress
    FOR EACH ROW EXECUTE FUNCTION course_child_of_its_course();
ALTER TABLE unit_progress ENABLE ROW LEVEL SECURITY;
ALTER TABLE unit_progress FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON unit_progress USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE unit_reviews (
    id uuid NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    unit_id uuid NOT NULL,
    container_id uuid NOT NULL,
    user_id uuid NOT NULL,
    scheduled_date text NOT NULL,
    completed_at timestamptz,
    interval_days integer NOT NULL,
    notified_at timestamptz,
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    CONSTRAINT unit_reviews_pkey PRIMARY KEY (org_id, id),
    CONSTRAINT unit_reviews_interval_days_check CHECK (interval_days >= 1
        AND interval_days <= 3650)
);
CREATE INDEX unit_reviews_container_user_unit_idx
    ON unit_reviews (org_id, container_id, user_id, unit_id);
CREATE INDEX unit_reviews_due_notify_idx ON unit_reviews (scheduled_date, created_at, id)
    WHERE completed_at IS NULL AND notified_at IS NULL;
CREATE INDEX unit_reviews_user_idx ON unit_reviews (user_id);
CREATE INDEX unit_reviews_user_scheduled_idx ON unit_reviews (org_id, user_id, scheduled_date);
CREATE INDEX unit_reviews_user_pending_scheduled_idx
    ON unit_reviews (org_id, user_id, scheduled_date, created_at, id)
    WHERE completed_at IS NULL;
CREATE TRIGGER unit_reviews_course_of_its_organization
    BEFORE INSERT OR UPDATE OF container_id, org_id ON unit_reviews
    FOR EACH ROW EXECUTE FUNCTION course_child_of_its_course();
ALTER TABLE unit_reviews ENABLE ROW LEVEL SECURITY;
ALTER TABLE unit_reviews FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON unit_reviews USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE meeting_attendance (
    meeting_id uuid NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    user_id uuid NOT NULL,
    status text NOT NULL,
    updated_at timestamptz NOT NULL,
    CONSTRAINT meeting_attendance_pkey PRIMARY KEY (meeting_id, org_id, user_id),
    CONSTRAINT meeting_attendance_status_check CHECK (status IN (
        'present', 'late', 'absent', 'excused'))
);
CREATE INDEX meeting_attendance_meeting_idx ON meeting_attendance (org_id, meeting_id);
CREATE INDEX meeting_attendance_user_idx ON meeting_attendance (user_id);
ALTER TABLE meeting_attendance ENABLE ROW LEVEL SECURITY;
ALTER TABLE meeting_attendance FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON meeting_attendance USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- An intake form takes cards from people outside: it is of a board, and of an
-- organization that people work in together, never of an account's own space.
CREATE FUNCTION board_forms_of_shared_boards() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path FROM CURRENT
    AS $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM containers AS c
                   JOIN organizations AS o ON o.id = c.org_id
                   WHERE c.id = NEW.container_id AND c.org_id = NEW.org_id
                     AND c.kind = 'board' AND o.kind = 'shared') THEN
        RAISE EXCEPTION 'an intake form is of a board of a shared organization'
            USING ERRCODE = 'restrict_violation';
    END IF;
    RETURN NEW;
END $$;
REVOKE ALL ON FUNCTION board_forms_of_shared_boards() FROM PUBLIC;

-- A board's public intake forms: whoever holds a form's token sends cards to the
-- board without an account. `fields` are the properties asked, `default_properties`
-- and `random_assignment` what the server sets on every card unasked, and
-- `assignment_counts` how many cards each option of the assignment got (its
-- `balanced` strategy). The token is the server's secret, as a public link's is; the
-- admins read it again to copy the address. A form goes with its board, also into the
-- trash, and comes back with it closed (`deleted_containers.board_forms`).
CREATE TABLE board_forms (
    id uuid NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    container_id uuid NOT NULL,
    token text NOT NULL,
    title text NOT NULL,
    description text NOT NULL DEFAULT '',
    enabled boolean NOT NULL DEFAULT true,
    submit_label text NOT NULL DEFAULT '',
    thank_you_message text NOT NULL DEFAULT '',
    title_field_label text NOT NULL DEFAULT '',
    fields jsonb NOT NULL DEFAULT '[]',
    default_properties jsonb NOT NULL DEFAULT '{}',
    consent_required boolean NOT NULL DEFAULT false,
    consent_text text NOT NULL DEFAULT '',
    random_assignment jsonb,
    assignment_counts jsonb NOT NULL DEFAULT '{}',
    submission_count bigint NOT NULL DEFAULT 0,
    created_by uuid,
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    CONSTRAINT board_forms_pkey PRIMARY KEY (id),
    CONSTRAINT board_forms_org_id_id_key UNIQUE (org_id, id),
    CONSTRAINT board_forms_token_key UNIQUE (token),
    CONSTRAINT board_forms_token_check CHECK (char_length(token) >= 32),
    CONSTRAINT board_forms_title_check CHECK (char_length(title) BETWEEN 1 AND 200),
    CONSTRAINT board_forms_fields_check CHECK (jsonb_typeof(fields) = 'array'),
    CONSTRAINT board_forms_default_properties_check
        CHECK (jsonb_typeof(default_properties) = 'object'),
    CONSTRAINT board_forms_random_assignment_check
        CHECK (random_assignment IS NULL OR jsonb_typeof(random_assignment) = 'object'),
    CONSTRAINT board_forms_assignment_counts_check
        CHECK (jsonb_typeof(assignment_counts) = 'object'),
    CONSTRAINT board_forms_submission_count_check CHECK (submission_count >= 0),
    CONSTRAINT board_forms_container_org_fkey
        FOREIGN KEY (org_id, container_id) REFERENCES containers (org_id, id) ON DELETE CASCADE,
    CONSTRAINT board_forms_created_by_fkey
        FOREIGN KEY (created_by) REFERENCES users (id) ON DELETE SET NULL
);
CREATE INDEX board_forms_container_id_idx ON board_forms (container_id, created_at, id);
CREATE INDEX board_forms_created_by_idx ON board_forms (created_by)
    WHERE created_by IS NOT NULL;
CREATE TRIGGER board_forms_of_shared_boards
    BEFORE INSERT OR UPDATE OF org_id, container_id ON board_forms
    FOR EACH ROW EXECUTE FUNCTION board_forms_of_shared_boards();
ALTER TABLE board_forms ENABLE ROW LEVEL SECURITY;
ALTER TABLE board_forms FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON board_forms USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- What a card was sent agreeing to is not rewritten: its line goes whole, with the card,
-- and of the line only the form may go, once the form is gone (`form_id` emptied, as the
-- form's key does when the form is deleted; never while the form is there), and come
-- back, to a form of the card's board, once the form is back (out of the trash with
-- its board).
CREATE FUNCTION board_form_consents_are_kept() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path FROM CURRENT
    AS $$
BEGIN
    IF (NEW.org_id, NEW.card_id, NEW.consent_digest, NEW.consent_text, NEW.accepted_at)
           IS DISTINCT FROM
           (OLD.org_id, OLD.card_id, OLD.consent_digest, OLD.consent_text, OLD.accepted_at)
    THEN
        NULL;
    ELSIF NEW.form_id IS NULL AND NOT EXISTS (
           SELECT 1 FROM board_forms AS f WHERE f.org_id = OLD.org_id AND f.id = OLD.form_id
       ) THEN
        RETURN NEW;
    ELSIF OLD.form_id IS NULL AND EXISTS (
           SELECT 1 FROM board_forms AS f
           JOIN blocks AS b ON b.org_id = f.org_id AND b.container_id = f.container_id
           WHERE f.org_id = NEW.org_id AND f.id = NEW.form_id AND b.id = NEW.card_id
       ) THEN
        RETURN NEW;
    END IF;
    RAISE EXCEPTION 'what a card was sent agreeing to is not changed'
        USING ERRCODE = 'restrict_violation';
END $$;
REVOKE ALL ON FUNCTION board_form_consents_are_kept() FROM PUBLIC;

-- What whoever sent a card through a form that asks for consent agreed to: the form's
-- consent text as it was when the card was stored, its digest (the SHA-256 of the
-- text's bytes in lowercase hexadecimal, which the form told and the submission sent
-- back), and when. One line a card, which the board's admins read with it. A line
-- hangs on no block by a key, as a card's activity does: it stays while the card is in
-- the trash, and goes when the card is gone for good, with its board, or with its
-- organization. The form may go first: the line keeps the words, without the form.
CREATE TABLE board_form_consents (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    card_id uuid NOT NULL,
    form_id uuid,
    consent_digest text NOT NULL,
    consent_text text NOT NULL,
    accepted_at timestamptz NOT NULL,
    CONSTRAINT board_form_consents_pkey PRIMARY KEY (org_id, card_id),
    CONSTRAINT board_form_consents_digest_check CHECK (consent_digest ~ '^[0-9a-f]{64}$'),
    CONSTRAINT board_form_consents_org_id_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE,
    CONSTRAINT board_form_consents_form_org_fkey
        FOREIGN KEY (org_id, form_id) REFERENCES board_forms (org_id, id)
        ON DELETE SET NULL (form_id)
);
CREATE INDEX board_form_consents_form_idx
    ON board_form_consents (form_id) WHERE form_id IS NOT NULL;
CREATE TRIGGER board_form_consents_are_kept
    BEFORE UPDATE ON board_form_consents
    FOR EACH ROW EXECUTE FUNCTION board_form_consents_are_kept();
ALTER TABLE board_form_consents ENABLE ROW LEVEL SECURITY;
ALTER TABLE board_form_consents FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON board_form_consents USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- Office hours. A member's booking page offers slots of their week to whoever holds its
-- address (`/book/{token}`), and each slot booked through it becomes a card on the
-- page's board, the host's calendar, due when the slot starts. A page is of a board of
-- an organization that people work in together: never of an account's own space, nor
-- of a diary, so nothing of a space or a diary is ever offered or written to. The
-- token is the server's secret, as a form's is: the host reads it again to copy the
-- address, and takes the address back by giving the page a new one.
CREATE FUNCTION booking_pages_of_shared_boards() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path FROM CURRENT
    AS $$
BEGIN
    IF NOT EXISTS (SELECT 1 FROM containers AS c
                   JOIN organizations AS o ON o.id = c.org_id
                   WHERE c.id = NEW.container_id AND c.org_id = NEW.org_id
                     AND c.kind = 'board' AND o.kind = 'shared') THEN
        RAISE EXCEPTION 'a booking page is of a board of a shared organization'
            USING ERRCODE = 'restrict_violation';
    END IF;
    RETURN NEW;
END $$;
REVOKE ALL ON FUNCTION booking_pages_of_shared_boards() FROM PUBLIC;

CREATE TABLE booking_pages (
    id uuid NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    container_id uuid NOT NULL,
    host_id uuid NOT NULL,
    token text NOT NULL,
    title text NOT NULL,
    description text NOT NULL DEFAULT '',
    time_zone text NOT NULL,
    -- `[{weekday, start, end}]`, Monday 1 to Sunday 7, `HH:MM` in `time_zone`.
    windows jsonb NOT NULL DEFAULT '[]',
    slot_minutes integer NOT NULL,
    days_ahead integer NOT NULL,
    enabled boolean NOT NULL DEFAULT true,
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    CONSTRAINT booking_pages_pkey PRIMARY KEY (id),
    CONSTRAINT booking_pages_org_id_id_key UNIQUE (org_id, id),
    CONSTRAINT booking_pages_token_key UNIQUE (token),
    CONSTRAINT booking_pages_token_check CHECK (char_length(token) >= 32),
    CONSTRAINT booking_pages_title_check CHECK (char_length(title) BETWEEN 1 AND 200),
    CONSTRAINT booking_pages_description_check CHECK (char_length(description) <= 2000),
    CONSTRAINT booking_pages_time_zone_check CHECK (char_length(time_zone) BETWEEN 1 AND 64),
    CONSTRAINT booking_pages_windows_check CHECK (jsonb_typeof(windows) = 'array'),
    CONSTRAINT booking_pages_slot_minutes_check CHECK (slot_minutes BETWEEN 10 AND 240),
    CONSTRAINT booking_pages_days_ahead_check CHECK (days_ahead BETWEEN 1 AND 60),
    CONSTRAINT booking_pages_container_org_fkey
        FOREIGN KEY (org_id, container_id) REFERENCES containers (org_id, id) ON DELETE CASCADE,
    CONSTRAINT booking_pages_host_id_fkey
        FOREIGN KEY (host_id) REFERENCES users (id) ON DELETE CASCADE
);
CREATE INDEX booking_pages_container_idx ON booking_pages (org_id, container_id);
CREATE INDEX booking_pages_host_idx ON booking_pages (host_id, created_at, id);
CREATE TRIGGER booking_pages_of_shared_boards
    BEFORE INSERT OR UPDATE OF org_id, container_id ON booking_pages
    FOR EACH ROW EXECUTE FUNCTION booking_pages_of_shared_boards();
ALTER TABLE booking_pages ENABLE ROW LEVEL SECURITY;
ALTER TABLE booking_pages FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON booking_pages USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- A slot booked through a page. Its host is kept with it, so that a slot overlapping
-- another booked of any of the host's pages is found by one index. One slot of a page
-- is booked once (`booking_slots_one_booking_idx`), whatever the transactions that
-- race for it: the claim's own check of overlaps runs with the page's board held, and
-- the index stands behind it. A cancelled slot keeps its row and frees its time.
CREATE TABLE booking_slots (
    id uuid NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    page_id uuid NOT NULL,
    host_id uuid NOT NULL,
    slot_start timestamptz NOT NULL,
    slot_end timestamptz NOT NULL,
    guest_name text NOT NULL,
    guest_email text NOT NULL,
    note text NOT NULL DEFAULT '',
    card_id uuid,
    status text NOT NULL DEFAULT 'booked',
    created_at timestamptz NOT NULL,
    cancelled_at timestamptz,
    CONSTRAINT booking_slots_pkey PRIMARY KEY (id),
    CONSTRAINT booking_slots_org_id_id_key UNIQUE (org_id, id),
    CONSTRAINT booking_slots_status_check CHECK (status IN ('booked', 'cancelled')),
    CONSTRAINT booking_slots_cancelled_check
        CHECK ((status = 'cancelled') = (cancelled_at IS NOT NULL)),
    CONSTRAINT booking_slots_span_check CHECK (slot_end > slot_start),
    CONSTRAINT booking_slots_guest_name_check CHECK (char_length(guest_name) BETWEEN 1 AND 100),
    CONSTRAINT booking_slots_guest_email_check
        CHECK (char_length(guest_email) BETWEEN 3 AND 254),
    CONSTRAINT booking_slots_note_check CHECK (char_length(note) <= 1000),
    CONSTRAINT booking_slots_page_fkey
        FOREIGN KEY (org_id, page_id) REFERENCES booking_pages (org_id, id) ON DELETE CASCADE,
    CONSTRAINT booking_slots_host_id_fkey
        FOREIGN KEY (host_id) REFERENCES users (id) ON DELETE CASCADE
);
CREATE UNIQUE INDEX booking_slots_one_booking_idx
    ON booking_slots (org_id, page_id, slot_start) WHERE status = 'booked';
CREATE INDEX booking_slots_page_idx ON booking_slots (org_id, page_id, slot_start);
CREATE INDEX booking_slots_host_idx ON booking_slots (host_id, slot_start);
CREATE INDEX booking_slots_card_idx ON booking_slots (org_id, card_id) WHERE card_id IS NOT NULL;
ALTER TABLE booking_slots ENABLE ROW LEVEL SECURITY;
ALTER TABLE booking_slots FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON booking_slots USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE trip_settings (
    container_id uuid NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    start_date text,
    end_date text,
    home_currency text NOT NULL DEFAULT 'KRW',
    default_trip_currency text NOT NULL DEFAULT 'USD',
    exchange_rates_json jsonb NOT NULL DEFAULT '{}',
    budget_home_minor bigint,
    allow_external_geo boolean NOT NULL DEFAULT false,
    share_hide_expenses boolean NOT NULL DEFAULT false,
    share_hide_sensitive_notes boolean NOT NULL DEFAULT true,
    updated_at timestamptz NOT NULL,
    CONSTRAINT trip_settings_pkey PRIMARY KEY (container_id, org_id),
    CONSTRAINT trip_settings_budget_check CHECK (budget_home_minor IS NULL
        OR (budget_home_minor >= 0 AND budget_home_minor <= 1000000000000000)),
    CONSTRAINT trip_settings_container_org_fkey
        FOREIGN KEY (org_id, container_id) REFERENCES containers (org_id, id) ON DELETE CASCADE
);
ALTER TABLE trip_settings ENABLE ROW LEVEL SECURITY;
ALTER TABLE trip_settings FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON trip_settings USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE trip_travelers (
    id uuid NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    container_id uuid NOT NULL,
    sort_order bigint NOT NULL DEFAULT 0,
    name text NOT NULL,
    user_id uuid,
    role text NOT NULL DEFAULT '',
    active_from text,
    active_until text,
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    CONSTRAINT trip_travelers_pkey PRIMARY KEY (org_id, id),
    CONSTRAINT trip_travelers_container_org_fkey
        FOREIGN KEY (org_id, container_id) REFERENCES containers (org_id, id) ON DELETE CASCADE,
    CONSTRAINT trip_travelers_user_id_fkey
        FOREIGN KEY (user_id) REFERENCES users (id) ON DELETE SET NULL
);
CREATE INDEX trip_travelers_container_idx
    ON trip_travelers (container_id, sort_order, id);
CREATE INDEX trip_travelers_user_id_idx
    ON trip_travelers (user_id) WHERE user_id IS NOT NULL;
ALTER TABLE trip_travelers ENABLE ROW LEVEL SECURITY;
ALTER TABLE trip_travelers FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON trip_travelers USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE trip_expenses (
    id uuid NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    container_id uuid NOT NULL,
    expense_date text NOT NULL,
    category text NOT NULL DEFAULT 'other',
    title text NOT NULL,
    paid_by_traveler_id uuid,
    amount_minor bigint NOT NULL,
    currency text NOT NULL,
    split_mode text NOT NULL DEFAULT 'all_active_on_date',
    notes text NOT NULL DEFAULT '',
    file_ids_json jsonb NOT NULL DEFAULT '[]',
    created_at timestamptz NOT NULL,
    updated_at timestamptz NOT NULL,
    CONSTRAINT trip_expenses_pkey PRIMARY KEY (org_id, id),
    CONSTRAINT trip_expenses_category_check
        CHECK (category IN ('lodging', 'transport', 'food', 'tickets', 'shopping', 'insurance', 'other')),
    CONSTRAINT trip_expenses_amount_check
        CHECK (amount_minor >= 0 AND amount_minor <= 1000000000000000),
    CONSTRAINT trip_expenses_split_mode_check
        CHECK (split_mode IN ('all_active_on_date', 'equal_selected', 'exact_amounts')),
    CONSTRAINT trip_expenses_container_org_fkey
        FOREIGN KEY (org_id, container_id) REFERENCES containers (org_id, id) ON DELETE CASCADE,
    CONSTRAINT trip_expenses_payer_org_fkey
        FOREIGN KEY (org_id, paid_by_traveler_id) REFERENCES trip_travelers (org_id, id)
        ON DELETE SET NULL (paid_by_traveler_id)
);
CREATE INDEX trip_expenses_container_idx
    ON trip_expenses (container_id, expense_date, created_at, id);
CREATE INDEX trip_expenses_payer_idx
    ON trip_expenses (org_id, paid_by_traveler_id) WHERE paid_by_traveler_id IS NOT NULL;
ALTER TABLE trip_expenses ENABLE ROW LEVEL SECURITY;
ALTER TABLE trip_expenses FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON trip_expenses USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE trip_expense_splits (
    expense_id uuid NOT NULL,
    traveler_id uuid NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    container_id uuid NOT NULL,
    share_minor bigint NOT NULL DEFAULT 0,
    weight bigint NOT NULL DEFAULT 1,
    CONSTRAINT trip_expense_splits_pkey PRIMARY KEY (org_id, expense_id, traveler_id),
    CONSTRAINT trip_expense_splits_share_check
        CHECK (share_minor >= 0 AND share_minor <= 1000000000000000),
    CONSTRAINT trip_expense_splits_weight_check CHECK (weight >= 1),
    CONSTRAINT trip_expense_splits_container_org_fkey
        FOREIGN KEY (org_id, container_id) REFERENCES containers (org_id, id) ON DELETE CASCADE,
    CONSTRAINT trip_expense_splits_expense_org_fkey
        FOREIGN KEY (org_id, expense_id) REFERENCES trip_expenses (org_id, id) ON DELETE CASCADE,
    CONSTRAINT trip_expense_splits_traveler_org_fkey
        FOREIGN KEY (org_id, traveler_id) REFERENCES trip_travelers (org_id, id) ON DELETE CASCADE
);
CREATE INDEX trip_expense_splits_container_idx ON trip_expense_splits (container_id);
CREATE INDEX trip_expense_splits_traveler_idx ON trip_expense_splits (org_id, traveler_id);
ALTER TABLE trip_expense_splits ENABLE ROW LEVEL SECURITY;
ALTER TABLE trip_expense_splits FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON trip_expense_splits USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- ======================================================================================
-- 9. Mail, notifications, audit logs and statistics.
-- ======================================================================================

-- Outgoing mail: one row a message to one recipient, written in the transaction of
-- what causes it and worked off by the server that holds the lock (`app/mail/drain.rs`).
-- No organization's: most of it goes to accounts and registrations, which are no
-- organization's either, and only the server's drain reads it. `org_id` names the
-- organization an invitation or a due reminder is of, so that one organization's mail
-- does not hold every connection; nothing an organization wrote is kept here (no title,
-- no name), only identifiers the message is written from when its turn comes. A secret
-- a message must carry as it was made (a member link, the link that gives an address
-- back) is in `payload` sealed with the server's key; a reset or confirmation link is
-- made as the message leaves and never kept. `outcome` is written once; a row with one
-- goes, address and all, `mail_outbox_retention_days` after it.
CREATE FUNCTION mail_outbox_outcome_is_kept() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path FROM CURRENT
    AS $$
BEGIN
    IF OLD.outcome IS NULL THEN
        RETURN NEW;
    END IF;
    RAISE EXCEPTION 'the outcome of a message is written once'
        USING ERRCODE = 'restrict_violation';
END $$;
REVOKE ALL ON FUNCTION mail_outbox_outcome_is_kept() FROM PUBLIC;

CREATE TABLE mail_outbox (
    id uuid NOT NULL,
    kind text NOT NULL,
    lane smallint NOT NULL,
    recipient text NOT NULL,
    user_id uuid,
    org_id uuid,
    notice_year smallint,
    payload jsonb NOT NULL,
    created_at timestamptz NOT NULL,
    not_before timestamptz NOT NULL,
    attempts integer NOT NULL DEFAULT 0,
    last_error text,
    leased_until timestamptz,
    -- The claim that holds the lease: each claim's own, so that what a claim writes
    -- after it lands only while the lease is still that claim's.
    leased_by uuid,
    outcome text,
    outcome_at timestamptz,
    CONSTRAINT mail_outbox_pkey PRIMARY KEY (id),
    -- The confirmation of a booked slot goes to the address its guest gave, queued with
    -- the slot in the claim's transaction, in the lane of invitations and of the
    -- organization.
    CONSTRAINT mail_outbox_kind_check CHECK (kind IN (
        'password_reset', 'email_verification', 'email_change', 'email_changed',
        'email_reverted', 'passkey_added', 'invitation', 'due_reminder', 'privacy_notice',
        'form_quota', 'edu_verification', 'booking_confirmation')),
    CONSTRAINT mail_outbox_lane_check CHECK (lane = CASE
        WHEN kind IN ('invitation', 'due_reminder', 'form_quota', 'booking_confirmation')
            THEN 1
        WHEN kind = 'privacy_notice' THEN 2
        ELSE 0 END),
    CONSTRAINT mail_outbox_recipient_check
        CHECK ((kind = 'edu_verification' AND outcome IS NOT NULL AND recipient = '')
               OR ((kind <> 'edu_verification' OR outcome IS NULL)
                   AND length(recipient) BETWEEN 3 AND 320
                   AND recipient !~ '[[:space:][:cntrl:]]')),
    CONSTRAINT mail_outbox_org_check
        CHECK ((kind IN ('invitation', 'due_reminder', 'form_quota', 'edu_verification',
                         'booking_confirmation')) = (org_id IS NOT NULL)),
    CONSTRAINT mail_outbox_notice_year_check
        CHECK ((kind = 'privacy_notice') = (notice_year IS NOT NULL)
               AND (notice_year IS NULL OR notice_year BETWEEN 2000 AND 9999)),
    CONSTRAINT mail_outbox_payload_check CHECK (jsonb_typeof(payload) = 'object'),
    CONSTRAINT mail_outbox_attempts_check CHECK (attempts >= 0),
    CONSTRAINT mail_outbox_last_error_check CHECK (last_error IS NULL OR last_error IN (
        'deferred', 'way_closed', 'refused', 'unreadable', 'failed')),
    CONSTRAINT mail_outbox_outcome_check CHECK (outcome IS NULL OR outcome IN (
        'sent', 'refused', 'suppressed', 'given_up', 'withdrawn', 'over_quota')),
    CONSTRAINT mail_outbox_outcome_at_check CHECK ((outcome IS NULL) = (outcome_at IS NULL)),
    CONSTRAINT mail_outbox_lease_check CHECK ((leased_by IS NULL) = (leased_until IS NULL)
                                              AND (outcome IS NULL OR leased_until IS NULL)),
    CONSTRAINT mail_outbox_user_id_fkey
        FOREIGN KEY (user_id) REFERENCES users (id) ON DELETE CASCADE,
    CONSTRAINT mail_outbox_org_id_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE
) WITH (autovacuum_vacuum_scale_factor = 0.02, autovacuum_analyze_scale_factor = 0.02);
-- In the order the drain reads: the first lane first, the earliest due first.
CREATE INDEX mail_outbox_due_idx ON mail_outbox (lane, not_before, id) WHERE outcome IS NULL;
CREATE INDEX mail_outbox_outcome_at_idx ON mail_outbox (outcome_at) WHERE outcome IS NOT NULL;
CREATE INDEX mail_outbox_user_id_idx ON mail_outbox (user_id) WHERE user_id IS NOT NULL;
-- A year's notice of an account waits once at most: two sweeps at once queue one.
CREATE UNIQUE INDEX mail_outbox_notice_key ON mail_outbox (user_id, notice_year)
    WHERE outcome IS NULL AND notice_year IS NOT NULL;
CREATE INDEX mail_outbox_org_id_idx ON mail_outbox (org_id) WHERE org_id IS NOT NULL;
CREATE TRIGGER mail_outbox_outcome_is_kept
    BEFORE UPDATE ON mail_outbox
    FOR EACH ROW EXECUTE FUNCTION mail_outbox_outcome_is_kept();

-- The addresses outgoing mail is not sent to: one a provider reported bounced for good
-- or was complained of, one that bounced for a while too often, or one the operator put
-- here. No address is kept as text: `address_digest` is HMAC-SHA-256, under a key
-- derived from the server's secret key, of the address trimmed and in lower case, in
-- hexadecimal. The table tells whether an address it is asked about is here, and
-- nothing of the addresses to whoever reads it without that key. The operator lifts a
-- suppression by deleting its row.
CREATE TABLE mail_suppressions (
    id uuid NOT NULL,
    address_digest text NOT NULL,
    reason text NOT NULL,
    source text NOT NULL,
    first_seen_at timestamptz NOT NULL,
    last_seen_at timestamptz NOT NULL,
    suppressed_at timestamptz NOT NULL,
    event_count bigint NOT NULL,
    CONSTRAINT mail_suppressions_pkey PRIMARY KEY (id),
    CONSTRAINT mail_suppressions_address_digest_key UNIQUE (address_digest),
    CONSTRAINT mail_suppressions_address_digest_check
        CHECK (address_digest ~ '^[0-9a-f]{64}$'),
    CONSTRAINT mail_suppressions_reason_check
        CHECK (reason IN ('hard_bounce', 'complaint', 'manual', 'soft_bounce_threshold')),
    CONSTRAINT mail_suppressions_source_check
        CHECK (source IN ('ses', 'oci', 'cloudflare', 'relay', 'operator')),
    CONSTRAINT mail_suppressions_event_count_check CHECK (event_count > 0),
    CONSTRAINT mail_suppressions_seen_check CHECK (first_seen_at <= last_seen_at)
);
CREATE INDEX mail_suppressions_suppressed_at_idx
    ON mail_suppressions (suppressed_at DESC, id DESC);

-- The bounces for a while (a full mailbox, a receiving server that was down) of an
-- address that is not suppressed, counted within a window that starts at the first of
-- them: past `mail_soft_bounce_threshold` within it, the address is suppressed and its
-- count goes. A window that ended is started again by the next bounce, and forgotten by
-- the housekeeping.
CREATE TABLE mail_soft_bounces (
    address_digest text NOT NULL,
    source text NOT NULL,
    window_started_at timestamptz NOT NULL,
    last_bounced_at timestamptz NOT NULL,
    bounce_count bigint NOT NULL,
    CONSTRAINT mail_soft_bounces_pkey PRIMARY KEY (address_digest),
    CONSTRAINT mail_soft_bounces_address_digest_check
        CHECK (address_digest ~ '^[0-9a-f]{64}$'),
    CONSTRAINT mail_soft_bounces_source_check
        CHECK (source IN ('ses', 'oci', 'cloudflare', 'relay')),
    CONSTRAINT mail_soft_bounces_bounce_count_check CHECK (bounce_count > 0),
    CONSTRAINT mail_soft_bounces_window_check CHECK (window_started_at <= last_bounced_at)
);
CREATE INDEX mail_soft_bounces_window_started_at_idx ON mail_soft_bounces (window_started_at);

-- The events of the providers taken, by the identifier their source gave them: an event
-- delivered again (a retry of SNS, a relay's second attempt) changes nothing. Kept 30
-- days, past any provider's retries, then forgotten by the housekeeping.
CREATE TABLE mail_events (
    source text NOT NULL,
    event_id text NOT NULL,
    received_at timestamptz NOT NULL,
    CONSTRAINT mail_events_pkey PRIMARY KEY (source, event_id),
    CONSTRAINT mail_events_source_check CHECK (source IN ('ses', 'oci', 'cloudflare', 'relay')),
    CONSTRAINT mail_events_event_id_check
        CHECK (length(event_id) BETWEEN 1 AND 200 AND event_id !~ '[[:cntrl:]]')
) WITH (autovacuum_vacuum_scale_factor = 0.02, autovacuum_analyze_scale_factor = 0.02);
CREATE INDEX mail_events_received_at_idx ON mail_events (received_at);

CREATE TABLE notifications (
    id uuid NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    recipient_id uuid NOT NULL,
    kind text NOT NULL,
    source_id uuid NOT NULL,
    block_id uuid NOT NULL,
    container_id uuid NOT NULL,
    actor_id uuid,
    created_at timestamptz NOT NULL,
    read_at timestamptz,
    made_by uuid,
    updated_at timestamptz NOT NULL,
    times bigint NOT NULL DEFAULT 1,
    doers jsonb NOT NULL DEFAULT '[]',
    counted jsonb NOT NULL DEFAULT '[]',
    actor_token_name text,
    archived_at timestamptz,
    automation_name text,
    CONSTRAINT notifications_pkey PRIMARY KEY (org_id, id),
    CONSTRAINT notifications_org_id_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE,
    CONSTRAINT notifications_kind_check CHECK (kind IN (
        'mention', 'assignment', 'comment', 'review_due', 'meeting_upcoming', 'due_soon',
        'due_today', 'added_to_container', 'form_quota_reached', 'automation', 'webhook_disabled')),
    -- Who did it, each once, and the [source, doer] pairs counted: lists of at most
    -- `MOST_DOERS` (`fvoci_store::notification_outbox`), of strings and of pairs of
    -- strings, as the store reads them.
    CONSTRAINT notifications_doers_check
        CHECK (jsonb_typeof(doers) = 'array' AND jsonb_array_length(doers) <= 100
            AND NOT jsonb_path_exists(doers,
                'strict $ ? (@.type() == "array")[*] ? (@.type() != "string")')),
    CONSTRAINT notifications_counted_check
        CHECK (jsonb_typeof(counted) = 'array' AND jsonb_array_length(counted) <= 100
            AND NOT jsonb_path_exists(counted,
                'strict $ ? (@.type() == "array")[*] ? (@.type() != "array" || @.size() != 2)')
            AND NOT jsonb_path_exists(counted,
                'strict $ ? (@.type() == "array")[*] ? (@.type() == "array")[*] ? (@.type() != "string")'))
);
CREATE INDEX notifications_block_idx ON notifications (block_id);
CREATE INDEX notifications_container_idx ON notifications (container_id);
CREATE INDEX notifications_id_idx ON notifications (id);
CREATE INDEX notifications_inbox_idx ON notifications (recipient_id, updated_at DESC, id DESC)
    WHERE archived_at IS NULL;
CREATE INDEX notifications_made_by_idx ON notifications (recipient_id, made_by, created_at);
CREATE INDEX notifications_read_at_idx ON notifications (read_at) WHERE read_at IS NOT NULL;
CREATE INDEX notifications_recipient_idx
    ON notifications (recipient_id, updated_at DESC, id DESC);
CREATE INDEX notifications_same_idx ON notifications (recipient_id, block_id, kind, created_at);
CREATE INDEX notifications_unread_idx ON notifications (recipient_id, org_id) WHERE read_at IS NULL;
ALTER TABLE notifications ENABLE ROW LEVEL SECURITY;
ALTER TABLE notifications FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON notifications USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE notification_outbox (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    recipient_id uuid NOT NULL,
    kind text NOT NULL,
    source_id uuid NOT NULL,
    block_id uuid NOT NULL,
    container_id uuid NOT NULL,
    actor_id uuid,
    seq bigint NOT NULL,
    due_at timestamptz NOT NULL,
    attempts bigint NOT NULL DEFAULT 0,
    actor_token_name text,
    automation_name text,
    CONSTRAINT notification_outbox_pkey PRIMARY KEY (org_id, recipient_id, kind, source_id),
    CONSTRAINT notification_outbox_org_id_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE,
    CONSTRAINT notification_outbox_kind_check CHECK (kind IN (
        'mention', 'assignment', 'comment', 'review_due', 'meeting_upcoming', 'due_soon',
        'due_today', 'added_to_container', 'automation', 'webhook_disabled'))
) WITH (autovacuum_vacuum_scale_factor = 0.02, autovacuum_analyze_scale_factor = 0.02);
CREATE INDEX notification_outbox_block_idx ON notification_outbox (block_id);
CREATE INDEX notification_outbox_container_idx ON notification_outbox (container_id);
-- In the order the drain reads (`due_at`, then the key): a burst noted at one `now`
-- is read a batch at a time, not sorted whole on every batch.
CREATE INDEX notification_outbox_due_at_idx
    ON notification_outbox (due_at, org_id, recipient_id, kind, source_id);
ALTER TABLE notification_outbox ENABLE ROW LEVEL SECURITY;
ALTER TABLE notification_outbox FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON notification_outbox USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE TABLE due_reminder_sent (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    user_id uuid NOT NULL,
    block_id uuid NOT NULL,
    due_date text NOT NULL,
    kind text NOT NULL,
    sent_at timestamptz NOT NULL,
    due_at timestamptz,
    CONSTRAINT due_reminder_sent_pkey PRIMARY KEY (org_id, user_id, block_id, due_date, kind),
    CONSTRAINT due_reminder_sent_kind_check CHECK (kind IN ('day_before', 'due_day')),
    CONSTRAINT due_reminder_sent_org_id_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE,
    CONSTRAINT due_reminder_sent_user_id_fkey
        FOREIGN KEY (user_id) REFERENCES users (id) ON DELETE CASCADE
);
CREATE INDEX due_reminder_sent_block_idx ON due_reminder_sent (block_id);
CREATE INDEX due_reminder_sent_user_idx ON due_reminder_sent (user_id);
CREATE INDEX due_reminder_sent_sent_at_idx ON due_reminder_sent (sent_at);
ALTER TABLE due_reminder_sent ENABLE ROW LEVEL SECURITY;
ALTER TABLE due_reminder_sent FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON due_reminder_sent USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

CREATE FUNCTION audit_log_is_kept() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path FROM CURRENT
    AS $$
BEGIN
    IF TG_OP = 'DELETE' AND (
           NOT EXISTS (SELECT 1 FROM organizations WHERE id = OLD.org_id)
           OR (OLD.workspace_id IS NOT NULL
               AND NOT EXISTS (SELECT 1 FROM workspaces WHERE id = OLD.workspace_id))) THEN
        RETURN OLD;
    END IF;
    IF TG_OP = 'UPDATE'
       AND NEW.identity IS NULL
       AND (NEW.id, NEW.org_id, NEW.workspace_id, NEW.actor_id, NEW.actor_kind, NEW.action,
            NEW.target_id, NEW.subject_id, NEW.created_at, NEW.changes, NEW.issuer, NEW.token_prefix)
           IS NOT DISTINCT FROM
           (OLD.id, OLD.org_id, OLD.workspace_id, OLD.actor_id, OLD.actor_kind, OLD.action,
            OLD.target_id, OLD.subject_id, OLD.created_at, OLD.changes, OLD.issuer, OLD.token_prefix)
       AND EXISTS (SELECT 1 FROM users
                   WHERE id IN (OLD.actor_id, OLD.subject_id) AND erase_started_at IS NOT NULL) THEN
        RETURN NEW;
    END IF;
    RAISE EXCEPTION 'a record of the audit log is not changed or removed'
        USING ERRCODE = 'restrict_violation';
END $$;
REVOKE ALL ON FUNCTION audit_log_is_kept() FROM PUBLIC;

CREATE TABLE audit_log (
    id uuid NOT NULL,
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    workspace_id uuid,
    actor_id uuid,
    action text NOT NULL,
    target_id uuid NOT NULL,
    created_at timestamptz NOT NULL,
    subject_id uuid,
    actor_kind text NOT NULL DEFAULT 'person',
    changes text[],
    issuer text,
    token_prefix text,
    identity text,
    CONSTRAINT audit_log_pkey PRIMARY KEY (id, org_id),
    CONSTRAINT audit_log_action_check CHECK (action IN (
        'self_added_to_container', 'added_to_container', 'org_admin_joined', 'org_admin_left',
        'org_admin_revoked', 'org_admin_granted', 'org_admin_removed', 'org_member_removed',
        'workspace_created', 'workspace_renamed', 'workspace_deleted', 'workspace_restored',
        'public_links_disabled', 'public_links_enabled', 'container_copied_out',
        'copy_out_disabled', 'copy_out_enabled', 'api_tokens_enabled', 'api_tokens_disabled',
        'api_token_revoked', 'oidc_provider_configured', 'oidc_provider_removed',
        'sso_required', 'sso_released', 'oidc_provider_pending_saved',
        'oidc_provider_pending_applied', 'oidc_provider_pending_discarded',
        'password_reset_link_made', 'password_set_by_operator', 'oidc_former_provider_kept',
        'oidc_former_provider_ended', 'oidc_former_provider_lapsed', 'oidc_identity_bound',
        'oidc_identity_carried_over', 'email_verified_by_operator', 'org_ai_updated',
        'org_embeddings_updated', 'org_geo_updated', 'org_audit_exported', 'edu_verified', 'form_badge_hidden',
        'form_badge_shown', 'org_deletion_scheduled', 'org_deletion_cancelled',
        'passkey_required', 'passkey_released')),
    CONSTRAINT audit_log_actor_check CHECK ((actor_kind = 'person' AND actor_id IS NOT NULL)
        OR (actor_kind IN ('server_operator', 'server') AND actor_id IS NULL)),
    CONSTRAINT audit_log_actor_kind_check
        CHECK (actor_kind IN ('person', 'server_operator', 'server')),
    CONSTRAINT audit_log_changes_check CHECK (
        (changes IS NULL OR (
            cardinality(changes) >= 1
            AND COALESCE(array_ndims(changes), 0) = 1
            AND COALESCE(array_lower(changes, 1), 0) = 1
            AND CASE
                WHEN COALESCE(array_ndims(changes), 0) = 1
                    THEN array_position(changes, NULL) IS NULL
                ELSE false
            END
            AND cardinality(changes) = (
                (CASE WHEN 'enabled' = ANY(changes) THEN 1 ELSE 0 END)
                + (CASE WHEN 'provider' = ANY(changes) THEN 1 ELSE 0 END)
                + (CASE WHEN 'base_url' = ANY(changes) THEN 1 ELSE 0 END)
                + (CASE WHEN 'opencode_plan' = ANY(changes) THEN 1 ELSE 0 END)
                + (CASE WHEN 'model' = ANY(changes) THEN 1 ELSE 0 END)
                + (CASE WHEN 'endpoint' = ANY(changes) THEN 1 ELSE 0 END)
                + (CASE WHEN 'private_only' = ANY(changes) THEN 1 ELSE 0 END)
                + (CASE WHEN 'key_set' = ANY(changes) THEN 1 ELSE 0 END)
                + (CASE WHEN 'key_cleared' = ANY(changes) THEN 1 ELSE 0 END)
                + (CASE WHEN 'deleted' = ANY(changes) THEN 1 ELSE 0 END)
            )
        ))
        AND CASE action
            WHEN 'org_ai_updated' THEN
                changes IS NOT NULL
                AND changes <@ ARRAY[
                    'enabled', 'provider', 'base_url', 'opencode_plan',
                    'model', 'key_set', 'key_cleared'
                ]::text[]
            WHEN 'org_embeddings_updated' THEN
                changes IS NOT NULL
                AND changes <@ ARRAY[
                    'provider', 'model', 'endpoint', 'private_only',
                    'key_set', 'key_cleared'
                ]::text[]
            WHEN 'org_geo_updated' THEN
                changes IS NOT NULL
                AND changes <@ ARRAY[
                    'enabled', 'key_set', 'key_cleared', 'deleted'
                ]::text[]
            ELSE changes IS NULL
        END
    ),
    CONSTRAINT audit_log_issuer_check CHECK (
        CASE
            WHEN action IN (
                'oidc_former_provider_kept',
                'oidc_former_provider_ended',
                'oidc_former_provider_lapsed',
                'oidc_identity_bound',
                'oidc_identity_carried_over'
            ) THEN issuer IS NOT NULL AND length(btrim(issuer)) > 0
            ELSE issuer IS NULL
        END
    ),
    CONSTRAINT audit_log_token_prefix_check CHECK (
        CASE
            WHEN action = 'api_token_revoked'
                THEN token_prefix IS NOT NULL AND token_prefix ~ '^fvoci_pat_[A-Za-z0-9_-]{6}$'
            ELSE token_prefix IS NULL
        END
    ),
    CONSTRAINT audit_log_place_check CHECK (workspace_id IS NOT NULL OR action IN (
        'org_admin_granted', 'org_admin_removed', 'org_member_removed', 'workspace_created',
        'workspace_renamed', 'workspace_deleted', 'workspace_restored',
        'public_links_disabled', 'public_links_enabled', 'container_copied_out',
        'copy_out_disabled', 'copy_out_enabled', 'api_tokens_enabled', 'api_tokens_disabled',
        'api_token_revoked', 'oidc_provider_configured', 'oidc_provider_removed',
        'sso_required', 'sso_released', 'oidc_provider_pending_saved',
        'oidc_provider_pending_applied', 'oidc_provider_pending_discarded',
        'password_reset_link_made', 'password_set_by_operator', 'oidc_former_provider_kept',
        'oidc_former_provider_ended', 'oidc_former_provider_lapsed', 'oidc_identity_bound',
        'oidc_identity_carried_over', 'email_verified_by_operator', 'org_ai_updated',
        'org_embeddings_updated', 'org_geo_updated', 'org_audit_exported', 'edu_verified', 'form_badge_hidden',
        'form_badge_shown', 'org_deletion_scheduled', 'org_deletion_cancelled',
        'passkey_required', 'passkey_released')),
    CONSTRAINT audit_log_org_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE,
    CONSTRAINT audit_log_workspace_org_fkey
        FOREIGN KEY (org_id, workspace_id) REFERENCES workspaces (org_id, id) ON DELETE CASCADE
);
CREATE INDEX audit_log_actor_identity_idx ON audit_log (actor_id) WHERE identity IS NOT NULL;
CREATE INDEX audit_log_org_idx ON audit_log (org_id, created_at, id) WHERE workspace_id IS NULL;
CREATE INDEX audit_log_subject_identity_idx ON audit_log (subject_id)
    WHERE identity IS NOT NULL;
CREATE INDEX audit_log_workspace_id_idx ON audit_log (workspace_id, created_at);
CREATE INDEX audit_log_org_workspace_idx ON audit_log (org_id, workspace_id);
CREATE TRIGGER audit_log_kept BEFORE DELETE OR UPDATE ON audit_log
    FOR EACH ROW EXECUTE FUNCTION audit_log_is_kept();
ALTER TABLE audit_log ENABLE ROW LEVEL SECURITY;
ALTER TABLE audit_log FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON audit_log USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- Per-organization UTC calendar day surface activity (`forms`, `mcp`, `webdav`),
-- holding no user, IP, or content identifiers and never written for personal spaces or diaries.
CREATE TABLE org_daily_activity (
    org_id uuid NOT NULL DEFAULT (NULLIF(current_setting('fvoci.org', true), ''))::uuid,
    day date NOT NULL,
    surface text NOT NULL,
    CONSTRAINT org_daily_activity_pkey PRIMARY KEY (org_id, day, surface),
    CONSTRAINT org_daily_activity_surface_check CHECK (surface IN ('forms', 'mcp', 'webdav')),
    CONSTRAINT org_daily_activity_org_id_fkey
        FOREIGN KEY (org_id) REFERENCES organizations (id) ON DELETE CASCADE
);
CREATE INDEX org_daily_activity_day_surface_idx ON org_daily_activity (day, surface, org_id);
ALTER TABLE org_daily_activity ENABLE ROW LEVEL SECURITY;
ALTER TABLE org_daily_activity FORCE ROW LEVEL SECURITY;
CREATE POLICY org_wall ON org_daily_activity USING (
    org_id = (SELECT (NULLIF(current_setting('fvoci.org', true), ''))::uuid)
    OR (SELECT current_setting('fvoci.system', true)) = 'on');

-- Cookieless, de-identified daily product statistics: permanent retention, no identifiers,
-- closed metric and bucket enums mirrored by `fvoci_model::product_stats`, and k >= 5 cell
-- suppression (`count IS NULL` when fewer than 5 organizations fall in a cell).
CREATE TABLE product_daily_stats (
    day date NOT NULL,
    metric text NOT NULL,
    bucket text NOT NULL,
    count bigint,
    CONSTRAINT product_daily_stats_pkey PRIMARY KEY (day, metric, bucket),
    CONSTRAINT product_daily_stats_metric_check CHECK (metric IN (
        'orgs_by_tier', 'storage_utilization', 'forms_utilization', 'mail_utilization',
        'active_orgs_forms', 'active_orgs_mcp', 'active_orgs_webdav', 'edu_conversions')),
    CONSTRAINT product_daily_stats_bucket_check CHECK (bucket IN (
        'free', 'edu', 'edu_pro', 'team', 'team_pro', 'enterprise',
        '0_25', '25_50', '50_75', '75_90', '90_100', 'over_100',
        'all')),
    CONSTRAINT product_daily_stats_metric_bucket_check CHECK (
        (metric = 'orgs_by_tier'
            AND bucket IN ('free', 'edu', 'edu_pro', 'team', 'team_pro', 'enterprise'))
        OR (metric IN ('storage_utilization', 'forms_utilization', 'mail_utilization')
            AND bucket IN ('0_25', '25_50', '50_75', '75_90', '90_100', 'over_100'))
        OR (metric IN ('active_orgs_forms', 'active_orgs_mcp', 'active_orgs_webdav',
                       'edu_conversions')
            AND bucket = 'all')),
    CONSTRAINT product_daily_stats_k_anonymity_check CHECK (count IS NULL OR count >= 5)
);

-- ======================================================================================
-- 10. Row-level security policies and triggers, where they are not kept with their
-- tables: the triggers that reach the tables of a later section.
-- ======================================================================================

-- A file whose name or text changes is to be analyzed again: the index job reads the
-- files of version 0 (`search_index::drain_files`). Its own write changes neither.
CREATE FUNCTION files_search_is_stale() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path FROM CURRENT
    AS $$
BEGIN
    NEW.analyzer_version := 0;
    NEW.search_vector := NULL;
    RETURN NEW;
END $$;
REVOKE ALL ON FUNCTION files_search_is_stale() FROM PUBLIC;
CREATE TRIGGER files_search_is_stale
    BEFORE UPDATE OF search_text, original_name ON files
    FOR EACH ROW
    WHEN (OLD.search_text IS DISTINCT FROM NEW.search_text
          OR OLD.original_name IS DISTINCT FROM NEW.original_name)
    EXECUTE FUNCTION files_search_is_stale();

-- A plan written (an operator's grant, a change of tier): the organization's embeddings
-- are resolved again at the job's next run, its capabilities perhaps changed. As the
-- writer, behind its wall: a writer of another organization's plan changes nothing here,
-- and the job resolves it again in its time all the same.
CREATE FUNCTION org_entitlements_resolve_embeddings() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path FROM CURRENT
    AS $$
BEGIN
    UPDATE org_embeddings SET resolved_at = NULL, revision = revision + 1
    WHERE org_id = NEW.org_id;
    RETURN NULL;
END $$;
REVOKE ALL ON FUNCTION org_entitlements_resolve_embeddings() FROM PUBLIC;
CREATE TRIGGER org_entitlements_resolve_embeddings
    AFTER INSERT OR UPDATE ON org_entitlements
    FOR EACH ROW EXECUTE FUNCTION org_entitlements_resolve_embeddings();

-- The same of a file whose name or text changed, or that came, by the same predicate.
CREATE FUNCTION files_owe_embedding() RETURNS trigger
    LANGUAGE plpgsql
    SET search_path FROM CURRENT
    AS $$
BEGIN
    PERFORM pg_advisory_xact_lock_shared(hashtext('org_embeddings_active'), hashtext(NEW.org_id::text));
    IF EXISTS (SELECT 1 FROM org_embeddings AS e
               JOIN organizations AS o ON o.id = e.org_id
               WHERE e.org_id = NEW.org_id AND e.active_model IS NOT NULL
                 AND o.kind = 'shared')
       AND NOT EXISTS (SELECT 1 FROM containers AS c
                       WHERE c.org_id = NEW.org_id AND c.id = NEW.container_id
                         AND c.kind = 'diary') THEN
        INSERT INTO embedding_jobs (org_id, file_id) VALUES (NEW.org_id, NEW.id)
        ON CONFLICT (org_id, source_id, page) DO UPDATE
            SET generation = nextval('embedding_job_generations'), attempts = 0, due_at = NULL,
                failure = NULL, dead_at = NULL;
    END IF;
    -- After the queue's row: the job holds it, then the vectors.
    IF TG_OP = 'UPDATE' THEN
        DELETE FROM file_vectors WHERE org_id = NEW.org_id AND file_id = NEW.id;
    END IF;
    RETURN NULL;
END $$;
REVOKE ALL ON FUNCTION files_owe_embedding() FROM PUBLIC;
CREATE TRIGGER files_owe_embedding
    AFTER INSERT ON files
    FOR EACH ROW EXECUTE FUNCTION files_owe_embedding();
CREATE TRIGGER files_text_owes_embedding
    AFTER UPDATE OF search_text, original_name ON files
    FOR EACH ROW
    WHEN (OLD.search_text IS DISTINCT FROM NEW.search_text
          OR OLD.original_name IS DISTINCT FROM NEW.original_name)
    EXECUTE FUNCTION files_owe_embedding();

-- The record of the migrations is read, never written, by every role but its owner, the
-- one that migrates: a server broken into does not make the schema read as another
-- build's. The migrator made the record before this file, so a role the owner's default
-- privileges give the tables to (the role fvoci of docker/compose.yaml) was given it as
-- well; that is taken back here, whoever the role is, in the transaction that records
-- this file.
DO $$
DECLARE
    migrations regclass := to_regclass(format('%I._sqlx_migrations', current_schema()));
    grantee text;
BEGIN
    FOR grantee IN
        SELECT DISTINCT CASE WHEN a.grantee = 0 THEN 'PUBLIC' ELSE quote_ident(r.rolname) END
        FROM pg_class AS c
        CROSS JOIN LATERAL aclexplode(c.relacl) AS a
        LEFT JOIN pg_roles AS r ON r.oid = a.grantee
        WHERE c.oid = migrations AND a.grantee <> c.relowner
          AND a.privilege_type IN ('INSERT', 'UPDATE', 'DELETE', 'TRUNCATE')
    LOOP
        EXECUTE format('REVOKE INSERT, UPDATE, DELETE, TRUNCATE ON %s FROM %s', migrations,
                       grantee);
    END LOOP;
END $$;

-- The record of the providers' events is written once and removed, never changed: the
-- role a server runs as is given no UPDATE of it (nor TRUNCATE), whatever the owner's
-- default privileges gave, so that a server broken into cannot make an event that was
-- taken read as one that was not.
DO $$
DECLARE
    events regclass := to_regclass(format('%I.mail_events', current_schema()));
    grantee text;
BEGIN
    FOR grantee IN
        SELECT DISTINCT CASE WHEN a.grantee = 0 THEN 'PUBLIC' ELSE quote_ident(r.rolname) END
        FROM pg_class AS c
        CROSS JOIN LATERAL aclexplode(c.relacl) AS a
        LEFT JOIN pg_roles AS r ON r.oid = a.grantee
        WHERE c.oid = events AND a.grantee <> c.relowner
          AND a.privilege_type IN ('UPDATE', 'TRUNCATE')
    LOOP
        EXECUTE format('REVOKE UPDATE, TRUNCATE ON %s FROM %s', events, grantee);
    END LOOP;
END $$;
