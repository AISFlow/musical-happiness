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

/// What `ops`, applied in their order, leave of each property they name: its value, or
/// `None` for one they remove.
fn outcome_of<'a>(ops: &[DavPropOp<'a>]) -> BTreeMap<(&'a str, &'a str), Option<&'a str>> {
    ops.iter()
        .map(|&op| match op {
            DavPropOp::Set {
                namespace,
                local_name,
                value_xml,
            } => ((namespace, local_name), Some(value_xml)),
            DavPropOp::Remove {
                namespace,
                local_name,
            } => ((namespace, local_name), None),
        })
        .collect()
}

/// The names of properties as the columns of one statement: their namespaces and their
/// local names.
fn columns_of<'a>(names: impl Iterator<Item = &'a (&'a str, &'a str)>) -> [Param; 2] {
    let (namespaces, local_names) = names
        .map(|&(namespace, local_name)| (namespace.to_owned(), local_name.to_owned()))
        .unzip();
    [namespaces, local_names].map(|column| Param::OptTexts(Some(column)))
}

/// Writes `props` of `node_id`, the value of each by its namespace and local name, over the
/// ones it has: one statement however many there are.
pub(crate) async fn put_props_in_tx(
    scope: &mut Scope<'_>,
    node_id: &str,
    props: &BTreeMap<(&str, &str), &str>,
    now: i64,
) -> Result<(), StoreError> {
    if props.is_empty() {
        return Ok(());
    }
    let [namespaces, local_names] = columns_of(props.keys());
    let values = props.values().map(|&value| value.to_owned()).collect();
    let mut sql = scope.sql(
        "INSERT INTO dav_props (node_id, namespace, local_name, value_xml, updated_at) SELECT ",
    );
    sql.bind(Id(node_id))
        .push_bind("::uuid, namespace, local_name, value_xml, ", Time(now))
        .push_bind("::timestamptz FROM unnest(", namespaces)
        .push_bind("::text[], ", local_names)
        .push_bind("::text[], ", Param::OptTexts(Some(values)))
        .push(
            "::text[]) AS put (namespace, local_name, value_xml) \
             ON CONFLICT (org_id, node_id, namespace, local_name) \
             DO UPDATE SET value_xml = EXCLUDED.value_xml, updated_at = EXCLUDED.updated_at",
        );
    scope.execute(sql).await?;
    Ok(())
}

/// Removes the properties `names` of `node_id`, those of them it has.
async fn remove_props_in_tx(
    scope: &mut Scope<'_>,
    node_id: &str,
    names: &[(&str, &str)],
) -> Result<(), StoreError> {
    if names.is_empty() {
        return Ok(());
    }
    let [namespaces, local_names] = columns_of(names.iter());
    let mut sql = scope.sql("DELETE FROM dav_props AS had USING unnest(");
    sql.bind(namespaces)
        .push_bind("::text[], ", local_names)
        .push_bind(
            "::text[]) AS gone (namespace, local_name) WHERE had.org_id = ",
            scope.org()?,
        )
        .push_bind(" AND had.node_id = ", Id(node_id))
        .push(" AND had.namespace = gone.namespace AND had.local_name = gone.local_name");
    scope.execute(sql).await?;
    Ok(())
}

impl Store {
    /// Atomically applies what `ops` leave of the properties they name, in document order
    /// (and optional live-property changes), on `node_id`. Verifies the post-patch
    /// dead-property total stays `<= 64 KiB` before modifying any row; rolls back completely
    /// on [`StoreError::DavPropsTooLarge`].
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
            let mut existing_sql = scope.sql(
                "SELECT namespace, local_name, octet_length(value_xml)::bigint \
                 FROM dav_props WHERE org_id = ",
            );
            existing_sql
                .bind(org.clone())
                .push_bind(" AND node_id = ", Id(node_id));
            let outcome = outcome_of(ops);
            let mut bytes: usize = outcome.values().flatten().map(|value| value.len()).sum();
            for row in scope.fetch_all(existing_sql).await? {
                let (namespace, local_name) = (row.text(0)?, row.text(1)?);
                if !outcome.contains_key(&(namespace.as_str(), local_name.as_str())) {
                    bytes =
                        bytes.saturating_add(usize::try_from(row.int(2)?).unwrap_or(usize::MAX));
                }
            }
            if bytes > DAV_MAX_PROPS_BYTES_PER_NODE {
                return Err(StoreError::DavPropsTooLarge {
                    limit: DAV_MAX_PROPS_BYTES_PER_NODE,
                });
            }

            let now = scope.now_millis();
            let removed: Vec<_> = outcome
                .iter()
                .filter(|(_, value)| value.is_none())
                .map(|(&name, _)| name)
                .collect();
            remove_props_in_tx(scope, node_id, &removed).await?;
            let set = outcome
                .into_iter()
                .filter_map(|(name, value)| Some((name, value?)))
                .collect();
            put_props_in_tx(scope, node_id, &set, now).await?;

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
