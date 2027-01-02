//! `trip.json` of a trashed trip in the member's own personal space.

use fvoci_store::personal_export::TrashedTripSnapshot;

use super::super::Space;
use super::super::manifest::ExportCounts;
use super::super::pages::Written;
use super::format::write_personal_trashed_trip_json;
use super::target::{Place, Target};
use crate::app::App;
use crate::app::export::ArchiveWriter;
use crate::error::AppError;

impl App {
    /// Writes `{folder}/trip.json` for a trashed trip in the member's personal space.
    pub(super) async fn write_personal_trashed_trip(
        &self,
        writer: &mut ArchiveWriter,
        space: Space<'_>,
        place: &mut Place<'_>,
        target: &Target<'_>,
        counts: &mut ExportCounts,
    ) -> Result<Written<u64>, AppError> {
        let Some((folder, head)) = target.head() else {
            return Ok(Written {
                count: 0,
                whole: true,
            });
        };
        if place
            .held(self, space, target.container_id)
            .await?
            .is_none()
        {
            return Ok(Written {
                count: 0,
                whole: false,
            });
        }
        let snapshot = match self
            .store()
            .personal_trashed_trip_snapshot((
                space.run.user_id(),
                space.reader.workspace_id,
                target.container_id,
            ))
            .await?
        {
            TrashedTripSnapshot::Present(snapshot) => snapshot,
            TrashedTripSnapshot::Empty => {
                return Ok(Written {
                    count: 0,
                    whole: true,
                });
            }
            TrashedTripSnapshot::Missing => {
                return Ok(Written {
                    count: 0,
                    whole: false,
                });
            }
        };
        let (travelers, expenses) = write_personal_trashed_trip_json(
            writer,
            &format!("{folder}/trip.json"),
            &head,
            &snapshot,
        )
        .await?;
        counts.trash.add_trip_snapshot(travelers, expenses);
        Ok(Written {
            count: 1,
            whole: true,
        })
    }
}
