/**
 * Tests the lazy `rhwp-studio` imperative host (`rhwp-host.ts`), its `AbortSignal`
 * teardown, `ResizeObserver.disconnect()`, live `MutationObserver` theme-token sync
 * across dark ↔ light switches, and read-only gating on `can_edit_hwp_studio = false`
 * (including `.docx`-named HWPX files sniffed by bytes in `FileViewer.svelte`).
 */
import { cleanup, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import FileViewer from '$lib/components/file-viewer/FileViewer.svelte';
import { EditingSession, type EditedFile } from '$lib/file-viewer/editing.svelte.ts';
import type { ToEditor } from '$lib/file-viewer/editor-protocol.ts';
import { setHangulSource } from '$lib/file-viewer/hangul.ts';
import { EditLease, LeaseWatch, startEditing } from '$lib/file-viewer/lease.svelte.ts';
import { mountRhwpHost, readDesignTokens } from '$lib/file-viewer/rhwp-host.ts';
import type { FileVersion, VersionsSource } from '$lib/file-viewer/versions.svelte.ts';
import { releaseOverlayEntries } from '$lib/layout/back.svelte.ts';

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
  cleanup();
  releaseOverlayEntries();
  setHangulSource(() => Promise.resolve(true));
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  document.body.replaceChildren();
  document.head.querySelectorAll('style[data-test-theme]').forEach((el) => {
    el.remove();
  });
  document.documentElement.classList.remove('dark');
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

  it('re-reads live CSS variables after <html class="dark"> toggles and disconnects on destroy', async () => {
    const style = document.createElement('style');
    style.dataset.testTheme = '1';
    style.textContent =
      ':root { --background: oklch(1 0 0); } :root.dark { --background: oklch(0.145 0 0); }';
    document.head.append(style);

    let currentTheme: 'light' | 'dark' = 'light';
    const container = document.createElement('div');
    document.body.append(container);
    const session = new EditingSession(stubFile(), stubVersions(), {
      theme: () => currentTheme,
      lang: () => 'ko',
      apartName: (name) => name,
      engine: () => Promise.resolve(new ArrayBuffer(8)),
    });
    const handle = mountRhwpHost(container, session, {
      address: '/static/editor-frame.html?chrome=embed',
      title: '안건.hwpx',
      theme: () => currentTheme,
    });
    const inside = handle.frame.contentWindow;
    if (!inside) throw new Error('expected iframe contentWindow');
    const posted: ToEditor[] = [];
    vi.spyOn(inside, 'postMessage').mockImplementation(((message: ToEditor) => {
      posted.push(message);
    }) as Window['postMessage']);

    // Toggle light -> dark: MutationObserver reads live post-toggle --background.
    currentTheme = 'dark';
    document.documentElement.classList.add('dark');
    await vi.waitFor(() => {
      const darkMsg = posted.findLast((m) => m.kind === 'theme');
      expect(darkMsg?.kind).toBe('theme');
      if (darkMsg?.kind === 'theme') {
        expect(darkMsg.theme).toBe('dark');
        expect(darkMsg.tokens.background).toBe(
          getComputedStyle(document.documentElement).getPropertyValue('--background').trim(),
        );
        expect(darkMsg.tokens.background).toBe('oklch(0.145 0 0)');
      }
    });

    // Toggle dark -> light: MutationObserver reads live light --background.
    currentTheme = 'light';
    document.documentElement.classList.remove('dark');
    await vi.waitFor(() => {
      const lightMsg = posted.findLast((m) => m.kind === 'theme');
      expect(lightMsg?.kind).toBe('theme');
      if (lightMsg?.kind === 'theme') {
        expect(lightMsg.theme).toBe('light');
        expect(lightMsg.tokens.background).toBe(
          getComputedStyle(document.documentElement).getPropertyValue('--background').trim(),
        );
        expect(lightMsg.tokens.background).toBe('oklch(1 0 0)');
      }
    });

    // Destroy disconnects MutationObserver cleanly: further class toggles post nothing.
    const countBeforeDestroy = posted.length;
    handle.destroy();
    document.documentElement.classList.add('dark');
    await Promise.resolve();
    await Promise.resolve();
    expect(posted).toHaveLength(countBeforeDestroy);
    session.close();
  });

  it('tears down immediately when AbortSignal aborts before or after mount', () => {
    const controller = new AbortController();
    const container = document.createElement('div');
    document.body.append(container);
    const session = new EditingSession(stubFile(), stubVersions(), {
      theme: () => 'light',
      lang: () => 'ko',
      apartName: (name) => name,
      engine: () => Promise.resolve(new ArrayBuffer(8)),
    });

    mountRhwpHost(container, session, {
      address: '/static/editor-frame.html?chrome=embed',
      title: '안건.hwpx',
      theme: () => 'light',
      signal: controller.signal,
    });
    expect(container.querySelector('iframe')).not.toBeNull();

    controller.abort();
    expect(container.querySelector('iframe')).toBeNull();
    session.close();
  });
});

