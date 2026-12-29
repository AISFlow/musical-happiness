//! What a user may do on one board, as a set: the permissions and the [`Grant`] that
//! holds those a user has.

use fvoci_model::ContainerPermissions;

/// Something a user can be allowed to do on a board.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContainerPermission {
    /// Know that the board is there: read the board itself, find it in a list. Who may
    /// not is told that the board does not exist; who may and is refused something
    /// else is told it is refused.
    See,
    /// Become a member of an open board with its minimum role.
    Join,
    /// Read what is on the board: its cards, blocks, files and comments, its archive.
    /// Copying a board takes this too.
    View,
    /// List the board's members.
    ListMembers,
    /// Comment on cards.
    CommentCards,
    /// Create, change and delete cards and their content.
    ManageCards,
    /// Change the board's title, properties and views.
    ManageProperties,
    /// Change the board between open and private, and its minimum role.
    ManageType,
    /// Add and remove members and change their roles.
    ManageRoles,
    /// Delete the board, and bring it back from the trash.
    Delete,
    /// Turn public sharing on and off.
    Share,
    /// Change and delete comments written by others.
    ManageOthersComments,
}

impl ContainerPermission {
    /// Every permission, in the order of the declaration.
    pub const ALL: [Self; 12] = [
        Self::See,
        Self::Join,
        Self::View,
        Self::ListMembers,
        Self::CommentCards,
        Self::ManageCards,
        Self::ManageProperties,
        Self::ManageType,
        Self::ManageRoles,
        Self::Delete,
        Self::Share,
        Self::ManageOthersComments,
    ];

    /// The bit of the permission in a [`Grant`].
    const fn bit(self) -> u16 {
        let place = match self {
            Self::See => 0,
            Self::Join => 1,
            Self::View => 2,
            Self::CommentCards => 3,
            Self::ManageCards => 4,
            Self::ManageProperties => 5,
            Self::ManageType => 6,
            Self::ManageRoles => 7,
            Self::Delete => 8,
            Self::Share => 9,
            Self::ManageOthersComments => 10,
            Self::ListMembers => 11,
        };
        1 << place
    }

    /// Whether the permission is over what is on the board: its cards, comments and
    /// files, and the link that shows them. Refused it, who only manages the board is
    /// told that it is not there ([`Grant::hides`]).
    #[must_use]
    pub const fn is_content(self) -> bool {
        matches!(
            self,
            Self::View
                | Self::CommentCards
                | Self::ManageCards
                | Self::ManageOthersComments
                | Self::Share
        )
    }
}

/// The bit of a [`Grant`] that says the user sees the board only as one who manages it:
/// an administrator of the workspace on a board for the invited only that they are no
/// reader of. No permission has it.
pub(super) const MANAGES_ONLY: u16 = 1 << 15;

/// What one user may do on one board.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[must_use]
pub struct Grant(pub(super) u16);

impl Grant {
    /// Nothing at all: the board is not there for the user.
    pub const NONE: Self = Self(0);

    /// The grant of exactly these permissions.
    pub(super) const fn of(permissions: &[ContainerPermission]) -> Self {
        let mut bits = 0;
        let mut index = 0;
        while index < permissions.len() {
            bits |= permissions[index].bit();
            index += 1;
        }
        Self(bits)
    }

    /// This grant with those of `other` added.
    pub(super) const fn with(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    /// Whether the grant has the permission.
    #[must_use]
    pub const fn allows(self, permission: ContainerPermission) -> bool {
        self.0 & permission.bit() != 0
    }

    /// Whether the user knows the board is there: refused something, they are told so
    /// (403); otherwise the board does not exist for them (404).
    #[must_use]
    pub const fn sees(self) -> bool {
        self.allows(ContainerPermission::See)
    }

    /// Whether a refusal of `permission` tells that the board is not there (404) rather
    /// than that it is refused (403): for who does not see the board, and for who only
    /// manages it and asks for its content.
    #[must_use]
    pub const fn hides(self, permission: ContainerPermission) -> bool {
        !self.sees() || (self.manages_only() && permission.is_content())
    }

    /// Whether the user sees the board only to manage it: an administrator of the
    /// workspace who reads none of it. What is on it, and what the board says of itself
    /// beyond its name and kind, is not for them.
    #[must_use]
    pub const fn manages_only(self) -> bool {
        self.0 & MANAGES_ONLY != 0
    }

    /// Whether the user reads what is on the board: refused something reached through
    /// a card or a block, they are told so (403); otherwise that card or block does not
    /// exist for them (404).
    #[must_use]
    pub const fn reads(self) -> bool {
        self.allows(ContainerPermission::View)
    }

    /// Whether the user reads what is on the board, or may join it to read it: whoever
    /// works in the workspace of an open board they have not joined. What happens on the
    /// board is told to them, and watched by them, as to a reader: what they are told of
    /// they may read by joining.
    #[must_use]
    pub const fn reads_on_joining(self) -> bool {
        self.reads() || self.allows(ContainerPermission::Join)
    }

    /// Projects this caller-specific grant into the wire [`ContainerPermissions`] flags.
    #[must_use]
    pub const fn to_container_permissions(self) -> ContainerPermissions {
        ContainerPermissions {
            can_edit: self.allows(ContainerPermission::ManageCards),
            can_comment: self.allows(ContainerPermission::CommentCards),
            can_manage_properties: self.allows(ContainerPermission::ManageProperties),
            can_manage_visibility: self.allows(ContainerPermission::ManageType),
            can_manage_roles: self.allows(ContainerPermission::ManageRoles),
            can_delete: self.allows(ContainerPermission::Delete),
            can_share: self.allows(ContainerPermission::Share),
            can_manage_others_comments: self.allows(ContainerPermission::ManageOthersComments),
        }
    }
}
