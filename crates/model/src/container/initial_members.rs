//! Optional initial direct user and team grants created atomically with a board or wiki.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use super::{ContainerRole, MinimumRole};
use crate::id::is_id;
use crate::refusal::{RefusalReason, Refusals};

/// Maximum number of initial user or team grants accepted in one container creation request.
pub const INITIAL_MEMBERS_MAX: usize = 200;
const _: () = assert!(
    INITIAL_MEMBERS_MAX == 200,
    "INITIAL_MEMBERS_MAX must match #[schema(max_items = 200)]"
);

/// An initial direct user grant requested when creating a container.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InitialContainerMember {
    /// Identifier of a member of the target workspace (including guests).
    pub user_id: String,
    /// Direct role on the new container (`viewer`, `commenter`, `editor`, or `admin`).
    /// Workspace guests cannot be granted `admin`.
    pub role: ContainerRole,
}

/// An initial workspace team grant requested when creating a container.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InitialContainerTeam {
    /// Identifier of a team belonging to the target workspace.
    pub team_id: String,
    /// Inherited role granted to current non-guest members of the team (`viewer`,
    /// `commenter`, or `editor`; teams never hold `admin`).
    pub role: MinimumRole,
}

/// Optional initial direct member and team grants written atomically when creating a
/// container (`NewBoard.members`, `NewWiki.members`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct InitialContainerMembers {
    /// Direct user grants to create alongside the container creator (at most 200).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[schema(max_items = 200)]
    pub users: Vec<InitialContainerMember>,
    /// Workspace team grants to create alongside the container (at most 200).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    #[schema(max_items = 200)]
    pub teams: Vec<InitialContainerTeam>,
}

/// One validated initial direct user grant, paired with its original request index for
/// precise JSON Pointer error reporting during transaction validation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedInitialUser {
    /// Zero-based index in `members.users`.
    pub index: usize,
    /// Validated user UUID (never the container creator).
    pub user_id: String,
    /// Requested container role.
    pub role: ContainerRole,
}

/// One validated initial team grant, paired with its original request index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedInitialTeam {
    /// Zero-based index in `members.teams`.
    pub index: usize,
    /// Validated team UUID.
    pub team_id: String,
    /// Requested team role (`viewer`, `commenter`, or `editor`).
    pub role: MinimumRole,
}

/// Validated, deduplicated initial member and team grants ready for atomic persistence.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CheckedInitialMembers {
    /// Additional direct user grants (excluding the creator, who is always created as admin).
    pub users: Vec<CheckedInitialUser>,
    /// Team grants for the target workspace.
    pub teams: Vec<CheckedInitialTeam>,
}

impl CheckedInitialMembers {
    /// Whether no additional user or team grants were requested.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.users.is_empty() && self.teams.is_empty()
    }
}

