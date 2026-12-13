//! What frames the member's own records of a container in their download: the name of
//! its folder (its title), a board's title and card properties, a course's title and
//! schedule, a trip's `trip.json`. The frame is the container's, made by others too:
//! it goes with the member's records while they may read the container. Of one they no
//! longer read their records go alone, in a folder named by its identifier, as their
//! access to its frame was taken away.

use fvoci_model::ContainerKind;
use fvoci_store::personal_export::ExportedContainer;

use super::support::UniqueNames;
use crate::app::App;
use crate::error::AppError;
use crate::permissions::ContainerPermission;

/// Whether a container's frame goes with the member's records of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Frame {
    /// They read the container: its title, structure and properties go with their
    /// records.
    Shown,
    /// They no longer read it: their records alone, under its identifier.
    Withheld,
}

impl Frame {
    /// The frame once the member holds the container as `now` says: withheld from the
    /// first time it is, as what they no longer read is not read as theirs again within
    /// one container's writing.
    pub(super) fn narrowed(self, now: Self) -> Self {
        if self == Self::Withheld { self } else { now }
    }

    /// `value` while the frame is shown, none while it is withheld.
    pub(super) fn shows<T>(self, value: T) -> Option<T> {
        (self == Self::Shown).then_some(value)
    }

    /// What names the container `container` while the frame is so: its title while it
    /// is shown, its identifier while it is withheld.
    pub(super) fn name(self, container: &ExportedContainer) -> &str {
        self.shows(container.title.as_str())
            .unwrap_or(container.id.as_str())
    }
}

impl App {
    /// The frame of the container `container_id` for the member `user_id`: shown if
    /// they may read it, as a route that names it would decide through this handle (the
    /// container's organization, reaching every kind); withheld too if it is not there.
    /// Asked before anything of the container is written and again before each page of
    /// it ([`super::pages::Run::holds`]).
    ///
    /// # Errors
    ///
    /// The store's error if who may read the container cannot be read.
    pub(super) async fn frame_for(
        &self,
        user_id: &str,
        container_id: &str,
    ) -> Result<Frame, AppError> {
        let reached = self.reach(user_id, container_id).await?;
        Ok(if reached.grant().allows(ContainerPermission::View) {
            Frame::Shown
        } else {
            Frame::Withheld
        })
    }
}

/// The folders of one workspace's containers in the archive, a kind each: the names
/// given in each, so that two containers of a kind never share one.
#[derive(Default)]
pub(super) struct Folders {
    boards: UniqueNames,
    wikis: UniqueNames,
    diaries: UniqueNames,
    journals: UniqueNames,
    courses: UniqueNames,
    trips: UniqueNames,
}

impl Folders {
    /// The folder of a container of `kind` named `name` (of the workspace whose folder is
    /// `ws_dir` in each kind's folder), under a name of its own among its kind's: its
    /// title while its frame is shown, its identifier while it is withheld
    /// ([`Frame::name`]). A diary's is in `diary/`, as the only diary in the archive is
    /// the caller's own.
    pub(super) fn of(&mut self, kind: ContainerKind, name: &str, ws_dir: &str) -> String {
        let (names, kind, fallback) = match kind {
            ContainerKind::Board => (&mut self.boards, "boards", "board"),
            ContainerKind::Wiki => (&mut self.wikis, "wikis", "wiki"),
            ContainerKind::Diary => {
                return format!("diary/{}", self.diaries.claim(name, "diary"));
            }
            ContainerKind::Journal => (&mut self.journals, "journals", "journal"),
            ContainerKind::Course => (&mut self.courses, "courses", "course"),
            ContainerKind::Trip => (&mut self.trips, "trips", "trip"),
        };
        format!("{kind}/{ws_dir}/{}", names.claim(name, fallback))
    }
}
