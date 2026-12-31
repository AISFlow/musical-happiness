//! The WebDAV file an item goes with as it changes hands: a copy of its file in the
//! managed folder of the space it goes to, or the owner's own file of the same bytes.

use fvoci_model::dav::DavNode;
use fvoci_model::dav::library_item::{LibraryItem, LibraryVisibility};
use fvoci_model::new_id;

use super::{BatchContext, SHARED_LIBRARY_DIR};
use crate::dav::DAV_NODE_COLUMNS;
use crate::dav::nodes::find_child_in_tx;
use crate::db::{Id, OptId, Param, Scope, Time};
use crate::error::StoreError;
use crate::paper::pages::{copy_pages_and_job_in_tx, ensure_managed_collection_in_tx};

const PERSONAL_LIBRARY_DIR: &str = "Library";

async fn clone_node_prelocked_in_tx(
    scope: &mut Scope<'_>,
    src: &DavNode,
    dest_parent: &DavNode,
    dest_name: &str,
    actor_id: &str,
) -> Result<String, StoreError> {
    let Some(blob_id) = src.blob_id.as_deref() else {
        return Err(StoreError::InvalidInput("source DAV node has no blob"));
    };
    let now = scope.now_millis();
    let (new_node_id, etag) = (new_id(), new_id());
    let mut ins = scope.sql(
        "INSERT INTO dav_nodes \
         (id, root_kind, owner_id, workspace_id, parent_id, name, kind, blob_id, size, etag, \
          content_type, display_name, is_metadata_hidden, created_by, created_at, updated_at) \
         VALUES (",
    );
    ins.bind(Id(&new_node_id))
        .push_bind(", ", dest_parent.root_kind.as_str())
        .push_bind(
            ", ",
            OptId(dest_parent.owner_id.as_deref().unwrap_or_default()),
        )
        .push_bind(
            ", ",
            OptId(dest_parent.workspace_id.as_deref().unwrap_or_default()),
        )
        .push_bind(", ", Id(&dest_parent.id))
        .push_bind(", ", dest_name)
        .push(", 'resource'")
        .push_bind(", ", Id(blob_id))
        .push_bind(", ", src.size)
        .push_bind(", ", &etag)
        .push_bind(", ", &src.content_type)
        .push_bind(", ", Param::OptText(src.display_name.clone()))
        .push(", false")
        .push_bind(", ", OptId(actor_id))
        .push_bind(", ", Time(now))
        .push_bind(", ", Time(now))
        .push(")");
    scope.execute(ins).await?;
    copy_pages_and_job_in_tx(scope, &src.id, &new_node_id, &etag, now).await?;
    Ok(new_node_id)
}

async fn find_personal_node_for_blob_in_tx(
    scope: &mut Scope<'_>,
    owner_id: &str,
    blob_id: &str,
) -> Result<Option<DavNode>, StoreError> {
    let mut sql = scope.sql([
        "SELECT ",
        DAV_NODE_COLUMNS,
        " FROM dav_nodes WHERE root_kind = 'personal' AND kind = 'resource' \
         AND deleted_at IS NULL AND NOT is_metadata_hidden AND owner_id = ",
    ]);
    sql.bind(Id(owner_id))
        .push_bind(" AND blob_id = ", Id(blob_id))
        .push(" ORDER BY created_at ASC LIMIT 1");
    scope.first(sql).await
}

async fn unique_managed_name_in_tx(
    scope: &mut Scope<'_>,
    dir_id: &str,
    item_key: &str,
    base_name: &str,
) -> Result<String, StoreError> {
    let stripped = base_name
        .strip_prefix(&format!("{item_key}-"))
        .unwrap_or(base_name);
    let candidate = format!("{item_key}-{stripped}");
    if find_child_in_tx(scope, dir_id, &candidate).await?.is_none() {
        return Ok(candidate);
    }
    Ok(format!("{item_key}-{}-{stripped}", &new_id()[28..])) // Its random end, not its time.
}

/// The file `item` goes with once it is as `ctx` wants it, and whether it was made for it.
pub(super) async fn resolve_prelocked_in_tx(
    scope: &mut Scope<'_>,
    item: &LibraryItem,
    src: &DavNode,
    ctx: &BatchContext<'_>,
) -> Result<(String, bool), StoreError> {
    let (root, folder) = match ctx.desired {
        LibraryVisibility::Workspace(_) => (ctx.workspace_root, SHARED_LIBRARY_DIR),
        LibraryVisibility::Owner => {
            if let Some(bid) = src.blob_id.as_deref()
                && let Some(reused) =
                    find_personal_node_for_blob_in_tx(scope, &item.owner_id, bid).await?
            {
                return Ok((reused.id, false));
            }
            (ctx.personal_root, PERSONAL_LIBRARY_DIR)
        }
    };
    let root = root.ok_or_else(|| StoreError::not_found("dav_root"))?;
    let dir = ensure_managed_collection_in_tx(scope, root, folder, &item.owner_id).await?;
    let name = unique_managed_name_in_tx(scope, &dir.id, item.item_key.as_str(), &src.name).await?;
    let id = clone_node_prelocked_in_tx(scope, src, &dir, &name, &item.owner_id).await?;
    Ok((id, true))
}
