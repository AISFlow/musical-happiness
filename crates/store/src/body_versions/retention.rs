//! Body version editor tracking, retention pruning, file references, and gone-block cleanup.

use std::collections::BTreeSet;

use super::PENDING;
use crate::db::{Id, Scope, SqlFragment};
use crate::error::StoreError;

/// Puts down `editors` as those who wrote version `version` of a card's body.
pub(super) async fn name_editors(
    scope: &mut Scope<'_>,
    block_id: &str,
    version: i64,
    editors: &BTreeSet<String>,
) -> Result<(), StoreError> {
    if editors.is_empty() {
        return Ok(());
    }
    let mut sql =
        scope.sql("INSERT INTO body_version_editors (block_id, version, user_id) VALUES ");
    for (index, user_id) in editors.iter().enumerate() {
        sql.push(if index == 0 { "(" } else { ", (" })
            .bind(Id(block_id))
            .push_bind(", ", version)
            .push_bind(", ", Id(user_id))
            .push(")");
    }
    scope.execute(sql).await?;
    Ok(())
}

/// The agent put down as having written a card's body since its newest version
/// ([`crate::Store::append_body_updates`]), by its token and the token's name, if one is;
/// it is put down no more.
pub(super) async fn take_pending_agent(
    scope: &mut Scope<'_>,
    block_id: &str,
) -> Result<Option<(String, String)>, StoreError> {
    let mut sql =
        scope.sql("SELECT agent_token_id, agent_token_name FROM body_docs WHERE block_id = ");
    sql.bind(Id(block_id))
        .push(" AND agent_token_id IS NOT NULL");
    let Some(row) = scope.fetch_optional(sql).await? else {
        return Ok(None);
    };
    let pending = (row.id(0)?, row.opt_text(1)?.unwrap_or_default());
    let mut sql = scope.sql(
        "UPDATE body_docs SET agent_token_id = NULL, agent_token_name = NULL WHERE block_id = ",
    );
    sql.bind(Id(block_id));
    scope.execute(sql).await?;
    Ok(Some(pending))
}

/// Forgets unsealed versions up to `through`; sealed ELN revisions are never pruned.
pub(super) async fn forget_past(
    scope: &mut Scope<'_>,
    block_id: &str,
    through: i64,
) -> Result<bool, StoreError> {
    if through < 1 {
        return Ok(false);
    }
    let mut sql = scope.sql("DELETE FROM body_versions WHERE block_id = ");
    sql.bind(Id(block_id))
        .push_bind(" AND version <= ", through)
        .push(" AND NOT EXISTS (SELECT 1 FROM wiki_revision_seals AS s WHERE s.org_id = body_versions.org_id AND s.block_id = body_versions.block_id AND s.version = body_versions.version)");
    if scope.execute(sql).await? == 0 {
        return Ok(false);
    }
    let mut sql = scope.sql("DELETE FROM body_version_editors WHERE block_id = ");
    sql.bind(Id(block_id))
        .push_bind(" AND version > ", PENDING)
        .push_bind(" AND version <= ", through)
        .push(" AND NOT EXISTS (SELECT 1 FROM wiki_revision_seals AS s WHERE s.org_id = body_version_editors.org_id AND s.block_id = body_version_editors.block_id AND s.version = body_version_editors.version)");
    scope.execute(sql).await?;
    Ok(true)
}

/// Forgets oldest unsealed versions over byte budget, keeping `newest` and sealed revisions.
pub(super) async fn forget_over_budget(
    scope: &mut Scope<'_>,
    block_id: &str,
    newest: i64,
) -> Result<bool, StoreError> {
    let mut sql = scope.sql("SELECT version, body_bytes FROM body_versions WHERE block_id = ");
    sql.bind(Id(block_id))
        .push(" AND NOT EXISTS (SELECT 1 FROM wiki_revision_seals AS s WHERE s.org_id = body_versions.org_id AND s.block_id = body_versions.block_id AND s.version = body_versions.version) ORDER BY version DESC");
    let versions: Vec<(i64, i64)> = scope
        .fetch_all(sql)
        .await?
        .iter()
        .map(|row| Ok((row.int(0)?, row.int(1)?)))
        .collect::<Result<_, StoreError>>()?;
    match budget_cutoff(&versions, newest, scope.body_versions_max_bytes()) {
        Some(through) => forget_past(scope, block_id, through).await,
        None => Ok(false),
    }
}

/// The highest version number to forget (inclusive) so that the remaining versions'
/// non-negative byte sizes sum to at most `max_bytes`, given `(version, body_bytes)`
/// ordered newest first. `newest` is always kept, even when it alone exceeds `max_bytes`.
fn budget_cutoff(versions_desc: &[(i64, i64)], newest: i64, max_bytes: u64) -> Option<i64> {
    let mut kept_bytes = 0_u128;
    let limit = u128::from(max_bytes);
    for &(version, bytes) in versions_desc {
        let size = u128::from(u64::try_from(bytes).unwrap_or(0));
        kept_bytes += size;
        if version < newest && kept_bytes > limit {
            return Some(version);
        }
    }
    None
}

