//! The intake forms, the site and the public link of a board or a wiki in the trash: kept
//! with its row there as their rows were (`deleted_containers.board_forms`, `public_site`
//! and `public_link`), and made again when it comes back, turned off: the forms closed,
//! the site unpublished, the link without its token. Nothing of the container is public
//! again until a person turns it on. Its forms keep their tokens, so a form opened again
//! is at the address it had. The site's address is free while it is in the trash, so
//! another site may take it, in any organization: then the site comes back without one
//! (`slug` NULL), which its settings show. Those who kept them and whose accounts are
//! gone since come back as nobody. A purge of the trash takes the rows kept with it.

use crate::db::{Id, Scope, Time};
use crate::error::StoreError;

/// Who kept a row, as the JSON of the row `kept` names them at `key`, if the user is
/// still there: `NULL` for one gone since.
macro_rules! still_a_user {
    ($kept:literal, $key:literal) => {
        concat!(
            "(SELECT u.id FROM users AS u WHERE u.id = (",
            $kept,
            " ->> '",
            $key,
            "')::uuid)"
        )
    };
}

/// Keeps the forms, the site and the link of `container_id`, on its way to the trash,
/// with its row there, which is stored already: they go with the container's row
/// (`ON DELETE CASCADE`).
///
/// # Errors
///
/// Returns the store's error.
pub(crate) async fn keep_with_trashed(
    scope: &mut Scope<'_>,
    container_id: &str,
) -> Result<(), StoreError> {
    let mut sql = scope.sql(
        "UPDATE deleted_containers SET board_forms = (SELECT \
         COALESCE(jsonb_agg(to_jsonb(f) ORDER BY f.created_at, f.id), '[]') \
         FROM board_forms AS f WHERE f.container_id = ",
    );
    sql.bind(Id(container_id))
        .push_bind(
            "), public_site = (SELECT to_jsonb(s) FROM public_sites AS s \
             WHERE s.container_id = ",
            Id(container_id),
        )
        .push_bind(
            "), public_link = (SELECT to_jsonb(l) FROM public_links AS l \
             WHERE l.container_id = ",
            Id(container_id),
        )
        .push_bind(") WHERE id = ", Id(container_id));
    scope.execute(sql).await?;
    Ok(())
}

/// Makes the forms, the site and the link `container_id` went to the trash with again,
/// turned off at `now`, its row back.
///
/// # Errors
///
/// Returns the store's error.
pub(crate) async fn bring_back(
    scope: &mut Scope<'_>,
    container_id: &str,
    now: i64,
) -> Result<(), StoreError> {
    let mut sql = scope.sql(concat!(
        "INSERT INTO board_forms SELECT r.* FROM deleted_containers AS d \
         CROSS JOIN LATERAL jsonb_array_elements(d.board_forms) AS f (kept) \
         CROSS JOIN LATERAL jsonb_populate_record(NULL::board_forms, f.kept \
         || jsonb_build_object('enabled', false, 'created_by', ",
        still_a_user!("f.kept", "created_by"),
        ", 'updated_at', ",
    ));
    sql.bind(Time(now))
        .push_bind(")) AS r WHERE d.id = ", Id(container_id));
    scope.execute(sql).await?;

    let mut sql = scope.sql(concat!(
        "INSERT INTO public_links SELECT r.* FROM deleted_containers AS d \
         CROSS JOIN LATERAL jsonb_populate_record(NULL::public_links, d.public_link \
         || jsonb_build_object('enabled', false, 'token', NULL, 'modified_by', ",
        still_a_user!("d.public_link", "modified_by"),
        ", 'updated_at', ",
    ));
    sql.bind(Time(now)).push_bind(
        ")) AS r WHERE d.public_link IS NOT NULL AND d.id = ",
        Id(container_id),
    );
    scope.execute(sql).await?;

    if bring_back_site(scope, container_id, now, Address::Kept).await? == 0 {
        bring_back_site(scope, container_id, now, Address::None).await?;
    }
    Ok(())
}

/// The address a site comes back with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Address {
    /// The one it had, unless another site has it now.
    Kept,
    /// None.
    None,
}

/// Makes the site `container_id` went to the trash with again, unpublished, at the
/// address `address` says: how many it made, none for no site kept, or for an address
/// another site has now. That other site may be of another organization, which the
/// wall hides: the address index tells, and `ON CONFLICT` refuses nothing for it.
async fn bring_back_site(
    scope: &mut Scope<'_>,
    container_id: &str,
    now: i64,
    address: Address,
) -> Result<u64, StoreError> {
    let mut sql = scope.sql(concat!(
        "INSERT INTO public_sites SELECT r.* FROM deleted_containers AS d \
         CROSS JOIN LATERAL jsonb_populate_record(NULL::public_sites, d.public_site \
         || jsonb_build_object('enabled', false, 'modified_by', ",
        still_a_user!("d.public_site", "modified_by"),
        ", 'updated_at', ",
    ));
    sql.bind(Time(now));
    if address == Address::None {
        sql.push(", 'slug', NULL");
    }
    sql.push_bind(
        ")) AS r WHERE d.public_site IS NOT NULL AND d.id = ",
        Id(container_id),
    )
    .push(" ON CONFLICT (slug) DO NOTHING");
    scope.execute(sql).await
}
