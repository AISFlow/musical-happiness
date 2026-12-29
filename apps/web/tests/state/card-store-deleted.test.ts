/**
 * A card deleted and brought back while it is open, by the reader and by
 * somebody else, and who may change and delete a comment. The open card, its
 * comments and attachments are in `card-store.test.ts`.
 */
import { describe, expect, it, vi } from 'vitest';

import { BackendError } from '$lib/state/backend.ts';

import { openFirstBoard, settle, text } from './support.ts';

/** Alpha opened, once `before` has had the board (the room is asked for as the card is opened). */
async function openAlpha(before?: (made: Awaited<ReturnType<typeof openFirstBoard>>) => void) {
  const made = await openFirstBoard();
  const alpha = made.board.realCards.find((card) => card.title === 'Alpha');
  if (!alpha) throw new Error('no card');
  before?.(made);
  const card = await made.board.showCard(alpha.id);
  return { ...made, card, cardId: alpha.id };
}

describe('deleted and brought back', () => {
  it('an open card deleted by somebody else is missing, and is there again once restored', async () => {
    const { card, other, board, cardId } = await openAlpha();
    await other.batchDeleteCards(board.boardId, [cardId]);
    await settle();
    expect(card.missing).toBe(true);
    await other.batchRestoreCards(board.boardId, [cardId]);
    await settle();
    await vi.waitFor(() => {
      expect(card.missing).toBe(false);
    });
    expect(card.summary?.title).toBe('Alpha');
  });

  it('restores deleted cards atomically without rereading all board cards, and keeps failed undo retryable', async () => {
    const { board, workspace, backend, cardId } = await openAlpha();
    const cardsSpy = vi.spyOn(backend, 'cards');
    await board.deleteCards([cardId]);
    vi.spyOn(backend, 'batchRestoreCards').mockRejectedValueOnce(
      new BackendError(500, { detail: 'down' }),
    );
    await workspace.undoLast();
    expect(workspace.problems).toHaveLength(1);
    expect(workspace.undo.canUndo).toBe(true);
    await workspace.undoLast();
    expect(workspace.undo.canUndo).toBe(false);
    expect(cardsSpy).not.toHaveBeenCalled();
    expect(board.card(cardId)?.title).toBe('Alpha');
  });

  it('undo of a card made goes on when somebody else deleted it first', async () => {
    const { board, workspace, other } = await openAlpha();
    const made = await board.createCard({ title: 'Brief', fields: {} } as never);
    if (!made) throw new Error('not made');
    await other.batchDeleteCards(board.boardId, [made.id]);
    await settle();
    await workspace.undoLast();
    expect(workspace.problems).toHaveLength(0);
    expect(board.card(made.id)).toBeUndefined();
  });

  it('shows a deleted comment again on card.refresh() when it was restored while offline', async () => {
    const { card, backend, board, cardId } = await openAlpha();
    const body = {
      type: 'doc',
      content: [{ type: 'paragraph', content: [{ type: 'text', text: 'Restored note' }] }],
    };
    const created = await backend.createComment(board.boardId, cardId, body);
    card.receive(created);
    expect(card.comments.map((c) => c.id)).toContain(created.id);

    // Simulate comment deletion recorded locally, then restored on the backend without live echo.
    card.forget([created.id]);
    expect(card.comments.map((c) => c.id)).not.toContain(created.id);

    await card.refresh();
    expect(card.comments.map((c) => c.id)).toContain(created.id);
  });

  it('updates body and board card summary on refresh() when idle, without clobbering an active Yjs room doc', async () => {
    const { card, backend, board, cardId } = await openAlpha();
    const initial = await backend.card(board.boardId, cardId);
    const updatedDetail = {
      ...initial,
      title: 'Alpha Refreshed',
      body: text('updated while offline'),
      updatedAt: initial.updatedAt + 1_000,
    };
    vi.spyOn(backend, 'card').mockResolvedValueOnce(updatedDetail);

    await card.refresh();
    expect(card.body).toEqual(text('updated while offline'));
    expect(card.summary?.title).toBe('Alpha Refreshed');
    expect(board.card(cardId)?.title).toBe('Alpha Refreshed');

    // Once the collaborative Yjs room holds a live document (`hasDoc`), `refresh()` must not overwrite `body`.
    card.openBody();
    await vi.waitFor(() => {
      expect(card.room?.status).toBe('joined');
      expect(card.room?.doc).toBeDefined();
    });
    vi.spyOn(backend, 'card').mockResolvedValueOnce({
      ...updatedDetail,
      title: 'While Editing',
      body: text('remote snapshot during active room'),
      updatedAt: updatedDetail.updatedAt + 1_000,
    });

    await card.refresh();
    expect(card.body).toEqual(text('updated while offline'));
    expect(card.summary?.title).toBe('Alpha Refreshed');
    card.close();
  });

  it('does not resurrect a card deleted via blocksDeleted while refresh() was in flight', async () => {
    const { card, backend, other, board, cardId } = await openAlpha();
    const initial = await backend.card(board.boardId, cardId);
    const stalePreDeleteSnapshot = {
      ...initial,
      title: 'Stale Pre-Delete Snapshot',
      body: text('stale body captured before delete'),
      updatedAt: initial.updatedAt + 1_000,
    };

    let releaseCardRead: ((detail: typeof stalePreDeleteSnapshot) => void) | undefined;
    vi.spyOn(backend, 'card').mockReturnValueOnce(
      new Promise<typeof stalePreDeleteSnapshot>((resolve) => {
        releaseCardRead = resolve;
      }),
    );

    const refreshing = card.refresh();
    await settle();

    // Live `blocksDeleted` removes the card from `board.cards` and calls `card.forget([cardId])`.
    await other.batchDeleteCards(board.boardId, [cardId]);
    await settle();
    expect(card.missing).toBe(true);
    expect(board.card(cardId)).toBeUndefined();

    // Delayed pre-deletion `refresh()` snapshot resolves afterwards: must not resurrect the card.
    releaseCardRead?.(stalePreDeleteSnapshot);
    await refreshing;
    await settle();

    expect(card.missing).toBe(true);
    expect(card.summary).toBeUndefined();
    expect(board.card(cardId)).toBeUndefined();
    card.close();
  });

  it('restarts full initialization to status === ready when deleted during initial load() and then restored', async () => {
    const { backend, other, board, cardId } = await openAlpha();
    board.closeCard();
    const beforeBody = await backend.card(board.boardId, cardId);
    await backend.writeCardBody(board.boardId, cardId, {
      body: text('Restorable Body'),
      readAt: beforeBody.updatedAt,
    });
    const comment = await other.createComment(board.boardId, cardId, text('Restorable Comment'));

    const initialSnapshot = await backend.card(board.boardId, cardId);
    let releaseInitialRead: ((detail: typeof initialSnapshot) => void) | undefined;
    const realCard = backend.card.bind(backend);
    vi.spyOn(backend, 'card')
      .mockImplementationOnce(
        () =>
          new Promise<typeof initialSnapshot>((resolve) => {
            releaseInitialRead = resolve;
          }),
      )
      .mockImplementation((boardId, id) => realCard(boardId, id));

    const opening = board.showCard(cardId);
    const card = board.openCard;
    if (!card) throw new Error('expected open card');
    expect(card.status).toBe('loading');

    // Live deletion arrives while initial `load()` is still pending (`status` stays `'loading'` until `load()` settles).
    await other.batchDeleteCards(board.boardId, [cardId]);
    await settle();
    expect([card.missing, card.status]).toEqual([true, 'loading']);

    // Stale initial `load()` resolves after deletion -> transitions to `'failed'` without resurrecting the card.
    releaseInitialRead?.(initialSnapshot);
    await opening;
    await settle();
    expect([card.missing, card.status, board.card(cardId)]).toEqual([true, 'failed', undefined]);

    // Authoritative live restoration arrives (`batchRestoreCards` -> `cardChanged`) -> restarts full `load()` to `'ready'`.
    await other.batchRestoreCards(board.boardId, [cardId]);
    await settle();

    expect(card.missing).toBe(false);
    expect(card.status).toBe('ready');
    expect(card.body).toEqual(text('Restorable Body'));
    expect(card.comments.map((c) => c.id)).toContain(comment.id);
    expect(board.card(cardId)?.id).toBe(cardId);
    card.close();
  });

  it('triggers a fresh load via #catchUp() when a restore notification arrives while an initial 404 load() is in flight', async () => {
    const { backend, other, board, cardId } = await openAlpha();
    board.closeCard();
    const beforeBody = await backend.card(board.boardId, cardId);
    await backend.writeCardBody(board.boardId, cardId, {
      body: text('Restored During Initial 404'),
      readAt: beforeBody.updatedAt,
    });
    const comment = await other.createComment(board.boardId, cardId, text('Restored 404 Comment'));
    await other.batchDeleteCards(board.boardId, [cardId]);
    await settle();

    let rejectInitial404: ((err: Error) => void) | undefined;
    const initial404Gate = new Promise<never>((_, reject) => {
      rejectInitial404 = reject;
    });
    const realCard = backend.card.bind(backend);
    const realComments = backend.comments.bind(backend);
    const realAttachments = backend.attachments.bind(backend);
    vi.spyOn(backend, 'card')
      .mockImplementationOnce(() => initial404Gate)
      .mockImplementation((boardId, id) => realCard(boardId, id));
    vi.spyOn(backend, 'comments')
      .mockImplementationOnce(() => initial404Gate)
      .mockImplementation((boardId, id) => realComments(boardId, id));
    vi.spyOn(backend, 'attachments')
      .mockImplementationOnce(() => initial404Gate)
      .mockImplementation((boardId, id) => realAttachments(boardId, id));

    const opening = board.showCard(cardId);
    const card = board.openCard;
    if (!card) throw new Error('expected open card');
    expect([card.missing, card.status]).toEqual([false, 'loading']);

    // Card is restored while the initial `load()` (sent when the card was deleted) is still in flight:
    // `cardChanged` queues the restored summary into `#news` while `status === 'loading'`.
    await other.batchRestoreCards(board.boardId, [cardId]);
    await settle();
    expect([card.missing, card.status]).toEqual([false, 'loading']);

    // Stale initial `load()` rejects with 404 -> `catch` sets `missing = true` and invokes `#catchUp()`,
    // which consumes `#news` and starts a fresh `load()` to `'ready'`.
    rejectInitial404?.(new BackendError(404, { detail: 'not found before restore' }));
    await opening;
    await settle();

    expect(card.missing).toBe(false);
    expect(card.status).toBe('ready');
    expect(card.body).toEqual(text('Restored During Initial 404'));
    expect(card.comments.map((c) => c.id)).toContain(comment.id);
    expect(board.card(cardId)?.id).toBe(cardId);
    card.close();
  });
});