/// Puts down who wrote a card's body since its newest version, besides those put down
/// already.
pub(crate) async fn note_editors(
    scope: &mut Scope<'_>,
    block_id: &str,
    user_ids: &[&str],
) -> Result<(), StoreError> {
    if user_ids.is_empty() {
        return Ok(());
    }
    let mut sql =
        scope.sql("INSERT INTO body_version_editors (block_id, version, user_id) VALUES ");
    for (index, user_id) in user_ids.iter().enumerate() {
        sql.push(if index == 0 { "(" } else { ", (" })
            .bind(Id(block_id))
            .push_bind(", ", PENDING)
            .push_bind(", ", Id(user_id))
            .push(")");
    }
    sql.push(" ON CONFLICT DO NOTHING");
    scope.execute(sql).await?;
    Ok(())
}

/// Who is put down as having written a card's body since its newest version.
pub(crate) async fn unkept_editors(
    scope: &mut Scope<'_>,
    block_id: &str,
) -> Result<Vec<String>, StoreError> {
    let mut sql = scope.sql("SELECT user_id FROM body_version_editors WHERE block_id = ");
    sql.bind(Id(block_id))
        .push_bind(" AND version = ", PENDING)
        .push(" ORDER BY user_id");
    scope.all(sql).await
}

/// The stored names of the files that the kept versions of a card's body show.
pub(crate) async fn files_of(
    scope: &mut Scope<'_>,
    block_id: &str,
) -> Result<Vec<String>, StoreError> {
    let mut sql = scope.sql("SELECT files FROM body_versions WHERE block_id = ");
    sql.bind(Id(block_id));
    if let Some(org) = scope.named_org() {
        sql.push_bind(" AND org_id = ", org);
    }
    let mut names = Vec::new();
    for row in scope.fetch_all(sql).await? {
        let files: Vec<String> = row.json_as(0, "body_versions.files")?;
        names.extend(files);
    }
    Ok(names)
}

/// Forgets the versions of the cards that are gone for good, and who wrote them:
/// neither on a board nor in the trash of the organization of the row.
pub(crate) async fn forget_gone_blocks(scope: &mut Scope<'_>) -> Result<(), StoreError> {
    for table in ["body_versions", "body_version_editors"] {
        let mut statement = SqlFragment::of(&[
            "DELETE FROM ",
            table,
            " WHERE NOT EXISTS (SELECT 1 FROM blocks b WHERE b.id = ",
            table,
            ".block_id",
        ]);
        statement
            .push_fragment(&scope.same_organization(&[("b", table)]))
            .push(") AND NOT EXISTS (SELECT 1 FROM deleted_blocks d WHERE d.id = ")
            .push(table)
            .push(".block_id")
            .push_fragment(&scope.same_organization(&[("d", table)]))
            .push(")");
        scope.execute(scope.sql(&statement)).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::budget_cutoff;

    #[test]
    fn budget_cutoff_keeps_within_budget_and_never_drops_newest() {
        assert_eq!(
            budget_cutoff(&[(3, 40), (2, 30), (1, 30)], 3, 100),
            None,
            "exact fit keeps all versions"
        );
        assert_eq!(
            budget_cutoff(&[(3, 40), (2, 30), (1, 31)], 3, 100),
            Some(1),
            "one byte over drops oldest version"
        );
        assert_eq!(
            budget_cutoff(&[(3, 60), (2, 50), (1, 10)], 3, 100),
            Some(2),
            "exceeding at v2 drops v2 and older"
        );
        assert_eq!(
            budget_cutoff(&[(1, 500)], 1, 100),
            None,
            "single version exceeding budget is kept"
        );
        assert_eq!(
            budget_cutoff(&[(4, 120), (3, 0), (2, 50), (1, 0)], 4, 100),
            Some(3),
            "when newest exceeds budget, every older version is dropped"
        );
        assert_eq!(
            budget_cutoff(&[(4, 60), (3, 40), (2, 0), (1, 50)], 4, 100),
            Some(1),
            "zero-byte version stays while cumulative total fits budget"
        );
        assert_eq!(
            budget_cutoff(&[(2, i64::MAX), (1, i64::MAX)], 2, u64::MAX),
            None,
            "two i64::MAX entries fit inside u64::MAX"
        );
        assert_eq!(
            budget_cutoff(&[(3, i64::MAX), (2, i64::MAX), (1, 2)], 3, u64::MAX),
            Some(1),
            "cumulative sum exceeding u64::MAX still prunes without saturating"
        );
    }
}
