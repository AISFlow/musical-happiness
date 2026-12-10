//! Which site an address opens: looked up by its slug, before the request names an
//! organization.

use fvoci_model::{ContainerKind, PublicSite};

use super::{IN_USE, OWNER_IN_USE};
use crate::Store;
use crate::container_kinds;
use crate::db::Scope;
use crate::error::StoreError;
use crate::public_sites::{SITE_COLUMNS, site_of_row};

/// A site that an address opens ([`Store::open_public_site`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenSite {
    /// The organization it is of, which it is read in.
    pub org_id: String,
    /// Whether it is a board's or a wiki's.
    pub kind: ContainerKind,
    /// Its settings, `container_id` among them.
    pub site: PublicSite,
}

impl Store {
    /// The site whose address is `slug`, while anybody reads it: enabled, of a board or
    /// a wiki of a workspace and an organization in use that people work in together
    /// and has its public links on. `None` for any other address: one answer, whatever
    /// is wrong. It is read anew each time, so that a site taken down, or an
    /// organization that turns its public links off, closes it from the next request.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    #[expect(
        clippy::disallowed_methods,
        reason = "resolves a public site via its address"
    )]
    pub async fn open_public_site(&self, slug: &str) -> Result<Option<OpenSite>, StoreError> {
        if slug.is_empty() {
            return Ok(None);
        }
        self.system()
            .with_conn(async |scope| opened_by(scope, slug).await)
            .await
    }
}

async fn opened_by(scope: &mut Scope<'_>, slug: &str) -> Result<Option<OpenSite>, StoreError> {
    let mut sql = scope.sql("SELECT t.org_id, b.kind, ");
    sql.push(SITE_COLUMNS)
        .push(
            " FROM public_sites AS s JOIN containers AS b ON b.id = s.container_id \
             JOIN workspaces AS t ON t.id = b.workspace_id \
             JOIN organizations AS o ON o.id = t.org_id WHERE s.slug = ",
        )
        .bind(slug)
        .push_bind(" AND s.enabled = ", true)
        .push(" AND b.kind IN ('board', 'wiki')")
        .push_bind(" AND o.kind = ", "shared")
        .push_bind(" AND o.public_links = ", true)
        .push(IN_USE)
        .push(OWNER_IN_USE)
        .push(&scope.same_organization(&[("s", "b"), ("b", "t")]));
    let Some(row) = scope.fetch_optional(sql).await? else {
        return Ok(None);
    };
    Ok(Some(OpenSite {
        org_id: row.id(0)?,
        kind: container_kinds::kind_from_text(&row.text(1)?)?,
        site: site_of_row(&row, 2)?,
    }))
}
