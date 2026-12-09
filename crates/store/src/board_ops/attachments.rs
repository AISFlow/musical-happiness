//! An attachment made on a card of a board, of a file the board holds, which is held
//! while the attachment is made.

use fvoci_model::{ATTACHMENT_SIZE_FIELD, BlockFields};
use fvoci_model::{
    Block, BlockType, Card, ContainerKind, FileRecord, JsonMap, NewCardAttachment, RefusalReason,
    Refusals, is_id, new_id,
};
use serde_json::Value;

use super::lock_live_board;
use crate::blobs::SettleReservation;
use crate::board_automations::settle_written;
use crate::db::{FromRow, Id, LockRank, RowLock, Scope};
use crate::error::StoreError;
use crate::files::{self, FILE_COLUMNS};
use crate::loose_objects::{self, BlobAccounting};
use crate::{Store, blocks, containers, storage_quota};

/// What [`Store::commit_exported_card_file`] wrote on the board: the card and its
/// attachment as the board's rules left them, and what else the rules changed or made.
#[derive(Debug, Clone)]
pub struct ExportedCardFile {
    /// The new card.
    pub card: Block,
    /// The attachment of the file on the card.
    pub attachment: Block,
    /// The other blocks the board's rules changed or made on the card's creation.
    pub automated: Vec<Block>,
}

impl Store {
    /// Creates a verified `BlockType::Attachment` on live card `card_id` of `board_id`
    /// by locking and verifying that `request.file_id` (matched by `files.id` or
    /// `files.name`) belongs to `board_id`, setting the byte size and the title (the
    /// file's name) from `files`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if `board_id` or `card_id` is not a live card on
    /// `board_id`, and [`StoreError::Refused`] if the file does not belong to `board_id`.
    pub async fn create_card_attachment(
        &self,
        board_id: &str,
        card_id: &str,
        request: &NewCardAttachment,
        user_id: &str,
    ) -> Result<Block, StoreError> {
        let file_id = request.file_id.as_str();
        if file_id.trim().is_empty() {
            let mut refused = Refusals::new();
            refused.refuse("fileId", RefusalReason::Required, "fileId is required");
            return Err(refused.into());
        }
        self.transaction(async |scope| {
            lock_live_board(scope, board_id).await?;
            let card = blocks::find_block(scope, card_id)
                .await?
                .filter(|b| b.container_id == board_id && b.block_type == BlockType::Card)
                .ok_or_else(|| StoreError::not_found(format_args!("card ID={card_id}")))?;
            let file = lock_board_file(scope, board_id, file_id).await?;
            let mut fields = JsonMap::new();
            fields.set_attachment_file(file.stored_name);
            fields.insert(
                ATTACHMENT_SIZE_FIELD.to_owned(),
                Value::Number(file.size.into()),
            );
            let mut attachment = Block {
                id: new_id(),
                parent_id: card.id,
                container_id: board_id.to_owned(),
                block_type: BlockType::Attachment,
                // Shown and saved under its file's name, which the server read as a file's
                // name is kept (`CleanFilename`).
                title: file.name,
                fields,
                ..Block::default()
            };
            blocks::insert_block(scope, &mut attachment, user_id).await?;
            Ok(attachment)
        })
        .await
    }

    /// Atomically commits a staged export file, a new ordinary card named by the file, and
    /// its attachment block on live non-template board `board_id` of `workspace_id`, all
    /// inside one transaction, with the board's rules run on the card and `reservation`,
    /// which has held the file's bytes since its blob was committed without settling it,
    /// settled into the organization's used bytes. Any failure (board deleted/template,
    /// 10,000-card cap, or DB error) rolls back the entire write so no file row is left
    /// behind and the reservation still holds.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if `board_id` is gone, not a `Board`, a template,
    /// or not in `workspace_id`, or if `reservation` is no longer held;
    /// [`StoreError::InvalidBlock`] if the board is at the card limit;
    /// [`StoreError::InvalidInput`] / [`StoreError::InvalidPath`] if `file` is
    /// inconsistent; [`StoreError::StorageFull`]; or [`StoreError::Database`].
    pub async fn commit_exported_card_file(
        &self,
        workspace_id: &str,
        board_id: &str,
        file: &FileRecord,
        user_id: &str,
        reservation: SettleReservation<'_>,
    ) -> Result<ExportedCardFile, StoreError> {
        if file.container_id != board_id {
            return Err(StoreError::InvalidInput("export file container mismatch"));
        }
        if file.blob_id.is_none() {
            return Err(StoreError::InvalidInput(
                "export file must reference a staged blob",
            ));
        }
        files::check_new_path(&file.path)?;
        self.transaction(async |scope| {
            lock_live_board(scope, board_id).await?;
            let Some(board) = containers::find_container(scope, board_id).await? else {
                return Err(StoreError::not_found(format_args!("board ID={board_id}")));
            };
            if board.kind != ContainerKind::Board
                || board.is_template
                || board.workspace_id != workspace_id
            {
                return Err(StoreError::not_found(format_args!("board ID={board_id}")));
            }
            loose_objects::stage_written_files(scope, std::slice::from_ref(file), "export").await?;
            let now = scope.now_millis();
            let mut card = Block::from(Card {
                id: new_id(),
                board_id: board_id.to_owned(),
                title: file.name.clone(),
                created_by: user_id.to_owned(),
                modified_by: user_id.to_owned(),
                created_at: now,
                updated_at: now,
                ..Card::default()
            });
            blocks::insert_block(scope, &mut card, user_id).await?;
            let mut fields = JsonMap::new();
            fields.set_attachment_file(file.stored_name.clone());
            fields.insert(
                ATTACHMENT_SIZE_FIELD.to_owned(),
                Value::Number(file.size.into()),
            );
            let mut attachment = Block {
                id: new_id(),
                parent_id: card.id.clone(),
                container_id: board_id.to_owned(),
                block_type: BlockType::Attachment,
                title: file.name.clone(),
                fields,
                ..Block::default()
            };
            blocks::insert_block(scope, &mut attachment, user_id).await?;
            // The blob's reference was counted when it was committed; its bytes were held
            // by the reservation until now, when the file that counts them is written.
            loose_objects::commit_written_files(
                scope,
                std::slice::from_ref(file),
                None,
                BlobAccounting::AlreadyCommitted,
            )
            .await?;
            storage_quota::settle_in_tx(scope, reservation.id, file.size, reservation.cap).await?;
            let mut written = [card, attachment];
            let automated = settle_written(scope, &mut written).await?;
            let [card, attachment] = written;
            Ok(ExportedCardFile {
                card,
                attachment,
                automated,
            })
        })
        .await
    }
}

async fn lock_board_file(
    scope: &mut Scope<'_>,
    board_id: &str,
    file_id: &str,
) -> Result<FileRecord, StoreError> {
    let mut sql = scope.sql(["SELECT ", FILE_COLUMNS, " FROM files WHERE container_id = "]);
    sql.bind(Id(board_id));
    if is_id(file_id) {
        sql.push_bind(" AND (id = ", Id(file_id))
            .push_bind(" OR name = ", file_id)
            .push(")");
    } else {
        sql.push_bind(" AND name = ", file_id);
    }
    sql.push_lock(scope.row_lock(LockRank::Container, board_id, RowLock::KeyShare));
    let Some(row) = scope.fetch_optional(sql).await? else {
        let mut refused = Refusals::new();
        refused.refuse(
            "fileId",
            RefusalReason::Invalid,
            "fileId does not belong to this board",
        );
        return Err(refused.into());
    };
    FileRecord::from_row(&row)
}
