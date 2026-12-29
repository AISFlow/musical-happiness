/** The workspaces, and what is under way in them, that the blue-team tests lock and leave. */
import { render, screen, waitFor } from '@testing-library/svelte';
import { flushSync } from 'svelte';
import { expect, vi } from 'vitest';

import { Router } from '../../../src/app/router.svelte.ts';
import WorkspaceShellHost from '../../../src/app/WorkspaceShellHost.svelte';
import type { Administered } from '../../../src/app/administered.svelte.ts';
import { viewing } from '$lib/components/file-viewer/viewing.svelte.ts';
import { BackendError, isOwnSpace } from '$lib/state/backend.ts';
import { newDiary } from '$lib/state/diary.svelte.ts';
import { embeddedBoards } from '$lib/state/embedded-board.svelte.ts';
import { referenceTitles } from '$lib/state/reference-titles.svelte.ts';
import type { LinkedBlock } from '$lib/state/references.ts';
import { TodayHubStore } from '$lib/state/today-hub.svelte.ts';
import { isOpen } from '$lib/state/workspace-entry.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

import { boardOpened, loadTemplates, openFirstBoard, settle, setup } from '../../state/support.ts';
import { held } from '../../support/held.ts';

/** The seeded world: its first board open, with a view and a card of it. */
export async function seeded() {
  const made = await openFirstBoard(setup(await loadTemplates()));
  const { workspace, board } = made;
  const { info, workspaces } = workspace;
  const [view] = board.orderedViews;
  const [card] = board.realCards;
  if (!info || !view || !card) throw new Error('the seed has no workspace, view or card');
  const own = workspaces.find(isOwnSpace);
  const shared = workspaces.find((one) => !isOwnSpace(one));
  const other = workspaces.find((one) => one.id !== info.id && isOpen(one));
  if (!own || !shared || !other) throw new Error('the seed has too few workspaces');
  return { ...made, info, view, card, own, shared, other };
}

/** An upload under way until the test ends it: `aborted` is what its signal says. */
export function startUpload(workspace: Workspace, name: string) {
  const sending = held<string>();
  let given: AbortSignal | undefined;
  const { id, done } = workspace.transfers.upload({
    file: new File(['payload'], name),
    send: ({ signal }) => {
      given = signal;
      return sending.promise;
    },
  });
  return {
    id,
    aborted: () => given?.aborted,
    fail: async (error: unknown = new BackendError(0, { detail: 'aborted' })): Promise<void> => {
      sending.refuse(error);
      await done;
    },
  };
}

/** A board held as one embedded in a body is, once it was read. */
export async function holdEmbedded(workspace: Workspace, boardId: string) {
  const { store } = embeddedBoards(workspace).hold(boardId);
  for (let i = 0; i < 20 && store.status !== 'ready'; i += 1) await settle();
  return store;
}

/** The first board of the workspace entered, and a card of it: made where there is none. */
export async function boardAndCard(workspace: Workspace) {
  const first =
    workspace.containers.find((one) => one.kind === 'board') ??
    (await workspace.createBoard({ title: 'Made Board' }));
  if (!first) throw new Error('no board');
  const board = await boardOpened(workspace, first.id);
  const card =
    board.realCards[0] ??
    (await workspace.backend.createCard(board.boardId, { title: 'Made Card' }));
  return { board, card };
}

export const passwordAsked = () => new BackendError(401, { reason: 'password_sign_in_required' });
export const ssoAsked = (orgId: string) => new BackendError(401, { reason: 'sso_required', orgId });

/** Changes what the workspace list says of one workspace. */
export function relist(workspace: Workspace, id: string, change: object): void {
  workspace.workspaces = workspace.workspaces.map((one) =>
    one.id === id ? { ...one, ...change } : one,
  );
}

/** Locks the workspace shown, as a password asked for anew does. */
export function lock(workspace: Workspace): void {
  flushSync(() => {
    workspace.entered = 'password';
    workspace.info = undefined;
  });
}

/** No title of `ids` is kept for `info`: they are asked of the backend anew, once. */
export async function areForgotten(
  workspace: Workspace,
  ids: string[],
  info = workspace.info,
): Promise<void> {
  const shown = workspace.info;
  const asked = vi.spyOn(workspace.backend.references, 'resolve').mockResolvedValueOnce([]);
  const before = asked.mock.calls.length;
  workspace.info = info;
  for (const id of ids) expect(referenceTitles(workspace).of(id)).toBeUndefined();
  await settle();
  expect(asked).toHaveBeenCalledTimes(before + 1);
  workspace.info = shown;
}

export const uuid = (tail: string): string => `01930000-0000-7000-8000-00000000${tail}`;

export function linked(tail: string, title: string, containerId: string): LinkedBlock {
  const at = { containerId, containerKind: 'board' as const };
  return { id: uuid(tail), kind: 'card', title, icon: '', ...at };
}

export const openFile = (name: string): Promise<boolean> =>
  viewing.open({ name, size: 16, read: () => Promise.resolve(new Blob(['%PDF-1.4'])) }, () => null);

export function routerAt(place: Parameters<Router['go']>[0]): Router {
  const router = new Router('');
  router.go(place, { replace: true });
  return router;
}

export function renderShellHost(workspace: Workspace, router: Router): void {
  const administered = {
    orgId: undefined,
    started: () => undefined,
    left: () => undefined,
  } as unknown as Administered;
  render(WorkspaceShellHost, {
    workspace,
    account: undefined,
    organizations: undefined,
    administered,
    router,
    initialSearch: '',
    openWorkspaces: workspace.workspaces
      .filter(isOpen)
      .map((one) => ({ ...one, href: router.href({ workspaceId: one.id }) })),
    refused: null,
    onClearRefusal: () => undefined,
    justLinked: false,
    linkedAsked: false,
    onOpenLinked: () => undefined,
    settingsOpen: false,
    signedIn: <T>(doing: () => Promise<T>) => doing(),
    onProvider: () => Promise.resolve(),
    onSignOut: () => undefined,
    onLeaveAccount: () => undefined,
  });
}

/** What has this test identifier leaves the page, and `secret` with it. */
export async function leaves(testId: string, secret?: string): Promise<void> {
  await waitFor(() => {
    expect(screen.queryByTestId(testId)).toBeNull();
  });
  if (secret !== undefined) expect(document.body.textContent).not.toContain(secret);
}

export const arrives = (testId: string): Promise<HTMLElement> =>
  screen.findByTestId(testId, {}, { timeout: 5000 });

/** The Today hub over a shared workspace, the diary `title` of the Personal Space read in it. */
export async function hubWithDiary(title: string) {
  const made = await seeded();
  const { workspace, own, shared } = made;
  const { diary } = workspace.backend;
  if (!diary) throw new Error('missing diary backend');
  await workspace.enter(own.id);
  if (!(await newDiary(workspace, title))) throw new Error('failed to create diary');
  // Switch to shared workspace so TodayHubStore reads diaries via `diary.diaries(own.id)`.
  await workspace.enter(shared.id);
  const hub = new TodayHubStore(workspace);
  const titles = (): string[] => hub.diaries.map((one) => one.title);
  const ownListed = () => workspace.workspaces.find((one) => one.id === own.id);
  return { ...made, diary, hub, titles, ownListed };
}