describe('who deletes a comment', () => {
  it('clamps per-comment server canDelete by live container permissions and falls back without flags', async () => {
    const { board, workspace } = await openAlpha();
    const me = workspace.me?.id ?? '';
    expect(board.canDeleteComment('someone')).toBe(true);
    // Per-comment server `canDelete` can narrow permissions, and allows moderation when container permits.
    expect(board.canDeleteComment({ createdBy: me, canDelete: false })).toBe(false);
    expect(board.canDeleteComment({ createdBy: 'someone', canDelete: true })).toBe(true);
    // Without per-comment flags (optimistic/WS echoes), fallback follows authoritative permissions only.
    board.permissions = {
      ...board.permissions,
      canComment: true,
      canManageOthersComments: false,
    };
    expect([board.canDeleteComment(me), board.canDeleteComment('someone')]).toEqual([true, false]);
    // Revoking container commenting/moderation clamps stale per-comment flags immediately.
    board.permissions = {
      ...board.permissions,
      canComment: false,
      canManageOthersComments: false,
    };
    expect(board.canDeleteComment(me)).toBe(false);
    expect(board.canDeleteComment({ createdBy: 'someone', canDelete: true })).toBe(false);
  });
});

describe('who changes a comment', () => {
  it('clamps per-comment server canEdit by live container permissions and falls back without flags', async () => {
    const { board, workspace } = await openAlpha();
    const me = workspace.me?.id ?? '';
    expect([board.canEditComment(me), board.canEditComment('someone')]).toEqual([true, true]);
    expect(board.canEditComment({ createdBy: me, canEdit: false })).toBe(false);
    expect(board.canEditComment({ createdBy: 'someone', canEdit: true })).toBe(true);
    board.permissions = {
      ...board.permissions,
      canComment: true,
      canManageOthersComments: false,
    };
    expect([board.canEditComment(me), board.canEditComment('someone')]).toEqual([true, false]);
    board.permissions = {
      ...board.permissions,
      canComment: false,
      canManageOthersComments: false,
    };
    expect([board.canEditComment(me), board.canEditComment('someone')]).toEqual([false, false]);
    expect(board.canEditComment({ createdBy: 'someone', canEdit: true })).toBe(false);
    // Any member reads what comments said before; whoever is none (a reader by the link) does not.
    expect(board.canReadCommentHistory).toBe(true);
    board.members = board.members.filter((member) => member.userId !== me);
    expect(board.canReadCommentHistory).toBe(false);
  });

  it('keeps canEdit clamped to false when a deferred refreshBoard snapshot lands after WS members eviction', async () => {
    const { board, backend, other, workspace } = await openAlpha();
    const me = workspace.me?.id;
    if (!me) throw new Error('expected reader');
    await board.setOpen(false);
    await board.setMemberRole(other.userId, 'admin');
    expect(board.canEdit).toBe(true);

    // Hold the container read inside `refresh()` while WS `members` evicts the reader.
    const staleSnapshot = await backend.container(board.boardId);
    let releaseContainer: ((read: typeof staleSnapshot) => void) | undefined;
    vi.spyOn(backend, 'container').mockImplementationOnce(
      () =>
        new Promise<typeof staleSnapshot>((resolve) => {
          releaseContainer = resolve;
        }),
    );
    // Hold post-eviction `myPermissions` too so only the synchronous WS clamp protects the UI.
    vi.spyOn(backend, 'myPermissions').mockReturnValueOnce(new Promise(() => undefined));

    const refreshing = board.refresh();
    await settle();

    await other.removeMember(board.boardId, me);
    await settle();
    expect(board.canEdit).toBe(false);

    // Stale pre-eviction `refreshBoard` snapshot arrives later: must NOT restore `canEdit: true`.
    releaseContainer?.(staleSnapshot);
    await refreshing;
    await settle();
    expect(board.canEdit).toBe(false);
  });
});
