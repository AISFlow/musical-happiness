//! Cursor-paginated and searchable organization member listing (`Store::org_members`).

use fvoci_model::OrgMember;
use fvoci_model::org_members::{OrgMemberCursor, OrgMembersPage};

use super::role;
use crate::Store;
use crate::db::{Id, TimeMicros};
use crate::error::StoreError;
use crate::person_names;

/// Query filter for [`Store::org_members`].
#[derive(Debug, Clone, Copy, Default)]
pub struct OrgMembersFilter<'a> {
    /// Exclusive keyset cursor `(created_at, user_id)` from the previous page.
    pub cursor: Option<&'a OrgMemberCursor>,
    /// Optional case-insensitive substring search against member display/account/person names.
    pub q: Option<&'a str>,
    /// Maximum members to return in this page.
    pub limit: u32,
}

impl Store {
    /// One cursor-paged slice of the members of the handle's organization, oldest first
    /// (`om.created_at ASC, om.user_id ASC`): those whose account is in use, and those
    /// whose account waits to be deleted, who are members until it is erased.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoOrganization`] or [`StoreError::Database`] if the query fails.
    pub async fn org_members(
        &self,
        filter: &OrgMembersFilter<'_>,
    ) -> Result<OrgMembersPage, StoreError> {
        let limit = i64::from(filter.limit);
        let q = filter.q.map(str::trim).filter(|text| !text.is_empty());
        self.with_conn(async |scope| {
            // The name's columns are the user's alone: no other table has them.
            let mut sql = scope.sql(concat!(
                "SELECT om.user_id, u.username, u.display_name, om.role, om.created_at, ",
                person_names::name_columns!(),
                " FROM organization_members AS om JOIN users AS u ON u.id = om.user_id \
                 WHERE (u.deleted_at IS NULL OR (u.delete_after IS NOT NULL AND u.erase_started_at IS NULL)) \
                 AND om.org_id = ",
            ));
            sql.bind(scope.org()?);
            if let Some(cursor) = filter.cursor {
                sql.push(" AND (om.created_at, om.user_id) > (")
                    .bind(TimeMicros(cursor.created_at_micros))
                    .push_bind(", ", Id(&cursor.user_id))
                    .push(")");
            }
            if let Some(needle) = q {
                sql.push(
                    " AND EXISTS (SELECT 1 FROM unnest(ARRAY[\
                     u.username, u.display_name, u.custom_name, \
                     u.first_name, u.last_name, \
                     u.last_name || u.first_name, \
                     u.last_name || ' ' || u.first_name, \
                     u.first_name || ' ' || u.last_name, \
                     u.latin_first_name, u.latin_last_name, \
                     u.latin_last_name || ' ' || u.latin_first_name, \
                     u.latin_first_name || ' ' || u.latin_last_name\
                     ]) AS candidate WHERE strpos(lower(candidate), lower(",
                )
                .bind(needle)
                .push(")) > 0)");
            }
            sql.push(" ORDER BY om.created_at ASC, om.user_id ASC LIMIT ")
                .bind(limit.saturating_add(1));

            let rows = scope.fetch_all(sql).await?;
            let page_len = usize::try_from(filter.limit).unwrap_or(usize::MAX);
            let has_more = rows.len() > page_len;
            let page_rows = &rows[..rows.len().min(page_len)];

            let mut members = Vec::with_capacity(page_rows.len());
            let mut next_cursor = None;
            for (index, row) in page_rows.iter().enumerate() {
                let user_id = row.id(0)?;
                let created_at_micros = row.time_micros(4)?;
                if has_more && index + 1 == page_rows.len() {
                    next_cursor =
                        Some(OrgMemberCursor::new(created_at_micros, user_id.clone()).to_string());
                }
                members.push(OrgMember {
                    user_id,
                    username: row.text(1)?,
                    display_name: row.text(2)?,
                    name: person_names::name_from_row(row, 5)?,
                    role: role(row, 3)?,
                });
            }
            Ok(OrgMembersPage {
                members,
                next_cursor,
            })
        })
        .await
    }
}
