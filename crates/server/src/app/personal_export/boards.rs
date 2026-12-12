//! The boards in the member's own download: `cards.json` of each board that holds a
//! card they wrote, with the cards they wrote (of a board they no longer read, those
//! they wrote last too) a page at a time, each with its fields by property identifier.
//! The board's frame, its title and the card properties its cards' fields are read by,
//! is read where it is written and only while they read the board: of one they no
//! longer read, the board is named by its identifier alone.

use fvoci_model::{BlockType, Card};
use fvoci_store::personal_export::ExportedContainer;
use serde_json::json;

use super::Space;
use super::frame::Frame;
use super::json::{to_json, write_item};
use super::pages::{BlockPages, Written};
use crate::app::App;
use crate::app::export::ArchiveWriter;
use crate::error::AppError;

/// What the download counts of one board: its cards, and its files (`cards.json`, or
/// none if the board went before it was begun).
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct BoardCount {
    pub(super) cards: u64,
    pub(super) files: u64,
}

impl App {
    /// Writes the board `container` (of the workspace `space`) as `cards.json` in the
    /// folder `folder`: the board, with its frame (its title and card properties, read
    /// now) while `frame` shows it and by its identifier alone otherwise, and the cards
    /// the caller wrote, a page at a time; gives what it wrote. Nothing, and not whole,
    /// if the board went to the trash before its frame was read.
    pub(super) async fn export_board_json(
        &self,
        writer: &mut ArchiveWriter,
        space: Space<'_>,
        (container, frame): (&ExportedContainer, &mut Frame),
        folder: &str,
    ) -> Result<Written<BoardCount>, AppError> {
        let head = match *frame {
            Frame::Shown => {
                let board = match self.store().get_container(&container.id).await {
                    Ok(board) => board,
                    Err(error) if error.is_not_found() => {
                        return Ok(Written {
                            count: BoardCount::default(),
                            whole: false,
                        });
                    }
                    Err(error) => return Err(error.into()),
                };
                json!({
                    "id": container.id,
                    "title": container.title,
                    "kind": container.kind,
                    "cardProperties": board.card_properties,
                })
            }
            Frame::Withheld => json!({"id": container.id, "kind": container.kind}),
        };
        writer.start_entry(&format!("{folder}/cards.json")).await?;
        writer.write(b"{\"board\":").await?;
        writer.write(&to_json(&head, "board header")?).await?;
        writer.write(b",\"cards\":[").await?;
        let mut cards = 0_u64;
        let mut pages = BlockPages::new(space, &container.id, BlockType::Card, frame);
        while let Some(page) = pages.next(self).await? {
            for block in page.iter().filter(|block| !block.is_template()) {
                match Card::from_block(block, 0) {
                    Ok(card) => write_item(writer, &mut cards, &card, "card").await?,
                    Err(error) => {
                        tracing::warn!(
                            container_id = %container.id,
                            block_id = %block.id,
                            %error,
                            "skipping malformed card block during personal data export"
                        );
                    }
                }
            }
        }
        writer.write(b"]}\n").await?;
        Ok(pages.written(BoardCount { cards, files: 1 }))
    }
}
