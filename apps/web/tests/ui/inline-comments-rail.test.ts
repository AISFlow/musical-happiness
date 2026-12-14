/**
 * Tests for `InlineCommentsStore` + `MemoryInlineComments` and `InlineCommentsRail.svelte`:
 * create/reply/edit/delete/resolve/reopen lifecycle, tab switching, bulk suggestions,
 * and responsive presentation (`docked` / `drawer` / `sheet`).
 */
import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { INLINE_COMMENTS } from '$lib/api/contract-bounds.ts';
import { InlineReviewBridge } from '$lib/features/card/inline-review-bridge.svelte.ts';
import InlineCommentsRail from '$lib/features/card/inline-review/InlineCommentsRail.svelte';
import InlineReviewHost from '$lib/features/card/inline-review/InlineReviewHost.svelte';
import { InlineCommentsStore } from '$lib/features/card/inline-review/store.svelte.ts';
import type { InlineCommentsApi, InlineCommentThread } from '$lib/state/inline-comments-types.ts';
import { MemoryBackend } from '$lib/state/memory/backend.ts';
import { seedWorld } from '$lib/state/memory/seed.ts';

describe('InlineCommentsStore with MemoryBackend', () => {
  it('supports create, reply, author edit, resolve, reopen, and empty-thread cleanup', async () => {
    const { world, readerId } = seedWorld([]);
    const backend = new MemoryBackend(world, readerId);
    const workspaces = await backend.workspaces();
    const firstWorkspace = workspaces[0];
    if (!firstWorkspace) throw new Error('expected seeded workspace');
    const wsId = firstWorkspace.id;
    const blockId = '01930000-0000-7000-8000-00000000b099';
    const store = new InlineCommentsStore(wsId, blockId, backend.inlineComments);

    await store.load();
    expect(store.threads).toEqual([]);

    const created = await store.createThread({
      anchorQuote: 'key assumption',
      body: 'Clarify baseline metric',
    });
    if (!created) throw new Error('expected created thread');
    expect(store.openThreads).toHaveLength(1);
    expect(store.resolvedThreads).toHaveLength(0);

    const reply = await store.addReply(created.id, 'Added benchmark link');
    if (!reply) throw new Error('expected created reply');
    expect(reply.body).toBe('Added benchmark link');
    expect(store.openThreads[0]?.messages).toHaveLength(2);

    const edited = await store.editMessage(created.id, reply.id, 'Added verified benchmark');
    expect(edited?.body).toBe('Added verified benchmark');
    expect(edited?.editedAt).not.toBeNull();

    await store.resolve(created.id);
    expect(store.openThreads).toHaveLength(0);
    expect(store.resolvedThreads).toHaveLength(1);

    await store.reopen(created.id);
    expect(store.openThreads).toHaveLength(1);

    await store.deleteMessage(created.id, reply.id);
    expect(store.openThreads[0]?.messages).toHaveLength(1);

    const firstMsg = created.messages[0];
    if (!firstMsg) throw new Error('expected initial message');
    await store.deleteMessage(created.id, firstMsg.id);
    expect(store.threads).toEqual([]);

    store.dispose();
  });
});

