/** Direct and inherited board roles and caller-scoped permissions as carried by responses. */
export type MemberRole = 'viewer' | 'commenter' | 'editor' | 'admin' | '';

/** Effective permissions of the current caller on a single container. */
export interface ContainerPermissions {
  canEdit: boolean;
  canComment: boolean;
  canManageProperties: boolean;
  canManageVisibility: boolean;
  canManageRoles: boolean;
  canDelete: boolean;
  canShare: boolean;
  canManageOthersComments: boolean;
}

/** Caller-scoped effective permissions plus optional open-container join offer (`my-permissions`). */
export interface MyContainerPermissions extends ContainerPermissions {
  /** Present only for open containers the caller may join on write. */
  joinPermissions?: ContainerPermissions;
  /** Server-authoritative role granted on joining an open container. */
  joinRole?: Exclude<MemberRole, ''>;
}

export interface ContainerMember {
  containerId: string;
  userId: string;
  role: Exclude<MemberRole, ''>;
  /** Server-computed effective role: the higher of `role` and any `inheritedRole`. */
  effectiveRole?: Exclude<MemberRole, ''>;
  synthetic: boolean;
  inheritedRole?: Exclude<MemberRole, 'admin' | ''>;
}
