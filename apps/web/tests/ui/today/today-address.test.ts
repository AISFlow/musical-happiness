/**
 * `/today?ws=<workspace>`: the hub of today in the workspace the address names, for a reader whose
 * it is, and in the one they are in for any other.
 */
import { flushSync } from 'svelte';
import { afterEach, describe, expect, it, onTestFinished, vi } from 'vitest';

import { isOwnSpace } from '$lib/state/backend.ts';

import { restorableWorkspace } from '../../../src/app/address.svelte.ts';
import { Router, workspaceIdOf } from '../../../src/app/router.svelte.ts';
import { settle, setup } from '../../state/support.ts';
import { mountFollowAddress } from '../app/follow-address-host.svelte.ts';

afterEach(() => {
  vi.restoreAllMocks();
});

const shown = (): string => `${location.pathname}${location.search}`;

/** The app on `address`, as it starts: loaded in the shared space unless the address says another. */
async function openAt(address: (own: string, shared: string) => string) {
  const made = setup();
  const { workspace, backend } = made;
  const spaces = await backend.workspaces();
  const own = spaces.find(isOwnSpace)?.id ?? '';
  const shared = spaces.find((one) => !isOwnSpace(one))?.id ?? '';
  vi.spyOn(workspace, 'firstChoice').mockReturnValue(shared);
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
  return { workspace, router, own, shared, entered, rest };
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
    // The sidebar's link names none: the hub stays where it is.
    router.go({ todayHub: true });
    await rest();
    expect([workspace.info?.id, shown()]).toEqual([own, '/today']);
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
    // Kept with the entry at once: loaded again, the page goes to no other first.
    expect(history.state).toMatchObject({ fvociWorkspaceId: own });
    await rest();
    expect([workspace.info?.id, shown()]).toEqual([own, `/today?ws=${own}`]);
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