describe('InlineCommentsRail component', () => {
  const sampleOpen: InlineCommentThread = {
    id: '01930000-0000-7000-8000-00000000e010',
    workspaceId: '01930000-0000-7000-8000-00000000w001',
    containerId: '01930000-0000-7000-8000-00000000a001',
    blockId: '01930000-0000-7000-8000-00000000b001',
    anchorQuote: 'target phrase',
    status: 'open',
    createdBy: '01930000-0000-7000-8000-00000000c001',
    resolvedBy: null,
    resolvedAt: null,
    createdAt: 1_700_000_000_000,
    updatedAt: 1_700_000_000_000,
    messages: [
      {
        id: '01930000-0000-7000-8000-00000000m001',
        threadId: '01930000-0000-7000-8000-00000000e010',
        authorId: '01930000-0000-7000-8000-00000000c001',
        body: 'Needs citation',
        canEdit: true,
        canDelete: true,
        editedAt: null,
        createdAt: 1_700_000_000_000,
      },
    ],
  };

  it('renders open threads, composer, resolve button, and suggestions tab with bulk actions', async () => {
    const onSubmitNewThread = vi.fn(async () => true);
    const onResolveThread = vi.fn(async () => undefined);
    const onAcceptAllSuggestions = vi.fn();
    const onTabChange = vi.fn();

    const { rerender } = render(InlineCommentsRail, {
      props: {
        presentation: 'docked',
        open: true,
        tab: 'open',
        openThreads: [sampleOpen],
        resolvedThreads: [],
        suggestions: [
          {
            id: '01930000-0000-7000-8000-00000000d001',
            kind: 'replace',
            authorId: '01930000-0000-7000-8000-00000000c001',
            createdAt: '2026-12-09T00:00:00.000Z',
            deletedText: 'old',
            insertedText: 'new',
            from: 1,
            to: 7,
          },
        ],
        activeThreadId: undefined,
        activeSuggestionId: undefined,
        pendingSelection: { from: 1, to: 10, quote: 'selected text' },
        loading: false,
        failed: false,
        busy: false,
        error: undefined,
        canComment: true,
        canEdit: true,
        canAdmin: false,
        currentUserId: '01930000-0000-7000-8000-00000000c001',
        resolveUser: () => 'Alice',
        onTabChange,
        onClose: vi.fn(),
        onRetry: vi.fn(),
        onSubmitNewThread,
        onCancelNewThread: vi.fn(),
        onSelectThread: vi.fn(),
        onReplyThread: vi.fn(async () => true),
        onEditMessage: vi.fn(async () => true),
        onDeleteMessage: vi.fn(async () => true),
        onResolveThread,
        onReopenThread: vi.fn(async () => undefined),
        onSelectSuggestion: vi.fn(),
        onAcceptSuggestion: vi.fn(),
        onRejectSuggestion: vi.fn(),
        onAcceptAllSuggestions,
        onRejectAllSuggestions: vi.fn(),
      },
    });

    expect(screen.getByTestId('inline-comments-rail').dataset.presentation).toBe('docked');
    expect(screen.getByText('Needs citation')).toBeTruthy();

    await fireEvent.input(screen.getByTestId('inline-comment-composer-input'), {
      target: { value: 'Fresh inline feedback' },
    });
    await fireEvent.submit(screen.getByTestId('inline-comment-composer'));
    expect(onSubmitNewThread).toHaveBeenCalledWith('Fresh inline feedback');

    await fireEvent.click(screen.getByTestId('inline-thread-resolve'));
    expect(onResolveThread).toHaveBeenCalledWith(sampleOpen.id);

    await rerender({
      presentation: 'sheet',
      open: true,
      tab: 'suggestions',
      pendingSelection: undefined,
    });
    expect(screen.getByTestId('inline-comments-rail').dataset.presentation).toBe('sheet');
    await fireEvent.click(screen.getByTestId('suggestions-accept-all'));
    expect(onAcceptAllSuggestions).toHaveBeenCalledTimes(1);
    cleanup();
  });

  it('trusts per-message server canEdit/canDelete flags and enforces contract bodyMaxChars', async () => {
    const baseMessage = sampleOpen.messages[0];
    if (!baseMessage) throw new Error('expected sample message');
    const thread: InlineCommentThread = {
      ...sampleOpen,
      messages: [
        {
          ...baseMessage,
          id: '01930000-0000-7000-8000-00000000m010',
          authorId: '01930000-0000-7000-8000-00000000c001',
          body: 'Author locked by server',
          canEdit: false,
          canDelete: false,
        },
        {
          ...baseMessage,
          id: '01930000-0000-7000-8000-00000000m011',
          authorId: '01930000-0000-7000-8000-00000000c999',
          body: 'Server granted delete',
          canEdit: true,
          canDelete: true,
        },
      ],
    };
    const { rerender } = render(InlineCommentsRail, {
      props: {
        presentation: 'docked',
        open: true,
        tab: 'open',
        openThreads: [thread],
        resolvedThreads: [],
        suggestions: [],
        activeThreadId: undefined,
        activeSuggestionId: undefined,
        pendingSelection: { from: 1, to: 10, quote: 'selected text' },
        loading: false,
        failed: false,
        busy: false,
        error: undefined,
        canComment: true,
        canEdit: true,
        canAdmin: false,
        currentUserId: '01930000-0000-7000-8000-00000000c001',
        resolveUser: () => 'Alice',
        onTabChange: vi.fn(),
        onClose: vi.fn(),
        onRetry: vi.fn(),
        onSubmitNewThread: vi.fn(async () => true),
        onCancelNewThread: vi.fn(),
        onSelectThread: vi.fn(),
        onReplyThread: vi.fn(async () => true),
        onEditMessage: vi.fn(async () => true),
        onDeleteMessage: vi.fn(async () => true),
        onResolveThread: vi.fn(async () => undefined),
        onReopenThread: vi.fn(async () => undefined),
        onSelectSuggestion: vi.fn(),
        onAcceptSuggestion: vi.fn(),
        onRejectSuggestion: vi.fn(),
        onAcceptAllSuggestions: vi.fn(),
        onRejectAllSuggestions: vi.fn(),
      },
    });

    // Only message #2 (server canEdit/canDelete = true) gets Edit/Delete buttons,
    // even though currentUserId is message #1's author and canAdmin is false.
    expect(screen.getAllByRole('button', { name: 'Edit' })).toHaveLength(1);
    expect(screen.getAllByRole('button', { name: 'Delete' })).toHaveLength(1);
    const max = String(INLINE_COMMENTS.bodyMaxChars);
    expect(screen.getByTestId('inline-comment-composer-input')).toHaveAttribute('maxlength', max);
    expect(screen.getByTestId('inline-thread-reply-input')).toHaveAttribute('maxlength', max);
    await fireEvent.click(screen.getByRole('button', { name: 'Edit' }));
    expect(screen.getByTestId('inline-message-edit-input')).toHaveAttribute('maxlength', max);

    // Clamping live container permissions to read-only hides Edit/Delete even if stale flags are true.
    await rerender({ canComment: false, canEdit: false, canAdmin: false });
    expect(screen.queryByRole('button', { name: 'Edit' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Delete' })).toBeNull();
    expect(screen.queryByTestId('inline-message-edit-input')).toBeNull();

    // Moderation right (`canAdmin`) keeps Delete while still hiding Edit when `canComment` is false.
    await rerender({ canComment: false, canEdit: false, canAdmin: true });
    expect(screen.queryByRole('button', { name: 'Edit' })).toBeNull();
    expect(screen.getAllByRole('button', { name: 'Delete' })).toHaveLength(1);
    cleanup();
  });

  it('reloads inline threads in InlineReviewHost when canComment or canAdmin is promoted so server flags update immediately', async () => {
    const baseMessage = sampleOpen.messages[0];
    if (!baseMessage) throw new Error('expected sample message');
    let serverCanEdit = false;
    let serverCanDelete = false;
    const list = vi.fn(async (): Promise<InlineCommentThread[]> => [
      {
        ...sampleOpen,
        messages: [
          {
            ...baseMessage,
            canEdit: serverCanEdit,
            canDelete: serverCanDelete,
          },
        ],
      },
    ]);
    const api: InlineCommentsApi = {
      list,
      createThread: vi.fn(),
      addMessage: vi.fn(),
      patchMessage: vi.fn(),
      deleteMessage: vi.fn(),
      resolveThread: vi.fn(),
      reopenThread: vi.fn(),
    };

    const { rerender } = render(InlineReviewHost, {
      props: {
        workspaceId: sampleOpen.workspaceId,
        blockId: sampleOpen.blockId,
        loadApi: () => Promise.resolve(api),
        editor: undefined,
        bridge: new InlineReviewBridge(),
        of: 'card',
        canEdit: false,
        canComment: false,
        canAdmin: false,
        currentUserId: sampleOpen.createdBy ?? undefined,
        resolveUser: () => 'Alice',
        watch: undefined,
      },
    });

    await vi.waitFor(() => {
      expect(list).toHaveBeenCalledTimes(1);
    });
    await fireEvent.click(screen.getByTestId('inline-review-toggle'));
    expect(await screen.findByText('Needs citation')).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Edit' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Delete' })).toBeNull();

    // Promoting `canComment: false -> true` triggers a fresh load and reveals updated server flags.
    serverCanEdit = true;
    serverCanDelete = true;
    await rerender({ canComment: true });
    await vi.waitFor(() => {
      expect(list).toHaveBeenCalledTimes(2);
    });
    expect(await screen.findByRole('button', { name: 'Edit' })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Delete' })).toBeInTheDocument();

    // Demoting `canComment: true -> false` clears rights, then promoting `canAdmin: false -> true`
    // triggers another fresh load so moderation delete updates immediately.
    serverCanEdit = false;
    serverCanDelete = false;
    await rerender({ canComment: false, canAdmin: false });
    await vi.waitFor(() => {
      expect(list).toHaveBeenCalledTimes(3);
    });
    expect(screen.queryByRole('button', { name: 'Edit' })).toBeNull();
    expect(screen.queryByRole('button', { name: 'Delete' })).toBeNull();

    serverCanEdit = false;
    serverCanDelete = true;
    await rerender({ canComment: false, canAdmin: true });
    await vi.waitFor(() => {
      expect(list).toHaveBeenCalledTimes(4);
    });
    expect(await screen.findByRole('button', { name: 'Delete' })).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Edit' })).toBeNull();
    cleanup();
  });
});

afterEach(cleanup);
