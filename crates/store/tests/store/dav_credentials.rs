//! Tests for WebDAV device token credentials: schema constraints on `dav_tokens.access`,
//! and source-level enforcement that every sign-in-ending path revokes WebDAV device tokens.

use std::path::Path;

use fvoci_model::dav::{DavTokenAccess, DavTokenScope, DavTokenScopes};
use fvoci_model::{Session, new_id};
use fvoci_store::Store;
use fvoci_store::dav::{DavTokenIssuance, NewDavTokenRow};

use crate::common;
use crate::lock_gate::{Gate, ended};
use crate::tenancy_sources::{compiled_lines, rust_sources};

/// Seeds a single `dav_tokens` row in `store` for RLS tenancy verification.
pub(crate) async fn seed_dav_token_for_tenancy(
    store: &Store,
    workspace_id: &str,
    user_id: &str,
    username: &str,
) {
    let token_id = new_id();
    let session_digest = format!("seed-dav-session-{token_id}");
    let user = store
        .get_user_by_id(user_id)
        .await
        .expect("seeded user exists");
    let session_id = make_session(store, user_id, &session_digest, &user.password_hash, 10).await;
    let mut hash = [0_u8; 32];
    let bytes = username.as_bytes();
    hash[..bytes.len().min(32)].copy_from_slice(&bytes[..bytes.len().min(32)]);
    hash[31] = token_id.as_bytes()[0];
    let scopes =
        DavTokenScopes::try_new([DavTokenScope::Dav, DavTokenScope::LibrarySync]).expect("scopes");
    let issued = store
        .create_dav_token(
            NewDavTokenRow {
                id: &token_id,
                user_id,
                session_id: &session_id,
                session_token_digest: &session_digest,
                workspace_id: Some(workspace_id),
                name: &format!("dav-{username}"),
                token_prefix: "fvoci_dav_abcdef",
                token_hash: &hash,
                scopes: &scopes,
                access: DavTokenAccess::ReadWrite,
                created_at: 10,
                expires_at: None,
            },
            None,
        )
        .await
        .expect("dav token stored");
    assert!(
        matches!(issued, DavTokenIssuance::Issued(_)),
        "the token is issued"
    );
}

