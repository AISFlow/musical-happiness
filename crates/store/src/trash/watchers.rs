//! Who watched the blocks in the trash: the subscriptions to a block go into the trash
//! with it, in its JSON of `deleted_blocks` (under [`KEY`]), and come back with it. A
//! subscriber whose account is gone, or erased, meanwhile comes back to nothing.

use std::collections::HashMap;

use fvoci_model::BlockType;
use serde_json::Value;

use crate::db::{Id, Scope, Sql, Time};
use crate::error::StoreError;

/// Where a block of the trash keeps its subscriptions: no member of a block's own JSON.
const KEY: &str = "watchedBy";

/// How many identifiers one statement binds.
const BATCH: usize = 300;

/// A subscription as the trash keeps it, without its block: its own type, so that what
/// is stored does not change with the store's interface.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct StoredWatcher {
    block_type: BlockType,
    user_id: String,
    notified_at: i64,
    created_at: i64,
}

/// The subscriptions to those of `block_ids` that have any, by block, each block's in
/// the order they were made.
pub(super) async fn watchers_of(
    scope: &mut Scope<'_>,
    block_ids: &[&str],
) -> Result<HashMap<String, Vec<StoredWatcher>>, StoreError> {
    let mut watchers: HashMap<String, Vec<StoredWatcher>> = HashMap::new();
    for batch in block_ids.chunks(BATCH) {
        let mut sql = scope.sql(
            "SELECT block_id, block_type, user_id, notified_at, \
             created_at FROM subscriptions WHERE block_id IN (",
        );
        sql.bind_list(batch.iter().map(|id| Id(id))).push(")");
        if let Some(org) = scope.named_org() {
            sql.push_bind(" AND org_id = ", org);
        }
        sql.push(" ORDER BY block_id, created_at, user_id");
        for row in scope.fetch_all(sql).await? {
            watchers.entry(row.id(0)?).or_default().push(StoredWatcher {
                block_type: crate::blocks::block_type_column(&row, 1, "block_type")?,
                user_id: row.id(2)?,
                notified_at: row.time(3)?,
                created_at: row.time(4)?,
            });
        }
    }
    Ok(watchers)
}

/// The JSON payload of a block kept in `deleted_blocks`, carrying optional sidecar
/// `watchedBy` and `reactedWith` arrays alongside the block itself.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub(super) struct TrashedBlockJson(pub(super) Value);

/// The JSON of a block of the trash, `in_trash` as it is, with `watchers` beside it.
pub(super) fn with_watchers(
    in_trash: &impl serde::Serialize,
    watchers: Option<Vec<StoredWatcher>>,
) -> Result<TrashedBlockJson, StoreError> {
    let corrupt = |error: serde_json::Error| StoreError::Corrupt {
        column: "block",
        reason: error.to_string(),
    };
    let mut value = serde_json::to_value(in_trash).map_err(corrupt)?;
    if let (Some(watchers), Some(members)) = (watchers, value.as_object_mut()) {
        members.insert(
            KEY.to_owned(),
            serde_json::to_value(watchers).map_err(corrupt)?,
        );
    }
    Ok(TrashedBlockJson(value))
}

/// Takes the subscriptions kept in a parsed block JSON of the trash: none for one that
/// kept none, as what went into the trash before they were kept.
pub(super) fn take_kept(block: &mut TrashedBlockJson) -> Result<Vec<StoredWatcher>, StoreError> {
    match block.0.get_mut(KEY).map(Value::take) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(kept) => serde_json::from_value(kept).map_err(|error| StoreError::Corrupt {
            column: "block",
            reason: error.to_string(),
        }),
    }
}

/// Removes `user_id` from the JSON array kept under `key` (each element an object with
/// `userId`) on `deleted_blocks` rows selected by `push_where`, in a single set-based
/// PostgreSQL JSONB `UPDATE` without transferring or parsing full `block` payloads.
pub(super) async fn forget_kept(
    scope: &mut Scope<'_>,
    key: &'static str,
    user_id: &str,
    push_where: impl FnOnce(&mut Sql) -> Result<(), StoreError>,
) -> Result<(), StoreError> {
    if !fvoci_model::is_id(user_id) {
        return Ok(());
    }
    let mut sql = scope.sql(
        "UPDATE deleted_blocks AS db SET block = CASE \
           WHEN filtered.items IS NULL THEN db.block - ",
    );
    sql.bind(key)
        .push(" ELSE jsonb_set(db.block, ARRAY[")
        .bind(key)
        .push(
            "::text], filtered.items) END \
             FROM (SELECT d.org_id, d.id, \
               (SELECT jsonb_agg(t.elem ORDER BY t.ord) \
                FROM jsonb_array_elements(\
                  CASE WHEN jsonb_typeof(d.block -> ",
        )
        .bind(key)
        .push(") = 'array' THEN d.block -> ")
        .bind(key)
        .push(
            " ELSE '[]'::jsonb END\
                ) WITH ORDINALITY AS t(elem, ord) \
                WHERE t.elem ->> 'userId' IS DISTINCT FROM ",
        )
        .bind(user_id)
        .push(") AS items FROM deleted_blocks AS d WHERE ");
    push_where(&mut sql)?;
    sql.push(" AND (CASE WHEN jsonb_typeof(d.block -> ")
        .bind(key)
        .push(") = 'array' THEN d.block -> ")
        .bind(key)
        .push(" ELSE '[]'::jsonb END) @> jsonb_build_array(jsonb_build_object('userId'::text, ")
        .bind(user_id)
        .push(
            "::text))) AS filtered \
             WHERE db.org_id = filtered.org_id AND db.id = filtered.id",
        );
    scope.execute(sql).await?;
    Ok(())
}

