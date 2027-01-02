//! What a connection follows that a change is checked against, and whether it is told
//! the change.

use fvoci_model::WorkspaceRole;

use super::super::{Hub, ListenerId, ReadPermit};
use super::{Access, AudienceRole, Known};
use crate::app::SessionMade;

impl Hub {
    pub(super) async fn authorizes(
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
    /// Only the board's readers ([`super::Readers`]), and `also` (who made it).
    Readers {
        also: Option<&'a str>,
    },
    /// Only who sees `person`, a member of the workspace, in it.
    Seers {
        person: &'a str,
    },
}

/// What `listener` follows of `workspace`, if it does.
fn following_workspace<'a>(
    listener: &super::super::Listener,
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