/// Every path that deletes an account's sessions must revoke its WebDAV device tokens too.
///
/// Fails if:
/// - any file outside the narrow allowlist executes `DELETE FROM sessions`,
/// - any function in `sessions.rs` calls `delete_sessions_where_user` without also calling
///   `dav::revoke_of_user` (outside the explicitly narrow `end_sessions_for_suspension` and
///   `end_sessions_of_identity`), or
/// - any function calls `api_tokens::revoke_of_user` without also calling `dav::revoke_of_user`.
#[test]
fn every_sign_in_ending_path_revokes_dav_tokens() {
    const DELETE_SESSIONS_ALLOWED: [&str; 4] = [
        "account_erasure/personal.rs",
        "org_erasure.rs",
        "passkeys.rs",
        "sessions.rs",
    ];
    const USER_SESSION_DELETE_WITHOUT_DAV_ALLOWED: [&str; 2] = [
        // PIPA Art. 37 suspension intentionally leaves API and DAV tokens in place so
        // callers receive `403 processing_suspended` instead of `401`.
        "end_sessions_for_suspension",
        // Unlinking one OIDC identity ends only sessions/API tokens tied to that identity.
        "end_sessions_of_identity",
    ];

    let store_src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    rust_sources(&store_src, &mut files);

    let mut delete_files = Vec::new();
    let mut unrevoked_functions = Vec::new();
    let mut api_without_dav = Vec::new();

    for file in files.iter().filter(|path| !path.ends_with("tests.rs")) {
        let rel = file
            .strip_prefix(&store_src)
            .expect("under store/src")
            .to_string_lossy()
            .replace('\\', "/");
        let text = std::fs::read_to_string(file).expect("read store source");
        let prod: Vec<&str> = compiled_lines(&text).collect();

        if prod
            .iter()
            .any(|line| line.contains("DELETE FROM sessions"))
        {
            delete_files.push(rel.clone());
        }

        // Partition compiled lines by top-level/impl `fn <name>` so we can verify
        // function-local pairing of session/token revocation.
        let mut current_fn = String::new();
        let mut fn_lines: Vec<(&str, Vec<&str>)> = Vec::new();
        for line in prod {
            let trimmed = line.trim_start();
            if let Some(name) = extract_fn_name(trimmed) {
                current_fn = name.to_owned();
                fn_lines.push((name, Vec::new()));
            }
            if !current_fn.is_empty()
                && let Some((_, body)) = fn_lines.last_mut()
            {
                body.push(trimmed);
            }
        }

        for (name, body) in fn_lines {
            let joined = body.join("\n");
            let calls_dav_revoke = joined.contains("dav::revoke_of_user(");
            if rel == "sessions.rs"
                && is_unrevoked_session_delete_fn(
                    name,
                    &joined,
                    &USER_SESSION_DELETE_WITHOUT_DAV_ALLOWED,
                )
            {
                unrevoked_functions.push(format!("{rel}::{name}"));
            }
            if joined.contains("api_tokens::revoke_of_user(") && !calls_dav_revoke {
                api_without_dav.push(format!("{rel}::{name}"));
            }
        }
    }

    delete_files.sort();
    assert_eq!(
        delete_files, DELETE_SESSIONS_ALLOWED,
        "unexpected DELETE FROM sessions outside the allowed modules"
    );
    assert!(
        unrevoked_functions.is_empty(),
        "functions ending a user's sessions without revoking DAV tokens: {unrevoked_functions:?}"
    );
    assert!(
        api_without_dav.is_empty(),
        "functions calling api_tokens::revoke_of_user without dav::revoke_of_user: {api_without_dav:?}"
    );
}

fn is_unrevoked_session_delete_fn(name: &str, joined: &str, without_dav_allowed: &[&str]) -> bool {
    const RAW_DELETE_SESSIONS_ALLOWED_FNS: [&str; 4] = [
        "delete_session",
        "clean_up_sessions",
        "end_sessions_of_origin",
        "delete_sessions_where_user",
    ];
    let calls_dav_revoke = joined.contains("dav::revoke_of_user(");
    if calls_dav_revoke {
        return false;
    }
    let calls_user_helper = name != "delete_sessions_where_user"
        && joined.contains("delete_sessions_where_user(")
        && !without_dav_allowed.contains(&name);
    let runs_raw_delete =
        joined.contains("DELETE FROM sessions") && !RAW_DELETE_SESSIONS_ALLOWED_FNS.contains(&name);
    calls_user_helper || runs_raw_delete
}

#[test]
fn source_guard_catches_raw_delete_from_sessions_in_sessions_rs() {
    let rogue_body = r#"let mut sql = scope.sql("DELETE FROM sessions WHERE user_id = ");"#;
    assert!(
        is_unrevoked_session_delete_fn(
            "rogue_end_user_sessions",
            rogue_body,
            &["end_sessions_for_suspension", "end_sessions_of_identity"],
        ),
        "source guard must flag a raw DELETE FROM sessions in sessions.rs without dav::revoke_of_user"
    );
}

fn extract_fn_name(trimmed: &str) -> Option<&str> {
    let after = trimmed.split_once("fn ")?.1;
    // Skip function pointer types (`fn(...)`) and closure-like tokens.
    let name = after
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .next()?;
    (!name.is_empty()).then_some(name)
}

