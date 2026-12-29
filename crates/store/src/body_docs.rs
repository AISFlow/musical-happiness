//! The Y documents of the bodies people edit together, as they are stored: a state and
//! the updates taken after it (`body_docs`, `body_updates`).
//!
//! The server takes an update into a document and logs it here before anybody else is
//! sent it, folds the log into the state when it grows, and writes the document's body
//! to its block a little later ([`Store::project_body`]). A document is its block's:
//! it stays while the block is in the trash and goes with it when it is gone for good
//! ([`forget_gone_blocks`]). What a document's bytes are is the server's to know: the
//! store keeps them.

mod writes;

use fvoci_model::Body;

use crate::Store;
use crate::body_versions;
use crate::db::{FromRow, Id, Row, Scope, Sql, SqlFragment};
use crate::error::StoreError;

/// A stored document and the updates it took after its state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredDoc {
    /// The document as a version 1 update of all of it.
    pub state: Vec<u8>,
    /// The last update the state holds; 0 for none.
    pub state_seq: i64,
    /// The last update logged: the next one is numbered after it.
    pub log_end: i64,
    /// The last update whose body the block holds.
    pub projected_seq: i64,
    /// The digest of the block's body as it was when the document's body was last the
    /// same: a body that is not that any more was written without the document.
    pub body_digest: Vec<u8>,
    /// Which making of the document it is: 1 for the first, one more each time it is
    /// made again ([`Store::remake_body_doc`]).
    pub epoch: i64,
    /// The user whose editor sent the last update logged; empty for none.
    pub last_writer: String,
    /// The updates after `state_seq`, in the order they were taken.
    pub updates: Vec<LoggedUpdate>,
    /// Who is put down as having written the body since the block's newest version
    /// ([`Store::append_body_updates`]): none once a version holds what they wrote.
    pub unkept_editors: Vec<String>,
}

/// What [`Store::project_body`] writes to the block of a document.
#[derive(Debug, Clone, PartialEq)]
pub enum Projection {
    /// The block holds the body of the document already: it is not patched.
    Held,
    /// The block takes `body`, if it was not changed since it was read: `read_at` is
    /// its `updated_at` then. (A restore from the trash in the same millisecond as the
    /// read, and the import's own writing of bodies, which keeps `updated_at`, are not
    /// seen; neither writes a block whose document is open.)
    Written {
        /// The body the block takes; `None` clears it.
        body: Option<Body>,
        /// The block's `updated_at` as it was read.
        read_at: i64,
    },
}

/// The numbers of a stored document as whoever writes it read them, or left them
/// with its own last write. Every write of the document, of its log, and of its body
/// to its block names them ([`Store::append_body_updates`],
/// [`Store::fold_body_doc`], [`Store::remake_body_doc`], [`Store::project_body`]),
/// and is refused once another writer changed any of them
/// ([`StoreError::DocumentWritten`]): what was logged, folded, written to the block
/// or made again since is the other's, and is not written over or logged after
/// unseen. The other writer is a server that took the lock of the server while the
/// one before had not noticed yet that it lost it.
///
/// Each of those writes changes at least one of the numbers, and none of them ever
/// goes back: a writer whose numbers are the stored ones holds the document as it is
/// stored, however it read it ([`Store::get_body_doc`] reads the document and its
/// log one after the other). The one write that changes none is a fold up to where
/// the state already is, which stores a state repaired as the document was opened:
/// a repair only deletes, and is the same whoever makes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DocAsRead {
    /// [`StoredDoc::epoch`] as it was read.
    pub epoch: i64,
    /// [`StoredDoc::state_seq`] as it was read.
    pub state_seq: i64,
    /// [`StoredDoc::log_end`] as it was read.
    pub log_end: i64,
    /// [`StoredDoc::projected_seq`] as it was read.
    pub projected_seq: i64,
}

impl StoredDoc {
    /// The numbers of the document as it is read here, for a write of it.
    #[must_use]
    pub fn as_read(&self) -> DocAsRead {
        DocAsRead {
            epoch: self.epoch,
            state_seq: self.state_seq,
            log_end: self.log_end,
            projected_seq: self.projected_seq,
        }
    }
}

/// An update a document took.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoggedUpdate {
    /// Its number: one after the update before it.
    pub seq: i64,
    /// The update, version 1.
    pub bytes: Vec<u8>,
    /// The user whose editor sent it; empty for the server's own.
    pub written_by: String,
    /// When it was taken, in milliseconds since the epoch.
    pub written_at: i64,
}

