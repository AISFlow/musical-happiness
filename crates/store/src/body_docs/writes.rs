//! Writing a document: its first state, the updates logged after it, the log folded into
//! the state, the document remade, and its body written to its block. Each write but the
//! first is of the document as it was read, in one statement with the check.

use fvoci_model::{BlockPatch, BodyChange};

use crate::Store;
use crate::block_derived::{self, Before};
use crate::blocks;
use crate::body_versions::{self, BodyBefore, BodyWrite};
use crate::db::{Id, OptId, Param, Scope, Sql, Time};
use crate::error::StoreError;
use crate::file_refs::{self, NewBodyFiles};
use crate::notification_noting::Telling;

use super::{DocAsRead, Projection};

/// Maximum updates inserted per multi-row `INSERT INTO body_updates` statement.
const UPDATE_INSERT_BATCH: usize = 300;

impl Store {
    /// Stores the first document of a block, made from its body, whose digest is
    /// `body_digest`: the block holds its body.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the block is not there (or not in reach),
    /// and [`StoreError::Database`] if it has a document already.
    pub async fn create_body_doc(
        &self,
        block_id: &str,
        state: &[u8],
        body_digest: &[u8],
    ) -> Result<(), StoreError> {
        self.transaction(async |scope| {
            blocks::get_block(scope, block_id).await?;
            let now = scope.now_millis();
            let mut sql = scope.sql(
                "INSERT INTO body_docs (block_id, state, state_seq, log_end, projected_seq, \
                 body_digest, epoch, created_at, updated_at) VALUES (",
            );
            sql.bind(Id(block_id))
                .push_bind(", ", Param::Bytes(state.to_vec()))
                .push(", 0, 0, 0")
                .push_bind(", ", Param::Bytes(body_digest.to_vec()))
                .push(", 1")
                .push_bind(", ", Time(now))
                .push_bind(", ", Time(now))
                .push(")");
            scope.execute(sql).await?;
            Ok(())
        })
        .await
    }

    /// Logs updates a block's document took, in order and all or none, and gives
    /// their numbers. Each comes with the user whose editor sent it; empty for the
    /// server's own. `files` are the files the images and file blocks of the
    /// document's body name with them: those the block does not show yet are asked of its board and held as
    /// a write of its body holds them ([`crate::NewBodyFiles::Recorded`]), and the block
    /// shows them from now on, so that the files are not collected before the body is
    /// written to it. `new_editors` are those of the senders who are not yet put down
    /// as having written the body since its newest version
    /// ([`Store::keep_body_version`]), as far as the caller knows: putting one down
    /// again changes nothing. With [`BodyBefore::Keep`] the body the block holds is
    /// kept as a version first, by those put down before.
    ///
    /// Only the document as it was read (`as_read`) logs them: one that was written
    /// since holds what the writer of these never took, and nothing of this call is
    /// written.
    ///
    /// A handle of an agent ([`Store::by_agent`]) logs the updates of a user as sent
    /// through its token, and puts the agent down as having written the body since its
    /// newest version: the next version kept is the agent's
    /// ([`Store::keep_body_version`]), whoever writes the body to the block.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the block, or its document, is not there,
    /// [`StoreError::DocumentWritten`] if the document is not as it was read, and
    /// [`StoreError::InvalidBlock`] if its board has no file one of them names.
    pub async fn append_body_updates(
        &self,
        block_id: &str,
        updates: &[(&[u8], &str)],
        as_read: DocAsRead,
        files: &[String],
        new_editors: &[&str],
        body_before: BodyBefore,
    ) -> Result<Vec<i64>, StoreError> {
        self.transaction(async |scope| {
            if body_before == BodyBefore::Keep {
                body_versions::keep_held(scope, block_id).await?;
            }
            if !files.is_empty() {
                file_refs::show_body_files(scope, block_id, files).await?;
            }
            body_versions::note_editors(scope, block_id, new_editors).await?;
            if updates.is_empty() {
                return Ok(Vec::new());
            }
            let now = scope.now_millis();
            let count = i64::try_from(updates.len()).unwrap_or(i64::MAX);
            let last_writer = updates
                .iter()
                .rev()
                .map(|(_, written_by)| *written_by)
                .find(|written_by| !written_by.is_empty());
            let agent = scope
                .agent()
                .filter(|_| last_writer.is_some())
                .map(|agent| (agent.token_id.to_owned(), agent.token_name.to_owned()));
            let mut sql = scope.sql("UPDATE body_docs SET log_end = log_end + ");
            sql.bind(count);
            if let Some(written_by) = last_writer {
                sql.push_bind(", last_writer = ", OptId(written_by));
            }
            if let Some((token_id, token_name)) = &agent {
                sql.push_bind(", agent_token_id = ", Id(token_id))
                    .push_bind(", agent_token_name = ", token_name.as_str());
            }
            sql.push_bind(", updated_at = ", Time(now));
            where_as_read(&mut sql, block_id, as_read);
            sql.push(" RETURNING log_end");
            let Some(new_end) = scope.first::<i64>(sql).await? else {
                return Err(not_as_read(scope, block_id).await);
            };
            let first_seq = new_end - count + 1;
            let seqs: Vec<i64> = (first_seq..=new_end).collect();
            for (chunk_idx, chunk) in updates.chunks(UPDATE_INSERT_BATCH).enumerate() {
                let base_seq =
                    first_seq + i64::try_from(chunk_idx * UPDATE_INSERT_BATCH).unwrap_or(0);
                let mut insert = scope.sql(
                    "INSERT INTO body_updates (block_id, seq, bytes, written_by, written_at, \
                     actor_token_id) VALUES ",
                );
                for (offset, (bytes, written_by)) in chunk.iter().enumerate() {
                    let seq = base_seq + i64::try_from(offset).unwrap_or(0);
                    // The server's own update (a repair) is nobody's, and no agent's.
                    let token_id = match &agent {
                        Some((token_id, _)) if !written_by.is_empty() => token_id.as_str(),
                        _ => "",
                    };
                    insert
                        .push(if offset == 0 { "(" } else { ", (" })
                        .bind(Id(block_id))
                        .push_bind(", ", seq)
                        .push_bind(", ", Param::Bytes(bytes.to_vec()))
                        .push_bind(", ", OptId(written_by))
                        .push_bind(", ", Time(now))
                        .push_bind(", ", OptId(token_id))
                        .push(")");
                }
                scope.execute(insert).await?;
            }
            Ok(seqs)
        })
        .await
    }

