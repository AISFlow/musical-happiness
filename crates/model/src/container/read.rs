//! Caller-scoped container reads carrying effective permissions and open-container join offers.

use serde::{Deserialize, Serialize};

use super::{Container, ContainerRole};
use crate::ContainerPermissions;

/// Caller-scoped effective permissions on a container (`getMyContainerPermissions`), plus
/// what joining would grant when the container is open and the caller is not yet a member.
///
/// Flags reflect the caller's account grant on the container; API-token route scopes are
/// still enforced per endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MyContainerPermissions {
    /// What the caller's account grant currently allows on this container.
    #[serde(flatten)]
    pub permissions: ContainerPermissions,
    /// What joining this open container would grant the caller; omitted when already a
    /// member or when joining is unavailable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub join_permissions: Option<ContainerPermissions>,
    /// The role joining this open container would grant the caller; omitted when already
    /// a member or when joining is unavailable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub join_role: Option<ContainerRole>,
}

/// A container as its reader opens it (`getContainer`): the container with the caller's
/// current effective account permissions and, for an open container the caller has not
/// joined, the role and permissions joining would grant.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ContainerRead {
    /// The container's fields, flattened beside `permissions`, `joinPermissions`, and
    /// `joinRole`.
    #[serde(flatten)]
    pub container: Container,
    /// What the caller's account grant currently allows on this container (API-token route
    /// scopes remain enforced per endpoint).
    pub permissions: ContainerPermissions,
    /// What joining this open container would grant the caller; omitted when already a
    /// member or when joining is unavailable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub join_permissions: Option<ContainerPermissions>,
    /// The role joining this open container would grant the caller; omitted when already
    /// a member or when joining is unavailable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub join_role: Option<ContainerRole>,
}
