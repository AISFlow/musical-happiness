/** Several workspaces to go between, and what the tests of the navigation caches opened there. */
import { expect, vi } from 'vitest';

import { type WorkspaceInfo } from '$lib/state/backend.ts';
import { Workspace } from '$lib/state/workspace.svelte.ts';
import type { Organizations } from '$lib/state/organization.ts';

import { holdNext } from '../support/held.ts';
import { setup, SMALL } from './support.ts';

export const closers: (() => void)[] = [];

export function track<T extends { close(): void }>(store: T): T {
  closers.push(() => {
    store.close();
  });
  return store;
}

export const TWO: WorkspaceInfo = { id: 'ws-2', title: 'Two' };
export const inOrg = (id: string, orgId: string): WorkspaceInfo => ({
  id,
  title: id,
  orgId,
  kind: 'shared',
});
export const ORG_A = inOrg('ws-a', 'org-a');
export const ORG_B = inOrg('ws-b', 'org-b');

/** An organization's side of the server, with nothing in it but what `parts` answers. */
export const organizations = (id: string, parts: Partial<Organizations> = {}): Organizations =>
  ({
    organization: () => Promise.resolve({ id, name: id, publicLinks: false }),
    workspaces: () => Promise.resolve([]),
    members: () => Promise.resolve({ members: [], nextCursor: null }),
    records: () => Promise.resolve([]),
    leaveWorkspace: () => Promise.resolve({}),
    setRole: () => Promise.resolve({}),
    ...parts,
  }) as unknown as Organizations;

export function multiWorkspaceSetup(
  extra: WorkspaceInfo[],
  cacheLimits?: { workspaces?: number; boards?: number; wikis?: number },
) {
  const made = setup([SMALL, { ...SMALL, key: 'small-2' }, { ...SMALL, key: 'small-3' }]);
  const { backend, world } = made;
  const first = world.workspace;
  const extras = new Set(extra.map((one) => one.id));

  vi.spyOn(backend, 'workspaces').mockResolvedValue([first, ...extra]);
  const realUsers = backend.users.bind(backend);
  const realBoards = backend.boards.bind(backend);
  const realCategories = backend.categories.bind(backend);
  const realCourses = backend.course.courses.bind(backend.course);

  const usersSpy = vi
    .spyOn(backend, 'users')
    .mockImplementation((id) => (extras.has(id) ? Promise.resolve([]) : realUsers(id)));
  const boardsSpy = vi
    .spyOn(backend, 'boards')
    .mockImplementation((id) => (extras.has(id) ? Promise.resolve([]) : realBoards(id)));
  const categoriesSpy = vi
    .spyOn(backend, 'categories')
    .mockImplementation((id) => (extras.has(id) ? Promise.resolve([]) : realCategories(id)));
  const realWikis = backend.wiki.wikis.bind(backend.wiki);
  vi.spyOn(backend.wiki, 'wikis').mockImplementation((id) =>
    extras.has(id) ? Promise.resolve([]) : realWikis(id),
  );
  vi.spyOn(backend.course, 'courses').mockImplementation((id) =>
    extras.has(id) ? Promise.resolve([]) : realCourses(id),
  );
  const realTrips = backend.tripList.bind(backend);
  vi.spyOn(backend, 'tripList').mockImplementation((id) =>
    extras.has(id) ? Promise.resolve([]) : realTrips(id),
  );
  const realJournals = backend.journalList.bind(backend);
  vi.spyOn(backend, 'journalList').mockImplementation((id) =>
    extras.has(id) ? Promise.resolve([]) : realJournals(id),
  );

  const workspace = track(new Workspace({ backend, locale: () => 'en', cacheLimits }));
  return { ...made, workspace, first, usersSpy, boardsSpy, categoriesSpy };
}
export type Made = ReturnType<typeof multiWorkspaceSetup>;

/** The first two boards of the workspace entered. */
export function twoBoards(workspace: Workspace) {
  const [b1, b2] = workspace.containers;
  if (!b1 || !b2) throw new Error('expected 2 boards');
  return [b1, b2] as const;
}

/** Entering the workspace reads it from the start, and shows nothing meanwhile: none of it was kept. */
export async function entersAfresh(
  { workspace, boardsSpy }: Pick<Made, 'workspace' | 'boardsSpy'>,
  id: string,
): Promise<void> {
  const boards = holdNext(boardsSpy);
  const entering = workspace.enter(id);
  expect(workspace.entered).toBe('loading');
  expect(workspace.containers).toEqual([]);
  boards.answer([]);
  await entering;
}

/** Another person signs in on the same page. */
export function signsInAs(
  id: string,
  { workspace, backend }: Pick<Made, 'workspace' | 'backend'>,
): void {
  if (!workspace.me) throw new Error('expected signed-in user');
  vi.spyOn(backend, 'me').mockResolvedValue({ ...workspace.me, id, username: id });
}

export const changeListed = (
  workspace: Workspace,
  id: string,
  change: Partial<WorkspaceInfo>,
): void => {
  workspace.workspaces = workspace.workspaces.map((w) => (w.id === id ? { ...w, ...change } : w));
};
