//! The scope of a change of access, and what its check does in a room's turn: whom it
//! holds, whom it lets go, and how the store's answer takes effect for a member.

use std::collections::BTreeSet;

use super::super::{Answer, Asked, Member, Room, Turn, Who};
use crate::collab::messages::reason_of;
use crate::collab::queue::Queued;
use crate::collab::{messages, refusals};
use crate::error::AppError;
use crate::permissions::DocMode;

/// The facts changed in this part of the application's organization, for everybody
/// or for some users.
#[derive(Debug, Clone)]
pub(crate) struct AccessScope {
    place: Place,
    /// The users whose facts changed; everybody's when `None`.
    users: Option<BTreeSet<String>>,
}

#[derive(Debug, Clone)]
enum Place {
    Containers(Vec<String>),
    /// The cards themselves: who may be in their rooms changes as they are deleted.
    Cards(Vec<String>),
    Workspace(String),
    Organization,
}

impl AccessScope {
    /// One board, including all its cards.
    pub(crate) fn container(container_id: &str) -> Self {
        Self::of(Place::Containers(vec![container_id.to_owned()]))
    }

    /// Boards changed at once (a batch, an import), including all their cards: one
    /// check for all of them.
    pub(crate) fn containers<'id>(container_ids: impl IntoIterator<Item = &'id String>) -> Self {
        Self::of(Place::Containers(
            container_ids.into_iter().cloned().collect(),
        ))
    }

    /// The rooms of these cards, as they are deleted.
    pub(in crate::collab::rooms) fn cards(card_ids: &[String]) -> Self {
        Self::of(Place::Cards(card_ids.to_vec()))
    }

    /// Every board of a workspace.
    pub(crate) fn workspace(workspace_id: &str) -> Self {
        Self::of(Place::Workspace(workspace_id.to_owned()))
    }

    /// Every workspace of the organization.
    pub(crate) fn organization() -> Self {
        Self::of(Place::Organization)
    }

    /// The same place, where only `user_id`'s facts changed: the others in its rooms
    /// are not asked about.
    pub(crate) fn of_user(self, user_id: &str) -> Self {
        self.of_users([user_id])
    }

    /// The same place, where only the facts of `users` changed (the people of a
    /// team): the others in its rooms are not asked about. A change of nobody's facts
    /// is no change: a caller has none to recheck.
    pub(crate) fn of_users<'id>(self, users: impl IntoIterator<Item = &'id str>) -> Self {
        let users: BTreeSet<String> = users.into_iter().map(str::to_owned).collect();
        debug_assert!(!users.is_empty(), "a change of nobody's facts at {self:?}");
        Self {
            users: Some(users),
            ..self
        }
    }

    fn of(place: Place) -> Self {
        Self { place, users: None }
    }

    /// Whether the change reached the room of `room`'s card.
    pub(in crate::collab::rooms) fn contains(&self, room: &Room) -> bool {
        self.reaches(&room.card_id, &room.container_id, &room.workspace_id)
    }

    /// Whether the change reached the card `card_id` of the board `container_id` of the
    /// workspace `workspace_id`.
    pub(in crate::collab::rooms) fn reaches(
        &self,
        card_id: &str,
        container_id: &str,
        workspace_id: &str,
    ) -> bool {
        match &self.place {
            Place::Containers(ids) => ids.iter().any(|id| id == container_id),
            Place::Cards(ids) => ids.iter().any(|id| id == card_id),
            Place::Workspace(id) => id == workspace_id,
            Place::Organization => true,
        }
    }

    /// The boards the change named, if it named boards.
    pub(in crate::collab::rooms) fn named_containers(&self) -> Option<&[String]> {
        match &self.place {
            Place::Containers(ids) => Some(ids),
            _ => None,
        }
    }

    /// The cards the change named, if it named cards.
    pub(in crate::collab::rooms) fn named_cards(&self) -> Option<&[String]> {
        match &self.place {
            Place::Cards(ids) => Some(ids),
            _ => None,
        }
    }

    /// Whether the change concerns `user_id`'s facts.
    pub(in crate::collab::rooms) fn concerns(&self, user_id: &str) -> bool {
        self.users
            .as_ref()
            .is_none_or(|changed| changed.contains(user_id))
    }
}

impl Asked {
    /// A member as it is asked about, by its connection and the room's number on it.
    pub(super) fn of(member: &Member) -> Self {
        Self {
            connection: member.connection.id,
            doc: member.doc,
            who: Who {
                user_id: member.connection.user_id.clone(),
                making: member.connection.making.making().into_owned(),
                workspace_id: member.workspace_id.clone(),
            },
        }
    }

    pub(in crate::collab::rooms) fn is(&self, member: &Member) -> bool {
        member.connection.id == self.connection && member.doc == self.doc
    }
}

impl Turn {
    /// Has an answer of the store take effect for a member: told how they are in the
    /// room if that changed (`docModeChanged`), or put out if they are not let in, if the
    /// store could not be asked (`None`: not answered in time).
    pub(super) fn settle(&mut self, index: usize, answer: Option<&Answer>) {
        let member = &mut self.members[index];
        match answer {
            Some(Ok(Some(mode))) if *mode == member.mode => {}
            Some(Ok(Some(mode))) => {
                member.mode = *mode;
                let (doc, connection, mode) = (member.doc, member.connection.id, *mode);
                if mode == DocMode::Read {
                    // Who reads shows no caret.
                    self.withdraw_caret(index);
                }
                self.send(
                    |member| member.connection.id == connection && member.doc == doc,
                    |_| [Queued::text(doc, messages::mode(doc, mode))],
                );
            }
            Some(Ok(None)) => self.put_out(index, &reason_of(&AppError::not_found("card"))),
            Some(Err(reason)) => self.put_out(index, reason),
            None => self.put_out(index, &reason_of(&refusals::unavailable())),
        }
    }

    /// Holds the members `scope` concerns for the check of `change`, but those a later
    /// change's check holds already: that check answers of them. Whom it holds, to be
    /// asked about.
    pub(super) fn hold(&mut self, scope: &AccessScope, change: u64) -> Vec<Asked> {
        self.members
            .iter_mut()
            .filter(|member| scope.concerns(&member.connection.user_id))
            .filter(|member| member.checking.is_none_or(|held| held < change))
            .map(|member| {
                member.checking = Some(change);
                Asked::of(member)
            })
            .collect()
    }

    /// Lets go of the member `asked` names if the check of `change` holds them, and
    /// says where they are; `None` if they left, or a later change's check holds
    /// them or answered of them already.
    pub(super) fn let_go(&mut self, asked: &Asked, change: u64) -> Option<usize> {
        let index = self.members.iter().position(|member| asked.is(member))?;
        let member = &mut self.members[index];
        if member.checking == Some(change) {
            member.checking = None;
            Some(index)
        } else {
            None
        }
    }
}
