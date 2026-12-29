//! What a person reads of what their notifications name: the places asked of each
//! organization, and the list made of what is seen there.

use std::collections::HashMap;

use fvoci_model::{
    ContainerKind, Notification, NotificationFilter, NotificationSubject, SearchKind,
};
use fvoci_store::{
    ContainerNotificationPlace, MeetingNotificationPlace, NotificationPlace, StoredNotification,
};

use super::super::App;
use super::super::sso::Asker;
use super::search_kind_of_container;
use crate::error::AppError;
use crate::permissions::ContainerPermission;

/// What a notification, or a row of the list, names.
#[derive(Debug, Clone, Copy)]
pub(in crate::app) struct Named<'a> {
    /// The card or the page it is about.
    pub(in crate::app) block_id: &'a str,
    /// Where it happened: that block, or a comment on it.
    pub(in crate::app) source_id: &'a str,
}

/// What a reader reads of what a notification names, now.
#[derive(Debug, Clone)]
pub(in crate::app) struct Seen {
    /// Where the card or the page is, and what it is called.
    pub(in crate::app) place: NotificationPlace,
    /// The comment it happened in, where that is there on the card or the page; empty
    /// where it happened in the card or the page itself, or the comment went.
    pub(in crate::app) comment_id: String,
}

impl Seen {
    /// Whether what `named` happened in is there: the card or the page, or the
    /// comment on it.
    pub(super) fn holds(&self, named: &Named<'_>) -> bool {
        named.source_id == named.block_id || !self.comment_id.is_empty()
    }
}

/// On whose word a person is let to what is an organization's.
#[derive(Debug, Clone, Copy)]
pub(in crate::app) enum Entry<'a> {
    /// A session's: its user enters each workspace as any request of it does, and one
    /// its sign-in does not open is closed to it.
    Session(Asker<'a>),
    /// Nobody's: what the user is there, whatever session they may come with later.
    Standing,
}

