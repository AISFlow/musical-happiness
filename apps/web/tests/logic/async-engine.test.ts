import { describe, expect, it, vi } from 'vitest';

import { createAsyncEngineLifecycle } from '$lib/logic/async-engine.ts';

describe('createAsyncEngineLifecycle', () => {
  it('mounts and deterministically destroys a single current instance', async () => {
    const lifecycle = createAsyncEngineLifecycle();
    const destroy = vi.fn();
    const cleanup = lifecycle.mount({
      load: async () => 'engine-v1',
      create: (engine) => ({ id: engine }),
      destroy,
    });

    await Promise.resolve();
    await Promise.resolve();

    cleanup();
    cleanup(); // idempotent
    expect(destroy).toHaveBeenCalledTimes(1);
    expect(destroy).toHaveBeenCalledWith({ id: 'engine-v1' });
  });

  it('aborts and suppresses create() when torn down before load() resolves', async () => {
    const lifecycle = createAsyncEngineLifecycle();
    let resolveLoad!: (value: string) => void;
    let observedSignal: AbortSignal | undefined;
    const create = vi.fn();
    const destroy = vi.fn();

    const cleanup = lifecycle.mount({
      load: (signal) => {
        observedSignal = signal;
        return new Promise<string>((resolve) => {
          resolveLoad = resolve;
        });
      },
      create,
      destroy,
    });

    cleanup();
    expect(observedSignal?.aborted).toBe(true);
    resolveLoad('late-engine');
    await Promise.resolve();
    await Promise.resolve();

    expect(create).not.toHaveBeenCalled();
    expect(destroy).not.toHaveBeenCalled();
  });

  it('ignores stale earlier mounts when superseded by a newer mount attempt', async () => {
    const lifecycle = createAsyncEngineLifecycle();
    let resolveFirst!: (v: string) => void;
    const created: string[] = [];
    const destroyed: string[] = [];

    lifecycle.mount({
      load: () => new Promise<string>((r) => (resolveFirst = r)),
      create: (e) => {
        created.push(e);
        return e;
      },
      destroy: (i) => destroyed.push(i),
    });

    const cleanupSecond = lifecycle.mount({
      load: async () => 'second',
      create: (e) => {
        created.push(e);
        return e;
      },
      destroy: (i) => destroyed.push(i),
    });

    resolveFirst('first');
    await Promise.resolve();
    await Promise.resolve();
    expect(created).toEqual(['second']);

    cleanupSecond();
    expect(destroyed).toEqual(['second']);
  });
});
