/**
 * What keeps its own draft of a body (the Markdown source) puts it in just
 * before the room is left, while it still goes to the server with the rest
 * (state/collab-body.svelte.ts `beforeClose`).
 */
import { describe, expect, it } from 'vitest';

import type { Backend, BodyDoc } from '$lib/state/backend.ts';
import { CollaborativeBodyState } from '$lib/state/collab-body.svelte.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

function opened(order: string[]): CollaborativeBodyState {
  const body = new CollaborativeBodyState({
    workspace: {} as unknown as Workspace,
    probeStillThere: () => Promise.resolve(),
    onGone: () => undefined,
  });
  const doc: BodyDoc = {
    state: { status: 'joining' } as BodyDoc['state'],
    retry: () => undefined,
    settle: () => {
      order.push('settled');
      return Promise.resolve();
    },
    close: () => {
      order.push('left');
    },
  };
  body.open({ openDoc: () => doc } as unknown as Backend, 'w', 'c', 'b');
  return body;
}

describe('before the room of a body is left', () => {
  it('runs what puts a draft in first, then leaves', () => {
    const order: string[] = [];
    const body = opened(order);
    body.beforeClose(() => {
      order.push('put in');
    });
    body.close();
    expect(order).toEqual(['put in', 'left']);
  });

  it('flushes drafts before settling and reports pending while an uncommitted draft exists', async () => {
    const order: string[] = [];
    const body = opened(order);
    let dirty = true;
    body.beforeClose(
      () => {
        order.push('flushed');
        dirty = false;
      },
      () => dirty,
    );
    expect(body.pending).toBe(true);
    await body.settle();
    expect(order).toEqual(['flushed', 'settled']);
    expect(body.pending).toBe(false);
  });

  it('runs nothing once stopped', () => {
    const order: string[] = [];
    const body = opened(order);
    const stop = body.beforeClose(() => {
      order.push('put in');
    });
    stop();
    body.close();
    expect(order).toEqual(['left']);
  });
});
