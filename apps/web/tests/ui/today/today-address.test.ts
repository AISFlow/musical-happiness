/**
 * `/today?ws=<workspace>`: the hub of today in the workspace the address names, for a reader whose
 * it is, and in the one they are in for any other.
 */
import { flushSync } from 'svelte';
import { afterEach, describe, expect, it, onTestFinished, vi } from 'vitest';

import { BackendError, isOwnSpace, type Backend } from '$lib/state/backend.ts';

import { restorableWorkspace } from '../../../src/app/address.svelte.ts';
import { Router, workspaceIdOf } from '../../../src/app/router.svelte.ts';
import { settle, setup } from '../../state/support.ts';
import { mountFollowAddress } from '../app/follow-address-host.svelte.ts';

afterEach(() => {
  vi.restoreAllMocks();
});

const shown = (): string => `${location.pathname}${location.search}`;

/** Has every reading of a workspace to enter it fail with `error`. */
function refuse(backend: Backend, workspaceId: string, error: BackendError) {
  const read = backend.users.bind(backend);
  return vi
    .spyOn(backend, 'users')
    .mockImplementation((id) => (id === workspaceId ? Promise.reject(error) : read(id)));
}

/**
 * The app on `address`, as it starts: loaded in the space the reader was in `last`, the shared
 * one, unless the address says another. `prepare` comes before it starts.
 */
async function openAt(
  address: (own: string, shared: string) => string,
  prepare?: (backend: Backend, own: string, shared: string) => void,
  last: 'own' | 'shared' = 'shared',
) {
  const made = setup();
  const { workspace, backend } = made;
  const spaces = await backend.workspaces();
  const own = spaces.find(isOwnSpace)?.id ?? '';
  const shared = spaces.find((one) => !isOwnSpace(one))?.id ?? '';
  vi.spyOn(workspace, 'firstChoice').mockReturnValue(last === 'own' ? own : shared);
  prepare?.(backend, own, shared);
  history.replaceState(null, '', address(own, shared));
  const router = new Router('');
  onTestFinished(router.listen());
  const entered = vi.spyOn(workspace, 'enter');
  onTestFinished(mountFollowAddress(router, workspace));
  await workspace.load(workspaceIdOf(router.route), undefined, () =>
    restorableWorkspace(router, workspace),
  );
  /** Lets the effects go round until nothing more comes of them. */
  const rest = async (): Promise<void> => {
    for (let turn = 0; turn < 5; turn += 1) {
      flushSync();
      await settle();
    }
  };
  await rest();
  return { workspace, backend, router, own, shared, entered, rest };
}

/** Goes back a step, and waits to be there. */
async function back(): Promise<void> {
  const arrived = new Promise((resolve) => {
    window.addEventListener('popstate', resolve, { once: true });
  });
  history.back();
  await arrived;
}

