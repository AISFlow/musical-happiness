//! Listing objects as doomed: those of the file storage that nothing names, and those of
//! records that are being removed, in the transaction that removes them.

use fvoci_model::FileKey;

use super::LooseState;
use crate::SYSTEM_ORG_ID;
use crate::Store;
use crate::db::{Id, OptId, Scope, Sql, Time};
use crate::error::StoreError;

impl Store {
    /// Dooms objects of the file storage that nothing names, due at once, and returns
    /// how many it listed: one listed already is left as it is. By a handle of an
    /// organization each is the organization's; by one that reaches every organization
    /// (PostgreSQL), each is the organization's whose key it is ([`FileKey`]), and the
    /// system organization's when it is no key of an organization there is.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidPath`] for a place spelled otherwise than the one way,
    /// or by a handle of an organization for the key of another (nothing is doomed then),
    /// and [`StoreError::Database`] if a statement fails.
    pub async fn doom_unrecorded(&self, paths: &[&str]) -> Result<u64, StoreError> {
        let org = self.tenant().org_id();
        let another_orgs = |path: &str| {
            org.as_deref()
                .is_some_and(|org| FileKey::parse(path).is_some_and(|key| key.org_id != org))
        };
        if let Some(path) = paths
            .iter()
            .find(|path| !fvoci_model::is_storage_path(path) || another_orgs(path))
        {
            return Err(StoreError::InvalidPath((*path).to_owned()));
        }
        // A statement takes a place once, and lists a few hundred.
        let paths: Vec<&str> = paths
            .iter()
            .copied()
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        self.transaction(async |scope| {
            let mut listed = 0;
            for chunk in paths.chunks(DOOMED_PER_STATEMENT) {
                let sql = unrecorded_doomed(scope, chunk);
                listed += scope.execute(sql).await?;
            }
            Ok(listed)
        })
        .await
    }
}

/// How many objects one statement of [`doom`] and of [`Store::doom_unrecorded`] lists.
const DOOMED_PER_STATEMENT: usize = 500;

/// The statement that lists the objects at `paths` as doomed and due at once, but those
/// listed already: by a handle that reaches every organization, each the
/// organization's whose key it is, or the system organization's when that is no
/// organization there is.
fn unrecorded_doomed(scope: &Scope<'_>, paths: &[&str]) -> Sql {
    let now = Time(scope.now_millis());
    let doomed = LooseState::Doomed.as_str();
    let mut sql = scope.sql("INSERT INTO loose_objects (path, state, created_at, retry_at");
    if !scope.has_org() {
        sql.push_bind(", org_id) SELECT v.column1, ", doomed)
            .push_bind(", ", now)
            .push_bind(", ", now)
            .push_bind(", COALESCE(o.id, ", Id(SYSTEM_ORG_ID))
            .push(") FROM (VALUES ");
        for (index, path) in paths.iter().enumerate() {
            let org = OptId(FileKey::parse(path).map_or("", |key| key.org_id));
            sql.push_bind(if index == 0 { "(" } else { ", (" }, *path)
                .push_bind(", ", org)
                .push(")");
        }
        sql.push(
            ") AS v LEFT JOIN organizations AS o ON o.id = v.column2 \
             ON CONFLICT (org_id, path) DO NOTHING",
        );
        return sql;
    }
    sql.push(") VALUES ");
    for (index, path) in paths.iter().enumerate() {
        sql.push_bind(if index == 0 { "(" } else { ", (" }, *path)
            .push_bind(", ", doomed)
            .push_bind(", ", now)
            .push_bind(", ", now)
            .push(")");
    }
    sql.push(" ON CONFLICT (org_id, path) DO NOTHING");
    sql
}

/// Dooms the objects of records that are being removed, in the caller's transaction,
/// a few hundred to a statement. Each comes with the organization of its record, which
/// a statement of a handle that reaches every organization names (PostgreSQL); one of
/// an organization lists them as its own.
pub(crate) async fn doom(
    scope: &mut Scope<'_>,
    objects: &[(String, Option<String>)],
) -> Result<(), StoreError> {
    let now = scope.now_millis();
    let names_org = !scope.has_org();
    // A statement takes a row once: two records of one place (which only a wrong call
    // of the store makes) are one object to doom.
    let objects: Vec<&(String, Option<String>)> = objects
        .iter()
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    for chunk in objects.chunks(DOOMED_PER_STATEMENT) {
        let mut sql = scope.sql("INSERT INTO loose_objects (path, state, created_at, retry_at");
        sql.push(if names_org {
            ", org_id) VALUES "
        } else {
            ") VALUES "
        });
        for (index, &(path, org_id)) in chunk.iter().enumerate() {
            sql.push_bind(if index == 0 { "(" } else { ", (" }, path.as_str())
                .push_bind(", ", LooseState::Doomed.as_str())
                .push_bind(", ", Time(now))
                .push_bind(", ", Time(now));
            if names_org {
                // None is refused by the column: a row is some organization's.
                sql.push_bind(", ", OptId(org_id.as_deref().unwrap_or_default()));
            }
            sql.push(")");
        }
        // A mark of writing of the same place, which no record should outlive, gives
        // way.
        // The key: a place is listed once by an organization.
        sql.push_bind(
            " ON CONFLICT (org_id, path) DO UPDATE SET state = ",
            LooseState::Doomed.as_str(),
        )
        .push(", retry_at = excluded.retry_at");
        scope.execute(sql).await?;
    }
    Ok(())
}
