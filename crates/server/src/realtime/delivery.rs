//! Authorization at dispatch, backed by the store's committed visibility revision.

mod public_block;

use bytes::Bytes;
use fvoci_model::{ContainerMember, WorkspaceRole};

use super::ending::{Ended, Of};
use super::{CHECKED_AT_MOST, Hub, ListenerId, Outgoing, ReadPermit, UpdateMemberMessage, text_of};
use crate::app::SessionMade;
use crate::metrics::Disconnect;
use crate::permissions::{ContainerScope, told_without_a_role};

#[derive(Clone, Copy)]
pub(super) enum Access<'a> {
    Workspace(&'a str),
    /// Who follows the workspace and reads the board (`readers`), and `also`.
    Members {
        workspace: &'a str,
        readers: Readers<'a>,
        also: Option<&'a str>,
    },
    Public(&'a str),
    /// Who follows the workspace and sees `person`, a member of it, in it.
    Seers {
        workspace: &'a str,
        person: &'a str,
    },
    All,
}

/// Who reads a board, for what is told of it to its readers alone: its members, and of
/// an open wiki whoever works in its workspace ([`told_without_a_role`]).
#[derive(Clone, Copy)]
pub(super) enum Readers<'a> {
    /// The board as it is when the change is sent: its members and its scope are read
    /// then, the scope only if it is a board of the workspace the change is told in.
    Now(&'a str),
    /// A board that is gone, as it was: its members and its scope, of the workspace the
    /// change is told in.
    Former {
        members: &'a [ContainerMember],
        scope: ContainerScope,
    },
}

/// What [`Readers`] stand for when a change is checked: the members, and the scope,
/// `None` for a board that is not there (whose members alone are told).
#[derive(Default)]
struct Known {
    members: Vec<ContainerMember>,
    scope: Option<ContainerScope>,
}

impl Known {
    fn reads(&self, user: &str, role: WorkspaceRole) -> bool {
        self.members.iter().any(|member| member.user_id == user)
            || self
                .scope
                .is_some_and(|scope| told_without_a_role(scope, role))
    }
}

/// Serialized payload(s) handed to [`Hub::deliver`].
#[derive(Clone, Copy)]
enum Payload<'a> {
    /// Every authorized recipient receives the same serialized frame.
    Same(&'a Bytes),
    /// Workspace guests receive `guest`; non-guest recipients receive `worker`.
    ByRole { worker: &'a Bytes, guest: &'a Bytes },
}

/// Authorized recipient category resolved under the current visibility revision.
#[derive(Clone, Copy, PartialEq, Eq)]
enum AudienceRole {
    Worker,
    Guest,
}

/// Recipients authorized under a single visibility-revision pass, split by whether their
/// verified workspace subscription is a guest or non-guest.
#[derive(Default)]
struct Authorized {
    workers: Vec<ListenerId>,
    guests: Vec<ListenerId>,
}

impl Authorized {
    fn push(&mut self, id: ListenerId, role: AudienceRole) {
        match role {
            AudienceRole::Worker => self.workers.push(id),
            AudienceRole::Guest => self.guests.push(id),
        }
    }

    fn into_ids(mut self) -> Vec<ListenerId> {
        self.workers.extend(self.guests);
        self.workers
    }
}

impl Hub {
    pub(super) async fn send(
        &self,
        ids: &[ListenerId],
        message: &impl Outgoing,
        access: Access<'_>,
    ) {
        if ids.is_empty() {
            return;
        }
        // Made once, before any revision is held: queueing under it only hands it on.
        let Some(text) = text_of(message) else {
            return;
        };
        let kind = message.kind();
        // What every connection is told depends on no one's access.
        if matches!(access, Access::All) {
            self.queue_text(ids, &text, kind);
            return;
        }
        self.deliver(ids, Payload::Same(&text), kind, access).await;
    }

    /// Tells authorized readers of `container_id` in `workspace_id` that `member` changed,
    /// selecting the full or guest-redacted (`members_as_told`) payload under the same
    /// visibility-revision authorization pass as recipient delivery.
    pub(super) async fn send_member_change(
        &self,
        ids: &[ListenerId],
        workspace_id: &str,
        container_id: &str,
        member: &ContainerMember,
    ) {
        if ids.is_empty() {
            return;
        }
        let access = Access::Members {
            workspace: workspace_id,
            readers: Readers::Now(container_id),
            also: None,
        };
        let message = UpdateMemberMessage {
            kind: "containerMemberChanged",
            workspace_id,
            member,
        };
        if member.inherited_role.is_none() && !member.synthetic {
            self.send(ids, &message, access).await;
            return;
        }
        let Some(worker) = text_of(&message) else {
            return;
        };
        let mut for_guest = member.clone();
        crate::app::members_as_told(WorkspaceRole::Guest, std::slice::from_mut(&mut for_guest));
        let Some(guest) = text_of(&UpdateMemberMessage {
            kind: "containerMemberChanged",
            workspace_id,
            member: &for_guest,
        }) else {
            return;
        };
        let payload = Payload::ByRole {
            worker: &worker,
            guest: &guest,
        };
        self.deliver(ids, payload, message.kind(), access).await;
    }

    async fn deliver(
        &self,
        ids: &[ListenerId],
        payload: Payload<'_>,
        kind: &'static str,
        access: Access<'_>,
    ) {
        let mut recipients = Authorized::default();
        for _ in 0..CHECKED_AT_MOST {
            // Not cacheable for a while after an abandoned write: the checks below
            // then read the store anew.
            let revision = self.audience.version().await;
            recipients = self.authorized(ids, access).await;
            #[cfg(feature = "test-util")]
            self.pause_dispatch().await;
            if self.audience.if_current(revision, || {
                self.queue_authorized(&recipients, payload, kind);
            }) {
                return;
            }
        }
        // Who was to be told at the last check: ask them to resync without dropping the socket.
        let remaining = recipients.into_ids();
        self.give_up(&remaining, kind, access);
    }

    fn queue_authorized(&self, recipients: &Authorized, payload: Payload<'_>, kind: &'static str) {
        match payload {
            Payload::Same(text) => {
                self.queue_text(&recipients.workers, text, kind);
                self.queue_text(&recipients.guests, text, kind);
            }
            Payload::ByRole { worker, guest } => {
                self.queue_text(&recipients.workers, worker, kind);
                self.queue_text(&recipients.guests, guest, kind);
            }
        }
    }

    /// Ends the affected subscription on recipients whose check was overtaken by
    /// permission writes every time so their client re-subscribes and reloads without
    /// dropping the entire WebSocket connection.
    fn give_up(&self, ids: &[ListenerId], message_type: &str, access: Access<'_>) {
        tracing::warn!(
            message_type,
            recipients = ids.len(),
            "websocket: a change was given up, checked again too often"
        );
        for id in ids {
            match access {
                Access::Workspace(workspace)
                | Access::Members { workspace, .. }
                | Access::Seers { workspace, .. } => {
                    self.end_workspace(*id, workspace, Ended::Access, Of::Any);
                }
                Access::Public(container) => {
                    self.end_container(*id, container);
                }
                Access::All => {
                    self.close_listener(*id, Disconnect::ChecksOvertaken);
                }
            }
        }
    }

    /// Closes connections that a change could not be checked for, as retryable
    /// (`StoreUnavailable`): a page connects again and reads anew, rather than miss
    /// the change unknowingly. Their access did not end.
    pub(super) fn close_unread(&self, ids: &[ListenerId]) {
        for id in ids {
            self.close_listener(*id, Disconnect::StoreUnavailable);
        }
    }

    async fn authorized(&self, ids: &[ListenerId], access: Access<'_>) -> Authorized {
        let known = if let Access::Members {
            workspace, readers, ..
        } = access
        {
            let Some(known) = self.known(workspace, readers).await else {
                self.close_unread(ids);
                return Authorized::default();
            };
            known
        } else {
            Known::default()
        };
        let mut authorized = Authorized::default();
        for id in ids {
            if let Some(role) = self.authorizes(*id, access, &known).await {
                authorized.push(*id, role);
            }
        }
        authorized
    }

    /// What `readers` stand for now in `workspace`; `None`, logged, if it cannot be read.
    /// A board of another workspace is told to its members alone: what it is there for
    /// besides them is of its own workspace.
    async fn known(&self, workspace: &str, readers: Readers<'_>) -> Option<Known> {
        match readers {
            Readers::Former { members, scope } => Some(Known {
                members: members.to_vec(),
                scope: Some(scope),
            }),
            Readers::Now(container) => {
                let members = self
                    .audience
                    .members(container)
                    .await
                    .inspect_err(|error| unread(container, error))
                    .ok()?;
                let scope = self
                    .audience
                    .container_scope(workspace, container)
                    .await
                    .inspect_err(|error| unread(container, error))
                    .ok()?;
                Some(Known { members, scope })
            }
        }
    }

    async fn authorizes(
        &self,
        id: ListenerId,
        access: Access<'_>,
        known: &Known,
    ) -> Option<AudienceRole> {
        let following = {
            let listeners = self.listeners();
            let listener = listeners.by_id.get(&id)?;
            match access {
                Access::All => return Some(AudienceRole::Worker),
                Access::Public(container) => listener
                    .shared_containers
                    .iter()
                    .find(|permit| permit.container == container)
                    .map(|permit| Following::Link(permit.clone())),
                Access::Workspace(workspace) => following_workspace(listener, workspace, Told::All),
                Access::Members {
                    workspace, also, ..
                } => following_workspace(listener, workspace, Told::Readers { also }),
                Access::Seers { workspace, person } => {
                    following_workspace(listener, workspace, Told::Seers { person })
                }
            }
        };
        match following {
            None => None,
            Some(Following::Link(permit)) => self
                .link_opens(id, &permit)
                .await
                .then_some(AudienceRole::Worker),
            Some(Following::Workspace {
                workspace,
                user,
                role,
                making,
                told,
            }) => {
                if !self
                    .still_in_workspace(id, workspace, &user, role, &making)
                    .await
                {
                    return None;
                }
                let allowed = match told {
                    Told::All => true,
                    Told::Readers { also } => {
                        also == Some(user.as_str()) || known.reads(&user, role)
                    }
                    Told::Seers { person } => self.sees(id, &user, workspace, role, person).await,
                };
                allowed.then_some(if role == WorkspaceRole::Guest {
                    AudienceRole::Guest
                } else {
                    AudienceRole::Worker
                })
            }
        }
    }

    /// Whether the board's read token still opens it for the connection; one whose
    /// link opens nothing now is ended and told.
    async fn link_opens(&self, id: ListenerId, permit: &ReadPermit) -> bool {
        match self
            .audience
            .shared_board(&permit.container, &permit.token)
            .await
        {
            Ok(true) => true,
            Ok(false) => {
                self.end_container(id, &permit.container);
                false
            }
            // The link may still open: not "ended", but not to miss the change.
            Err(error) => {
                tracing::error!(
                    %error,
                    container_id = %permit.container,
                    "websocket: reading a board's sharing failed"
                );
                self.close_unread(&[id]);
                false
            }
        }
    }

    /// Whether `user`, in `role` in the workspace, sees `person`, a member of it, by name;
    /// one whose sight cannot be read now is closed as retryable, and reads anew.
    async fn sees(
        &self,
        id: ListenerId,
        user: &str,
        workspace: &str,
        role: WorkspaceRole,
        person: &str,
    ) -> bool {
        match self
            .audience
            .sees_member(user, workspace, role, person)
            .await
        {
            Ok(sees) => sees,
            Err(error) => {
                tracing::error!(%error, workspace_id = workspace, "websocket: reading whom a user sees failed");
                self.close_unread(&[id]);
                false
            }
        }
    }

    /// Whether `user` is still in the workspace with the role the connection follows
    /// it with, by a session that opens its organization. What ended is ended only if
    /// the connection still follows it with that role (a subscription made since is
    /// not), and told; what cannot be read closes the connection as retryable.
    async fn still_in_workspace(
        &self,
        id: ListenerId,
        workspace: &str,
        user: &str,
        role: WorkspaceRole,
        making: &SessionMade,
    ) -> bool {
        let checked = Of::Role(role);
        let current = match self.audience.workspace_access(user, workspace).await {
            Ok(Some(current)) => current,
            Ok(None) => {
                self.end_workspace(id, workspace, Ended::Access, checked);
                return false;
            }
            // Access that cannot be read has not ended, but the change is not to be
            // missed either.
            Err(error) => {
                tracing::error!(%error, workspace_id = workspace, "websocket: reading a workspace's membership failed");
                self.close_unread(&[id]);
                return false;
            }
        };
        if current.workspace_role != role {
            self.end_workspace(id, workspace, Ended::Access, checked);
            return false;
        }
        if !current.takes.opened_by(making.making()) {
            let ended = if current.takes.asks_for_password() {
                Ended::Password
            } else {
                Ended::Sso
            };
            self.end_workspace(id, workspace, ended, checked);
            return false;
        }
        true
    }
}

/// What a connection follows that a change is checked against.
enum Following<'a> {
    /// The board, by its read token.
    Link(ReadPermit),
    /// The workspace, as `user` with `role`, by a session of that `making`.
    Workspace {
        workspace: &'a str,
        user: String,
        role: WorkspaceRole,
        making: SessionMade,
        told: Told<'a>,
    },
}

/// Who of those that follow a workspace is told a change of it.
#[derive(Clone, Copy)]
enum Told<'a> {
    All,
    /// Only the board's readers ([`Readers`]), and `also` (who made it).
    Readers {
        also: Option<&'a str>,
    },
    /// Only who sees `person`, a member of the workspace, in it.
    Seers {
        person: &'a str,
    },
}

/// Logs that who reads `container` could not be read for a change of it.
fn unread(container: &str, error: &impl std::fmt::Display) {
    tracing::error!(%error, container_id = container, "websocket: cannot read dispatch membership");
}

/// What `listener` follows of `workspace`, if it does.
fn following_workspace<'a>(
    listener: &super::Listener,
    workspace: &'a str,
    told: Told<'a>,
) -> Option<Following<'a>> {
    let role = listener.workspace_roles.get(workspace)?;
    let making = listener.made()?;
    Some(Following::Workspace {
        workspace,
        user: listener.user_id.clone(),
        role: *role,
        making,
        told,
    })
}
