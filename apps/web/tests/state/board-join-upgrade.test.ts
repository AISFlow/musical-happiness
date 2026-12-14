/**
 * Board UI role-upgrade offer (`joinRole` / `joinPermissions`): a direct or
 * team-inherited `viewer` on an open board with `minimumRole = 'editor'` sees
 * `isBoardJoinable === true`, offers join-on-write, and upgrades to `'editor'`
 * via either explicit `board.join()` or their first write.
 */
import { describe, expect, it, vi } from 'vitest';

import { createBoard, createBoardView, type Container } from '$lib/logic/wire.ts';
import { READ_ONLY_PERMISSIONS, type MyContainerPermissions } from '$lib/state/backend.ts';
import { isBoardJoinable } from '$lib/state/board-runtime.ts';

import { boardOpened, setup } from './support.ts';

const EDITOR_PERMS = {
  ...READ_ONLY_PERMISSIONS,
  canEdit: true,
  canComment: true,
  canManageProperties: true,
};

const OPEN_BOARD: Container = {
  ...createBoard(),
  id: 'b1',
  workspaceId: 'w1',
  visibility: 'open',
  minimumRole: 'editor',
  isTemplate: false,
};

describe('isBoardJoinable honors server joinRole with role === "" fallback', () => {
  it('returns true for a direct or team viewer when server supplies joinRole', () => {
    const offer: MyContainerPermissions = {
      ...READ_ONLY_PERMISSIONS,
      joinRole: 'editor',
      joinPermissions: EDITOR_PERMS,
    };
    expect(isBoardJoinable('ready', OPEN_BOARD, 'viewer', offer)).toBe(true);
    expect(isBoardJoinable('ready', OPEN_BOARD, 'commenter', offer)).toBe(true);
    expect(isBoardJoinable('ready', OPEN_BOARD, '', offer)).toBe(true);
  });

  it('falls back to role === "" when joinRole is absent on legacy mock fixtures', () => {
    expect(isBoardJoinable('ready', OPEN_BOARD, '', READ_ONLY_PERMISSIONS)).toBe(true);
    expect(isBoardJoinable('ready', OPEN_BOARD, 'viewer', READ_ONLY_PERMISSIONS)).toBe(false);
    expect(isBoardJoinable('ready', OPEN_BOARD, 'editor', READ_ONLY_PERMISSIONS)).toBe(false);
    expect(isBoardJoinable('ready', OPEN_BOARD, '')).toBe(true);
    expect(
      isBoardJoinable('ready', { ...OPEN_BOARD, visibility: 'private' }, '', {
        ...READ_ONLY_PERMISSIONS,
        joinRole: 'editor',
      }),
    ).toBe(false);
    expect(
      isBoardJoinable('ready', { ...OPEN_BOARD, isTemplate: true }, '', {
        ...READ_ONLY_PERMISSIONS,
        joinRole: 'editor',
      }),
    ).toBe(false);
  });
});

async function openBoardAsViewer(kind: 'direct' | 'team') {
  const made = setup();
  await made.workspace.load();
  const me = made.workspace.me?.id;
  if (!me) throw new Error('expected signed-in user');
  const { board } = await made.other.createBoard(
    made.world.workspace.id,
    { title: 'Open Upgrade Board', visibility: 'open' },
    { title: 'Board', fields: createBoardView().fields },
  );
  await made.other.patchContainer(board.id, { minimumRole: 'editor' });
  if (kind === 'direct') {
    await made.other.addMember(board.id, me, 'viewer');
  } else {
    made.world.teamMembers.set('team-viewers', new Set([me]));
    made.world.containerTeams.set(board.id, [{ teamId: 'team-viewers', role: 'viewer' }]);
    made.world.members.set(board.id, [
      ...(made.world.members.get(board.id) ?? []),
      {
        containerId: board.id,
        userId: me,
        role: 'viewer',
        effectiveRole: 'viewer',
        synthetic: true,
        inheritedRole: 'viewer',
      },
    ]);
  }
  const store = await boardOpened(made.workspace, board.id);
  return { made, store, me };
}

describe('open board role upgrade for direct and team viewers', () => {
  it.each(['direct', 'team'] as const)(
    'upgrades a %s viewer on an open minimumRole=editor board via join-on-write',
    async (kind) => {
      const { made, store, me } = await openBoardAsViewer(kind);
      const joinSpy = vi.spyOn(made.backend, 'joinContainer');

      expect(store.role).toBe('viewer');
      expect(store.permissions.joinRole).toBe('editor');
      expect(store.joinable).toBe(true);
      expect(store.joinsOnWrite).toBe(true);
      expect(store.canEdit).toBe(true);

      const created = await store.createCard({ title: 'Upgraded card', properties: {} });
      expect(created?.title).toBe('Upgraded card');
      expect(joinSpy).toHaveBeenCalledWith(store.boardId);
      expect(store.role).toBe('editor');
      expect(store.permissions.joinRole).toBeUndefined();
      expect(store.joinable).toBe(false);
      expect(store.joinsOnWrite).toBe(false);
      expect(store.canEdit).toBe(true);
      expect(
        (made.world.members.get(store.boardId) ?? []).find((m) => m.userId === me),
      ).toMatchObject({ role: 'editor', synthetic: false });

      store.close();
    },
  );

  it.each(['direct', 'team'] as const)(
    'upgrades a %s viewer on an open minimumRole=editor board via explicit join()',
    async (kind) => {
      const { store } = await openBoardAsViewer(kind);

      expect(store.role).toBe('viewer');
      expect(store.joinable).toBe(true);

      expect(await store.join()).toBe(true);
      expect(store.role).toBe('editor');
      expect(store.permissions.joinRole).toBeUndefined();
      expect(store.joinable).toBe(false);
      expect(store.canEdit).toBe(true);

      store.close();
    },
  );
});
