/**
 * Blue-team regression tests covering session/lock/route isolation of overlays,
 * cross-account state cleanup, and OIDC navigation scheme validation.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { flushSync } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import App from '../../../src/app/App.svelte';
import * as backendModule from '../../../src/app/backend.ts';
import BoardViewHost from '../../../src/app/embedded/BoardViewHost.svelte';
import { forgetUnscoped } from '../../../src/app/last-workspace.ts';
import { Router } from '../../../src/app/router.svelte.ts';
import { signInWays } from '../../../src/app/sign-in-organizations.ts';
import WorkspaceSearch from '../../../src/app/WorkspaceSearch.svelte';
import WorkspaceShellHost from '../../../src/app/WorkspaceShellHost.svelte';
import { askToWriteToday, takeWriteToday } from '../../../src/app/write-today.ts';
import type { Administered } from '../../../src/app/administered.svelte.ts';
import { viewerChunk } from '$lib/components/file-viewer/chunk.svelte.ts';
import { viewing } from '$lib/components/file-viewer/viewing.svelte.ts';
import CommentComposer from '$lib/features/card/CommentComposer.svelte';
import { draftOf, keepDraft } from '$lib/features/card/comment-drafts.ts';
import { keepsCopiesIn, noteCopyOut } from '$lib/state/copy-out.svelte.ts';
import { BackendError, isOwnSpace, type Account } from '$lib/state/backend.ts';
import { newDiary } from '$lib/state/diary.svelte.ts';
import { embeddedBoards } from '$lib/state/embedded-board.svelte.ts';
import { noteMembership, readerOf } from '$lib/state/memberships.svelte.ts';
import { referenceTitles } from '$lib/state/reference-titles.svelte.ts';
import type { LinkedBlock } from '$lib/state/references.ts';
import { chooseTimeZone, followsDeviceTimeZone } from '$lib/state/time-zone-sync.svelte.ts';
import { TodayHubStore } from '$lib/state/today-hub.svelte.ts';
import { UploadKept } from '$lib/state/transfers.svelte.ts';
import { isOpen } from '$lib/state/workspace-entry.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';
import { safeOidcAuthorizationUrl } from '$lib/state/oidc.ts';

import { boardOpened, loadTemplates, openFirstBoard, settle, setup } from '../../state/support.ts';
import { held, holdNext } from '../../support/held.ts';

beforeEach(() => {
  vi.stubGlobal(
    'ResizeObserver',
    class {
      observe = vi.fn();
      unobserve = vi.fn();
      disconnect = vi.fn();
    },
  );
  localStorage.clear();
  sessionStorage.clear();
  history.replaceState(null, '', '/');
  viewing.forget();
  forgetUnscoped();
});

afterEach(() => {
  cleanup();
  viewing.forget();
  forgetUnscoped();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

/** The seeded world: its first board open, with a view and a card of it. */
async function seeded() {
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
function startUpload(workspace: Workspace, name: string) {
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
async function holdEmbedded(workspace: Workspace, boardId: string) {
  const { store } = embeddedBoards(workspace).hold(boardId);
  for (let i = 0; i < 20 && store.status !== 'ready'; i += 1) await settle();
  return store;
}

/** The first board of the workspace entered, and a card of it: made where there is none. */
async function boardAndCard(workspace: Workspace) {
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

const passwordAsked = () => new BackendError(401, { reason: 'password_sign_in_required' });
const ssoAsked = (orgId: string) => new BackendError(401, { reason: 'sso_required', orgId });

/** Changes what the workspace list says of one workspace. */
function relist(workspace: Workspace, id: string, change: object): void {
  workspace.workspaces = workspace.workspaces.map((one) =>
    one.id === id ? { ...one, ...change } : one,
  );
}

/** Locks the workspace shown, as a password asked for anew does. */
function lock(workspace: Workspace): void {
  flushSync(() => {
    workspace.entered = 'password';
    workspace.info = undefined;
  });
}

/** No title of `ids` is kept for `info`: they are asked of the backend anew, once. */
async function areForgotten(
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

const uuid = (tail: string): string => `01930000-0000-7000-8000-00000000${tail}`;

function linked(tail: string, title: string, containerId: string): LinkedBlock {
  const at = { containerId, containerKind: 'board' as const };
  return { id: uuid(tail), kind: 'card', title, icon: '', ...at };
}

const openFile = (name: string): Promise<boolean> =>
  viewing.open({ name, size: 16, read: () => Promise.resolve(new Blob(['%PDF-1.4'])) }, () => null);

function routerAt(place: Parameters<Router['go']>[0]): Router {
  const router = new Router('');
  router.go(place, { replace: true });
  return router;
}

function renderShellHost(workspace: Workspace, router: Router): void {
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
async function leaves(testId: string, secret?: string): Promise<void> {
  await waitFor(() => {
    expect(screen.queryByTestId(testId)).toBeNull();
  });
  if (secret !== undefined) expect(document.body.textContent).not.toContain(secret);
}

const arrives = (testId: string): Promise<HTMLElement> =>
  screen.findByTestId(testId, {}, { timeout: 5000 });

describe('file viewer isolation across lock and route transitions', () => {
  it('does not reopen a file if viewing.forget() runs while viewerChunk.load() is pending', async () => {
    const chunk = holdNext(vi.spyOn(viewerChunk, 'load'));
    const opening = openFile('secret.pdf');
    viewing.forget();
    chunk.answer(true);
    await opening;
    expect(viewing.file).toBeUndefined();
  });

  it('drops an open file in WorkspaceShellHost when the workspace locks or leaves the container', async () => {
    const { workspace, board, info, view } = await seeded();
    const place = { workspaceId: info.id, boardId: board.boardId, viewId: view.id };
    const router = routerAt(place);
    renderShellHost(workspace, router);
    const load = vi.spyOn(viewerChunk, 'load').mockResolvedValue(true);

    await openFile('personal-notes.pdf');
    expect(viewing.file?.name).toBe('personal-notes.pdf');
    // Navigating away from the board drops the open file immediately.
    flushSync(() => {
      router.go({ todayHub: true });
    });
    expect(viewing.file).toBeUndefined();

    // Opening on the board again and then hitting a password lock also drops the file.
    flushSync(() => {
      router.go(place);
    });
    await openFile('locked.pdf');
    expect(viewing.file?.name).toBe('locked.pdf');
    flushSync(() => {
      workspace.entered = 'password';
    });
    expect(viewing.file).toBeUndefined();

    // Captures active container scope before `await viewerChunk.load()` so switching containers
    // while the viewer chunk is still downloading never adopts the stale file into the new board.
    flushSync(() => {
      workspace.entered = 'ready';
      router.go(place);
    });
    const otherBoard = await workspace.createBoard({ title: 'Second Board' });
    if (!otherBoard) throw new Error('failed to create second board');
    const lateChunk = holdNext(load);
    const pendingOpen = openFile('board-a-only.pdf');
    router.go({ workspaceId: info.id, boardId: otherBoard.id });
    lateChunk.answer(true);
    expect(await pendingOpen).toBe(true);
    expect(viewing.file).toBeUndefined();
  });

  it('blocks viewing.open() when a shared link URL/token changes while viewerChunk.load() is pending', async () => {
    history.replaceState(null, '', '/shared/container-a?r=token-a');
    const chunk = holdNext(vi.spyOn(viewerChunk, 'load'));
    const pending = openFile('shared-a.pdf');
    history.replaceState(null, '', '/shared/container-b?r=token-b');
    chunk.answer(true);
    await pending;
    expect(viewing.file).toBeUndefined();
  });
});

describe('search and embedded card dialog isolation on workspace lock', () => {
  it('closes SearchDialog and purges diary hits when Personal Space locks', async () => {
    const { workspace, info } = await seeded();
    workspace.info = { ...info, kind: 'personal' };
    vi.spyOn(workspace.backend.search, 'enabled').mockResolvedValue(true);
    vi.spyOn(workspace.backend.search, 'find').mockResolvedValue([
      {
        kind: 'entry',
        id: uuid('0901'),
        containerId: uuid('0902'),
        containerKind: 'diary',
        containerTitle: 'Private Diary',
        title: '2026-11-30',
        snippet: [{ text: 'Strictly personal reflection', matched: false }],
      },
    ]);

    render(WorkspaceSearch, { workspace, router: new Router('') });
    await fireEvent.click(await screen.findByTestId('open-search'));
    await fireEvent.input(await arrives('search-field'), { target: { value: 'personal' } });
    expect(await screen.findByText(/Strictly personal reflection/)).toBeInTheDocument();

    lock(workspace);
    await leaves('search-dialog', 'Strictly personal reflection');
  });

  it('closes an open embedded card dialog and releases its board when the workspace locks', async () => {
    const { workspace, board, info, view, card } = await seeded();
    const router = routerAt({ workspaceId: info.id, boardId: board.boardId, viewId: view.id });
    let triggerOpenCard: ((boardId: string, v: typeof view, cardId: string) => void) | undefined;
    render(BoardViewHost, {
      workspace,
      router,
      loadEmbeddedView: () =>
        Promise.resolve({
          default: ((_anchor: unknown, props: { onOpenCard: typeof triggerOpenCard }) => {
            triggerOpenCard = props.onOpenCard;
            return {};
          }) as never,
        }),
    });

    const place = document.createElement('div');
    const unmountView = embeddedBoards(workspace).host?.mount(place, view.id);
    await settle();
    triggerOpenCard?.(board.boardId, view, card.id);
    expect(await arrives('card-dialog')).toBeInTheDocument();

    lock(workspace);
    await leaves('card-dialog');
    unmountView?.();
  });

  it('closes an open BoardViewPicker immediately when navigating to another container', async () => {
    const { workspace, board, info, view } = await seeded();
    const secondBoard = await workspace.createBoard({ title: 'Other Container' });
    if (!secondBoard) throw new Error('failed to create second board');
    const router = routerAt({ workspaceId: info.id, boardId: board.boardId, viewId: view.id });
    render(BoardViewHost, { workspace, router });

    const choosing = embeddedBoards(workspace).host?.choose();
    expect(await arrives('board-view-picker')).toBeInTheDocument();
    flushSync(() => {
      router.go({ workspaceId: info.id, boardId: secondBoard.id });
    });
    expect(await choosing).toBeUndefined();
    await leaves('board-view-picker');
  });
});

describe('cross-account state isolation and OIDC redirect validation', () => {
  it('clears comment drafts, copy-out flags, and write-today asks in forgetUnscoped and scopes drafts by user', async () => {
    keepDraft('user-a:card-1', 'User A secret draft');
    noteCopyOut('org-1', false, 'refused');
    askToWriteToday('diary-1', 1000);
    forgetUnscoped();
    expect(draftOf('user-a:card-1')).toBe('');
    expect(keepsCopiesIn('org-1')).toBe(false);
    expect(takeWriteToday('diary-1', 1001)).toBe(false);

    const { workspace } = await openFirstBoard(setup());
    const firstUserId = workspace.me?.id ?? 'user-1';
    const composer = () => {
      const view = render(CommentComposer, {
        board: { workspace },
        card: { addComment: () => Promise.resolve(true) },
        draftKey: 'shared-card-id',
      });
      return { view, field: view.getByTestId('comment-field') as HTMLTextAreaElement };
    };
    const first = composer();
    await fireEvent.input(first.field, { target: { value: 'Draft from first user' } });
    expect(draftOf(`${firstUserId}:shared-card-id`)).toBe('Draft from first user');
    first.view.unmount();

    if (workspace.me) workspace.me = { ...workspace.me, id: uuid('0777') };
    expect(composer().field.value).toBe('');
  });

  it('allows http(s) and same-origin OIDC redirect URLs while rejecting dangerous schemes', async () => {
    for (const allowed of [
      'https://idp.example.com/authorize?state=1',
      'http://127.0.0.1:8080/authorize',
      '/api/v1/auth/oidc/mock',
    ]) {
      expect(safeOidcAuthorizationUrl(allowed)).toBe(allowed);
    }
    for (const refused of [
      'javascript:alert(1)',
      '  JaVaScRiPt:alert(1)  ',
      'data:text/html,<script>alert(1)</script>',
      '//evil.example.com/phish',
      '/\\evil.example.com',
    ]) {
      expect(() => safeOidcAuthorizationUrl(refused), refused).toThrow();
    }

    const assign = vi.fn();
    vi.stubGlobal('location', { assign });
    try {
      const account = {
        startOidcCarryOver: () => Promise.resolve('javascript:alert(1)'),
      } as unknown as Account;
      const ways = signInWays(account, () => Promise.resolve(), '/');
      await expect(ways.onCarryOver('org-1')).rejects.toThrow(/OIDC/);
      expect(assign).not.toHaveBeenCalled();
    } finally {
      vi.unstubAllGlobals();
    }
  });
});

/** The Today hub over a shared workspace, the diary `title` of the Personal Space read in it. */
async function hubWithDiary(title: string) {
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

describe('workspace session access-loss wiring, reference-title epochs, and TodayHub diary refusal (M1, S1-S4)', () => {
  it('preserves running uploads and embedded boards on routine evictWorkspace, and tears them down on lock (M1, S4)', async () => {
    const { workspace, board, info, card } = await seeded();
    workspace.info = { ...info, kind: 'personal' };
    relist(workspace, info.id, { kind: 'personal' });

    const upload = startUpload(workspace, 'routine-admin.pdf');
    const embedded = await holdEmbedded(workspace, board.boardId);
    const titles = referenceTitles(workspace);
    expect(await titles.seen(card.id)).toBe(true);
    expect(titles.of(card.id)?.title).toBe(card.title);

    // M1: Routine admin cache invalidation must NOT abort uploads or drop live embedded boards.
    workspace.evictWorkspace(info.id);
    expect(workspace.entered).toBe('ready');
    expect(upload.aborted()).toBe(false);
    expect(workspace.transfers.list.map((one) => one.name)).toEqual(['routine-admin.pdf']);
    expect(embedded.isClosed()).toBe(false);
    expect(titles.of(card.id)?.title).toBe(card.title);

    // S4: Password lock (`ends()`) aborts the workspace's uploads, closes embedded boards, and purges titles.
    expect(workspace.ends(passwordAsked())).toBe(true);
    expect(workspace.entered).toBe('password');
    expect(upload.aborted()).toBe(true);
    expect(workspace.transfers.list).toEqual([]);
    expect(embedded.isClosed()).toBe(true);
    expect(embeddedBoards(workspace).boardIds).toEqual([]);
    await areForgotten(workspace, [card.id]);
    await upload.fail();
  });

  it('discards in-flight ReferenceTitles reads that settle after evictWorkspace or close (S2)', async () => {
    const { workspace, board, info, card } = await seeded();
    const titles = referenceTitles(workspace);
    const resolveSpy = vi.spyOn(workspace.backend.references, 'resolve');
    const secondCard = board.realCards[1] ?? card;
    const rounds = [
      {
        id: card.id,
        title: 'Stale Purged Secret',
        drop: () => {
          titles.evictWorkspace(info.id);
        },
      },
      {
        id: secondCard.id,
        title: 'Stale Closed Secret',
        drop: () => {
          titles.close();
        },
      },
    ];
    for (const [round, { id, title, drop }] of rounds.entries()) {
      const inFlight = holdNext(resolveSpy);
      expect(titles.of(id)).toBeUndefined();
      await Promise.resolve();
      expect(resolveSpy).toHaveBeenCalledTimes(2 * round + 1);
      // Dropped before the in-flight resolve settles.
      drop();
      inFlight.answer([{ ...linked('0000', title, board.boardId), id }]);
      await settle();
      // Asking again must NOT return the stale title; it must issue a fresh resolve.
      await areForgotten(workspace, [id]);
      expect(resolveSpy).toHaveBeenCalledTimes(2 * round + 2);
    }
  });

  it('prunes ReferenceTitles, EmbeddedBoards, and Transfers on pruneWorkspaces and pruneContainers, and cleans up on close (S3, S4)', async () => {
    const { workspace, board, info, card } = await seeded();
    if (!workspace.me) throw new Error('missing seed user');
    const embedded = await holdEmbedded(workspace, board.boardId);
    const titles = referenceTitles(workspace);
    expect(await titles.seen(card.id)).toBe(true);
    expect(titles.of(card.id)?.title).toBe(card.title);

    // Container disappearance during workspace re-entry (`pruneContainers` wiring) prunes EmbeddedBoards and ReferenceTitles.
    vi.spyOn(workspace.backend, 'boards').mockResolvedValueOnce([]);
    await workspace.enter(info.id, true);
    expect(embedded.isClosed()).toBe(true);
    expect(titles.of(card.id)).toBeNull();

    // Re-seed embedded board, title, upload, membership, and manual time-zone choice, then pruneWorkspaces.
    const embeddedAgain = await holdEmbedded(workspace, board.boardId);
    titles.evictWorkspace(info.id);
    expect(await titles.seen(card.id)).toBe(true);
    expect(titles.of(card.id)?.title).toBe(card.title);
    const pruned = startUpload(workspace, 'pruned.txt');
    relist(workspace, info.id, { ssoRequired: true, orgId: 'org-locked' });
    workspace.pruneWorkspaces();
    expect(pruned.aborted()).toBe(true);
    expect(workspace.transfers.list).toEqual([]);
    expect(embeddedAgain.isClosed()).toBe(true);
    await areForgotten(workspace, [card.id]);
    await pruned.fail();

    // `workspace.close()` clears transfers, ReferenceTitles, memberships, and time-zone-sync state.
    noteMembership(workspace, board.boardId, [
      { containerId: board.boardId, userId: workspace.me.id, role: 'editor', synthetic: false },
    ]);
    expect(readerOf(workspace).memberOf.has(board.boardId)).toBe(true);
    await chooseTimeZone(workspace, 'Europe/Oslo');
    expect(followsDeviceTimeZone(workspace)).toBe(false);
    const closing = startUpload(workspace, 'closing.txt');
    workspace.close();
    expect(closing.aborted()).toBe(true);
    expect(workspace.transfers.list).toEqual([]);
    expect(readerOf(workspace).memberOf.size).toBe(0);
    workspace.settings = { ...workspace.settings, timeZone: 'auto' };
    expect(followsDeviceTimeZone(workspace)).toBe(true);
    await closing.fail();
  });

  it('clears cached TodayHubStore diaries on 401/403 access refusal while keeping them on transient 500 (S1)', async () => {
    const { diary, hub, titles, ownListed } = await hubWithDiary('Morning Pages');
    await hub.load();
    expect(titles()).toEqual(['Morning Pages']);

    // Transient 500 preserves previously loaded diaries.
    const read = vi.spyOn(diary, 'diaries').mockRejectedValueOnce(new BackendError(500));
    await hub.load();
    expect(titles()).toEqual(['Morning Pages']);

    // 401 `password_sign_in_required` clears diaries immediately and marks Personal Space locked.
    read.mockRejectedValueOnce(passwordAsked());
    await hub.load();
    expect(hub.diaries).toEqual([]);
    expect(ownListed()?.passwordRequired).toBe(true);
    hub.close();
  });

  it('runs forgetUnscoped() and viewing.forget() when App transitions to signedOut on 401 (S4)', async () => {
    const made = setup();
    vi.spyOn(made.backend, 'me').mockRejectedValue(
      new BackendError(401, { reason: 'unauthenticated' }),
    );
    vi.spyOn(backendModule, 'startBackend').mockResolvedValue({
      backend: made.backend,
      account: {
        loginOptions: () =>
          Promise.resolve({
            registrationOpen: true,
            mailEnabled: false,
            emailVerification: false,
            organizationRequired: false,
          }),
        legalLinks: () => Promise.resolve({}),
        legalPolicy: () => Promise.resolve({ termsVersion: '', privacyVersion: '' }),
      } as unknown as Account,
      hangul: () => Promise.resolve(true),
    });
    vi.spyOn(viewerChunk, 'load').mockResolvedValue(true);
    await openFile('session-file.pdf');
    keepDraft('user-1:card-9', 'Confidential draft');
    noteCopyOut('org-9', false, 'refused');
    askToWriteToday('diary-9', Date.now());

    render(App, { router: new Router('') });
    await waitFor(() => {
      expect(draftOf('user-1:card-9')).toBe('');
      expect(viewing.file).toBeUndefined();
    });
    expect(keepsCopiesIn('org-9')).toBe(false);
    expect(takeWriteToday('diary-9', Date.now())).toBe(false);
  });
});

describe('PR #162 R2 probes P1-P9 and N4 lock/entry/prune mutation coverage', () => {
  it('P1 & n3: preserves template board and course titles across resync/pruneContainers and deduplicates prune evictions', async () => {
    const { workspace, backend, world, board, info } = await seeded();
    const templateBoard = await workspace.createTemplateFromBoard(board.boardId);
    if (!templateBoard) throw new Error('failed to create template board');
    const [templateCard] = await backend.cards(templateBoard.id);
    const sourceCourse = await backend.course.createCourse(info.id, {
      title: 'Source Course',
      visibility: 'private',
    });
    await backend.course.createUnit(sourceCourse.id, { kind: 'unit', title: 'Template Lesson' });
    const templateCourse = await workspace.createTemplateFromBoard(sourceCourse.id);
    if (!templateCourse) throw new Error('failed to create template course');
    const [templateUnit] = await backend.course.units(templateCourse.id);
    if (!templateCard || !templateUnit) throw new Error('missing template card or unit');

    const titles = referenceTitles(workspace);
    expect(await titles.seen(templateCard.id)).toBe(true);
    expect(await titles.seen(templateUnit.id)).toBe(true);
    const areKnown = (): void => {
      expect(titles.of(templateCard.id)?.title).toBe(templateCard.title);
      expect(titles.of(templateUnit.id)?.title).toBe('Template Lesson');
    };
    areKnown();
    await settle();

    // `resync` refreshes the sidebar (`containers` excludes templates) and calls `pruneContainers`.
    world.tellUsers([backend.userId], { kind: 'resync' });
    for (let i = 0; i < 6; i += 1) {
      await settle();
      areKnown();
    }

    // n3: Multiple cached entries on one removed container trigger `evictContainer` once, not per entry.
    for (const c of board.realCards.slice(0, 2)) expect(await titles.seen(c.id)).toBe(true);
    const evictContainerSpy = vi.spyOn(titles, 'evictContainer');
    titles.pruneContainers(info.id, new Set());
    expect(evictContainerSpy).toHaveBeenCalledTimes(workspace.containers.length);
  });

  it.each([403, 404] as const)(
    'P2: %i in refreshWorkspaceSidebar tears down uploads, embedded boards, and titles after switching workspaces (N2)',
    async (status) => {
      const { workspace, backend, world, board, info, card, other } = await seeded();
      const uploadA = startUpload(workspace, `refused-${status}.pdf`);
      const embeddedA = await holdEmbedded(workspace, board.boardId);
      expect(await referenceTitles(workspace).seen(card.id)).toBe(true);
      const boardsA = holdNext(vi.spyOn(workspace.backend, 'boards'));
      world.tellUsers([backend.userId], { kind: 'resync' });
      await Promise.resolve();

      // Switch to another workspace before the first one's sidebar refresh fails.
      await workspace.enter(other.id);
      const uploadB = startUpload(workspace, 'active-ws-b.pdf');
      boardsA.refuse(new BackendError(status));
      await settle();

      expect(uploadA.aborted()).toBe(true);
      await uploadA.fail(new UploadKept(new Error('attached before 403')));
      expect(workspace.transfers.list.map((t) => t.name)).toEqual(['active-ws-b.pdf']);
      expect(embeddedA.isClosed()).toBe(true);
      expect(uploadB.aborted()).toBe(false);
      expect(workspace.entered).toBe('ready');
      // The first workspace's title was actually purged from `#known` (`${wsA.id}/${cardA.id}`).
      await areForgotten(workspace, [card.id], info);
      await uploadB.fail();
    },
  );

  it('P3, P4, P5 & m31/m34/m36: blocks stale in-flight ReferenceTitles responses across pruneContainers, pruneWorkspaces, evictContainer, evictWorkspace, and fresh close()', async () => {
    const { workspace, board, info, other } = await seeded();
    const droppedBoard = await workspace.createBoard({ title: 'Dropped Board' });
    if (!droppedBoard) throw new Error('failed to create dropped board');
    const titles = referenceTitles(workspace);
    const { references } = workspace.backend;
    const holdsNext = (name: 'resolve' | 'to' | 'search') => holdNext(vi.spyOn(references, name));
    /** Longer than `search()` waits before it asks. */
    const debounced = () => new Promise((resolve) => setTimeout(resolve, 170));

    // P3: In-flight `of`, `to`, and `search` for a dropped container that has no `#known` entries yet.
    const stale = ['c301', 'c302', 'c303'].map((tail) =>
      linked(tail, 'Stale Pruned Container', droppedBoard.id),
    );
    const [staleOf, staleTo, staleSearch] = stale;
    if (!staleOf || !staleTo || !staleSearch) throw new Error('three blocks');
    const [resolveP3, toP3, searchP3] = [
      holdsNext('resolve'),
      holdsNext('to'),
      holdsNext('search'),
    ];
    expect(titles.of(staleOf.id)).toBeUndefined();
    const askedP3 = [titles.to(uuid('beef')), titles.search('pruned')];
    await debounced();
    titles.pruneContainers(info.id, new Set([board.boardId]));
    resolveP3.answer([staleOf]);
    toP3.answer([staleTo]);
    searchP3.answer([staleSearch]);
    await Promise.all(askedP3);
    await settle();
    for (const { id } of stale) expect(titles.of(id)).toBeNull();

    // m36: Direct `evictContainer` blocks in-flight `to()` on that container.
    const evicted = linked('c304', 'Stale Evicted Container', board.boardId);
    const toM36 = holdsNext('to');
    const pendingM36 = titles.to(uuid('bee2'));
    titles.evictContainer(board.boardId);
    toM36.answer([evicted]);
    await pendingM36;
    expect(titles.of(evicted.id)).toBeNull();

    // P5 & m31: Debounced `search()` across `evictWorkspace` asks after eviction and holds fresh answer (P5),
    // while an already in-flight `to()` started before `evictWorkspace` is discarded by `#set` (m31).
    const toM31 = holdsNext('to');
    const freshP5 = linked('c306', 'Fresh Post-Evict', board.boardId);
    vi.spyOn(references, 'search').mockResolvedValueOnce([freshP5]);
    const inFlightM31 = titles.to(uuid('bee3'));
    const debouncedP5 = titles.search('fresh');
    titles.evictWorkspace(info.id);
    const staleM31 = linked('c305', 'Stale Before Evict', board.boardId);
    toM31.answer([staleM31]);
    await inFlightM31;
    await debouncedP5;
    expect(titles.of(freshP5.id)?.title).toBe('Fresh Post-Evict');
    await areForgotten(workspace, [staleM31.id]);

    // P4: `to()` and `search()` in flight for a workspace with NO keys in `#known`, left and pruned.
    titles.evictWorkspace(info.id);
    const [toP4, searchP4] = [holdsNext('to'), holdsNext('search')];
    const askedP4 = [titles.to(uuid('bee4')), titles.search('locked')];
    await debounced();
    await workspace.enter(other.id);
    await areForgotten(workspace, [uuid('b0b0')]);
    relist(workspace, info.id, { passwordRequired: true });
    workspace.pruneWorkspaces();
    const staleP4 = ['c401', 'c402'].map((tail) =>
      linked(tail, 'Stale Locked Workspace A', board.boardId),
    );
    toP4.answer(staleP4.slice(0, 1));
    searchP4.answer(staleP4.slice(1));
    await Promise.all(askedP4);
    await areForgotten(
      workspace,
      staleP4.map((one) => one.id),
      info,
    );
  });

  it('m34: close() on a brand-new Workspace (where workspaceEpoch was never bumped) invalidates in-flight to() and of()', async () => {
    const { workspace, board } = await seeded();
    const titles = referenceTitles(workspace);
    const to = holdNext(vi.spyOn(workspace.backend.references, 'to'));
    const stale = linked('c409', 'Stale Across Fresh Close', board.boardId);
    const pendingClose = titles.to(uuid('bee9'));
    titles.close();
    to.answer([stale]);
    await pendingClose;
    await areForgotten(workspace, [stale.id]);
  });

  it('P6 (n1): purges dismissed uploads still in #running on pruneWorkspaces so UploadKept cannot resurrect them', async () => {
    const { workspace, info } = await seeded();
    const upload = startUpload(workspace, 'dismissed-personal.pdf');
    // Dismissing removes from `transfers.list`, leaving the aborted upload in `#running` until `send` settles.
    workspace.transfers.dismiss(upload.id);
    expect(workspace.transfers.list).toEqual([]);
    relist(workspace, info.id, { passwordRequired: true });
    workspace.pruneWorkspaces();
    await upload.fail(new UploadKept(new Error('already attached')));
    expect(workspace.transfers.list).toEqual([]);
    expect(workspace.transfers.said).toEqual([]);
  });

  it('P7, P8, P9 & m41 (n2a/b/c): TodayHubStore ignores late 401 after close, keeps cache on 404/429, refuses on 403, and hides diaries immediately on external lock', async () => {
    const { workspace, diary, hub, titles, ownListed } = await hubWithDiary('Secret Journal');

    // P7: Late 401 after `hub.close()` must NOT call `workspace.ends()` or sign out.
    const closedHub = new TodayHubStore(workspace);
    const read = vi.spyOn(diary, 'diaries');
    const lateDiaries = holdNext(read);
    const pendingLoad = closedHub.load();
    closedHub.close();
    lateDiaries.refuse(new BackendError(401, { reason: 'unauthenticated' }));
    await pendingLoad;
    expect(workspace.status).toBe('ready');
    expect(ownListed()?.passwordRequired).not.toBe(true);

    // P8: 404 (deleted volume's runs) and 429 preserve cached diaries; 403 clears them.
    await hub.load();
    expect(titles()).toEqual(['Secret Journal']);
    vi.spyOn(diary, 'runs').mockRejectedValueOnce(new BackendError(404));
    await hub.load();
    expect(titles()).toEqual(['Secret Journal']);
    read.mockRejectedValueOnce(new BackendError(429));
    await hub.load();
    expect(titles()).toEqual(['Secret Journal']);
    read.mockRejectedValueOnce(new BackendError(403));
    await hub.load();
    expect(hub.diaries).toEqual([]);

    // Re-load, then P9: another request discovers Personal Space password lock -> `hub.diaries` is `[]` immediately without `hub.load()`.
    await hub.load();
    expect(titles()).toEqual(['Secret Journal']);
    workspace.ends(passwordAsked());
    expect(hub.diaries).toEqual([]);

    // m41: Loading while Personal Space is locked keeps diaries empty and resets `#diariesRead`.
    await hub.load();
    expect(hub.diaries).toEqual([]);
    hub.close();
  });

  it('N4: pins dropPersonal from shared screen, dropOrg from another workspace, routine evictOrg, evictContainer, live load() clear, and missing/sso/password entry & revalidation', async () => {
    const { workspace, own, shared } = await seeded();
    const embed = (boardId: string) => embeddedBoards(workspace).hold(boardId).store;
    const titles = referenceTitles(workspace);

    // 1. Seed Personal Space (`own`) with a board, upload, held embedded board, and reference title,
    //    then switch to `shared` and trigger a personal password lock (ONLY `dropPersonal` acts!).
    await workspace.enter(own.id);
    const { board: ownBoard, card: ownCard } = await boardAndCard(workspace);
    expect(await titles.seen(ownCard.id)).toBe(true);
    const heldOwn = embed(ownBoard.boardId);
    const ownUpload = startUpload(workspace, 'own-secret.pdf');
    await workspace.enter(shared.id);
    expect(workspace.info?.id).toBe(shared.id);
    workspace.ends(passwordAsked());
    expect(ownUpload.aborted()).toBe(true);
    expect(heldOwn.isClosed()).toBe(true);
    await areForgotten(workspace, [ownCard.id], own);
    await ownUpload.fail();

    // 2. Tag `shared` with `orgId: 'org-alpha'`; verify routine `evictOrg` preserves live state (m21b),
    //    then switch away and trigger `sso_required` for `'org-alpha'` (ONLY `dropOrg` acts!).
    relist(workspace, shared.id, { orgId: 'org-alpha' });
    relist(workspace, own.id, { passwordRequired: false });
    if (workspace.info?.id === shared.id) {
      workspace.info = { ...workspace.info, orgId: 'org-alpha' };
    }
    const { board: sharedBoard, card: sharedCard } = await boardAndCard(workspace);
    expect(await titles.seen(sharedCard.id)).toBe(true);
    const heldOrg = embed(sharedBoard.boardId);
    const orgUpload = startUpload(workspace, 'org-doc.pdf');
    workspace.evictOrg('org-alpha');
    expect(orgUpload.aborted()).toBe(false);
    expect(heldOrg.isClosed()).toBe(false);
    expect(titles.of(sharedCard.id)?.title).toBe(sharedCard.title);

    // m11: `workspace.evictContainer` closes held embedded board and marks title `null`.
    const extraBoard = await workspace.createBoard({ title: 'Temp Container' });
    if (!extraBoard) throw new Error('missing extra board');
    const extraCard = await workspace.backend.createCard(extraBoard.id, { title: 'Temp Card' });
    expect(await titles.seen(extraCard.id)).toBe(true);
    const heldExtra = embed(extraBoard.id);
    workspace.evictContainer(extraBoard.id);
    expect(heldExtra.isClosed()).toBe(true);
    expect(titles.of(extraCard.id)).toBeNull();

    // Switch to `own` and trigger SSO lock for `'org-alpha'` (`dropOrg`).
    await workspace.enter(own.id);
    workspace.ends(ssoAsked('org-alpha'));
    expect(orgUpload.aborted()).toBe(true);
    expect(heldOrg.isClosed()).toBe(true);
    await areForgotten(workspace, [sharedCard.id], { ...shared, orgId: 'org-alpha' });
    titles.evictWorkspace(shared.id);
    await orgUpload.fail();

    // 3. `dropMissingWorkspace` when entering an ID absent from `workspace.workspaces` (m20/m20v),
    //    and `evictForEntered` on `missing` / `password` / `sso` during fresh & cached `enter()`.
    relist(workspace, shared.id, { ssoRequired: false, orgId: 'org-alpha' });
    await workspace.enter(shared.id);
    expect(await titles.seen(sharedCard.id)).toBe(true);
    const heldBeforeMissing = embed(sharedBoard.boardId);
    // Cached snapshot is remembered on leaving `shared`; re-entering `shared` runs `enterCachedWorkspace`,
    // where a 403/401 refusal exercises `evictForEntered`.
    await workspace.enter(own.id);
    vi.spyOn(workspace.backend, 'boards').mockRejectedValueOnce(ssoAsked('org-alpha'));
    await workspace.enter(shared.id);
    expect(workspace.entered).toBe('sso');
    expect(heldBeforeMissing.isClosed()).toBe(true);

    // Entering an ID removed from `workspace.workspaces` while coming from another workspace
    // so `leave(..., true)` does not tear down `own`, isolating `caches.dropMissingWorkspace` (m20/m20v).
    await workspace.enter(own.id);
    const heldOwn2 = embed(ownBoard.boardId);
    relist(workspace, shared.id, { ssoRequired: false });
    await workspace.enter(shared.id);
    expect(heldOwn2.isClosed()).toBe(false);
    workspace.workspaces = workspace.workspaces.filter((ws) => ws.id !== own.id);
    await workspace.enter(own.id);
    expect(workspace.entered).toBe('missing');
    expect(heldOwn2.isClosed()).toBe(true);

    // 4. Calling `workspace.load()` again on a live `Workspace` clears embedded boards & closes ReferenceTitles (m04/m05/m22).
    await workspace.load();
    const { board: liveBoard, card: liveCard } = await boardAndCard(workspace);
    const heldLive = embed(liveBoard.boardId);
    expect(await titles.seen(liveCard.id)).toBe(true);
    await workspace.load();
    expect(heldLive.isClosed()).toBe(true);
    await areForgotten(workspace, [liveCard.id]);
  });

  it('PR #164 R1: pins #stampedWorkspaces while loading, close() #latest reset, and A -> locked -> A viewer scope turn', async () => {
    const { workspace, board, info, other } = await seeded();
    const { references } = workspace.backend;

    // 1. SF5: Start `to()` while `workspace.entered !== 'ready'` so `#allowedContainers` is empty
    // and only `#stampedWorkspaces` tracks `wsA`; switch to `wsB`, read in `wsB`, and prune `wsA`.
    const titles = referenceTitles(workspace);
    titles.evictWorkspace(info.id);
    workspace.entered = 'loading';
    const to = holdNext(vi.spyOn(references, 'to'));
    const loadingTo = titles.to(uuid('c501'));
    await workspace.enter(other.id);
    await areForgotten(workspace, [uuid('b1b1')]);
    relist(workspace, info.id, { passwordRequired: true });
    workspace.pruneWorkspaces();
    const staleLoadingHit = linked('c502', 'Stale While Loading', board.boardId);
    to.answer([staleLoadingHit]);
    await loadingTo;
    workspace.info = info;
    workspace.entered = 'ready';
    await areForgotten(workspace, [staleLoadingHit.id]);

    // 2. SF5: Chaining `search()` across `close()` returns `[]` instead of pre-close `#latest`.
    const priorHit = linked('c503', 'Stale While Loading', board.boardId);
    vi.spyOn(references, 'search').mockResolvedValueOnce([priorHit]);
    expect(await titles.search('prior')).toEqual([priorHit]);
    const superseded = titles.search('superseded');
    titles.close();
    expect(await superseded).toEqual([]);

    // 3. Nit 6: `viewing.open()` returns `true` when scope is locked (`''`), and `A -> '' -> A`
    // while `viewerChunk.load()` is pending cancels the pre-lock open via `#turn`.
    const load = vi.spyOn(viewerChunk, 'load');
    const roundTrip = holdNext(load);
    renderShellHost(workspace, routerAt({ workspaceId: info.id, boardId: board.boardId }));
    flushSync();
    const enters = (entered: 'password' | 'ready'): void => {
      workspace.entered = entered;
      flushSync();
    };

    // When locked (`entered = 'password'`), `viewing.open` refuses quietly (`true`, no fetch).
    enters('password');
    expect(await openFile('roundtrip.pdf')).toBe(true);
    expect(load).not.toHaveBeenCalled();
    expect(viewing.file).toBeUndefined();

    // Unlock (`entered = 'ready'`), start `viewing.open`, then lock & unlock (`A -> '' -> A`)
    // while `viewerChunk.load()` is in flight: `#turn` cancels the pre-lock open.
    enters('ready');
    const inFlightOpen = openFile('roundtrip.pdf');
    enters('password');
    enters('ready');
    roundTrip.answer(true);
    expect(await inFlightOpen).toBe(true);
    expect(viewing.file).toBeUndefined();
  });
});
