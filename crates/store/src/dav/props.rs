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

/// The most characters of a property's local name (`dav_props_local_name_check`).
pub const DAV_MAX_PROP_NAME_CHARS: usize = 255;

/// The most bytes of a property's value (`dav_props_value_len_check`).
const MAX_VALUE_BYTES: usize = 16 * 1024;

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

/// What instructions leave of each property they name: its value, or `None` for one they
/// remove, by its namespace and in that by its local name. A request names thousands of one
/// namespace, which is most of its bytes: a key of both would compare those with each.
pub(crate) type Outcome<'a> = BTreeMap<&'a str, BTreeMap<&'a str, Option<&'a str>>>;

/// What `ops`, applied in their order, leave.
pub(crate) fn outcome_of<'a>(ops: &[DavPropOp<'a>]) -> Outcome<'a> {
    let mut outcome = Outcome::new();
    for &op in ops {
        let (namespace, local_name, value) = match op {
            DavPropOp::Set {
                namespace,
                local_name,
                value_xml,
            } => (namespace, local_name, Some(value_xml)),
            DavPropOp::Remove {
                namespace,
                local_name,
            } => (namespace, local_name, None),
        };
        let named = outcome.entry(namespace).or_default();
        named.insert(local_name, value);
    }
    outcome
}

/// Writes the properties `outcome` sets of `node_id` over the ones it has: one statement
/// however many there are. Their values are checked to be [`DAV_MAX_PROPS_BYTES_PER_NODE`]
/// together before, and each names its namespace.
pub(crate) async fn put_props_in_tx(
    scope: &mut Scope<'_>,
    node_id: &str,
    outcome: &Outcome<'_>,
    now: i64,
) -> Result<(), StoreError> {
    let [mut namespaces, mut local_names, mut values] = [const { Vec::new() }; 3];
    for (&namespace, named) in outcome {
        for (&local_name, value) in named {
            if let Some(value) = value {
                namespaces.push(namespace.to_owned());
                local_names.push(local_name.to_owned());
                values.push((*value).to_owned());
            }
        }
    }
    if values.is_empty() {
        return Ok(());
    }
    let texts = |texts| Param::OptTexts(Some(texts));
    let mut sql = scope.sql(
        "INSERT INTO dav_props (node_id, namespace, local_name, value_xml, updated_at) SELECT ",
    );
    sql.bind(Id(node_id))
        .push_bind("::uuid, namespace, local_name, value_xml, ", Time(now))
        .push_bind("::timestamptz FROM unnest(", texts(namespaces))
        .push_bind("::text[], ", texts(local_names))
        .push_bind("::text[], ", texts(values))
        .push(
            "::text[]) AS put (namespace, local_name, value_xml) \
             ON CONFLICT (org_id, node_id, namespace, local_name) \
             DO UPDATE SET value_xml = EXCLUDED.value_xml, updated_at = EXCLUDED.updated_at",
        );
    scope.execute(sql).await?;
    Ok(())
}

/// Refuses a property its table would refuse. A property that a request sets and then
/// removes, or sets again, is never written: it is checked here, or a request with a bad
/// one in it would do the rest of what it asks.
pub(crate) fn check_property(local_name: &str, value_xml: &str) -> Result<(), StoreError> {
    if !(1..=DAV_MAX_PROP_NAME_CHARS).contains(&local_name.chars().count()) {
        return Err(StoreError::InvalidInput(
            "the local name of a property is 1 to 255 characters",
        ));
    }
    if !(1..=MAX_VALUE_BYTES).contains(&value_xml.len()) {
        return Err(StoreError::InvalidInput(
            "the value of a property is 1 to 16384 bytes",
        ));
    }
    Ok(())
}

/// The properties a node has, as an outcome ([`outcome_of`]) finds them.
#[derive(Default)]
struct Had {
    /// The bytes of the values of those the outcome does not name.
    kept_bytes: usize,
    /// Those the outcome removes: their local names, by their namespace.
    removed: BTreeMap<String, Vec<String>>,
}

