/** Direct and inherited board roles and caller-scoped permissions as carried by responses. */
export type MemberRole = 'viewer' | 'commenter' | 'editor' | 'admin' | '';

/** Effective permissions of the current caller on a single container (`my-permissions`). */
export interface ContainerPermissions {
  canEdit: boolean;
  canComment: boolean;
  canManageProperties: boolean;
  canManageVisibility: boolean;
  canManageRoles: boolean;
  canDelete: boolean;
  canShare: boolean;
  canManageOthersComments: boolean;
  /** Present only for open containers the caller may join on write (`MyContainerPermissions`). */
  joinPermissions?: ContainerPermissions;
  /** Server-authoritative role granted on joining an open container (`MyContainerPermissions`). */
  joinRole?: Exclude<MemberRole, ''>;
}

/** Caller-scoped effective permissions plus optional open-container join offer. */
export type MyContainerPermissions = ContainerPermissions;

export interface ContainerMember {
  containerId: string;
  userId: string;
  role: Exclude<MemberRole, ''>;
  /** Server-computed effective role: the higher of `role` and any `inheritedRole`. */
  effectiveRole?: Exclude<MemberRole, ''>;
  synthetic: boolean;
  inheritedRole?: Exclude<MemberRole, 'admin' | ''>;
}