impl App {
    /// Where each of `named` is now, for a user who reads it now; `None` for what the
    /// user does not read. For a handle behind the wall of the organization the rows
    /// are of.
    ///
    /// What is read is a card that is no template of its board, or a page, that is
    /// not in the trash, on a board or in a wiki that is no template, in a workspace
    /// the user enters (`entry`), which the user reads there, or may join to read
    /// (`Grant::reads_on_joining`: an open board of their workspace they did not join,
    /// whose title and way to join they are shown), as [`App::container_access`] says,
    /// asked once a container. Where it happened in a comment, [`Seen::comment_id`]
    /// says whether that is there, on that card or page.
    pub(in crate::app) async fn places_read_by(
        &self,
        user_id: &str,
        entry: Entry<'_>,
        named: &[Named<'_>],
    ) -> Result<Vec<Option<Seen>>, AppError> {
        let block_ids: Vec<&str> = named.iter().map(|named| named.block_id).collect();
        let places: HashMap<String, NotificationPlace> = self
            .store()
            .notification_places(&block_ids)
            .await?
            .into_iter()
            .map(|place| (place.block_id.clone(), place))
            .collect();
        let comment_ids: Vec<&str> = named
            .iter()
            .filter(|named| named.source_id != named.block_id)
            .map(|named| named.source_id)
            .collect();
        let comments: HashMap<String, String> = self
            .store()
            .comments_with_parents(&comment_ids)
            .await?
            .into_iter()
            .collect();
        let mut entered: HashMap<&str, Option<Self>> = HashMap::new();
        let mut reads: HashMap<&str, bool> = HashMap::new();
        let mut read = Vec::with_capacity(named.len());
        for named in named {
            let Some(place) = places.get(named.block_id) else {
                read.push(None);
                continue;
            };
            let workspace_id = place.workspace_id.as_str();
            if !entered.contains_key(workspace_id) {
                let app = self.entered_workspace(entry, workspace_id).await?;
                entered.insert(workspace_id, app);
            }
            let Some(app) = entered.get(workspace_id).and_then(Option::as_ref) else {
                read.push(None);
                continue;
            };
            let container_id = place.container_id.as_str();
            let reads_it = if let Some(reads_it) = reads.get(container_id) {
                *reads_it
            } else {
                let reads_it = app
                    .container_access(user_id, container_id)
                    .await?
                    .is_some_and(|access| {
                        access.grant.reads_on_joining()
                            && !access.container.is_template
                            && access.container.workspace_id == workspace_id
                    });
                reads.insert(container_id, reads_it);
                reads_it
            };
            let comment_there = named.source_id != named.block_id
                && comments.get(named.source_id).map(String::as_str) == Some(named.block_id);
            read.push(reads_it.then(|| Seen {
                place: place.clone(),
                comment_id: if comment_there {
                    named.source_id.to_owned()
                } else {
                    String::new()
                },
            }));
        }
        Ok(read)
    }

    /// Where each course meeting among `meeting_ids` is now, for an enrolled course
    /// member whose session enters its workspace and reads the course.
    pub(super) async fn meeting_places_read_by(
        &self,
        user_id: &str,
        entry: Entry<'_>,
        meeting_ids: &[&str],
    ) -> Result<Vec<Option<Seen>>, AppError> {
        let places: HashMap<String, MeetingNotificationPlace> = self
            .store()
            .meeting_notification_places(meeting_ids)
            .await?
            .into_iter()
            .map(|place| (place.meeting_id.clone(), place))
            .collect();
        let mut entered: HashMap<&str, Option<Self>> = HashMap::new();
        let mut reads: HashMap<&str, bool> = HashMap::new();
        let mut read = Vec::with_capacity(meeting_ids.len());
        for meeting_id in meeting_ids {
            let Some(place) = places.get(*meeting_id) else {
                read.push(None);
                continue;
            };
            let workspace_id = place.workspace_id.as_str();
            if !entered.contains_key(workspace_id) {
                let app = self.entered_workspace(entry, workspace_id).await?;
                entered.insert(workspace_id, app);
            }
            let Some(app) = entered.get(workspace_id).and_then(Option::as_ref) else {
                read.push(None);
                continue;
            };
            let container_id = place.container_id.as_str();
            let reads_it = if let Some(reads_it) = reads.get(container_id) {
                *reads_it
            } else {
                let reads_it = app
                    .container_access(user_id, container_id)
                    .await?
                    .is_some_and(|access| {
                        access.has_membership()
                            && access.grant.allows(ContainerPermission::View)
                            && !access.container.is_template
                            && access.container.workspace_id == workspace_id
                    });
                reads.insert(container_id, reads_it);
                reads_it
            };
            read.push(reads_it.then(|| Seen {
                place: NotificationPlace {
                    block_id: place.meeting_id.clone(),
                    block_kind: SearchKind::Unit,
                    title: place.title.clone(),
                    container_id: place.container_id.clone(),
                    container_kind: ContainerKind::Course,
                    workspace_id: place.workspace_id.clone(),
                },
                comment_id: String::new(),
            }));
        }
        Ok(read)
    }

    /// Where each container among `container_ids` is now, for a user who reads it or may
    /// join it (`AddedToContainer`).
    pub(super) async fn container_places_read_by(
        &self,
        user_id: &str,
        entry: Entry<'_>,
        container_ids: &[&str],
    ) -> Result<Vec<Option<Seen>>, AppError> {
        let places: HashMap<String, ContainerNotificationPlace> = self
            .store()
            .container_notification_places(container_ids)
            .await?
            .into_iter()
            .map(|place| (place.container_id.clone(), place))
            .collect();
        let mut entered: HashMap<&str, Option<Self>> = HashMap::new();
        let mut reads: HashMap<&str, bool> = HashMap::new();
        let mut read = Vec::with_capacity(container_ids.len());
        for container_id in container_ids {
            let Some(place) = places.get(*container_id) else {
                read.push(None);
                continue;
            };
            let workspace_id = place.workspace_id.as_str();
            if !entered.contains_key(workspace_id) {
                let app = self.entered_workspace(entry, workspace_id).await?;
                entered.insert(workspace_id, app);
            }
            let Some(app) = entered.get(workspace_id).and_then(Option::as_ref) else {
                read.push(None);
                continue;
            };
            let cid = place.container_id.as_str();
            let reads_it = if let Some(reads_it) = reads.get(cid) {
                *reads_it
            } else {
                let reads_it = app
                    .container_access(user_id, cid)
                    .await?
                    .is_some_and(|access| {
                        access.grant.reads_on_joining()
                            && !access.container.is_template
                            && access.container.workspace_id == workspace_id
                    });
                reads.insert(cid, reads_it);
                reads_it
            };
            read.push(reads_it.then(|| Seen {
                place: NotificationPlace {
                    block_id: String::new(),
                    block_kind: search_kind_of_container(place.container_kind),
                    title: place.title.clone(),
                    container_id: place.container_id.clone(),
                    container_kind: place.container_kind,
                    workspace_id: place.workspace_id.clone(),
                },
                comment_id: String::new(),
            }));
        }
        Ok(read)
    }

    /// This handle for what is in the workspace, as `entry` lets its user in; `None`
    /// for a workspace a session does not enter: one its user is no member of, and
    /// one its sign-in does not open.
    async fn entered_workspace(
        &self,
        entry: Entry<'_>,
        workspace_id: &str,
    ) -> Result<Option<Self>, AppError> {
        let Entry::Session(asker) = entry else {
            return Ok(Some(self.clone()));
        };
        Ok(self
            .enter_workspace_quietly(asker, workspace_id)
            .await?
            .map(|entered| entered.app))
    }
}

pub(super) fn add_seen<'a>(
    places: &mut HashMap<&'a str, Seen>,
    list: Vec<&'a StoredNotification>,
    read: Vec<Option<Seen>>,
) {
    for (told, place) in list.into_iter().zip(read) {
        if let Some(place) = place {
            places.insert(told.id.as_str(), place);
        }
    }
}

/// The notifications `stored`, each with its subject where the reader reads what it is
/// about (`places`), the others with none; where `filter` asks for a kind, those alone
/// that have one.
pub(super) fn as_seen(
    stored: &[StoredNotification],
    mut places: HashMap<&str, Seen>,
    filter: NotificationFilter,
) -> Vec<Notification> {
    stored
        .iter()
        .map(|told| Notification {
            id: told.id.clone(),
            created_at: told.created_at,
            updated_at: told.updated_at,
            // The wire says zero for a time that has not come.
            read_at: told.read_at.unwrap_or_default(),
            archived_at: told.archived_at.unwrap_or_default(),
            subject: places
                .remove(told.id.as_str())
                .map(|seen| subject(told, seen)),
        })
        .filter(|told| filter.kind.is_none() || told.subject.is_some())
        .collect()
}

/// What a notification is about, for a reader who reads what `seen` says now.
fn subject(told: &StoredNotification, seen: Seen) -> NotificationSubject {
    let Seen { place, comment_id } = seen;
    NotificationSubject {
        kind: told.kind,
        actor_id: told.actor_id.clone(),
        times: told.times,
        people: told.people,
        workspace_id: place.workspace_id,
        container_id: place.container_id,
        container_kind: place.container_kind,
        block_id: place.block_id,
        block_kind: place.block_kind,
        title: place.title,
        comment_id,
        agent_token_name: told.actor_token_name.clone(),
        automation_name: told.automation_name.clone(),
    }
}