    /// Folds the updates up to `through_seq` into a block's document: `state` is the
    /// document with them, and they are removed from the log. Only the document as it
    /// was read (`as_read`) is folded: one that was written since is left as it is.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the block has no document, and
    /// [`StoreError::DocumentWritten`] if the document is not as it was read.
    pub async fn fold_body_doc(
        &self,
        block_id: &str,
        state: &[u8],
        through_seq: i64,
        as_read: DocAsRead,
    ) -> Result<(), StoreError> {
        debug_assert!(
            through_seq >= as_read.state_seq,
            "a fold through {through_seq} of a state that holds {} already",
            as_read.state_seq
        );
        self.transaction(async |scope| {
            let mut sql = scope.sql("UPDATE body_docs SET state = ");
            sql.bind(Param::Bytes(state.to_vec()))
                .push_bind(", state_seq = ", through_seq)
                .push_bind(", updated_at = ", Time(scope.now_millis()));
            where_as_read(&mut sql, block_id, as_read);
            if scope.execute(sql).await? == 0 {
                return Err(not_as_read(scope, block_id).await);
            }
            let mut sql = scope.sql("DELETE FROM body_updates WHERE block_id = ");
            sql.bind(Id(block_id))
                .push_bind(" AND seq <= ", through_seq);
            scope.execute(sql).await?;
            Ok(())
        })
        .await
    }

    /// Replaces a block's document with one made again from the body the block holds,
    /// whose digest is `body_digest`: the log is emptied, the numbers of updates go on
    /// after the last one, and its epoch, which this gives, is one more. Only the
    /// document as it was read (`as_read`) is replaced: the log of one that was
    /// written since may hold what its reader never saw, and stays.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the block has no document, and
    /// [`StoreError::DocumentWritten`] if the document is not as it was read.
    pub async fn remake_body_doc(
        &self,
        block_id: &str,
        state: &[u8],
        body_digest: &[u8],
        as_read: DocAsRead,
    ) -> Result<i64, StoreError> {
        self.transaction(async |scope| {
            let mut sql = scope.sql("UPDATE body_docs SET state = ");
            sql.bind(Param::Bytes(state.to_vec()))
                .push(", state_seq = log_end, projected_seq = log_end, epoch = epoch + 1")
                .push_bind(", body_digest = ", Param::Bytes(body_digest.to_vec()))
                .push_bind(", updated_at = ", Time(scope.now_millis()));
            where_as_read(&mut sql, block_id, as_read);
            sql.push(" RETURNING epoch");
            let Some(epoch) = scope.first::<i64>(sql).await? else {
                return Err(not_as_read(scope, block_id).await);
            };
            // The row is held from the update above: nothing is logged between it and
            // this, and the log is the one that was read.
            let mut sql = scope.sql("DELETE FROM body_updates WHERE block_id = ");
            sql.bind(Id(block_id));
            scope.execute(sql).await?;
            Ok(epoch)
        })
        .await
    }

