/**
 * Blue-team regression tests covering session/lock/route isolation of overlays,
 * cross-account state cleanup, and OIDC navigation scheme validation. The probes
 * of access lost are in `blue-team-access-loss.test.ts`.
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
import { askToWriteToday, takeWriteToday } from '../../../src/app/write-today.ts';
import { viewerChunk } from '$lib/components/file-viewer/chunk.svelte.ts';
import { viewing } from '$lib/components/file-viewer/viewing.svelte.ts';
import CommentComposer from '$lib/features/card/CommentComposer.svelte';
import { draftOf, keepDraft } from '$lib/features/card/comment-drafts.ts';
import { keepsCopiesIn, noteCopyOut } from '$lib/state/copy-out.svelte.ts';
import { BackendError, type Account } from '$lib/state/backend.ts';
import { embeddedBoards } from '$lib/state/embedded-board.svelte.ts';
import { noteMembership, readerOf } from '$lib/state/memberships.svelte.ts';
import { referenceTitles } from '$lib/state/reference-titles.svelte.ts';
import { chooseTimeZone, followsDeviceTimeZone } from '$lib/state/time-zone-sync.svelte.ts';
import { safeOidcAuthorizationUrl } from '$lib/state/oidc.ts';
import { VIEW_READER } from '$lib/state/view-looks.ts';

import { openFirstBoard, settle, setup } from '../../state/support.ts';
import { held, holdNext } from '../../support/held.ts';
import {
  seeded,
  startUpload,
  holdEmbedded,
  passwordAsked,
  relist,
  lock,
  areForgotten,
  uuid,
  linked,
  openFile,
  routerAt,
  renderShellHost,
  leaves,
  arrives,
  hubWithDiary,
} from './blue-team.support.ts';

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

  /** The app with no session, or with one that is over: `read` says so once `answer` comes. */
  const openSignedOut = (answer: Promise<never>, read: 'me' | 'users' = 'me') => {
    const made = setup();
    const reads = vi.spyOn(made.backend, read).mockReturnValue(answer);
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
    render(App, { router: new Router('') });
    return reads;
  };
  const noSession = () => new BackendError(401, { reason: 'unauthenticated' });

  it('runs forgetUnscoped() and viewing.forget() when App transitions to signedOut on 401 (S4)', async () => {
    vi.spyOn(viewerChunk, 'load').mockResolvedValue(true);
    await openFile('session-file.pdf');
    keepDraft('user-1:card-9', 'Confidential draft');
    noteCopyOut('org-9', false, 'refused');
    askToWriteToday('diary-9', Date.now());
    localStorage.setItem(VIEW_READER, 'of-the-session-before');

    openSignedOut(Promise.reject(noSession()));
    await waitFor(() => {
      expect(draftOf('user-1:card-9')).toBe('');
      expect(viewing.file).toBeUndefined();
    });
    expect(keepsCopiesIn('org-9')).toBe(false);
    expect(takeWriteToday('diary-9', Date.now())).toBe(false);
    expect(localStorage.getItem(VIEW_READER)).toBeNull();
  });

  it.each([
    ['no account', 'me'],
    ['the account of a session that is over', 'users'],
  ] as const)(
    'leaves who has signed in in another tab since, on a late 401 (%s)',
    async (_, read) => {
      const look = 'fvoci:view:newer:sidebar-folds:w';
      const late = held<never>();
      const reads = openSignedOut(late.promise, read);
      await waitFor(() => {
        expect(reads).toHaveBeenCalled();
      });
      keepDraft('user-1:card-9', 'Confidential draft');
      const tell = (newValue: string | null): void => {
        const told = { key: VIEW_READER, newValue, storageArea: localStorage };
        window.dispatchEvent(new StorageEvent('storage', told));
      };
      localStorage.setItem(VIEW_READER, 'newer');
      localStorage.setItem(look, '1');
      tell('newer');
      late.refuse(noSession());
      await waitFor(() => {
        expect(draftOf('user-1:card-9')).toBe('');
      });
      expect([VIEW_READER, look].map((key) => localStorage.getItem(key))).toEqual(['newer', '1']);
      localStorage.clear();
      tell(null);
    },
  );
});
