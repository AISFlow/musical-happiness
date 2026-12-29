/** The people and the team a new private container is made with. */

import type { MemoryBackend } from '$lib/state/memory/backend.ts';
import type { World } from '$lib/state/memory/world.ts';
import type { Team } from '$lib/state/team-types.ts';

export const uuid = (tail: string): string => `01930000-0000-7000-8000-00000000${tail}`;

export const TEAM_DESIGN: Team = {
  id: uuid('t001'),
  workspaceId: 'w1',
  name: 'Design',
  members: [{ userId: 'u2', username: 'grace', displayName: 'Grace' }],
};

/** A person of the workspace, a guest of it where `guest`. */
export function join(world: World, id: string, displayName: string, guest = false): string {
  const username = displayName.toLowerCase().replace(' ', '-');
  world.users.set(id, { id, username, displayName, email: '', createdAt: 1, updatedAt: 1 });
  world.workspaceMembers.add(id);
  if (guest) world.workspaceGuests.add(id);
  return id;
}

export const roleOf = async (
  backend: Pick<MemoryBackend, 'members'>,
  container: string,
  user: string,
) => (await backend.members(container)).find((member) => member.userId === user)?.role;
