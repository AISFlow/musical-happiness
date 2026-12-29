/**
 * Atomic initial members (`5d`) below the picker:
 * - `INITIAL_MEMBERS_MAX` matches `contracts/openapi.json` (`InitialContainerMembers`).
 * - `newBoardOf` / `newWikiOf` serialize `members: { users, teams }` on create.
 * - `MemoryBackend` validates & persists initial users/teams atomically (including 403 `guest_role_limit`).
 * The picker itself is in `new-private-members.test.ts`.
 */
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';

import { cleanup } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { newBoardOf } from '$lib/api/convert.ts';
import { ServerWikis } from '$lib/api/wikis.ts';
import { INITIAL_MEMBERS_MAX, isBackendError } from '$lib/state/backend.ts';
import { MemoryBackend } from '$lib/state/memory/backend.ts';
import { seedWorld } from '$lib/state/memory/seed.ts';
import type { ContainerDraft } from '$lib/state/new-container.ts';
import { Offline } from '$lib/state/offline.svelte.ts';
import { firstKanban } from '$lib/state/workspace-entry.ts';

import { uuid, TEAM_DESIGN, join, roleOf } from './new-private-members.support.ts';

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

describe('5d initial container members contract, API, and memory double', () => {
  it('pins INITIAL_MEMBERS_MAX to contracts/openapi.json InitialContainerMembers maxItems', () => {
    const specPath = resolve(process.cwd(), '../../contracts/openapi.json');
    const spec = JSON.parse(readFileSync(specPath, 'utf8')) as {
      components: {
        schemas: {
          InitialContainerMembers: {
            properties: {
              users: { maxItems: number };
              teams: { maxItems: number };
            };
          };
        };
      };
    };
    const schema = spec.components.schemas.InitialContainerMembers.properties;
    expect(INITIAL_MEMBERS_MAX).toBe(schema.users.maxItems);
    expect(INITIAL_MEMBERS_MAX).toBe(schema.teams.maxItems);
  });

  it('serializes InitialContainerMembers on NewBoard and NewWiki when non-empty and omits when empty', async () => {
    const view = firstKanban([], 'Board');
    const members = {
      users: [{ userId: 'u2', role: 'editor' as const }],
      teams: [{ teamId: TEAM_DESIGN.id, role: 'viewer' as const }],
    };
    expect(
      newBoardOf({ title: 'Priv', visibility: 'private', scaffold: true, members }, view),
    ).toMatchObject({
      visibility: 'private',
      scaffold: true,
      members,
    });
    expect(
      newBoardOf(
        {
          title: 'Empty',
          visibility: 'private',
          scaffold: true,
          members: { users: [], teams: [] },
        },
        view,
      ).members,
    ).toBeUndefined();

    const sent: unknown[] = [];
    const wikis = new ServerWikis(
      (_path, _params, options) => {
        sent.push(options?.json);
        return Promise.resolve({
          id: 'wiki-1',
          workspaceId: 'w1',
          kind: 'wiki',
          visibility: 'private',
          minimumRole: 'editor',
          title: 'Spec',
          createdBy: 'u1',
          createdAt: 1,
          updatedAt: 1,
          isTemplate: false,
          cardProperties: [],
        } as never);
      },
      () => undefined,
      new Offline(vi.fn()),
      () => 'w1',
    );
    await wikis.createWiki('w1', { title: 'Spec', visibility: 'private', members });
    expect(sent[0]).toMatchObject({ title: 'Spec', visibility: 'private', members });
    await wikis.createWiki('w1', {
      title: 'Empty',
      visibility: 'private',
      members: { users: [], teams: [] },
    });
    expect((sent[1] as { members?: unknown }).members).toBeUndefined();
  });

  it('adds initial users and teams atomically in MemoryBackend and rejects guest admin with 403 guest_role_limit', async () => {
    const { world, readerId } = seedWorld([]);
    const backend = new MemoryBackend(world, readerId);
    const otherId = [...world.workspaceMembers].find((id) => id !== readerId);
    if (!otherId) throw new Error('expected another workspace member');
    const privateWiki = (title: string, members: ContainerDraft['members']) =>
      backend.wiki.createWiki(world.workspace.id, { title, visibility: 'private', members });

    const teams = [{ teamId: TEAM_DESIGN.id, role: 'editor' as const }];
    const { board } = await backend.createBoard(
      world.workspace.id,
      {
        title: 'Private Project',
        visibility: 'private',
        scaffold: true,
        members: { users: [{ userId: otherId, role: 'commenter' }], teams },
      },
      firstKanban([], 'Board'),
    );
    expect(await roleOf(backend, board.id, readerId)).toBe('admin');
    expect(await roleOf(backend, board.id, otherId)).toBe('commenter');
    expect(world.containerTeams.get(board.id)).toEqual(teams);

    // Workspace guest granted `admin` fails atomically without creating an orphan wiki.
    const guestId = join(world, uuid('g999'), 'Guest User', true);
    const beforeCount = world.containers.size;
    const refused = privateWiki('Bad Wiki', { users: [{ userId: guestId, role: 'admin' }] });
    await expect(refused).rejects.toSatisfy(isBackendError);
    await expect(refused).rejects.toMatchObject({ status: 403, reason: 'guest_role_limit' });
    expect(world.containers.size).toBe(beforeCount);

    // Inherited team grants authorize members in `world.teamMembers` on private containers.
    const teamMemberId = join(world, uuid('u777'), 'Team Member');
    world.teamMembers.set(TEAM_DESIGN.id, new Set([teamMemberId]));
    const teamWiki = await privateWiki('Team Private Wiki', { teams });
    const teamMemberBackend = new MemoryBackend(world, teamMemberId);
    const inheritedRead = await teamMemberBackend.container(teamWiki.id);
    expect(inheritedRead.permissions.canEdit).toBe(true);
    expect((await teamMemberBackend.myPermissions(teamWiki.id)).canEdit).toBe(true);

    // Teams cannot hold `admin`.
    const teamAdmin = { teams: [{ teamId: TEAM_DESIGN.id, role: 'admin' as never }] };
    await expect(privateWiki('Refused', teamAdmin)).rejects.toMatchObject({ status: 400 });
  });

  it('takes 200 users and 200 teams with a new container, and refuses one more of either', async () => {
    const { world, readerId } = seedWorld([]);
    const backend = new MemoryBackend(world, readerId);
    const role = 'viewer' as const;
    // All of them people of the workspace: nothing but how many they are can refuse them.
    const ids = Array.from({ length: INITIAL_MEMBERS_MAX + 1 }, (_, at) => `id-${at}`);
    const users = ids.map((id, at) => ({ userId: join(world, id, `Person ${at}`), role }));
    const teams = ids.map((teamId) => ({ teamId, role }));
    const create = (members: ContainerDraft['members']) =>
      backend.wiki.createWiki(world.workspace.id, {
        title: 'Many',
        visibility: 'private',
        members,
      });

    const most = { users: users.slice(1), teams: teams.slice(1) };
    const { id } = await create(most);
    expect(await backend.members(id)).toHaveLength(INITIAL_MEMBERS_MAX + 1);
    expect(world.containerTeams.get(id)).toEqual(most.teams);
    const containers = world.containers.size;
    const users201 = create({ users, teams: [] });
    await expect(users201).rejects.toMatchObject({
      status: 400,
      message: 'too many initial users',
    });
    const teams201 = create({ users: [], teams });
    await expect(teams201).rejects.toMatchObject({
      status: 400,
      message: 'too many initial teams',
    });
    expect(world.containers.size).toBe(containers);
  });
});