impl Store {
    /// The board a card is on, or the wiki a page is in; `None` for no block of that
    /// identifier, and for a block whose body has no room ([`fvoci_model::BlockType::has_room`]).
    /// Nothing else of the block is read: who asks whether somebody may come to its
    /// body is answered in the same time whatever the body is.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn board_of_card(&self, card_id: &str) -> Result<Option<String>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql("SELECT type, container_id FROM blocks WHERE id = ");
            sql.bind(Id(card_id));
            let Some(row) = scope.fetch_optional(sql).await? else {
                return Ok(None);
            };
            let has_room = crate::blocks::block_type_column(&row, 0, "type")?.has_room();
            Ok(if has_room { Some(row.id(1)?) } else { None })
        })
        .await
    }

    /// The stored document of a block, with the updates it took after its state;
    /// `None` if the block has none. Read in two statements outside a transaction: the
    /// server writes a block's document only while it holds the block's place, as the
    /// reader does (the purge of the trash aside, which removes it whole).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a query fails.
    pub async fn get_body_doc(&self, block_id: &str) -> Result<Option<StoredDoc>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT state, state_seq, log_end, projected_seq, body_digest, epoch, \
                 last_writer FROM body_docs WHERE block_id = ",
            );
            sql.bind(Id(block_id));
            let Some(row) = scope.fetch_optional(sql).await? else {
                return Ok(None);
            };
            let state_seq = row.int(1)?;
            let mut sql = scope.sql(
                "SELECT seq, bytes, written_by, written_at FROM body_updates WHERE block_id = ",
            );
            sql.bind(Id(block_id))
                .push_bind(" AND seq > ", state_seq)
                .push(" ORDER BY seq");
            let updates = scope.all(sql).await?;
            Ok(Some(StoredDoc {
                state: row.bytes(0)?,
                state_seq,
                log_end: row.int(2)?,
                projected_seq: row.int(3)?,
                body_digest: row.bytes(4)?,
                epoch: row.int(5)?,
                last_writer: row.id(6)?,
                updates,
                unkept_editors: body_versions::unkept_editors(scope, block_id).await?,
            }))
        })
        .await
    }
}

impl Store {
    /// Whether a block has a document whose log holds updates the block's body does not.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn has_unwritten_body(&self, block_id: &str) -> Result<bool, StoreError> {
        self.with_conn(async |scope| {
            let mut sql =
                scope.sql("SELECT 1 FROM body_docs WHERE projected_seq < log_end AND block_id = ");
            sql.bind(Id(block_id));
            scope.exists(sql).await
        })
        .await
    }

    /// Those of `block_ids` that have a document whose log holds updates the block's
    /// body does not: [`Self::has_unwritten_body`] for many blocks at once.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if a query fails.
    pub async fn with_unwritten_bodies(
        &self,
        block_ids: &[String],
    ) -> Result<Vec<String>, StoreError> {
        /// Identifiers bound in one query: far below the bound parameters either
        /// database takes.
        const CHUNK: usize = 500;
        self.with_conn(async |scope| {
            let mut found = Vec::new();
            for chunk in block_ids.chunks(CHUNK) {
                let mut sql = scope.sql(
                    "SELECT block_id FROM body_docs WHERE projected_seq < log_end AND block_id IN (",
                );
                sql.bind_list(chunk.iter().map(|id| Id(id))).push(")");
                for row in scope.fetch_all(sql).await? {
                    found.push(row.id(0)?);
                }
            }
            Ok(found)
        })
        .await
    }

    /// The documents whose block does not hold their body yet, or is a card or a page that
    /// holds a body its editors wrote since its newest version, with the organization of each: what a
    /// server that ended before it wrote and kept them has to. Blocks in the trash
    /// are left out; theirs is written when they are opened again.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn unfinished_body_docs(&self) -> Result<Vec<(String, String)>, StoreError> {
        self.body_docs_where(|scope, sql| {
            sql.push(" WHERE d.projected_seq < d.log_end OR (")
                .push(&body_versions::with_room_sql("b.type"))
                .push_bind(
                    " AND EXISTS (SELECT 1 FROM body_version_editors e \
                     WHERE e.block_id = d.block_id AND e.version = ",
                    body_versions::PENDING,
                )
                .push(&scope.same_organization(&[("e", "d")]))
                .push("))");
        })
        .await
    }

    /// How many updates a block's log holds, whether or not its state holds them: for
    /// the tests of the folds, which remove them.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    #[cfg(feature = "test-util")]
    pub async fn logged_body_updates(&self, block_id: &str) -> Result<i64, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql("SELECT COUNT(*) FROM body_updates WHERE block_id = ");
            sql.bind(Id(block_id));
            Ok(scope.first(sql).await?.unwrap_or(0))
        })
        .await
    }

    /// The documents of cards and pages whose log holds updates their state does not,
    /// with the organization of each: what a server that ended before it folded them
    /// leaves. Blocks in the trash are left out; theirs is folded when they are opened
    /// again and closed.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Database`] if the query fails.
    pub async fn unfolded_body_docs(&self) -> Result<Vec<(String, String)>, StoreError> {
        self.body_docs_where(|_, sql| {
            // Of a block that is a card or a page no more, nothing is opened.
            sql.push(" WHERE d.state_seq < d.log_end AND ")
                .push(&body_versions::with_room_sql("b.type"));
        })
        .await
    }

    /// The documents of the blocks that are not in the trash, of the condition
    /// `condition` appends for a scope (on `d`, the document, and `b`, its block), with
    /// the organization of each, by block.
    async fn body_docs_where(
        &self,
        condition: impl Fn(&Scope<'_>, &mut Sql) + Send + Sync,
    ) -> Result<Vec<(String, String)>, StoreError> {
        self.with_conn(async |scope| {
            let mut sql = scope.sql(
                "SELECT d.block_id, w.org_id FROM body_docs d JOIN blocks b ON b.id = d.block_id",
            );
            sql.push(&scope.same_organization(&[("b", "d")]))
                .push(" JOIN containers o ON o.id = b.container_id")
                .push(&scope.same_organization(&[("o", "b")]))
                .push(" JOIN workspaces w ON w.id = o.workspace_id")
                .push(&scope.same_organization(&[("w", "o")]));
            condition(scope, &mut sql);
            sql.push(" ORDER BY d.block_id");
            scope.all(sql).await
        })
        .await
    }
}

