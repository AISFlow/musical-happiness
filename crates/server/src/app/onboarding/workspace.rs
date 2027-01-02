//! The welcome board of a workspace that was just started: made once, with the files
//! its blocks show.

use fvoci_model::DuplicateAs;
use fvoci_model::{
    BlockType, ContainerCopy, ContainersAndBlocks, CopyTitle, OrgKind, move_copied_days,
    renew_containers_and_blocks_ids,
};

use super::super::accept_language::{Device, Reader};
use super::super::board_ops::remap_copied_block_files;
use super::super::loose_objects::{Written, finish_failed_places};
use super::super::plans::StorageReservationGuard;
use super::super::templates::changes_of_copy;
use crate::app::App;
use crate::error::AppError;

impl App {
    pub(super) async fn welcome_workspace_once(
        &self,
        org_id: &str,
        user_id: &str,
        workspace_id: &str,
        org_kind: OrgKind,
        device: &Device,
        now: i64,
    ) -> Result<Option<String>, AppError> {
        if self.store().is_workspace_welcomed(workspace_id).await? {
            return Ok(None);
        }
        let reader = self.reader_at(user_id, device, now).await?;
        let Some(template_id) = self
            .marked_or_restocked_template_for(reader.language, org_kind)
            .await?
        else {
            return Ok(None);
        };
        let (mut copies, board_id) = self
            .prepare_welcome_board_copy(&template_id, user_id, workspace_id, &reader)
            .await?;
        let file_ids: Vec<String> = copies
            .blocks
            .iter()
            .flat_map(fvoci_model::Block::shown_files)
            .collect();
        let (file_map, staged_files, written_places, reservation) = self
            .pre_copy_files_to_container(self, &template_id, org_id, &board_id, &file_ids, user_id)
            .await?;
        if let Err(error) = remap_copied_block_files(&mut copies.blocks, &file_map) {
            finish_failed_places(written_places, reservation, Written::Settled).await;
            return Err(error);
        }
        let settlement = StorageReservationGuard::settlement_of(reservation.as_ref());
        let committed = self
            .store()
            .commit_workspace_welcome_board(
                workspace_id,
                &mut copies,
                &staged_files,
                user_id,
                now,
                settlement,
            )
            .await;
        let members = match committed {
            Ok(Some(members)) => {
                StorageReservationGuard::disarm_optional(reservation);
                for place in written_places {
                    place.settled_in_transaction();
                }
                members
            }
            Ok(None) => {
                StorageReservationGuard::release_optional(reservation).await;
                for place in written_places {
                    let _ = self.remove_doomed_now(place.path()).await;
                    place.settled_in_transaction();
                }
                return Ok(None);
            }
            Err(error) => {
                finish_failed_places(written_places, reservation, Written::of_store_error(&error))
                    .await;
                return Err(error.into());
            }
        };
        self.finish_workspace_welcome(
            user_id,
            workspace_id,
            org_kind,
            now,
            &board_id,
            copies,
            members,
        )
        .await;
        Ok(Some(board_id))
    }

    async fn prepare_welcome_board_copy(
        &self,
        template_id: &str,
        user_id: &str,
        workspace_id: &str,
        reader: &Reader,
    ) -> Result<(ContainersAndBlocks, String), AppError> {
        let mut template = self.container(template_id).await?;
        let changes = changes_of_copy(&template, reader.today.as_deref());
        self.write_container_bodies(template_id).await?;
        template.make_copy(&ContainerCopy {
            by: user_id,
            made_as: DuplicateAs::Copy,
            without_properties: changes.without_properties,
            title: CopyTitle::Kept,
        });
        workspace_id.clone_into(&mut template.workspace_id);

        let mut blocks: Vec<_> = self
            .blocks_for_container(template_id)
            .await?
            .into_iter()
            .filter(|block| block.block_type != BlockType::Comment)
            .collect();
        // An attachment of no file of the template would be copied as one of nothing.
        self.store()
            .drop_attachments_of_no_record(template_id, &mut blocks)
            .await?;
        // A board has no units: its blocks move by the days of the copy.
        let days = changes.days_later;
        move_copied_days(&mut blocks, &template.card_properties, days, days);
        let copies = renew_containers_and_blocks_ids(ContainersAndBlocks {
            containers: vec![template],
            blocks,
        });
        let [board] = copies.containers.as_slice() else {
            return Err(AppError::internal("new welcome board wasn't prepared"));
        };
        let board_id = board.id.clone();
        Ok((copies, board_id))
    }
}
