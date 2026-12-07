/**
 * Tests the lazy `rhwp-studio` imperative host (`rhwp-host.ts`), its cancellable
 * `createAsyncEngineLifecycle()` mount + deterministic `ResizeObserver.disconnect()` /
 * `.destroy()` teardown, canonical design-token extraction, and read-only gating
 * when `can_edit_hwp_studio` is false or the server returns `403 plan_limit`.
 */
import { afterEach, describe, expect, it, vi } from 'vitest';

import { EditingSession, type EditedFile } from '$lib/file-viewer/editing.svelte.ts';
import type { ToEditor } from '$lib/file-viewer/editor-protocol.ts';
import { EditLease, LeaseWatch, startEditing } from '$lib/file-viewer/lease.svelte.ts';
import { mountRhwpHost, readDesignTokens } from '$lib/file-viewer/rhwp-host.ts';
import type { FileVersion, VersionsSource } from '$lib/file-viewer/versions.svelte.ts';
import { createAsyncEngineLifecycle } from '$lib/logic/async-engine.ts';

import { koreanHwpx } from '../support/hwp-files.ts';

const bufferOf = (data: Uint8Array): ArrayBuffer => {
  const copy = new ArrayBuffer(data.byteLength);
  new Uint8Array(copy).set(data);
  return copy;
};

function stubFile(): EditedFile {
  return { name: '안건.hwpx', format: 'hwpx', bytes: bufferOf(koreanHwpx()), version: 1 };
}

class PlanLimitError extends Error {}

function stubVersions(
  options: { canEditHwpStudio?: boolean; denyPlan?: boolean } = {},
): VersionsSource {
  return {
    canWrite: true,
    list: () => Promise.resolve([]),
    bytes: () => Promise.resolve(new Blob()),
    upload: (file) =>
      Promise.resolve({ fileId: 'u1', name: file.name, size: file.size, contentType: file.type }),
    add: () =>
      options.denyPlan
        ? Promise.reject(new PlanLimitError('plan_limit'))
        : Promise.resolve({ version: 2 } as FileVersion),
    restore: () => Promise.reject(new Error('unused')),
    attachApart: () =>
      options.denyPlan ? Promise.reject(new PlanLimitError('plan_limit')) : Promise.resolve(),
    refusalOf: (error) => (error instanceof PlanLimitError ? 'plan' : 'failed'),
    userName: () => undefined,
    learnUsers: () => Promise.resolve(),
    me: 'me',
    lease: () =>
      Promise.resolve({
        editing: false,
        editorId: '',
        canEditHwpStudio: options.canEditHwpStudio ?? true,
      }),
    holdLease: () =>
      options.denyPlan
        ? Promise.reject(new PlanLimitError('plan_limit'))
        : Promise.resolve({ leaseId: 'lease-1', seconds: 90 }),
    releaseLease: () => Promise.resolve(),
  };
}

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  document.body.replaceChildren();
  document.documentElement.removeAttribute('style');
});

