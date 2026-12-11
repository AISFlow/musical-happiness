//! WebDAV dead property reads (`PROPFIND`) and atomic `PROPPATCH` updates (`dav_props`).

use std::collections::BTreeMap;

use fvoci_model::dav::{DAV_MAX_PROPS_BYTES_PER_NODE, DavNode, DavProp, DavWriteGuard};
use fvoci_model::new_id;

use crate::Store;
use crate::dav::DAV_NODE_COLUMNS;
use crate::dav::nodes::lock_dav_nodes_in_tx;
use crate::dav::{guard, tree};
use crate::db::{Id, Param, Scope, Time};
use crate::error::StoreError;

/// One dead-property instruction applied in document order inside a `PROPPATCH` transaction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DavPropOp<'a> {
    /// Insert or overwrite `(namespace, local_name)` with `value_xml` (`<= 16 KiB`).
    Set {
        /// Property namespace URI (empty for no namespace).
        namespace: &'a str,
        /// Property local name.
        local_name: &'a str,
        /// Canonical stored XML fragment.
        value_xml: &'a str,
    },
    /// Remove `(namespace, local_name)` if present (idempotent per RFC 4918 §14.23).
    Remove {
        /// Property namespace URI.
        namespace: &'a str,
        /// Property local name.
        local_name: &'a str,
    },
}

/// Optional live-property updates applied atomically alongside dead properties in `PROPPATCH`.
#[derive(Debug, Clone, Copy, Default)]
pub struct DavLivePropPatch<'a> {
    /// `Some(Some(name))` sets `display_name`; `Some(None)` clears it; `None` leaves unchanged.
    pub display_name: Option<Option<&'a str>>,
    /// `Some(ct)` updates `content_type`; `None` leaves unchanged.
    pub content_type: Option<&'a str>,
}

impl Store {
    /// Batch-loads all dead properties for `node_ids` in one query, grouped by `node_id`
    /// and ordered deterministically by `(namespace, local_name)`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] on failure.
    pub async fn list_dav_props_for_nodes(
        &self,
        node_ids: &[&str],
    ) -> Result<BTreeMap<String, Vec<DavProp>>, StoreError> {
        if node_ids.is_empty() {
            return Ok(BTreeMap::new());
        }
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT node_id, namespace, local_name, value_xml, updated_at \
                 FROM dav_props WHERE org_id = ",
            );
            sql.bind(scope.org()?)
                .push(" AND node_id IN (")
                .bind_list(node_ids.iter().map(|id| Id(id)))
                .push(") ORDER BY node_id, namespace, local_name");
            let mut by_node: BTreeMap<String, Vec<DavProp>> = BTreeMap::new();
            for row in scope.fetch_all(sql).await? {
                let node_id = row.id(0)?;
                let prop = DavProp {
                    namespace: row.text(1)?,
                    local_name: row.text(2)?,
                    value_xml: row.text(3)?,
                    updated_at: row.time(4)?,
                };
                by_node.entry(node_id).or_default().push(prop);
            }
            Ok(by_node)
        })
        .await
    }
}

