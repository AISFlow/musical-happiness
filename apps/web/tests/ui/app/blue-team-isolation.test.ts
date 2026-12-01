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
import { embeddedBoards, isOpen, type Account } from '$lib/state/index.ts';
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