describe('rhwp-host imperative lifecycle and token sync', () => {
  it('mounts sandboxed iframe, disconnects ResizeObserver and removes iframe on destroy', () => {
    const observe = vi.fn();
    const disconnect = vi.fn();
    let resizeCallback: ResizeObserverCallback | undefined;
    class FakeResizeObserver {
      constructor(callback: ResizeObserverCallback) {
        resizeCallback = callback;
      }
      observe = observe;
      disconnect = disconnect;
      unobserve = vi.fn();
    }
    vi.stubGlobal('ResizeObserver', FakeResizeObserver);

    document.documentElement.style.setProperty('--background', 'oklch(1 0 0)');
    document.documentElement.style.setProperty('--foreground', 'oklch(0.145 0 0)');
    document.documentElement.style.setProperty('--ring', 'oklch(0.55 0.2 260)');

    const tokens = readDesignTokens(document);
    expect(tokens.background).toBe('oklch(1 0 0)');
    expect(tokens.foreground).toBe('oklch(0.145 0 0)');
    expect(tokens.ring).toBe('oklch(0.55 0.2 260)');

    const container = document.createElement('div');
    document.body.append(container);
    const session = new EditingSession(stubFile(), stubVersions(), {
      theme: () => 'light',
      lang: () => 'ko',
      apartName: (name) => name,
      engine: () => Promise.resolve(new ArrayBuffer(8)),
    });

    const handle = mountRhwpHost(container, session, {
      address: '/static/editor-frame.html?chrome=embed',
      title: '안건.hwpx',
      theme: () => 'light',
    });

    expect(observe).toHaveBeenCalledWith(container);
    expect(handle.frame.getAttribute('sandbox')).toBe('allow-scripts');
    expect(handle.frame.getAttribute('referrerpolicy')).toBe('no-referrer');
    expect(handle.frame.classList.contains('invisible')).toBe(true);

    const inside = handle.frame.contentWindow;
    if (!inside) throw new Error('expected iframe contentWindow');
    const posted: ToEditor[] = [];
    vi.spyOn(inside, 'postMessage').mockImplementation(((message: ToEditor) => {
      posted.push(message);
    }) as Window['postMessage']);

    window.dispatchEvent(
      new MessageEvent('message', { data: { kind: 'opened', pages: 1 }, source: inside }),
    );
    handle.setVisible(true);
    expect(handle.frame.classList.contains('invisible')).toBe(false);

    handle.syncTheme('dark');
    expect(posted.some((m) => m.kind === 'theme' && m.theme === 'dark')).toBe(true);

    resizeCallback?.(
      [{ contentRect: { width: 920, height: 640 } } as ResizeObserverEntry],
      {} as ResizeObserver,
    );
    expect(posted).toContainEqual({ kind: 'resize', width: 920, height: 640 });

    handle.destroy();
    handle.destroy();
    expect(disconnect).toHaveBeenCalledTimes(1);
    expect(container.querySelector('iframe')).toBeNull();
    session.close();
  });

  it('aborts cleanly via createAsyncEngineLifecycle when unmounted mid-import', async () => {
    let resolveImport!: (value: { mountRhwpHost: typeof mountRhwpHost }) => void;
    const deferred = new Promise<{ mountRhwpHost: typeof mountRhwpHost }>((resolve) => {
      resolveImport = resolve;
    });
    const lifecycle = createAsyncEngineLifecycle();
    const container = document.createElement('div');
    document.body.append(container);
    const session = new EditingSession(stubFile(), stubVersions(), {
      theme: () => 'light',
      lang: () => 'ko',
      apartName: (name) => name,
      engine: () => Promise.resolve(new ArrayBuffer(8)),
    });
    const destroySpy = vi.fn();

    const dispose = lifecycle.mount({
      load: () => deferred,
      create: ({ mountRhwpHost: mount }, signal) =>
        mount(container, session, {
          address: '/static/editor-frame.html?chrome=embed',
          title: '안건.hwpx',
          theme: () => 'light',
          signal,
        }),
      destroy: (handle) => {
        destroySpy();
        handle.destroy();
      },
    });

    dispose();
    resolveImport({ mountRhwpHost });
    await Promise.resolve();
    await Promise.resolve();

    expect(container.querySelector('iframe')).toBeNull();
    expect(destroySpy).not.toHaveBeenCalled();
    session.close();
  });
});

describe('can_edit_hwp_studio read-only gating', () => {
  it('exposes canEditHwpStudio = false on LeaseWatch and returns plan on 403 plan_limit', async () => {
    const source = stubVersions({ canEditHwpStudio: false, denyPlan: true });
    const watch = new LeaseWatch(source);
    expect(watch.canEditHwpStudio).toBe(true);
    await watch.read();
    expect(watch.canEditHwpStudio).toBe(false);

    const lease = new EditLease(source);
    expect(await lease.take()).toBe('plan');

    const started = await startEditing(source, 1, () => Promise.resolve(1));
    expect(started).toEqual({ as: 'plan' });
  });

  it('surfaces reason = plan on EditingSession save when server returns 403 plan_limit', async () => {
    const source = stubVersions({ canEditHwpStudio: true, denyPlan: true });
    const session = new EditingSession(stubFile(), source, {
      theme: () => 'light',
      lang: () => 'ko',
      apartName: (name) => name,
      engine: () => Promise.resolve(new ArrayBuffer(8)),
    });
    const frame = document.createElement('iframe');
    document.body.append(frame);
    const inside = frame.contentWindow;
    if (!inside) throw new Error('expected iframe contentWindow');
    vi.spyOn(inside, 'postMessage').mockImplementation(() => undefined);
    const detach = session.attach(frame);

    window.dispatchEvent(
      new MessageEvent('message', { data: { kind: 'opened', pages: 1 }, source: inside }),
    );
    session.save();
    window.dispatchEvent(
      new MessageEvent('message', {
        data: {
          kind: 'exported',
          request: 1,
          bytes: bufferOf(koreanHwpx()),
          count: 0,
          losses: [],
          unprotected: false,
          recounts: [],
        },
        source: inside,
      }),
    );

    await vi.waitFor(() => {
      expect(session.saving).toEqual({ name: 'failed', reason: 'plan' });
    });

    detach();
    session.close();
  });
});
