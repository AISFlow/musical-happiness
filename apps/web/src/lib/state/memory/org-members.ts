/** Cursor + substring-search helper for `MemoryOrganizations.members`. */
import type { OrgMember, OrgMembersPage, OrgMembersQuery } from '../organization.ts';

function matchesMember(member: OrgMember, needle: string): boolean {
  const n = member.name;
  const candidates = [
    member.username,
    member.displayName,
    n?.customName ?? '',
    n?.firstName ?? '',
    n?.lastName ?? '',
    n ? `${n.lastName}${n.firstName}` : '',
    n ? `${n.firstName} ${n.lastName}` : '',
    n?.latinFirstName ?? '',
    n?.latinLastName ?? '',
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
  const start = query.cursor
    ? Math.max(0, filtered.findIndex((m) => m.userId === query.cursor) + 1)
    : 0;
  const slice = filtered.slice(start, start + perPage);
  const last = slice.at(-1);
  const nextCursor = start + perPage < filtered.length && last ? last.userId : null;
  return {
    members: slice.map((member) => ({ ...member })),
    nextCursor,
  };
}