/// Forgets `user_id` among the saved watchers of blocks in the trash of `container_id`,
/// so a user removed from a board does not come back as a watcher when a block is
/// restored.
pub(crate) async fn forget_watcher_of_container(
    scope: &mut Scope<'_>,
    container_id: &str,
    user_id: &str,
) -> Result<(), StoreError> {
    let org = scope.named_org();
    forget_kept(scope, KEY, user_id, |sql| {
        sql.push_bind("d.container_id = ", Id(container_id));
        if let Some(org) = org {
            sql.push_bind(" AND d.org_id = ", org);
        }
        Ok(())
    })
    .await
}

/// Forgets `user_id` among the saved watchers of blocks in the trash of `workspace_id`,
/// on both live and trashed containers of that workspace.
pub(crate) async fn forget_watcher_of_workspace(
    scope: &mut Scope<'_>,
    workspace_id: &str,
    user_id: &str,
) -> Result<(), StoreError> {
    let org = scope.named_org();
    forget_kept(scope, KEY, user_id, |sql| {
        if let Some(org) = org {
            sql.push_bind("d.org_id = ", org.clone())
                .push_bind(
                    " AND d.container_id IN (SELECT id FROM containers WHERE org_id = ",
                    org.clone(),
                )
                .push_bind(" AND workspace_id = ", Id(workspace_id))
                .push_bind(
                    " UNION SELECT id FROM deleted_containers WHERE org_id = ",
                    org,
                )
                .push_bind(" AND workspace_id = ", Id(workspace_id))
                .push(")");
        } else {
            sql.push_bind(
                "d.container_id IN (SELECT id FROM containers WHERE workspace_id = ",
                Id(workspace_id),
            )
            .push_bind(
                " UNION SELECT id FROM deleted_containers WHERE workspace_id = ",
                Id(workspace_id),
            )
            .push(")");
        }
        Ok(())
    })
    .await
}

/// Forgets `user_id` among the saved watchers of every trashed block of the scope's
/// organization (live and trashed containers alike).
pub(crate) async fn forget_watcher_of_organization(
    scope: &mut Scope<'_>,
    user_id: &str,
) -> Result<(), StoreError> {
    let org = scope.org()?;
    forget_kept(scope, KEY, user_id, |sql| {
        sql.push_bind("d.org_id = ", org);
        Ok(())
    })
    .await
}

/// Makes again the subscriptions `block_id` kept in the trash, of the subscribers that
/// are accounts still; the block is back among the blocks. One made since stays as it is.
pub(super) async fn watch_again(
    scope: &mut Scope<'_>,
    block_id: &str,
    watchers: &[StoredWatcher],
) -> Result<(), StoreError> {
    // A statement to a few hundred subscribers, each joined to its account: the block is
    // one, and a key of the table is a subscriber of it once.
    for chunk in watchers.chunks(BATCH) {
        let mut sql = scope.sql(
            "INSERT INTO subscriptions (org_id, block_type, block_id, user_id, notified_at, \
             created_at) SELECT b.org_id, v.column1, b.id, u.id, v.column3, v.column4 \
             FROM (VALUES ",
        );
        for (index, watcher) in chunk.iter().enumerate() {
            sql.push_bind(
                if index == 0 { "(" } else { ", (" },
                watcher.block_type.as_str(),
            )
            .push_bind(", ", Id(&watcher.user_id))
            .push_bind(", ", Time(watcher.notified_at))
            .push_bind(", ", Time(watcher.created_at))
            .push(")");
        }
        sql.push_bind(
            ") AS v JOIN users AS u ON u.id = v.column2 JOIN blocks AS b ON b.id = ",
            Id(block_id),
        )
        .push(" WHERE u.erased_at IS NULL ON CONFLICT (block_id, user_id) DO NOTHING");
        scope.execute(sql).await?;
    }
    Ok(())
}
