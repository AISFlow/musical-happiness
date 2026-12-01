/**
 * Blue-team regression tests covering session/lock/route isolation of overlays,
 * cross-account state cleanup, OIDC navigation scheme validation, and editor
 * link mark schema invariants.
 */
import type { Editor } from '@tiptap/core';
import { TextSelection } from '@tiptap/pm/state';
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
import BodyEditor from '$lib/editor/BodyEditor.svelte';
import { validateDoc } from '$lib/editor/schema.ts';
import CommentComposer from '$lib/features/card/CommentComposer.svelte';
import { draftOf, keepDraft } from '$lib/features/card/comment-drafts.ts';
import { keepsCopiesIn, noteCopyOut } from '$lib/state/copy-out.svelte.ts';
import {
  BackendError,
  chooseTimeZone,
  embeddedBoards,
  followsDeviceTimeZone,
  isOpen,
  isOwnSpace,
  newDiary,
  noteMembership,
  readerOf,
  referenceTitles,
  TodayHubStore,
  type Account,
  type LinkedBlock,
} from '$lib/state/index.ts';
import { safeOidcAuthorizationUrl } from '$lib/state/oidc.ts';

import { doc, paragraph, text } from '../../support/body-docs.ts';
import { loadTemplates, openFirstBoard, settle, setup } from '../../state/support.ts';

Range.prototype.getClientRects = function getClientRects() {
  return [] as unknown as DOMRectList;
};
Range.prototype.getBoundingClientRect = function getBoundingClientRect() {
  return new DOMRect();
};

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
    let resolveChunk: (loaded: boolean) => void = () => undefined;
    vi.spyOn(viewerChunk, 'load').mockImplementation(
      () =>
        new Promise<boolean>((resolve) => {
          resolveChunk = resolve;
        }),
    );

    const opening = viewing.open(
      {
        name: 'secret.pdf',
        size: 16,
        read: () => Promise.resolve(new Blob(['%PDF-1.4'])),
      },
      () => null,
    );
    viewing.forget();
    resolveChunk(true);
    await opening;
    expect(viewing.file).toBeUndefined();
  });

  it('drops an open file in WorkspaceShellHost when the workspace locks or leaves the container', async () => {
    const { workspace, board } = await openFirstBoard(setup(await loadTemplates()));
    const wsId = workspace.info?.id ?? '';
    const viewId = board.orderedViews[0]?.id ?? '';
    const router = new Router('');
    router.go({ workspaceId: wsId, boardId: board.boardId, viewId }, { replace: true });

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

    vi.spyOn(viewerChunk, 'load').mockResolvedValue(true);
    await viewing.open(
      {
        name: 'personal-notes.pdf',
        size: 16,
        read: () => Promise.resolve(new Blob(['%PDF-1.4'])),
      },
      () => null,
    );
    expect(viewing.file?.name).toBe('personal-notes.pdf');

    // Navigating away from the board drops the open file immediately.
    flushSync(() => {
      router.go({ todayHub: true });
    });
    expect(viewing.file).toBeUndefined();

    // Opening on the board again and then hitting a password lock also drops the file.
    flushSync(() => {
      router.go({ workspaceId: wsId, boardId: board.boardId, viewId });
    });
    await viewing.open(
      {
        name: 'locked.pdf',
        size: 16,
        read: () => Promise.resolve(new Blob(['%PDF-1.4'])),
      },
      () => null,
    );
    expect(viewing.file?.name).toBe('locked.pdf');

    flushSync(() => {
      workspace.entered = 'password';
    });
    expect(viewing.file).toBeUndefined();
  });
});