impl InitialContainerMembers {
    /// Whether no initial user or team grants are listed.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.users.is_empty() && self.teams.is_empty()
    }

    /// Validates counts, identifier shapes, duplicate entries, and creator role
    /// consistency before touching the database.
    ///
    /// # Errors
    ///
    /// Returns [`Refusals`] naming every invalid entry under `/members/...`.
    pub fn check_request(&self, creator_id: &str) -> Result<CheckedInitialMembers, Refusals> {
        let mut refused = Refusals::new();
        if self.users.len() > INITIAL_MEMBERS_MAX {
            refused.refuse_at(
                "/members/users",
                RefusalReason::TooLong,
                format!("at most {INITIAL_MEMBERS_MAX} initial users may be added at once"),
            );
        }
        if self.teams.len() > INITIAL_MEMBERS_MAX {
            refused.refuse_at(
                "/members/teams",
                RefusalReason::TooLong,
                format!("at most {INITIAL_MEMBERS_MAX} initial teams may be added at once"),
            );
        }
        // Return count refusals before allocating sets or scanning entries so oversized
        // payloads do O(1) work and return a bounded refusal list.
        if !refused.is_empty() {
            return Err(refused);
        }
        let mut seen_users = HashSet::with_capacity(self.users.len());
        let mut users = Vec::with_capacity(self.users.len());
        for (index, entry) in self.users.iter().enumerate() {
            if !is_id(&entry.user_id) {
                refused.refuse_at(
                    format!("/members/users/{index}/userId"),
                    RefusalReason::Invalid,
                    "no such user",
                );
                continue;
            }
            if !seen_users.insert(entry.user_id.as_str()) {
                refused.refuse_at(
                    format!("/members/users/{index}/userId"),
                    RefusalReason::Invalid,
                    "names a user named before",
                );
                continue;
            }
            if entry.user_id == creator_id {
                if entry.role != ContainerRole::Admin {
                    refused.refuse_at(
                        format!("/members/users/{index}/role"),
                        RefusalReason::Invalid,
                        "the creator starts as admin",
                    );
                }
                continue;
            }
            users.push(CheckedInitialUser {
                index,
                user_id: entry.user_id.clone(),
                role: entry.role,
            });
        }

        let mut seen_teams = HashSet::with_capacity(self.teams.len());
        let mut teams = Vec::with_capacity(self.teams.len());
        for (index, entry) in self.teams.iter().enumerate() {
            if !is_id(&entry.team_id) {
                refused.refuse_at(
                    format!("/members/teams/{index}/teamId"),
                    RefusalReason::Invalid,
                    "no such team",
                );
                continue;
            }
            if !seen_teams.insert(entry.team_id.as_str()) {
                refused.refuse_at(
                    format!("/members/teams/{index}/teamId"),
                    RefusalReason::Invalid,
                    "names a team named before",
                );
                continue;
            }
            teams.push(CheckedInitialTeam {
                index,
                team_id: entry.team_id.clone(),
                role: entry.role,
            });
        }

        refused.into_result()?;
        Ok(CheckedInitialMembers { users, teams })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::new_id;

    #[test]
    fn check_request_validates_duplicates_ids_and_creator_role() {
        let creator = new_id();
        let peer = new_id();
        let team = new_id();

        let ok = InitialContainerMembers {
            users: vec![
                InitialContainerMember {
                    user_id: creator.clone(),
                    role: ContainerRole::Admin,
                },
                InitialContainerMember {
                    user_id: peer.clone(),
                    role: ContainerRole::Editor,
                },
            ],
            teams: vec![InitialContainerTeam {
                team_id: team.clone(),
                role: MinimumRole::Commenter,
            }],
        }
        .check_request(&creator)
        .expect("valid request");
        assert_eq!(ok.users.len(), 1, "creator admin entry is deduplicated");
        assert_eq!(ok.users[0].user_id, peer);
        assert_eq!(ok.teams.len(), 1);
        assert_eq!(ok.teams[0].team_id, team);

        let bad_creator_role = InitialContainerMembers {
            users: vec![InitialContainerMember {
                user_id: creator.clone(),
                role: ContainerRole::Viewer,
            }],
            teams: Vec::new(),
        }
        .check_request(&creator)
        .expect_err("creator cannot be demoted on creation");
        assert_eq!(
            bad_creator_role.iter().next().expect("entry").pointer,
            "/members/users/0/role"
        );

        let duplicate = InitialContainerMembers {
            users: vec![
                InitialContainerMember {
                    user_id: peer.clone(),
                    role: ContainerRole::Editor,
                },
                InitialContainerMember {
                    user_id: peer,
                    role: ContainerRole::Viewer,
                },
            ],
            teams: vec![InitialContainerTeam {
                team_id: "not-a-uuid".to_owned(),
                role: MinimumRole::Viewer,
            }],
        }
        .check_request(&creator)
        .expect_err("duplicate user and invalid team rejected");
        let pointers: Vec<&str> = duplicate
            .iter()
            .map(|entry| entry.pointer.as_str())
            .collect();
        assert_eq!(
            pointers,
            ["/members/users/1/userId", "/members/teams/0/teamId"]
        );
    }

    #[test]
    fn check_request_rejects_over_cap_lists_early() {
        let creator = new_id();
        let over_cap = InitialContainerMembers {
            users: (0..=INITIAL_MEMBERS_MAX)
                .map(|_| InitialContainerMember {
                    user_id: "not-a-uuid".to_owned(),
                    role: ContainerRole::Editor,
                })
                .collect(),
            teams: (0..=INITIAL_MEMBERS_MAX)
                .map(|_| InitialContainerTeam {
                    team_id: "not-a-uuid".to_owned(),
                    role: MinimumRole::Viewer,
                })
                .collect(),
        };
        let refused = over_cap
            .check_request(&creator)
            .expect_err("201 users and 201 teams must be refused");
        let entries: Vec<(&str, RefusalReason)> = refused
            .iter()
            .map(|entry| (entry.pointer.as_str(), entry.reason))
            .collect();
        assert_eq!(
            entries,
            [
                ("/members/users", RefusalReason::TooLong),
                ("/members/teams", RefusalReason::TooLong),
            ],
            "count refusals must return early without per-entry validation"
        );
    }
}
