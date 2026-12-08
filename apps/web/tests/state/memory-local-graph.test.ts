/**
 * The local graph of the backend in memory (state/memory/graph.ts,
 * `focusId`): the card it is around and what is one link away, or two;
 * a transclusion links as a reference does; a focus the reader may not see
 * is 404 as none is; and what is asked wrongly is 400.
 */
import { describe, expect, it } from 'vitest';

import type { DocNode } from '$lib/editor/schema.ts';
import { createBoardView } from '$lib/logic/wire.ts';
import { isBackendError } from '$lib/state/backend.ts';

import { setup } from './support.ts';

const naming = (...ids: string[]): DocNode => ({
  type: 'doc',
  content: [
    { type: 'paragraph', content: ids.map((id) => ({ type: 'reference', attrs: { id } })) },
  ],
});

const showing = (id: string): DocNode => ({
  type: 'doc',
  content: [{ type: 'transclusion', attrs: { id, heading: 'Steps' } }],
});

async function status(promise: Promise<unknown>): Promise<number> {
  try {
    await promise;
  } catch (error) {
    if (isBackendError(error)) return error.status;
    throw error;
  }
  return 200;
}

async function world() {
  const made = setup();
  const alpha = [...made.world.blocks.values()].find(
    (block) => block.type === 'card' && block.title === 'Alpha',
  );
  if (!alpha) throw new Error('the seed has no such card');
  const boardId = alpha.containerId;
  const [near, far, farther] = await Promise.all(
    ['Near', 'Far', 'Farther'].map((title) => made.backend.createCard(boardId, { title })),
  );
  if (!near || !far || !farther) throw new Error('no cards made');
  const write = async (cardId: string, body: DocNode): Promise<void> => {
    const now = await made.backend.card(boardId, cardId);
    await made.backend.writeCardBody(boardId, cardId, { body, readAt: now.updatedAt });
  };
  // Alpha names Near; Near shows Far whole; Far names Farther.
  await write(alpha.id, naming(near.id));
  await write(near.id, showing(far.id));
  await write(far.id, naming(farther.id));
  const ids = { alpha: alpha.id, near: near.id, far: far.id, farther: farther.id };
  return { ...made, workspaceId: made.world.workspace.id, boardId, ids };
}

describe('a local graph, in memory', () => {
  it('reaches one link away, or two, a transclusion linking as a reference does', async () => {
    const { backend, workspaceId, ids } = await world();
    const one = await backend.graph.read(workspaceId, { focusId: ids.near });
    const oneIds = one.nodes.map((node) => node.id);
    expect(oneIds).toEqual(expect.arrayContaining([ids.alpha, ids.near, ids.far]));
    expect(oneIds).not.toContain(ids.farther);
    expect(one.edges).toContainEqual({ sourceId: ids.near, targetId: ids.far, kind: 'body_link' });
    expect(one.truncated).toBe(false);

    const two = await backend.graph.read(workspaceId, { focusId: ids.alpha, depth: 2 });
    const twoIds = two.nodes.map((node) => node.id);
    expect(twoIds).toEqual(expect.arrayContaining([ids.alpha, ids.near, ids.far]));
    expect(twoIds).not.toContain(ids.farther);
    const three = await backend.graph.read(workspaceId, { focusId: ids.near, depth: 2 });
    expect(three.nodes.map((node) => node.id)).toContain(ids.farther);
  });

  it('is cut at the limit and says so', async () => {
    const { backend, workspaceId, ids } = await world();
    const cut = await backend.graph.read(workspaceId, { focusId: ids.near, limit: 2 });
    expect(cut.nodes).toHaveLength(2);
    expect(cut.truncated).toBe(true);
  });

  it('tells nothing of a focus the reader may not see, and refuses what is asked wrongly', async () => {
    const { backend, other, workspaceId, boardId, ids } = await world();
    await backend.removeMember(boardId, other.userId);
    const unseen = await status(other.graph.read(workspaceId, { focusId: ids.near }));
    const none = await status(
      other.graph.read(workspaceId, { focusId: '00000000-0000-4000-8000-000000000000' }),
    );
    expect([unseen, none]).toEqual([404, 404]);
    expect(
      await status(backend.graph.read(workspaceId, { focusId: ids.near, containerId: boardId })),
    ).toBe(400);
    expect(await status(backend.graph.read(workspaceId, { depth: 2 }))).toBe(400);
  });

  it('counts repeated comment mentions from one card as a single edge in ranking', async () => {
    const { backend, workspaceId, boardId, ids } = await world();
    const noisy = await backend.createCard(boardId, { title: 'Noisy' });
    for (let i = 0; i < 6; i += 1) {
      await backend.createComment(boardId, noisy.id, naming(ids.farther));
    }
    // Two distinct cards link to `farther`: `far` (from world) and `extra` (which also links via a second card).
    const peer = await backend.createCard(boardId, { title: 'Peer' });
    const now = await backend.card(boardId, peer.id);
    await backend.writeCardBody(boardId, peer.id, {
      body: naming(ids.farther),
      readAt: now.updatedAt,
    });
    const graph = await backend.graph.read(workspaceId, { focusId: ids.farther, depth: 1 });
    expect(
      graph.edges.filter((edge) => edge.sourceId === noisy.id && edge.targetId === ids.farther),
    ).toHaveLength(1);
    // With weight 1 each, `peer` (newer updatedAt) beats `noisy` when limited to 2 nodes.
    const limited = await backend.graph.read(workspaceId, {
      focusId: ids.farther,
      depth: 1,
      limit: 2,
    });
    expect(limited.nodes.map((node) => node.id)).toEqual(
      expect.arrayContaining([ids.farther, peer.id]),
    );
    expect(limited.nodes.map((node) => node.id)).not.toContain(noisy.id);
  });

  it('discovers incoming card relations pointing into the focus without wikilinks', async () => {
    const { backend, workspaceId } = await world();
    const { board } = await backend.createBoard(
      workspaceId,
      {
        title: 'RelBoard',
        cardProperties: [{ id: 'rel', name: 'Related', type: 'relation', options: [] }],
      },
      { title: 'Board', fields: createBoardView().fields },
    );
    const [target, source] = await Promise.all([
      backend.createCard(board.id, { title: 'Target' }),
      backend.createCard(board.id, { title: 'Source' }),
    ]);
    await backend.patchCard(board.id, source.id, {
      updatedProperties: { rel: [{ card: target.id, kind: 'fs', lagDays: 0 }] },
    });
    const local = await backend.graph.read(workspaceId, { focusId: target.id, depth: 1 });
    expect(local.nodes.map((node) => node.id)).toEqual(
      expect.arrayContaining([target.id, source.id]),
    );
    expect(local.edges).toContainEqual({
      sourceId: source.id,
      targetId: target.id,
      kind: 'card_relation',
      relationKind: 'fs',
    });
  });
});