impl FromRow for LoggedUpdate {
    fn from_row(row: &Row) -> Result<Self, StoreError> {
        Ok(LoggedUpdate {
            seq: row.int(0)?,
            bytes: row.bytes(1)?,
            written_by: row.id(2)?,
            written_at: row.time(3)?,
        })
    }
}

/// The updates the log of a block's document holds past `seq`, the oldest first, each
/// with the user whose editor sent it: who typed what the block's body does not hold
/// yet. The server's own updates are not among them; and those that were folded into
/// the document's state meanwhile are in no log any more.
pub(crate) async fn updates_since(
    scope: &mut Scope<'_>,
    block_id: &str,
    seq: i64,
) -> Result<Vec<TypedUpdate>, StoreError> {
    // A token is no organization's: it is read by its identifier alone.
    let mut sql = scope.sql(
        "SELECT u.written_by, u.bytes, t.id, t.name, t.notify_self FROM body_updates AS u \
         LEFT JOIN api_tokens AS t ON t.id = u.actor_token_id WHERE u.block_id = ",
    );
    sql.bind(Id(block_id))
        .push_bind(" AND u.seq > ", seq)
        .push(" AND u.written_by IS NOT NULL ORDER BY u.seq");
    scope
        .fetch_all(sql)
        .await?
        .iter()
        .map(|row| {
            let token_id = row.id(2)?;
            let agent = if token_id.is_empty() {
                None
            } else {
                Some(TypingAgent {
                    token_id,
                    token_name: row.text(3)?,
                    notify_self: row.bool(4)?,
                })
            };
            Ok(TypedUpdate {
                written_by: row.id(0)?,
                bytes: row.bytes(1)?,
                agent,
            })
        })
        .collect()
}

/// An update of a document that its body did not hold yet ([`updates_since`]).
#[derive(Debug, Clone)]
pub(crate) struct TypedUpdate {
    /// Who sent it.
    pub(crate) written_by: String,
    /// The update.
    pub(crate) bytes: Vec<u8>,
    /// The agent that sent it through a token of `written_by`, if one did.
    pub(crate) agent: Option<TypingAgent>,
}

/// The agent of a [`TypedUpdate`], as its token is now.
#[derive(Debug, Clone)]
pub(crate) struct TypingAgent {
    pub(crate) token_id: String,
    pub(crate) token_name: String,
    pub(crate) notify_self: bool,
}

impl TypingAgent {
    pub(crate) fn by(&self) -> crate::ByAgent<'_> {
        crate::ByAgent {
            token_id: &self.token_id,
            token_name: &self.token_name,
            notify_self: self.notify_self,
        }
    }
}

/// Removes the documents whose blocks are gone for good: neither there nor in the
/// trash of their organization. Their logs go with them.
pub(crate) async fn forget_gone_blocks(scope: &mut Scope<'_>) -> Result<(), StoreError> {
    let mut gone = SqlFragment::of(&[
        " WHERE NOT EXISTS (SELECT 1 FROM blocks b WHERE b.id = body_docs.block_id",
    ]);
    gone.push_fragment(&scope.same_organization(&[("b", "body_docs")]))
        .push(") AND NOT EXISTS (SELECT 1 FROM deleted_blocks d WHERE d.id = body_docs.block_id")
        .push_fragment(&scope.same_organization(&[("d", "body_docs")]))
        .push(")");

    let mut updates =
        SqlFragment::of(&["DELETE FROM body_updates WHERE EXISTS (SELECT 1 FROM body_docs"]);
    updates
        .push_fragment(&gone)
        .push(" AND body_docs.block_id = body_updates.block_id")
        .push_fragment(&scope.same_organization(&[("body_docs", "body_updates")]))
        .push(")");
    scope.execute(scope.sql(&updates)).await?;

    let mut docs = SqlFragment::of(&["DELETE FROM body_docs"]);
    docs.push_fragment(&gone);
    scope.execute(scope.sql(&docs)).await?;
    Ok(())
}

/// Whether `block_id` has collaborative updates in `body_docs` that have not yet been
/// projected into `blocks.body` (`projected_seq < log_end`).
pub(crate) async fn has_unwritten_body(
    scope: &mut Scope<'_>,
    block_id: &str,
) -> Result<bool, StoreError> {
    let mut sql =
        scope.sql("SELECT 1 FROM body_docs WHERE projected_seq < log_end AND block_id = ");
    sql.bind(Id(block_id));
    scope.exists(sql).await
}