/// PostgreSQL itself enforces the allowed `dav_tokens.access` values via a `CHECK`
/// constraint, rejecting any value outside `('read_only', 'read_write')`.
#[tokio::test]
async fn dav_tokens_access_constraint_refuses_unknown_value() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice_access_check").await;
    let session_id = make_session(&test, &alice, "digest-access-check", "", 100).await;
    let token_id = new_id();
    let scopes = DavTokenScopes::try_new([DavTokenScope::Dav]).expect("scopes");
    let hash = [0xAB_u8; 32];
    let issued = test
        .create_dav_token(
            NewDavTokenRow {
                id: &token_id,
                user_id: &alice,
                session_id: &session_id,
                session_token_digest: "digest-access-check",
                workspace_id: None,
                name: "Backup",
                token_prefix: "fvoci_dav_abcdef",
                token_hash: &hash,
                scopes: &scopes,
                access: DavTokenAccess::ReadWrite,
                created_at: 100,
                expires_at: None,
            },
            None,
        )
        .await
        .expect("token created");
    assert!(matches!(issued, DavTokenIssuance::Issued(_)));

    // First verify the `access` column exists with default `'read_write'`.
    let default_access = test
        .system()
        .texts_unchecked(&format!(
            "SELECT access FROM dav_tokens WHERE id = '{token_id}'"
        ))
        .await
        .expect("dav_tokens.access column must exist");
    assert_eq!(default_access, vec!["read_write".to_owned()]);

    // Updating to `'read_only'` succeeds.
    test.system()
        .execute_unchecked(&format!(
            "UPDATE dav_tokens SET access = 'read_only' WHERE id = '{token_id}'"
        ))
        .await
        .expect("read_only is an allowed access value");

    // Updating to an unknown value is refused by PostgreSQL's CHECK constraint.
    let err = test
        .system()
        .execute_unchecked(&format!(
            "UPDATE dav_tokens SET access = 'super_admin' WHERE id = '{token_id}'"
        ))
        .await
        .expect_err("unknown access value must be refused by database constraint");
    let msg = err.to_string();
    assert!(
        msg.contains("dav_tokens_access_check") || msg.contains("check constraint"),
        "expected check constraint violation, got: {msg}"
    );
    test.teardown().await;
}

async fn make_session(
    store: &Store,
    user_id: &str,
    digest: &str,
    seen_password_hash: &str,
    now: i64,
) -> String {
    let id = new_id();
    let session = Session {
        id: id.clone(),
        user_id: user_id.to_owned(),
        created_at: now,
        last_used_at: now,
        expires_at: now + 60_000,
        ..Session::default()
    };
    let created = store
        .create_session(&session, digest, seen_password_hash)
        .await
        .expect("session created");
    assert!(created, "session must be stored");
    id
}

/// Deterministic interleaving (both ways) between `create_dav_token` and
/// `change_user_password`: a token must never end up live once the sign-ins it came from
/// have ended, whether the issuing session was deleted, had its credential rotated, or
/// its user was marked deleted.
#[tokio::test]
async fn dav_token_issuance_and_password_change_interleave_both_ways_without_live_token() {
    interleaving_password_change_first_deletes_other_session().await;
    interleaving_password_change_first_rotates_kept_session().await;
    interleaving_issuance_first_then_password_change().await;
}

async fn assert_deleted_user_refused(test: &common::TestStore, user_id: &str, session_id: &str) {
    test.system()
        .execute_unchecked(&format!(
            "UPDATE users SET deleted_at = NOW() WHERE id = '{user_id}'"
        ))
        .await
        .expect("mark deleted");
    let scopes = DavTokenScopes::try_new([DavTokenScope::Dav]).expect("scopes");
    let token_id = new_id();
    let hash = [0x44_u8; 32];
    let after_delete = test
        .create_dav_token(
            NewDavTokenRow {
                id: &token_id,
                user_id,
                session_id,
                session_token_digest: "digest-kept-new-2",
                workspace_id: None,
                name: "Deleted User Token",
                token_prefix: "fvoci_dav_delet1",
                token_hash: &hash,
                scopes: &scopes,
                access: DavTokenAccess::ReadWrite,
                created_at: 130,
                expires_at: None,
            },
            None,
        )
        .await
        .expect("refused cleanly");
    assert_eq!(
        after_delete,
        DavTokenIssuance::SessionEnded,
        "deleted user must be refused with SessionEnded"
    );
}

