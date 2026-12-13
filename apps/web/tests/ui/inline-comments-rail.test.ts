/**
 * Tests for `InlineCommentsStore` + `MemoryInlineComments` and `InlineCommentsRail.svelte`:
 * create/reply/edit/delete/resolve/reopen lifecycle, tab switching, bulk suggestions,
 * and responsive presentation (`docked` / `drawer` / `sheet`).
 */
import { fireEvent, render, screen } from '@testing-library/svelte';
import { describe, expect, it, vi } from 'vitest';

import InlineCommentsRail from '$lib/features/card/inline-review/InlineCommentsRail.svelte';
import { InlineCommentsStore } from '$lib/features/card/inline-review/store.svelte.ts';
import type { InlineCommentThread } from '$lib/state/inline-comments-types.ts';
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
  });
});
