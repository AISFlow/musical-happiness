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

  it('immediately disposes a still-active prior instance when mount() is called again', async () => {
    const lifecycle = createAsyncEngineLifecycle();
    const events: string[] = [];

    const cleanupFirst = lifecycle.mount({
      load: async () => 'first',
      create: (e) => {
        events.push(`create:${e}`);
        return e;
      },
      destroy: (i) => events.push(`destroy:${i}`),
    });

    await Promise.resolve();
    await Promise.resolve();
    expect(events).toEqual(['create:first']);

    const cleanupSecond = lifecycle.mount({
      load: async () => 'second',
      create: (e) => {
        events.push(`create:${e}`);
        return e;
      },
      destroy: (i) => events.push(`destroy:${i}`),
    });

    // Prior instance is destroyed synchronously before the second attempt even resolves.
    expect(events).toEqual(['create:first', 'destroy:first']);

    await Promise.resolve();
    await Promise.resolve();
    expect(events).toEqual(['create:first', 'destroy:first', 'create:second']);

    // Invoking the stale cleanup from the first mount does not touch the active second mount.
    cleanupFirst();
    expect(events).toEqual(['create:first', 'destroy:first', 'create:second']);

    cleanupSecond();
    expect(events).toEqual(['create:first', 'destroy:first', 'create:second', 'destroy:second']);
  });

  it('keeps a newer in-flight mount valid when an older cleanup function is invoked', async () => {
    const lifecycle = createAsyncEngineLifecycle();
    let resolveSecond!: (value: string) => void;
    let firstSignal: AbortSignal | undefined;
    const created: string[] = [];
    const destroyed: string[] = [];

    const cleanupFirst = lifecycle.mount({
      load: (signal) => {
        firstSignal = signal;
        return new Promise<string>(() => {
          // Never resolves.
        });
      },
      create: (e) => {
        created.push(e);
        return e;
      },
      destroy: (i) => destroyed.push(i),
    });

    const cleanupSecond = lifecycle.mount({
      load: () =>
        new Promise<string>((resolve) => {
          resolveSecond = resolve;
        }),
      create: (e) => {
        created.push(e);
        return e;
      },
      destroy: (i) => destroyed.push(i),
    });

    expect(firstSignal?.aborted).toBe(true);

    // Calling the superseded cleanup while mount #2 is still loading must not cancel mount #2.
    cleanupFirst();
    resolveSecond('second');
    await Promise.resolve();
    await Promise.resolve();

    expect(created).toEqual(['second']);
    expect(destroyed).toEqual([]);

    cleanupSecond();
    expect(destroyed).toEqual(['second']);
  });
});
