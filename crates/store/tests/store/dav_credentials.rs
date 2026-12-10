//! Tests for WebDAV device token credentials: schema constraints on `dav_tokens.access`,
//! and source-level enforcement that every sign-in-ending path revokes WebDAV device tokens.

use std::path::Path;

use fvoci_model::dav::{DavTokenAccess, DavTokenScope, DavTokenScopes};
use fvoci_model::new_id;
use fvoci_store::Store;
use fvoci_store::dav::{DavTokenIssuance, NewDavTokenRow};

use crate::common;
use crate::tenancy_sources::{compiled_lines, rust_sources};

/// Seeds a single `dav_tokens` row in `store` for RLS tenancy verification.
pub(crate) async fn seed_dav_token_for_tenancy(
    store: &Store,
    workspace_id: &str,
    user_id: &str,
    username: &str,
) {
    let token_id = new_id();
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
                && name != "delete_sessions_where_user"
                && joined.contains("delete_sessions_where_user(")
                && !USER_SESSION_DELETE_WITHOUT_DAV_ALLOWED.contains(&name)
                && !calls_dav_revoke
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
    let token_id = new_id();
    let scopes = DavTokenScopes::try_new([DavTokenScope::Dav]).expect("scopes");
    let hash = [0xAB_u8; 32];
    let issued = test
        .create_dav_token(
            NewDavTokenRow {
                id: &token_id,
                user_id: &alice,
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
