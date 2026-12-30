//! Which of the statements a write sends change who may see what.

use super::ACCESS_TABLES;
use crate::sql_writes::{self, Written};

/// Whether a statement writes a table of who may see what, by the tables it writes and
/// not those it only reads: not the trash (`deleted_containers`, `deleted_blocks`), nor
/// blocks, whose going changes nobody's access, as the purge of the trash writes them;
/// a user's row only as it goes, with the user's memberships. A statement whose target
/// cannot be placed ([`Written::Unknown`]) does.
pub(super) fn writes_access(text: &str) -> bool {
    sql_writes::written(text).touches(&ACCESS_TABLES) || sql_writes::deletes_from(text, "users")
}

/// Every statement is built by the store. Treat any write mentioning these tables
/// conservatively, including writes with subqueries and the test-only raw SQL path.
/// Ordinary card/body writes stay cacheable; type changes invalidate explicitly,
/// and deleting or restoring cards changes their visibility through the trash.
/// Of a user's row a cached check reads only whether it has a password (which
/// sessions the user's own space takes), and the write of a first one says so
/// ([`Writing::invalidate_of`]); changing it otherwise (a name, another password) moves
/// nothing. Deleting one does, as it takes the user's memberships with it. A text that
/// cannot be read to its end, or whose target cannot be placed, does as well.
pub(super) fn affects_visibility(text: &str) -> bool {
    const TRASH: [&str; 2] = ["deleted_containers", "deleted_blocks"];
    if notes_for_later(text) {
        return false;
    }
    let Some(names) = sql_writes::names(text) else {
        return true;
    };
    let mentions = |tables: &[&str]| names.iter().any(|name| tables.contains(&name.as_str()));
    let deletes = names.iter().any(|name| name == "delete");
    mentions(&ACCESS_TABLES)
        || mentions(&TRASH)
        || (deletes && mentions(&["blocks", "users"]))
        || sql_writes::written(text) == Written::Unknown
}

/// The lists a write keeps of what to do later or beside the blocks: whom to tell, what
/// the search finds, who watches what, what to post to the webhooks. None of them lets
/// anybody see anything, though the statements that fill them join the boards, the
/// workspaces and the organizations to find whose rows they note.
const NOTED_FOR_LATER: [&str; 4] = [
    "notification_outbox",
    "search_blocks",
    "subscriptions",
    "webhook_deliveries",
];

/// Whether `text` only inserts rows into one of [`NOTED_FOR_LATER`].
fn notes_for_later(text: &str) -> bool {
    sql_writes::inserts_only(text).is_some_and(|table| NOTED_FOR_LATER.contains(&table.as_str()))
}