async fn interleaving_password_change_first_deletes_other_session() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice_race_pw_first").await;
    test.system()
        .execute_unchecked(&format!(
            "UPDATE users SET password_hash = 'hash-old' WHERE id = '{alice}'"
        ))
        .await
        .expect("seed password hash");
    let kept_session = make_session(&test, &alice, "digest-kept-old", "hash-old", 100).await;
    let other_session = make_session(&test, &alice, "digest-other", "hash-old", 100).await;

    let mut gate = Gate::before(
        &test,
        "DELETE",
        "sessions",
        &format!("OLD.id = '{other_session}'"),
    )
    .await;
    let changer_store = test.store.clone();
    let changer_user = alice.clone();
    let changer_kept = kept_session.clone();
    let changing = tokio::spawn(async move {
        changer_store
            .change_user_password(
                &changer_user,
                "hash-old",
                "hash-new",
                &changer_kept,
                "digest-kept-new",
            )
            .await
    });
    let changer_pid = gate.stopped(&changing).await;

    let issuer_store = gate.second_store(&test).await;
    let issuer_user = alice.clone();
    let issuer_session = other_session.clone();
    let issuing = tokio::spawn(async move {
        let scopes = DavTokenScopes::try_new([DavTokenScope::Dav]).expect("scopes");
        let token_id = new_id();
        let hash = [0x11_u8; 32];
        issuer_store
            .create_dav_token(
                NewDavTokenRow {
                    id: &token_id,
                    user_id: &issuer_user,
                    session_id: &issuer_session,
                    session_token_digest: "digest-other",
                    workspace_id: None,
                    name: "Raced Token",
                    token_prefix: "fvoci_dav_raced1",
                    token_hash: &hash,
                    scopes: &scopes,
                    access: DavTokenAccess::ReadWrite,
                    created_at: 110,
                    expires_at: None,
                },
                None,
            )
            .await
    });
    gate.waits_for(changer_pid, &issuing).await;
    gate.open().await;

    assert!(
        ended(changing).await.expect("password change ok").is_some(),
        "password change must commit"
    );
    assert_eq!(
        ended(issuing).await.expect("issuance settled"),
        DavTokenIssuance::SessionEnded,
        "deleted session must be refused with SessionEnded"
    );
    let live = test
        .list_user_dav_tokens(&alice, 120)
        .await
        .expect("list tokens");
    assert!(
        live.is_empty(),
        "ended session must never leave a live DAV token after password change: {live:?}"
    );
    test.teardown().await;
}

async fn interleaving_password_change_first_rotates_kept_session() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice_race_rotated").await;
    test.system()
        .execute_unchecked(&format!(
            "UPDATE users SET password_hash = 'hash-old' WHERE id = '{alice}'"
        ))
        .await
        .expect("seed password hash");
    let kept_session = make_session(&test, &alice, "digest-kept-old-b", "hash-old", 100).await;

    let mut gate = Gate::before(
        &test,
        "UPDATE",
        "sessions",
        &format!("OLD.id = '{kept_session}'"),
    )
    .await;
    let changer_store = test.store.clone();
    let changer_user = alice.clone();
    let changer_kept = kept_session.clone();
    let changing = tokio::spawn(async move {
        changer_store
            .change_user_password(
                &changer_user,
                "hash-old",
                "hash-new",
                &changer_kept,
                "digest-kept-new-b",
            )
            .await
    });
    let changer_pid = gate.stopped(&changing).await;

    let issuer_store = gate.second_store(&test).await;
    let issuer_user = alice.clone();
    let issuer_session = kept_session.clone();
    let issuing = tokio::spawn(async move {
        let scopes = DavTokenScopes::try_new([DavTokenScope::Dav]).expect("scopes");
        let token_id = new_id();
        let hash = [0x33_u8; 32];
        issuer_store
            .create_dav_token(
                NewDavTokenRow {
                    id: &token_id,
                    user_id: &issuer_user,
                    session_id: &issuer_session,
                    session_token_digest: "digest-kept-old-b",
                    workspace_id: None,
                    name: "Rotated Credential Token",
                    token_prefix: "fvoci_dav_rotat1",
                    token_hash: &hash,
                    scopes: &scopes,
                    access: DavTokenAccess::ReadWrite,
                    created_at: 110,
                    expires_at: None,
                },
                None,
            )
            .await
    });
    gate.waits_for(changer_pid, &issuing).await;
    gate.open().await;

    assert!(
        ended(changing).await.expect("password change ok").is_some(),
        "password change must commit"
    );
    assert_eq!(
        ended(issuing).await.expect("issuance settled"),
        DavTokenIssuance::SessionEnded,
        "rotated pre-change credential on kept session must be refused with SessionEnded"
    );
    let live = test.list_user_dav_tokens(&alice, 120).await.expect("list");
    assert_eq!(
        live,
        Vec::new(),
        "rotated credential must never leave a live DAV token"
    );
    test.teardown().await;
}

