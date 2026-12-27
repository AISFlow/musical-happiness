//! A WebDAV path resolved from its root collection to the node it names, in one statement
//! however deep it goes.

use fvoci_model::dav::{DavNode, DavNodeKind};

use crate::Store;
use crate::dav::DAV_NODE_COLUMNS;
use crate::db::{Id, Param};
use crate::error::StoreError;

/// Result of resolving a WebDAV path from a root collection down a sequence of segments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DavPathLookup {
    /// Existing nodes from the root down to the target's parent (inclusive).
    /// When `segments` is empty, `ancestors` is empty and `target` is `Some(root)`.
    pub ancestors: Vec<DavNode>,
    /// The resolved node at the full path, or `None` if unmapped.
    pub target: Option<DavNode>,
    /// `true` if any intermediate parent segment did not exist or was not a collection
    /// (so `PUT`/`MKCOL`/`COPY`/`MOVE` must answer `409 Conflict`).
    pub missing_parent: bool,
}

impl DavPathLookup {
    /// What the nodes `found` on the way down a path of `segments` segments say of it: the
    /// root first, then the member each segment names, as far as there is one. `None` if
    /// not even the root was found.
    fn of(mut found: Vec<DavNode>, segments: usize) -> Option<Self> {
        let last = found.pop()?;
        let walked = found.len();
        if walked == segments {
            return Some(Self {
                ancestors: found,
                target: Some(last),
                missing_parent: false,
            });
        }
        // Where the way ends early, a collection has no such member, and what is no
        // collection has none at all.
        let is_collection = last.kind == DavNodeKind::Collection;
        if is_collection {
            found.push(last);
        }
        Some(Self {
            ancestors: found,
            target: None,
            missing_parent: !is_collection || walked + 1 < segments,
        })
    }
}

impl Store {
    /// Walks `segments` from `root_id`, returning the chain of existing ancestor nodes, the
    /// resolved target (if any), and whether an intermediate parent collection was missing.
    ///
    /// The walk is one statement, so what it tells of is one moment of the tree: each step
    /// down is one probe of the index of live names (`dav_nodes_parent_name_live_key`).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if `root_id` does not exist, or [`StoreError::Database`].
    pub async fn resolve_dav_path(
        &self,
        root_id: &str,
        segments: &[&str],
    ) -> Result<DavPathLookup, StoreError> {
        self.with_conn(async |scope| {
            let org = scope.org()?;
            let names = segments.iter().map(|&name| name.to_owned()).collect();
            // The recursion is inside a plain `SELECT`: the store takes a statement that
            // begins otherwise for one that may write.
            let mut sql = scope.sql([
                "SELECT ",
                DAV_NODE_COLUMNS,
                " FROM (WITH RECURSIVE way AS (SELECT 1 AS step, root.* \
                 FROM dav_nodes AS root WHERE root.org_id = ",
            ]);
            sql.bind(org.clone())
                .push_bind(" AND root.id = ", Id(root_id))
                .push_bind(
                    " UNION ALL SELECT way.step + 1, member.* FROM way JOIN dav_nodes AS member \
                     ON member.parent_id = way.id AND member.deleted_at IS NULL \
                     AND member.org_id = ",
                    org,
                )
                // Past the last name the array holds `NULL`, which no member is called.
                .push_bind(" AND member.name = (", Param::OptTexts(Some(names)))
                .push_bind(
                    "::text[])[way.step] WHERE way.kind = ",
                    DavNodeKind::Collection.as_str(),
                )
                .push(") SELECT * FROM way) AS way ORDER BY step");
            DavPathLookup::of(scope.all(sql).await?, segments.len())
                .ok_or_else(|| StoreError::not_found("dav_root"))
        })
        .await
    }
}