    /// Writes the body of a block's document to the block, as the document was after
    /// the update `through_seq`, as `projection` says: the block is patched by
    /// `user_id` as any change of its body is (its plain text, task counts and the
    /// files it shows with it), and the document is marked as written up to there, with
    /// `body_digest` the digest of the body. A block that holds the body already
    /// ([`Projection::Held`]) is not patched.
    ///
    /// Only the body of the document as it was read (`as_read`) is written: the block
    /// is left as it is if the document was written since, also by one whose body is
    /// the block's already and changed nothing of the block.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the block, or its document, is not there,
    /// [`StoreError::Stale`] if the block changed since it was read,
    /// [`StoreError::DocumentWritten`] if the document is not as it was read, and the
    /// errors of a patch of the block.
    pub async fn project_body(
        &self,
        block_id: &str,
        projection: Projection,
        through_seq: i64,
        body_digest: &[u8],
        user_id: &str,
        as_read: DocAsRead,
    ) -> Result<(), StoreError> {
        debug_assert!(
            through_seq >= as_read.projected_seq,
            "a body as of {through_seq} for a block that holds the one of {} already",
            as_read.projected_seq
        );
        self.transaction(async |scope| {
            match projection {
                // What the block shows is put down again all the same, in place of the
                // images the log showed meanwhile. Nothing else that follows from the
                // block changes: it is as it was stored.
                Projection::Held => {
                    let block = blocks::get_block(scope, block_id).await?;
                    block_derived::refresh(
                        scope,
                        &block,
                        Before::Unchanged,
                        NewBodyFiles::Unchecked,
                    )
                    .await?;
                }
                Projection::Written { body, read_at } => {
                    let patch = BlockPatch {
                        body: body.map_or(BodyChange::Clear, BodyChange::Set),
                        read_at: Some(read_at),
                        ..BlockPatch::default()
                    };
                    // No version: the server keeps one when it is due.
                    let projected = BodyWrite::Projected;
                    // Its writer is the last of those who typed it: who typed a name
                    // it newly holds is read off the updates it did not hold yet.
                    let telling = Telling::of_typed(scope, as_read.projected_seq);
                    blocks::patch_block(scope, block_id, &patch, user_id, projected, telling)
                        .await?;
                }
            }
            // The document's row last, as an update takes it; a document that is not
            // as it was read fails the transaction, and the write of the block with it.
            let mut sql = scope.sql("UPDATE body_docs SET projected_seq = ");
            sql.bind(through_seq)
                .push_bind(", body_digest = ", Param::Bytes(body_digest.to_vec()));
            where_as_read(&mut sql, block_id, as_read);
            if scope.execute(sql).await? == 0 {
                return Err(not_as_read(scope, block_id).await);
            }
            Ok(())
        })
        .await
    }
}

fn no_doc(block_id: &str) -> StoreError {
    StoreError::not_found(format_args!("the document of block ID={block_id}"))
}

/// Ends a statement that writes a block's document with the condition every such
/// write has: the document of the block, with its numbers as they were read. The
/// check and the write are one statement, so nothing is written in between.
fn where_as_read(sql: &mut Sql, block_id: &str, as_read: DocAsRead) {
    sql.push_bind(" WHERE block_id = ", Id(block_id))
        .push_bind(" AND epoch = ", as_read.epoch)
        .push_bind(" AND state_seq = ", as_read.state_seq)
        .push_bind(" AND log_end = ", as_read.log_end)
        .push_bind(" AND projected_seq = ", as_read.projected_seq);
}

/// Why a write of a block's document as it was read wrote nothing: the block has no
/// document, or the document is not as it was read any more.
async fn not_as_read(scope: &mut Scope<'_>, block_id: &str) -> StoreError {
    let mut sql = scope.sql("SELECT 1 FROM body_docs WHERE block_id = ");
    sql.bind(Id(block_id));
    match scope.fetch_optional(sql).await {
        Ok(Some(_)) => StoreError::DocumentWritten {
            block_id: block_id.to_owned(),
        },
        Ok(None) => no_doc(block_id),
        Err(error) => error,
    }
}