describe('can_edit_hwp_studio read-only gating', () => {
  it('detects a .docx-named HWPX in FileViewer, reads lease, hides Edit/Studio, and shows plan notice', async () => {
    const hwpxBytes = koreanHwpx();
    const blob = new Blob([bufferOf(hwpxBytes)], {
      type: 'application/vnd.openxmlformats-officedocument.wordprocessingml.document',
    });
    const leaseSpy = vi.fn(() =>
      Promise.resolve({ editing: false, editorId: '', canEditHwpStudio: false }),
    );
    const source: VersionsSource = {
      ...stubVersions({ canEditHwpStudio: false, denyPlan: true }),
      list: () =>
        Promise.resolve([
          {
            version: 1,
            createdAt: 1,
            createdBy: 'me',
            size: hwpxBytes.byteLength,
            isCurrent: true,
            restoredFrom: null,
          },
        ]),
      bytes: () => Promise.resolve(blob),
      lease: leaseSpy,
    };

    render(FileViewer, {
      props: {
        file: {
          name: 'disguised.docx',
          size: hwpxBytes.byteLength,
          read: () => Promise.resolve(blob),
          place: { containerId: 'b1', fileId: 'f1.docx' },
        },
        versions: source,
        onClose: () => undefined,
        onOpenStudio: () => undefined,
        onEdit: () => undefined,
      },
    });

    await waitFor(() => {
      expect(leaseSpy).toHaveBeenCalled();
      expect(screen.getByTestId('file-viewer-editing')).toHaveAttribute(
        'data-plan-limited',
        'true',
      );
    });
    expect(screen.queryByTestId('file-viewer-edit')).toBeNull();
    expect(screen.queryByTestId('file-viewer-studio')).toBeNull();
  });

  it('clears a plan-limit refusal on LeaseWatch once a newer poll reports canEditHwpStudio = true', async () => {
    let allowed = false;
    let resolveSlowPoll: (() => void) | undefined;
    let calls = 0;
    const source: VersionsSource = {
      ...stubVersions({ canEditHwpStudio: false, denyPlan: true }),
      lease: async () => {
        calls += 1;
        if (calls === 1) {
          await new Promise<void>((resolve) => {
            resolveSlowPoll = resolve;
          });
          // Stale response from before the downgrade / refusal.
          return { editing: false, editorId: '', canEditHwpStudio: true };
        }
        return { editing: false, editorId: '', canEditHwpStudio: allowed };
      },
    };

    const watch = new LeaseWatch(source);
    const stalePoll = watch.read();
    watch.markPlanRefused();
    expect(watch.canEditHwpStudio).toBe(false);

    // Even when an older in-flight poll resolves with true, the refusal stays enforced.
    resolveSlowPoll?.();
    await stalePoll;
    expect(watch.canEditHwpStudio).toBe(false);

    // A fresh poll while still on FREE keeps canEditHwpStudio = false.
    await watch.read();
    expect(watch.canEditHwpStudio).toBe(false);

    // After upgrade, a subsequent poll returning canEditHwpStudio = true recovers editing.
    allowed = true;
    await watch.read();
    expect(watch.canEditHwpStudio).toBe(true);
  });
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