describe('the hub of today in a workspace', () => {
  it('opens in the one a link names, and there again on the way back', async () => {
    const { workspace, router, own, shared, rest } = await openAt((id) => `/today?ws=${id}`);
    expect([workspace.info?.id, shown()]).toEqual([own, `/today?ws=${own}`]);
    expect(restorableWorkspace(new Router(''), workspace)).toBe(own);
    router.go({ workspaceId: shared });
    await rest();
    expect(workspace.info?.id).toBe(shared);
    await back();
    await rest();
    expect([workspace.info?.id, shown()]).toEqual([own, `/today?ws=${own}`]);
  });

  it('is left for another by the switcher, which stays there when the page is loaded again', async () => {
    const { workspace, router, shared, rest } = await openAt((id) => `/today?ws=${id}`);
    router.go({ workspaceId: shared });
    await rest();
    // To where the reader was last in that one: the hub.
    router.go({ todayHub: true }, { replace: true });
    await rest();
    expect([workspace.info?.id, shown()]).toEqual([shared, '/today']);
    expect(restorableWorkspace(new Router(''), workspace)).toBe(shared);
  });

  it('goes to the one a link names from the hub of another', async () => {
    const { workspace, router, own, shared, rest } = await openAt(() => '/today');
    expect(workspace.info?.id).toBe(shared);
    router.go({ todayHub: true, workspaceId: own });
    await rest();
    expect([workspace.info?.id, shown()]).toEqual([own, `/today?ws=${own}`]);
    // The sidebar's link names none: the hub stays where it is, with no step to come back from.
    const steps = history.length;
    router.go({ todayHub: true });
    await rest();
    expect([workspace.info?.id, shown(), history.length]).toEqual([own, '/today', steps]);
    // What is opened from there is in it too, and not in the one before.
    router.go({ meTime: true });
    await rest();
    expect([workspace.info?.id, router.historyWorkspaceId]).toEqual([own, own]);
  });

  it('opens in the one a link names though the one the reader was in last cannot be read', async () => {
    const { workspace, own } = await openAt(
      (id) => `/today?ws=${id}`,
      (backend, _own, shared) => refuse(backend, shared, new BackendError(500)),
    );
    expect([workspace.status, workspace.info?.id]).toEqual(['ready', own]);
  });

  it.each([
    ['closes', 401, '/today'],
    ['closes', 401, undefined],
    ['is gone', 404, '/today'],
    ['is gone', 404, undefined],
  ] as const)(
    'is shown in one that is open where the one named %s (%i) as it is entered from %s',
    async (_, status, from) => {
      const error = new BackendError(status, { reason: 'password_sign_in_required' });
      const { workspace, router, own, shared, rest } = await openAt(
        (id) => from ?? `/today?ws=${id}`,
        (backend, id) => refuse(backend, id, error),
      );
      router.go({ todayHub: true, workspaceId: own });
      await rest();
      expect([workspace.info?.id, workspace.entered]).toEqual([shared, 'ready']);
      // And is what is opened from there, and comes back with it.
      expect(router.historyWorkspaceId).toBe(shared);
    },
  );

  const closed = new BackendError(401, { reason: 'sso_required', orgId: 'o' });

  it('is shown in the one last used, not just any that is open, where the one named asks for its single sign-on', async () => {
    const { workspace, router, own, entered } = await openAt(
      (_own, shared) => `/today?ws=${shared}`,
      (backend, _own, shared) => {
        const list = backend.workspaces.bind(backend);
        vi.spyOn(backend, 'workspaces').mockImplementation(async () => {
          const spaces = await list();
          const more = spaces
            .filter((one) => one.id === shared)
            .map((one) => ({ ...one, id: 'b' }));
          return [...more, ...spaces];
        });
        refuse(backend, shared, closed);
      },
      'own',
    );
    expect(workspace.workspaces).toHaveLength(3);
    expect([workspace.info?.id, workspace.entered]).toEqual([own, 'ready']);
    expect(entered.mock.calls).toEqual([[own]]);
    expect(router.historyWorkspaceId).toBe(own);
  });

  it('comes back in the one it is shown in once the one it was shown in before has closed', async () => {
    const { workspace, backend, router, own, shared, rest } = await openAt(
      (id) => `/today?ws=${id}`,
    );
    const stamp = (): unknown =>
      (history.state as Record<string, unknown> | null)?.fvociWorkspaceId;
    expect([workspace.info?.id, stamp()]).toEqual([own, own]);
    router.go({ workspaceId: shared });
    await rest();
    refuse(backend, own, new BackendError(401, { reason: 'password_sign_in_required' }));
    await back();
    await rest();
    expect([workspace.info?.id, workspace.entered]).toEqual([shared, 'ready']);
    expect([router.historyWorkspaceId, stamp()]).toEqual([shared, shared]);
    // What is opened from there is in it too.
    router.go({ meTime: true });
    await rest();
    expect([workspace.info?.id, stamp()]).toEqual([shared, shared]);
  });

  it('goes to no other by itself where the one the reader was last in closes', async () => {
    const { workspace, shared, entered } = await openAt(
      () => '/today',
      (backend, _own, last) => refuse(backend, last, closed),
    );
    // As before: the way through its single sign-on is the reader's to take.
    expect([workspace.asked, workspace.entered]).toEqual([shared, 'sso']);
    expect(entered).not.toHaveBeenCalled();
  });

  it('comes back in the one it was shown in, where the one named was not the reader’s', async () => {
    const { workspace, router, own, shared, rest } = await openAt(() => '/today');
    router.go({ todayHub: true, workspaceId: 'ws-of-others' });
    await rest();
    router.go({ todayHub: true });
    await rest();
    router.go({ workspaceId: own });
    await rest();
    expect(workspace.info?.id).toBe(own);
    await back();
    await rest();
    expect([workspace.info?.id, shown()]).toEqual([shared, '/today']);
  });

  it.each([
    ['is not the reader’s', 'ws-of-others'],
    ['is no identifier', '%00%2F..'],
    ['is not said', ''],
  ])('stays in the one the reader is in where the one named %s', async (_, ws) => {
    const { workspace, router, shared, entered, rest } = await openAt(() => `/today?ws=${ws}`);
    expect([workspace.info?.id, workspace.entered]).toEqual([shared, 'ready']);
    router.go({ meTime: true });
    router.go({ todayHub: true, workspaceId: 'ws-of-others' });
    await rest();
    expect([workspace.info?.id, router.route.kind]).toEqual([shared, 'todayHub']);
    // The server is never asked for it.
    expect(entered).not.toHaveBeenCalled();
    expect(workspaceIdOf(router.route)).toBeUndefined();
  });

  it('stays out of one that is closed to the session, and goes in once it is open', async () => {
    const { workspace, own, shared, router, rest } = await openAt(() => '/today');
    const listed = workspace.workspaces;
    workspace.workspaces = listed.map((one) =>
      one.id === own ? { ...one, passwordRequired: true } : one,
    );
    router.go({ todayHub: true, workspaceId: own });
    await rest();
    expect(workspace.info?.id).toBe(shared);
    workspace.workspaces = listed;
    await rest();
    expect(workspace.info?.id).toBe(own);
  });
});