describe('search and embedded card dialog isolation on workspace lock', () => {
  it('closes SearchDialog and purges diary hits when Personal Space locks', async () => {
    const { workspace } = await openFirstBoard(setup(await loadTemplates()));
    if (!workspace.info) throw new Error('missing workspace info');
    workspace.info = { ...workspace.info, kind: 'personal' };
    vi.spyOn(workspace.backend.search, 'enabled').mockResolvedValue(true);
    vi.spyOn(workspace.backend.search, 'find').mockResolvedValue([
      {
        kind: 'entry',
        id: '01930000-0000-7000-8000-000000000901',
        containerId: '01930000-0000-7000-8000-000000000902',
        containerKind: 'diary',
        containerTitle: 'Private Diary',
        title: '2026-11-30',
        snippet: [{ text: 'Strictly personal reflection', matched: false }],
      },
    ]);

    const router = new Router('');
    render(WorkspaceSearch, { workspace, router });
    const trigger = await screen.findByTestId('open-search');
    await fireEvent.click(trigger);

    const field = await screen.findByTestId('search-field');
    await fireEvent.input(field, { target: { value: 'personal' } });
    expect(await screen.findByText(/Strictly personal reflection/)).toBeInTheDocument();

    flushSync(() => {
      workspace.entered = 'password';
      workspace.info = undefined;
    });

    await waitFor(() => {
      expect(screen.queryByTestId('search-dialog')).toBeNull();
    });
    expect(document.body.textContent).not.toContain('Strictly personal reflection');
  });

  it('closes an open embedded card dialog and releases its board when the workspace locks', async () => {
    const { workspace, board } = await openFirstBoard(setup(await loadTemplates()));
    const wsId = workspace.info?.id ?? '';
    const view = board.orderedViews[0];
    const card = board.realCards[0];
    if (!view || !card) throw new Error('missing seed view or card');

    const router = new Router('');
    router.go({ workspaceId: wsId, boardId: board.boardId, viewId: view.id }, { replace: true });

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
    expect(await screen.findByTestId('card-dialog')).toBeInTheDocument();

    flushSync(() => {
      workspace.entered = 'password';
      workspace.info = undefined;
    });

    await waitFor(() => {
      expect(screen.queryByTestId('card-dialog')).toBeNull();
    });
    unmountView?.();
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
    const viewA = render(CommentComposer, {
      board: { workspace },
      card: { addComment: () => Promise.resolve(true) },
      draftKey: 'shared-card-id',
    });
    const fieldA = viewA.getByTestId('comment-field') as HTMLTextAreaElement;
    await fireEvent.input(fieldA, { target: { value: 'Draft from first user' } });
    expect(draftOf(`${firstUserId}:shared-card-id`)).toBe('Draft from first user');
    viewA.unmount();

    if (workspace.me)
      workspace.me = { ...workspace.me, id: '01930000-0000-7000-8000-000000000777' };
    const viewB = render(CommentComposer, {
      board: { workspace },
      card: { addComment: () => Promise.resolve(true) },
      draftKey: 'shared-card-id',
    });
    const fieldB = viewB.getByTestId('comment-field') as HTMLTextAreaElement;
    expect(fieldB.value).toBe('');
  });

  it('allows http(s) and same-origin OIDC redirect URLs while rejecting dangerous schemes', async () => {
    expect(safeOidcAuthorizationUrl('https://idp.example.com/authorize?state=1')).toBe(
      'https://idp.example.com/authorize?state=1',
    );
    expect(safeOidcAuthorizationUrl('http://127.0.0.1:8080/authorize')).toBe(
      'http://127.0.0.1:8080/authorize',
    );
    expect(safeOidcAuthorizationUrl('/api/v1/auth/oidc/mock')).toBe('/api/v1/auth/oidc/mock');

    expect(() => safeOidcAuthorizationUrl('javascript:alert(1)')).toThrow();
    expect(() => safeOidcAuthorizationUrl('  JaVaScRiPt:alert(1)  ')).toThrow();
    expect(() => safeOidcAuthorizationUrl('data:text/html,<script>alert(1)</script>')).toThrow();
    expect(() => safeOidcAuthorizationUrl('//evil.example.com/phish')).toThrow();
    expect(() => safeOidcAuthorizationUrl('/\\evil.example.com')).toThrow();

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

describe('editor link mark parity with schema.ts', () => {
  function editorIn(container: HTMLElement): Editor {
    const root = container.querySelector<HTMLElement & { editor?: Editor }>('.ProseMirror');
    if (!root?.editor) throw new Error('no editor in the component');
    return root.editor;
  }

  it('refuses disallowed schemes on linkOnPaste and overlong auto-prefixed bare domains', () => {
    const { container } = render(BodyEditor, { doc: doc(paragraph(text('Download archive'))) });
    const editor = editorIn(container);

    // Select "Download" and paste an ftp:// URL: pasteHandler must not apply a schema-invalid link mark.
    editor.view.dispatch(
      editor.state.tr.setSelection(TextSelection.create(editor.state.doc, 1, 9)),
    );
    const pasteEvent = new Event('paste', { bubbles: true, cancelable: true });
    Object.defineProperty(pasteEvent, 'clipboardData', {
      value: {
        getData: (type: string) => (type === 'text/plain' ? 'ftp://files.example.com/a.zip' : ''),
        files: [],
        types: ['text/plain'],
      },
    });
    editor.view.dom.dispatchEvent(pasteEvent);
    expect(validateDoc(editor.getJSON())).toEqual([]);

    // Typing a 2045-character bare domain whose `https://` prefix exceeds 2048 characters must not autolink.
    const overlongHost = `${'a'.repeat(2041)}.com `;
    editor.commands.setContent(doc(paragraph(text('x'))));
    editor.commands.insertContent(overlongHost);
    expect(validateDoc(editor.getJSON())).toEqual([]);
  });
});

describe('workspace session access-loss wiring, reference-title epochs, and TodayHub diary refusal (M1, S1-S4)', () => {
  it('preserves running uploads and embedded boards on routine evictWorkspace, and tears them down on lock (M1, S4)', async () => {
    const made = await openFirstBoard(setup(await loadTemplates()));
    const { workspace, board } = made;
    const wsId = workspace.info?.id ?? '';
    if (!workspace.info) throw new Error('missing workspace info');
    workspace.info = { ...workspace.info, kind: 'personal' };
    workspace.workspaces = workspace.workspaces.map((one) =>
      one.id === wsId ? { ...one, kind: 'personal' } : one,
    );

    const card = board.realCards[0];
    if (!card) throw new Error('missing seed card');

    let uploadSignal: AbortSignal | undefined;
    let rejectUpload: (error: unknown) => void = () => undefined;
    const uploading = workspace.transfers.upload({
      file: new File(['payload'], 'routine-admin.pdf'),
      send: ({ signal }) => {
        uploadSignal = signal;
        return new Promise<string>((_resolve, reject) => {
          rejectUpload = reject;
        });
      },
    });

    const held = embeddedBoards(workspace).hold(board.boardId);
    for (let i = 0; i < 20 && held.store.status !== 'ready'; i += 1) await settle();
    const titles = referenceTitles(workspace);
    expect(await titles.seen(card.id)).toBe(true);
    expect(titles.of(card.id)?.title).toBe(card.title);

    // M1: Routine admin cache invalidation must NOT abort uploads or drop live embedded boards.
    workspace.evictWorkspace(wsId);
    expect(workspace.entered).toBe('ready');
    expect(uploadSignal?.aborted).toBe(false);
    expect(workspace.transfers.list.map((one) => one.name)).toEqual(['routine-admin.pdf']);
    expect(held.store.isClosed()).toBe(false);
    expect(titles.of(card.id)?.title).toBe(card.title);

    // S4: Password lock (`ends()`) aborts the workspace's uploads, closes embedded boards, and purges titles.
    const ended = workspace.ends(new BackendError(401, { reason: 'password_sign_in_required' }));
    expect(ended).toBe(true);
    expect(workspace.entered).toBe('password');
    expect(uploadSignal?.aborted).toBe(true);
    expect(workspace.transfers.list).toEqual([]);
    expect(held.store.isClosed()).toBe(true);
    expect(embeddedBoards(workspace).boardIds).toEqual([]);

    const resolveSpy = vi.spyOn(workspace.backend.references, 'resolve');
    expect(titles.of(card.id)).toBeUndefined();
    await settle();
    expect(resolveSpy).toHaveBeenCalled();

    rejectUpload(new BackendError(0, { detail: 'aborted' }));
    await uploading.done;
  });

  it('discards in-flight ReferenceTitles reads that settle after evictWorkspace or close (S2)', async () => {
    const { workspace, board } = await openFirstBoard(setup(await loadTemplates()));
    const wsId = workspace.info?.id ?? '';
    const card = board.realCards[0];
    if (!card) throw new Error('missing seed card');

    const titles = referenceTitles(workspace);
    let resolveInFlight: (blocks: LinkedBlock[]) => void = () => undefined;
    const resolveSpy = vi.spyOn(workspace.backend.references, 'resolve').mockImplementationOnce(
      () =>
        new Promise<LinkedBlock[]>((resolve) => {
          resolveInFlight = resolve;
        }),
    );

    expect(titles.of(card.id)).toBeUndefined();
    await Promise.resolve();
    expect(resolveSpy).toHaveBeenCalledTimes(1);

    // Evict workspace before the in-flight resolve settles.
    titles.evictWorkspace(wsId);
    resolveInFlight([
      {
        id: card.id,
        kind: 'card',
        title: 'Stale Purged Secret',
        icon: '',
        containerId: board.boardId,
        containerKind: 'board',
      },
    ]);
    await settle();

    // Asking again must NOT return the stale purged title; it must issue a fresh resolve.
    resolveSpy.mockResolvedValueOnce([]);
    expect(titles.of(card.id)).toBeUndefined();
    await settle();
    expect(resolveSpy).toHaveBeenCalledTimes(2);

    // Same guarantee across `titles.close()`.
    const secondCard = board.realCards[1] ?? card;
    let resolveBeforeClose: (blocks: LinkedBlock[]) => void = () => undefined;
    resolveSpy.mockImplementationOnce(
      () =>
        new Promise<LinkedBlock[]>((resolve) => {
          resolveBeforeClose = resolve;
        }),
    );
    expect(titles.of(secondCard.id)).toBeUndefined();
    await Promise.resolve();
    expect(resolveSpy).toHaveBeenCalledTimes(3);

    titles.close();
    resolveBeforeClose([
      {
        id: secondCard.id,
        kind: 'card',
        title: 'Stale Closed Secret',
        icon: '',
        containerId: board.boardId,
        containerKind: 'board',
      },
    ]);
    await settle();

    resolveSpy.mockResolvedValueOnce([]);
    expect(titles.of(secondCard.id)).toBeUndefined();
    await settle();
    expect(resolveSpy).toHaveBeenCalledTimes(4);
  });

  it('prunes ReferenceTitles, EmbeddedBoards, and Transfers on pruneWorkspaces and pruneContainers, and cleans up on close (S3, S4)', async () => {
    const made = await openFirstBoard(setup(await loadTemplates()));
    const { workspace, board } = made;
    const wsId = workspace.info?.id ?? '';
    const card = board.realCards[0];
    if (!card || !workspace.me) throw new Error('missing seed card or user');

    const held = embeddedBoards(workspace).hold(board.boardId);
    for (let i = 0; i < 20 && held.store.status !== 'ready'; i += 1) await settle();
    const titles = referenceTitles(workspace);
    expect(await titles.seen(card.id)).toBe(true);
    expect(titles.of(card.id)?.title).toBe(card.title);

    // Container disappearance during workspace re-entry (`pruneContainers` wiring) prunes EmbeddedBoards and ReferenceTitles.
    vi.spyOn(workspace.backend, 'boards').mockResolvedValueOnce([]);
    await workspace.enter(wsId, true);
    expect(held.store.isClosed()).toBe(true);
    expect(titles.of(card.id)).toBeNull();

    // Re-seed embedded board, title, upload, membership, and manual time-zone choice, then pruneWorkspaces.
    const heldAgain = embeddedBoards(workspace).hold(board.boardId);
    for (let i = 0; i < 20 && heldAgain.store.status !== 'ready'; i += 1) await settle();
    titles.evictWorkspace(wsId);
    expect(await titles.seen(card.id)).toBe(true);
    expect(titles.of(card.id)?.title).toBe(card.title);

    let prunedSignal: AbortSignal | undefined;
    let rejectPruned: (error: unknown) => void = () => undefined;
    const prunedUpload = workspace.transfers.upload({
      file: new File(['abc'], 'pruned.txt'),
      send: ({ signal }) => {
        prunedSignal = signal;
        return new Promise<string>((_resolve, reject) => {
          rejectPruned = reject;
        });
      },
    });

    workspace.workspaces = workspace.workspaces.map((one) =>
      one.id === wsId ? { ...one, ssoRequired: true, orgId: 'org-locked' } : one,
    );
    workspace.pruneWorkspaces();

    expect(prunedSignal?.aborted).toBe(true);
    expect(workspace.transfers.list).toEqual([]);
    expect(heldAgain.store.isClosed()).toBe(true);
    const resolveAfterPrune = vi
      .spyOn(workspace.backend.references, 'resolve')
      .mockResolvedValueOnce([]);
    expect(titles.of(card.id)).toBeUndefined();
    await settle();
    expect(resolveAfterPrune).toHaveBeenCalledTimes(1);
    rejectPruned(new BackendError(0, { detail: 'aborted' }));
    await prunedUpload.done;

    // `workspace.close()` clears transfers, ReferenceTitles, memberships, and time-zone-sync state.
    noteMembership(workspace, board.boardId, [
      { containerId: board.boardId, userId: workspace.me.id, role: 'editor', synthetic: false },
    ]);
    expect(readerOf(workspace).memberOf.has(board.boardId)).toBe(true);
    await chooseTimeZone(workspace, 'Europe/Oslo');
    expect(followsDeviceTimeZone(workspace)).toBe(false);

    let closedSignal: AbortSignal | undefined;
    let rejectClosed: (error: unknown) => void = () => undefined;
    const closedUpload = workspace.transfers.upload({
      file: new File(['xyz'], 'closing.txt'),
      send: ({ signal }) => {
        closedSignal = signal;
        return new Promise<string>((_resolve, reject) => {
          rejectClosed = reject;
        });
      },
    });

    workspace.close();
    expect(closedSignal?.aborted).toBe(true);
    expect(workspace.transfers.list).toEqual([]);
    expect(readerOf(workspace).memberOf.size).toBe(0);
    workspace.settings = { ...workspace.settings, timeZone: 'auto' };
    expect(followsDeviceTimeZone(workspace)).toBe(true);
    rejectClosed(new BackendError(0, { detail: 'aborted' }));
    await closedUpload.done;
  });

  it('clears cached TodayHubStore diaries on 401/403 access refusal while keeping them on transient 500 (S1)', async () => {
    const made = await openFirstBoard(setup(await loadTemplates()));
    const { workspace } = made;
    const own = workspace.workspaces.find(isOwnSpace);
    if (!own || !workspace.backend.diary)
      throw new Error('missing personal space or diary backend');

    await workspace.enter(own.id);
    const createdDiary = await newDiary(workspace, 'Morning Pages');
    if (!createdDiary) throw new Error('failed to create diary');
    // Switch to shared workspace so TodayHubStore reads diaries via `diary.diaries(own.id)`.
    const shared = workspace.workspaces.find((ws) => !isOwnSpace(ws));
    if (shared) await workspace.enter(shared.id);

    const hub = new TodayHubStore(workspace);
    await hub.load();
    expect(hub.diaries.map((d) => d.title)).toEqual(['Morning Pages']);

    // Transient 500 preserves previously loaded diaries.
    vi.spyOn(workspace.backend.diary, 'diaries').mockRejectedValueOnce(new BackendError(500));
    await hub.load();
    expect(hub.diaries.map((d) => d.title)).toEqual(['Morning Pages']);

    // 401 `password_sign_in_required` clears diaries immediately and marks Personal Space locked.
    vi.spyOn(workspace.backend.diary, 'diaries').mockRejectedValueOnce(
      new BackendError(401, { reason: 'password_sign_in_required' }),
    );
    await hub.load();
    expect(hub.diaries).toEqual([]);
    expect(workspace.workspaces.find((ws) => ws.id === own.id)?.passwordRequired).toBe(true);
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
      } as unknown as Account,
      hangul: () => Promise.resolve(true),
    });

    vi.spyOn(viewerChunk, 'load').mockResolvedValue(true);
    await viewing.open(
      {
        name: 'session-file.pdf',
        size: 16,
        read: () => Promise.resolve(new Blob(['%PDF-1.4'])),
      },
      () => null,
    );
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
