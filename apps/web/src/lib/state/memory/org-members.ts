/** Cursor + substring-search and seed helpers for `MemoryOrganizations`. */
import type { MemberApiToken } from '../api-tokens.ts';
import type { OrgAiSettings } from '../assistant.ts';
import type {
  AuditRecord,
  Organization,
  OrgMember,
  OrgMembersPage,
  OrgMembersQuery,
  OrgWorkspace,
} from '../organization.ts';

import { fail } from './refuse.ts';
import type { World } from './world.ts';

function matchesMember(member: OrgMember, needle: string): boolean {
  const n = member.name;
  const candidates = [
    member.username,
    member.displayName,
    n?.customName ?? '',
    n?.firstName ?? '',
    n?.lastName ?? '',
    n ? `${n.lastName}${n.firstName}` : '',
    n ? `${n.lastName} ${n.firstName}` : '',
    n ? `${n.firstName} ${n.lastName}` : '',
    n?.latinFirstName ?? '',
    n?.latinLastName ?? '',
    n ? `${n.latinLastName} ${n.latinFirstName}` : '',
    n ? `${n.latinFirstName} ${n.latinLastName}` : '',
  ];
  return candidates.some((text) => text.toLowerCase().includes(needle));
}

export function pageMemoryOrgMembers(
  all: readonly OrgMember[],
  query: OrgMembersQuery = {},
): OrgMembersPage {
  const perPage = query.perPage ?? 50;
  const needle = query.q?.trim().toLowerCase() ?? '';
  const filtered = needle ? all.filter((m) => matchesMember(m, needle)) : all;
  let start = 0;
  if (query.cursor !== undefined && query.cursor.trim() !== '') {
    const idx = filtered.findIndex((m) => m.userId === query.cursor);
    if (idx === -1) {
      fail(400, 'invalid `cursor` parameter');
    }
    start = idx + 1;
  }
  const slice = filtered.slice(start, start + perPage);
  const last = slice.at(-1);
  const nextCursor = start + perPage < filtered.length && last ? last.userId : null;
  return {
    members: slice.map((member) => ({ ...member })),
    nextCursor,
  };
}

export interface MemoryOrgSeed {
  org: Organization;
  workspaces: OrgWorkspace[];
  members: OrgMember[];
  tokens: MemberApiToken[];
  aiSettings: OrgAiSettings;
  records: AuditRecord[];
}

export function seedMemoryOrganization(
  world: World,
  orgId: string,
  readerId: string,
): MemoryOrgSeed {
  const ws = world.workspace;
  const now = world.now();
  const reader = world.users.get(readerId);
  return {
    org: {
      id: orgId,
      name: ws.title || 'Sample Organization',
      publicLinks: true,
      allowCopyOut: true,
      allowApiTokens: true,
      hideFormBadge: false,
      canHideFormBadge: true,
      defaultWorkspaceId: ws.id,
    },
    workspaces: [
      {
        id: ws.id,
        name: ws.title || 'Workspace',
        memberCount: world.workspaceMembers.size,
        isDefault: true,
        role: 'admin',
        joinedAsOrgAdmin: false,
      },
    ],
    members: [...world.users.values()].map((user) => ({
      userId: user.id,
      username: user.username,
      displayName: user.displayName,
      ...(user.name ? { name: user.name } : {}),
      role: user.id === readerId ? 'admin' : 'member',
    })),
    tokens: [
      {
        id: world.newId(),
        userId: readerId,
        ownerUsername: reader?.username ?? 'admin',
        ownerDisplayName: reader?.displayName ?? 'Admin',
        name: 'CI automation token',
        tokenPrefix: 'fvoci_pat_demo01',
        scope: 'read',
        workspaces: [{ workspaceId: ws.id, orgId, name: ws.title || 'Workspace' }],
        createdAt: now - 86_400_000,
        expiresAt: now + 30 * 86_400_000,
        lastUsedAt: now - 3_600_000,
      },
    ],
    aiSettings: {
      enabled: false,
      provider: 'anthropic',
      opencodeAllowed: false,
      model: '',
      defaultModel: 'claude-sonnet-4-5',
      hasOrgApiKey: false,
      keyHint: '',
      operatorKeyAvailable: false,
      operatorProvider: 'anthropic',
      effectiveSource: 'none',
      updatedAt: now,
    },
    records: [
      {
        id: world.newId(),
        action: 'workspace_created',
        actor: {
          kind: 'person',
          id: readerId,
          username: reader?.username ?? 'admin',
          displayName: reader?.displayName ?? 'Admin',
        },
        subject: null,
        targetId: ws.id,
        targetName: ws.title || 'Workspace',
        changes: [],
        issuer: null,
        tokenPrefix: null,
        identity: null,
        createdAt: now - 86_400_000,
      },
    ],
  };
}