async fn write_prop_ops_in_tx(
    scope: &mut Scope<'_>,
    node_id: &str,
    ops: &[DavPropOp<'_>],
    now: i64,
) -> Result<(), StoreError> {
    for &op in ops {
        match op {
            DavPropOp::Set {
                namespace,
                local_name,
                value_xml,
            } => {
                let mut upsert = scope.sql(
                    "INSERT INTO dav_props \
                     (node_id, namespace, local_name, value_xml, updated_at) VALUES (",
                );
                upsert
                    .bind(Id(node_id))
                    .push_bind(", ", namespace)
                    .push_bind(", ", local_name)
                    .push_bind(", ", value_xml)
                    .push_bind(", ", Time(now))
                    .push(
                        ") ON CONFLICT (org_id, node_id, namespace, local_name) \
                         DO UPDATE SET value_xml = EXCLUDED.value_xml, \
                         updated_at = EXCLUDED.updated_at",
                    );
                scope.execute(upsert).await?;
            }
            DavPropOp::Remove {
                namespace,
                local_name,
            } => {
                let mut del = scope.sql("DELETE FROM dav_props WHERE org_id = ");
                del.bind(scope.org()?)
                    .push_bind(" AND node_id = ", Id(node_id))
                    .push_bind(" AND namespace = ", namespace)
                    .push_bind(" AND local_name = ", local_name);
                scope.execute(del).await?;
            }
        }
    }
    Ok(())
}

impl Store {
    /// Atomically applies `ops` in document order (and optional live-property changes) on
    /// `node_id`. Verifies the post-patch dead-property total stays `<= 64 KiB` before
    /// modifying any row; rolls back completely on [`StoreError::DavPropsTooLarge`].
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`], [`StoreError::DavPropsTooLarge`], or [`StoreError::Database`].
    pub async fn proppatch_dav_node(
        &self,
        node_id: &str,
        ops: &[DavPropOp<'_>],
        live: DavLivePropPatch<'_>,
        guard: &DavWriteGuard<'_>,
    ) -> Result<DavNode, StoreError> {
        self.transaction(async |scope| {
            tree::lock_trees_in_tx(scope, &[node_id]).await?;
            guard::check_in_tx(scope, guard).await?;
            let locked = lock_dav_nodes_in_tx(scope, &[node_id]).await?;
            let Some(current) = locked.into_iter().next() else {
                return Err(StoreError::not_found("dav_node"));
            };

            let org = scope.org()?;
            let mut existing_sql =
                scope.sql("SELECT namespace, local_name, value_xml FROM dav_props WHERE org_id = ");
            existing_sql
                .bind(org.clone())
                .push_bind(" AND node_id = ", Id(node_id));
            let mut props: BTreeMap<(String, String), String> = BTreeMap::new();
            for row in scope.fetch_all(existing_sql).await? {
                props.insert((row.text(0)?, row.text(1)?), row.text(2)?);
            }

            for &op in ops {
                match op {
                    DavPropOp::Set {
                        namespace,
                        local_name,
                        value_xml,
                    } => {
                        props.insert(
                            (namespace.to_owned(), local_name.to_owned()),
                            value_xml.to_owned(),
                        );
                    }
                    DavPropOp::Remove {
                        namespace,
                        local_name,
                    } => {
                        props.remove(&(namespace.to_owned(), local_name.to_owned()));
                    }
                }
            }
            if props.values().map(String::len).sum::<usize>() > DAV_MAX_PROPS_BYTES_PER_NODE {
                return Err(StoreError::DavPropsTooLarge {
                    limit: DAV_MAX_PROPS_BYTES_PER_NODE,
                });
            }

            let now = scope.now_millis();
            write_prop_ops_in_tx(scope, node_id, ops, now).await?;

            let next_display = live.display_name.unwrap_or(current.display_name.as_deref());
            let next_ct = live.content_type.unwrap_or(current.content_type.as_str());
            let new_etag = new_id();
            let mut upd = scope.sql("UPDATE dav_nodes SET display_name = ");
            upd.bind(Param::OptText(next_display.map(str::to_owned)))
                .push_bind(", content_type = ", next_ct)
                .push_bind(", etag = ", &new_etag)
                .push_bind(", updated_at = ", Time(now))
                .push_bind(" WHERE org_id = ", org.clone())
                .push_bind(" AND id = ", Id(node_id));
            scope.execute(upd).await?;

            let mut sel = scope.sql([
                "SELECT ",
                DAV_NODE_COLUMNS,
                " FROM dav_nodes WHERE org_id = ",
            ]);
            sel.bind(org).push_bind(" AND id = ", Id(node_id));
            scope.first(sel).await?.ok_or(StoreError::NoRows)
        })
        .await
    }
}
