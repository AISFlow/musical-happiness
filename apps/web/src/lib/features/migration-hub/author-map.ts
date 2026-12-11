/**
 * Author-mapping selection for workspace migrations: pre-fills suggested member matches
 * from inspection and drops any mapping whose member is no longer active before commit.
 */
import type {
  DetectedMigrationAuthor,
  MigrationWorkspaceMember,
} from '$lib/state/migration-types.ts';

/** Suggested author-to-member mappings for a shared workspace with multiple active members. */
export function initialAuthorMap(
  ownSpace: boolean,
  availableMembers: readonly MigrationWorkspaceMember[],
  detectedAuthors: readonly DetectedMigrationAuthor[],
): Record<string, string> {
  const mapped: Record<string, string> = {};
  if (ownSpace || availableMembers.length <= 1) return mapped;
  const availableIds = new Set(availableMembers.map((member) => member.id));
  for (const author of detectedAuthors) {
    if (author.suggestedMemberId && availableIds.has(author.suggestedMemberId)) {
      mapped[author.externalKey] = author.suggestedMemberId;
    }
  }
  return mapped;
}

/** Keeps only mappings targeting active members of a shared workspace. */
export function filterAuthorMap(
  ownSpace: boolean,
  availableMembers: readonly MigrationWorkspaceMember[],
  authorMap: Readonly<Record<string, string>>,
): Record<string, string> {
  const filtered: Record<string, string> = {};
  if (ownSpace || availableMembers.length <= 1) return filtered;
  const availableIds = new Set(availableMembers.map((member) => member.id));
  for (const [extKey, uid] of Object.entries(authorMap)) {
    if (uid && availableIds.has(uid)) filtered[extKey] = uid;
  }
  return filtered;
}