/// Reads the properties of `node_id`, whose row is locked, for `outcome`.
async fn had_in_tx(
    scope: &mut Scope<'_>,
    node_id: &str,
    outcome: &Outcome<'_>,
) -> Result<Had, StoreError> {
    let mut sql = scope.sql(
        "SELECT namespace, local_name, octet_length(value_xml)::bigint \
         FROM dav_props WHERE org_id = ",
    );
    sql.bind(scope.org()?)
        .push_bind(" AND node_id = ", Id(node_id));
    let mut had = Had::default();
    for row in scope.fetch_all(sql).await? {
        let (namespace, local_name) = (row.text(0)?, row.text(1)?);
        let left = outcome
            .get(namespace.as_str())
            .and_then(|named| named.get(local_name.as_str()));
        match left {
            Some(Some(_)) => {}
            Some(None) => had.removed.entry(namespace).or_default().push(local_name),
            None => {
                let bytes = usize::try_from(row.int(2)?).unwrap_or(usize::MAX);
                had.kept_bytes = had.kept_bytes.saturating_add(bytes);
            }
        }
    }
    Ok(had)
}

/// Removes the properties `removed` of `node_id`, one statement a namespace.
///
/// They are of those the node has, and each namespace is bound once: the instructions of a
/// request share the text of theirs, and a copy of it for each would be many times the
/// request, held with the tree locked.
async fn remove_props_in_tx(
    scope: &mut Scope<'_>,
    node_id: &str,
    removed: BTreeMap<String, Vec<String>>,
) -> Result<(), StoreError> {
    for (namespace, local_names) in removed {
        let mut sql = scope.sql("DELETE FROM dav_props WHERE org_id = ");
        sql.bind(scope.org()?)
            .push_bind(" AND node_id = ", Id(node_id))
            .push_bind(" AND namespace = ", namespace)
            .push_bind(" AND local_name = ANY(", Param::OptTexts(Some(local_names)))
            .push("::text[])");
        scope.execute(sql).await?;
    }
    Ok(())
}

impl Store {
    /// Atomically applies what `ops` leave of the properties they name, in document order
    /// (and optional live-property changes), on `node_id`. Verifies the post-patch
    /// dead-property total stays `<= 64 KiB` before modifying any row; rolls back completely
    /// on [`StoreError::DavPropsTooLarge`], and on a property any of `ops` sets that no
    /// node may have, though a later one removes it or sets it again.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`], [`StoreError::DavPropsTooLarge`],
    /// [`StoreError::InvalidInput`] for a property no node may have, or
    /// [`StoreError::Database`].
    pub async fn proppatch_dav_node(
        &self,
        node_id: &str,
        ops: &[DavPropOp<'_>],
        live: DavLivePropPatch<'_>,
        guard: &DavWriteGuard<'_>,
    ) -> Result<DavNode, StoreError> {
        let outcome = outcome_of(ops);
        let set = outcome.values().flat_map(BTreeMap::values).flatten();
        let set_bytes: usize = set.map(|value| value.len()).sum();
        self.transaction(async |scope| {
            tree::lock_trees_in_tx(scope, &[node_id]).await?;
            guard::check_in_tx(scope, guard).await?;
            let locked = lock_dav_nodes_in_tx(scope, &[node_id]).await?;
            let Some(current) = locked.into_iter().next() else {
                return Err(StoreError::not_found("dav_node"));
            };

            let org = scope.org()?;
            let had = had_in_tx(scope, node_id, &outcome).await?;
            if had.kept_bytes.saturating_add(set_bytes) > DAV_MAX_PROPS_BYTES_PER_NODE {
                return Err(StoreError::DavPropsTooLarge {
                    limit: DAV_MAX_PROPS_BYTES_PER_NODE,
                });
            }
            for op in ops {
                if let DavPropOp::Set {
                    local_name,
                    value_xml,
                    ..
                } = op
                {
                    check_property(local_name, value_xml)?;
                }
            }

            let now = scope.now_millis();
            remove_props_in_tx(scope, node_id, had.removed).await?;
            put_props_in_tx(scope, node_id, &outcome, now).await?;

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
