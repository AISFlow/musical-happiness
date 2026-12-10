import { afterEach, describe, expect, it, vi } from 'vitest';

import { leavePaperJump, takePaperJump } from '$lib/state/paper-jump.svelte.ts';

const jump = {
  workspaceId: 'w1',
  ref: { kind: 'file', davNodeId: 'n1', title: 'Paper' },
  page: 7,
} as const;

describe('the paper the search leaves for the library', () => {
  afterEach(() => {
    vi.useRealTimers();
  });

  it('is taken once, by the library of its workspace', () => {
    leavePaperJump(jump);
    expect(takePaperJump('w1')).toEqual(jump);
    expect(takePaperJump('w1')).toBeUndefined();
    leavePaperJump(jump);
    expect(takePaperJump('w2')).toBeUndefined();
    expect(takePaperJump('w1')).toBeUndefined();
  });

  it('is no more once the library did not come in its time', () => {
    vi.useFakeTimers();
    leavePaperJump(jump);
    vi.advanceTimersByTime(9_000);
    expect(takePaperJump('w1')).toEqual(jump);
    leavePaperJump(jump);
    vi.advanceTimersByTime(11_000);
    expect(takePaperJump('w1')).toBeUndefined();
  });
});
