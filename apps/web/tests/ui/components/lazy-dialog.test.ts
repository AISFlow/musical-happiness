/**
 * Lifecycle tests for `LazyDialog`, `LazyView`, `LazyChunk`, and `BoardViewHost`:
 * pending open, open-then-close race before arrival, failure fallback + busy Retry
 * focus stability, `staleBuild.detected` reload action, `closeOnBack` history
 * cleanup, and embedded board-view chunk vs mount error separation.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { flushSync } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import BoardViewHost from '../../../src/app/embedded/BoardViewHost.svelte';
import { Router } from '../../../src/app/router.svelte.ts';
import * as chunkReload from '$lib/chunk-reload.svelte.ts';
import { isOverlayEntry } from '$lib/layout/back.svelte.ts';
import { embeddedBoards } from '$lib/state/index.ts';

import { openFirstBoard } from '../../state/support.ts';
import { makeDialogControl } from './dialog-control.svelte.ts';
import LazyDialogHarness from './LazyDialogHarness.svelte';
import LazySampleDialog from './LazySampleDialog.svelte';
import LazySampleView from './LazySampleView.svelte';
import LazyViewHarness from './LazyViewHarness.svelte';

interface Deferred<T> {
  promise: Promise<T>;
  resolve: (value: T) => void;
  reject: (reason?: unknown) => void;
}

function deferred<T>(): Deferred<T> {
  let resolve: (value: T) => void = () => undefined;
  let reject: (reason?: unknown) => void = () => undefined;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

const settle = (): Promise<void> => new Promise((resolve) => setTimeout(resolve, 25));

beforeEach(() => {
  chunkReload.staleBuild.resetForTests();
  history.replaceState(null, '', '/w/t/boards/b/v');
});

afterEach(async () => {
  cleanup();
  chunkReload.staleBuild.resetForTests();
  vi.restoreAllMocks();
  await settle();
});

describe('LazyDialog', () => {
  it('fetches on first open and renders the dialog when the module arrives', async () => {
    const gate = deferred<{ default: typeof LazySampleDialog }>();
    const load = vi.fn(() => gate.promise);
    const chunk = new chunkReload.LazyChunk(load);
    const control = makeDialogControl(false);

    render(LazyDialogHarness, { props: { chunk, control } });
    expect(load).not.toHaveBeenCalled();

    control.open = true;
    flushSync();
    expect(load).toHaveBeenCalledTimes(1);
    expect(screen.queryByTestId('loaded-dialog')).toBeNull();

    gate.resolve({ default: LazySampleDialog });
    expect(await screen.findByTestId('loaded-dialog')).toBeInTheDocument();
    expect(load).toHaveBeenCalledTimes(1);
  });

  it('does not flash open if closed before the module arrives, and reopens from cache', async () => {
    const gate = deferred<{ default: typeof LazySampleDialog }>();
    const load = vi.fn(() => gate.promise);
    const chunk = new chunkReload.LazyChunk(load);
    const control = makeDialogControl(true);

    render(LazyDialogHarness, { props: { chunk, control } });
    expect(load).toHaveBeenCalledTimes(1);

    control.open = false;
    flushSync();

    gate.resolve({ default: LazySampleDialog });
    await settle();
    expect(screen.queryByTestId('loaded-dialog')).toBeNull();

    control.open = true;
    flushSync();
    expect(await screen.findByTestId('loaded-dialog')).toBeInTheDocument();
    expect(load).toHaveBeenCalledTimes(1);
  });

  it('shows a single Close button on failure, stays mounted with busy Retry, and recovers', async () => {
    let attempt = deferred<{ default: typeof LazySampleDialog }>();
    const load = vi.fn(() => attempt.promise);
    const chunk = new chunkReload.LazyChunk(load);
    const control = makeDialogControl(true);

    render(LazyDialogHarness, { props: { chunk, control } });
    attempt.reject(new Error('network down'));

    const fallback = await screen.findByTestId('lazy-dialog-fallback');
    expect(fallback).toBeInTheDocument();
    expect(screen.getAllByRole('button', { name: 'Close' })).toHaveLength(1);

    const retry = screen.getByRole('button', { name: 'Try again' });
    retry.focus();
    expect(document.activeElement).toBe(retry);

    // Retry fails once while keeping the fallback mounted and focus on Try again.
    attempt = deferred<{ default: typeof LazySampleDialog }>();
    await fireEvent.click(retry);
    expect(screen.getByTestId('lazy-dialog-fallback')).toBe(fallback);
    expect(retry).toHaveAttribute('aria-busy', 'true');
    expect(document.activeElement).toBe(retry);

    attempt.reject(new Error('still offline'));
    await waitFor(() => {
      expect(retry).not.toHaveAttribute('aria-busy');
    });
    expect(screen.getByTestId('lazy-dialog-fallback')).toBe(fallback);
    expect(document.activeElement).toBe(retry);

    // Next retry succeeds and mounts the real dialog.
    attempt = deferred<{ default: typeof LazySampleDialog }>();
    await fireEvent.click(retry);
    attempt.resolve({ default: LazySampleDialog });
    expect(await screen.findByTestId('loaded-dialog')).toBeInTheDocument();
    expect(load).toHaveBeenCalledTimes(3);
  });

  it('offers Reload instead of Retry in both LazyDialog and LazyView when staleBuild is detected', async () => {
    const reloadCalls: number[] = [];
    const register = chunkReload.registerActiveBodySettler(async () => {
      await Promise.resolve();
      reloadCalls.push(1);
    });
    const originalLocation = window.location;
    const reloadSpy = vi.fn();
    Object.defineProperty(window, 'location', {
      configurable: true,
      value: { origin: originalLocation.origin, reload: reloadSpy },
    });

    try {
      const dialogChunk = new chunkReload.LazyChunk<typeof LazySampleDialog>(() =>
        Promise.reject(new Error('404')),
      );
      const viewChunk = new chunkReload.LazyChunk<typeof LazySampleView>(() =>
        Promise.reject(new Error('404')),
      );
      const control = makeDialogControl(true);

      render(LazyDialogHarness, { props: { chunk: dialogChunk, control } });
      render(LazyViewHarness, { props: { chunk: viewChunk, fullPage: true } });

      await screen.findByTestId('lazy-dialog-fallback');
      chunkReload.staleBuild.detected = true;
      flushSync();

      const reloads = screen.getAllByRole('button', { name: 'Reload' });
      expect(reloads).toHaveLength(2);
      expect(screen.queryByRole('button', { name: 'Try again' })).toBeNull();

      const firstReload = reloads[0];
      if (!firstReload) throw new Error('expected Reload button');
      await fireEvent.click(firstReload);
      await waitFor(() => {
        expect(reloadCalls).toHaveLength(1);
        expect(reloadSpy).toHaveBeenCalledTimes(1);
      });
    } finally {
      register();
      Object.defineProperty(window, 'location', { configurable: true, value: originalLocation });
    }
  });

  it('adds and cleans up one overlay history entry on failure unless backEntry is false', async () => {
    expect(isOverlayEntry(history.state)).toBe(false);
    const pushSpy = vi.spyOn(history, 'pushState');
    const chunk = new chunkReload.LazyChunk<typeof LazySampleDialog>(() =>
      Promise.reject(new Error('offline')),
    );
    const control = makeDialogControl(true);

    const view = render(LazyDialogHarness, { props: { chunk, control } });
    await screen.findByTestId('lazy-dialog-fallback');
    expect(pushSpy).toHaveBeenCalledTimes(1);
    expect(isOverlayEntry(history.state)).toBe(true);

    // Closing via the button pops the overlay history entry cleanly.
    await fireEvent.click(screen.getByRole('button', { name: 'Close' }));
    await waitFor(() => {
      expect(control.open).toBe(false);
      expect(isOverlayEntry(history.state)).toBe(false);
    });
    view.unmount();
    await settle();

    // Reopening and pressing browser Back closes the fallback dialog.
    const secondChunk = new chunkReload.LazyChunk<typeof LazySampleDialog>(() =>
      Promise.reject(new Error('offline')),
    );
    const control2 = makeDialogControl(true);
    const view2 = render(LazyDialogHarness, { props: { chunk: secondChunk, control: control2 } });
    await screen.findByTestId('lazy-dialog-fallback');
    expect(isOverlayEntry(history.state)).toBe(true);
    history.back();
    await waitFor(() => {
      expect(control2.open).toBe(false);
      expect(isOverlayEntry(history.state)).toBe(false);
    });
    view2.unmount();
    await settle();

    // URL-addressed dialogs (`backEntry={false}`) push no synthetic overlay entry.
    pushSpy.mockClear();
    const cardChunk = new chunkReload.LazyChunk<typeof LazySampleDialog>(() =>
      Promise.reject(new Error('offline')),
    );
    const cardControl = makeDialogControl(true);
    render(LazyDialogHarness, {
      props: { chunk: cardChunk, control: cardControl, backEntry: false },
    });
    await screen.findByTestId('lazy-dialog-fallback');
    expect(pushSpy).not.toHaveBeenCalled();
    expect(isOverlayEntry(history.state)).toBe(false);
  });
});

describe('BoardViewHost chunk vs mount errors', () => {
  it('draws a visible failure with Retry on chunk rejection, and lets mount errors propagate', async () => {
    const { workspace } = await openFirstBoard();
    const router = new Router('');
    const checkSpy = vi.spyOn(chunkReload.staleBuild, 'check').mockResolvedValue(false);

    let shouldFailImport = true;
    const loadEmbeddedView = vi.fn(async () => {
      await Promise.resolve();
      if (shouldFailImport) throw new Error('chunk fetch failed');
      return { default: LazySampleView as never };
    });

    render(BoardViewHost, { props: { workspace, router, loadEmbeddedView } });
    const host = embeddedBoards(workspace).host;
    if (!host) throw new Error('expected BoardViewHost');

    const place = document.createElement('div');
    document.body.append(place);
    const stop = host.mount(place, '01930000-0000-7000-8000-0000000b0001');

    await waitFor(() => {
      expect(place.querySelector('[role="alert"]')).not.toBeNull();
    });
    expect(checkSpy).toHaveBeenCalledTimes(1);

    shouldFailImport = false;
    const retryBtn = place.querySelector('button');
    if (!retryBtn) throw new Error('expected retry button');
    retryBtn.click();

    await waitFor(() => {
      expect(place.querySelector('[data-testid="loaded-view"]')).not.toBeNull();
    });
    stop();
    place.remove();

    // A synchronous error inside component mount does not call `staleBuild.check()` or draw chunk failure UI.
    checkSpy.mockClear();
    const brokenComponent = (() => {
      throw new Error('component bug');
    }) as never;
    cleanup();

    render(BoardViewHost, {
      props: {
        workspace,
        router,
        loadEmbeddedView: () => Promise.resolve({ default: brokenComponent }),
      },
    });
    const host2 = embeddedBoards(workspace).host;
    if (!host2) throw new Error('expected second BoardViewHost');
    const place2 = document.createElement('div');
    const caught: unknown[] = [];
    const onUnhandled = (reason: unknown): void => {
      caught.push(reason);
    };
    process.on('unhandledRejection', onUnhandled);
    try {
      const stop2 = host2.mount(place2, '01930000-0000-7000-8000-0000000b0001');
      await settle();
      expect(checkSpy).not.toHaveBeenCalled();
      expect(place2.querySelector('[role="alert"]')).toBeNull();
      expect(caught).toHaveLength(1);
      stop2();
    } finally {
      process.off('unhandledRejection', onUnhandled);
    }
  });
});
