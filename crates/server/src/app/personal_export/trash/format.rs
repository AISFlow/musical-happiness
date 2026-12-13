//! Serialization structures and entry writers for `trash/` archive files.

use fvoci_model::{Block, BlockType, Body, ContainerKind, JsonMap};
use fvoci_store::personal_export::{TrashedBlock, TripRawData};
use serde::Serialize;

use super::super::json::{to_json, write_item};
use crate::app::export::ArchiveWriter;
use crate::error::AppError;

/// The container at the head of its `trashed.json` (and personal-space trashed `trip.json`).
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Head<'a> {
    pub(super) id: &'a str,
    pub(super) kind: ContainerKind,
    /// Its title, where its frame is the member's to read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) title: Option<&'a str>,
    /// Whether the member made it.
    pub(super) made: bool,
    /// When it went to the trash, if it is there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) deleted_at: Option<i64>,
    /// Whether the container itself is in the trash, or live with blocks in the trash.
    pub(super) in_trash: bool,
}

/// A block in the trash in `trashed.json`: as the member stored it, its body too.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Line<'a> {
    id: &'a str,
    #[serde(rename = "type")]
    block_type: BlockType,
    parent_id: &'a str,
    title: &'a str,
    fields: &'a JsonMap,
    body: Option<&'a Body>,
    created_at: i64,
    updated_at: i64,
    deleted_at: i64,
    in_trash: bool,
}

impl<'a> From<&'a TrashedBlock> for Line<'a> {
    fn from(trashed: &'a TrashedBlock) -> Self {
        let block: &Block = &trashed.block;
        Self {
            id: &block.id,
            block_type: block.block_type,
            parent_id: &block.parent_id,
            title: &block.title,
            fields: &block.fields,
            body: block.body.as_ref(),
            created_at: block.created_at,
            updated_at: block.updated_at,
            deleted_at: trashed.deleted_at,
            in_trash: true,
        }
    }
}

/// Starts `{folder}/trashed.json` and writes its container header once.
pub(super) async fn begin_trashed(
    writer: &mut ArchiveWriter,
    folder: &str,
    head: &Head<'_>,
    begun: &mut bool,
) -> Result<(), AppError> {
    if !*begun {
        writer
            .start_entry(&format!("{folder}/trashed.json"))
            .await?;
        writer.write(b"{\"container\":").await?;
        writer.write(&to_json(head, "trashed container")?).await?;
        writer.write(b",\"blocks\":[").await?;
        *begun = true;
    }
    Ok(())
}

/// Writes `trip.json` for a trashed trip in the requester's personal space.
pub(super) async fn write_personal_trashed_trip_json(
    writer: &mut ArchiveWriter,
    path: &str,
    head: &Head<'_>,
    snapshot: &TripRawData,
) -> Result<(u64, u64), AppError> {
    writer.start_entry(path).await?;
    writer.write(b"{\"inTrash\":true,\"trip\":").await?;
    writer.write(&to_json(head, "trashed trip")?).await?;
    writer.write(b",\"settings\":").await?;
    writer
        .write(&to_json(&snapshot.settings, "trashed trip settings")?)
        .await?;
    writer.write(b",\"travelers\":").await?;
    writer
        .write(&to_json(&snapshot.travelers, "trashed trip travelers")?)
        .await?;
    writer.write(b",\"expenses\":[").await?;
    let mut expenses = 0_u64;
    for expense in &snapshot.expenses {
        write_item(writer, &mut expenses, expense, "trashed trip expense").await?;
    }
    writer.write(b"]}\n").await?;
    let travelers = u64::try_from(snapshot.travelers.len()).map_err(AppError::internal)?;
    Ok((travelers, expenses))
}