async fn interleaving_issuance_first_then_password_change() {
    let test = common::setup().await;
    let alice = common::user(&test, "alice_race_issue_first").await;
    test.system()
        .execute_unchecked(&format!(
            "UPDATE users SET password_hash = 'hash-old' WHERE id = '{alice}'"
        ))
        .await
        .expect("seed password hash");
    let kept_session = make_session(&test, &alice, "digest-kept-old-2", "hash-old", 100).await;
    let other_session = make_session(&test, &alice, "digest-other-2", "hash-old", 100).await;

    let mut gate = Gate::before(
        &test,
        "INSERT",
        "dav_tokens",
        &format!("NEW.user_id = '{alice}'"),
    )
    .await;
    let issuer_store = test.store.clone();
    let issuer_user = alice.clone();
    let issuer_session = other_session.clone();
    let issuing = tokio::spawn(async move {
        let scopes = DavTokenScopes::try_new([DavTokenScope::Dav]).expect("scopes");
        let token_id = new_id();
        let hash = [0x22_u8; 32];
        issuer_store
            .create_dav_token(
                NewDavTokenRow {
                    id: &token_id,
                    user_id: &issuer_user,
                    session_id: &issuer_session,
                    session_token_digest: "digest-other-2",
                    workspace_id: None,
                    name: "Committed First",
                    token_prefix: "fvoci_dav_first1",
                    token_hash: &hash,
                    scopes: &scopes,
                    access: DavTokenAccess::ReadWrite,
                    created_at: 110,
                    expires_at: None,
                },
                None,
            )
            .await
    });
    let issuer_pid = gate.stopped(&issuing).await;

    let changer_store = gate.second_store(&test).await;
    let changer_user = alice.clone();
    let changer_kept = kept_session.clone();
    let changing = tokio::spawn(async move {
        changer_store
            .change_user_password(
                &changer_user,
                "hash-old",
                "hash-new",
                &changer_kept,
                "digest-kept-new-2",
            )
            .await
    });
    gate.waits_for(issuer_pid, &changing).await;
    gate.open().await;

    assert!(
        matches!(
            ended(issuing).await.expect("issuance ok"),
            DavTokenIssuance::Issued(_)
        ),
        "issuance that acquired the users lock first should commit before password change"
    );
    assert!(
        ended(changing).await.expect("password change ok").is_some(),
        "password change waiting behind issuance must commit"
    );
    let live = test
        .list_user_dav_tokens(&alice, 120)
        .await
        .expect("list tokens");
    assert_eq!(
        live,
        Vec::new(),
        "password change waiting behind issuance must revoke the just-inserted token"
    );
    assert_deleted_user_refused(&test, &alice, &kept_session).await;
    test.teardown().await;
}
