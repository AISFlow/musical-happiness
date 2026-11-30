/**
 * Back-button handling across `LazyDialog` loading, failure, and child-dialog
 * handoff (`LazyDialog.svelte`, `layout/back.svelte.ts`).
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { flushSync, tick } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { LazyChunk } from '$lib/chunk-reload.svelte.ts';
import { isOverlayEntry } from '$lib/layout/back.svelte.ts';

import LazyDialogBackHarness from './LazyDialogBackHarness.svelte';

const settle = (): Promise<void> => new Promise((resolve) => setTimeout(resolve, 25));

beforeEach(() => {
  history.replaceState(null, '', '/w/t/courses/c1');
});

afterEach(async () => {
  cleanup();
  await settle();
});

describe('LazyDialog back navigation while chunk is pending, failed, or handed off', () => {
  it('closes the pending LazyDialog on Back without navigating away, and adds no duplicate entry when the chunk resolves afterward', async () => {
    let resolveChunk: ((mod: { default: unknown }) => void) | undefined;
    const chunk = new LazyChunk<unknown>(
      () =>
        new Promise<{ default: unknown }>((resolve) => {
          resolveChunk = resolve;
        }),
    );

    render(LazyDialogBackHarness, { props: { chunk } });
    await fireEvent.click(screen.getByTestId('open-lazy-dialog'));
    flushSync();

    // While the chunk promise is still pending, an overlay history entry is already registered.
    expect(isOverlayEntry(history.state)).toBe(true);
    expect(screen.getByTestId('lazy-open-state')).toHaveTextContent('true');

    // Pressing Back while still downloading closes `open` and stays on the course URL.
    history.back();
    await settle();
    expect(screen.getByTestId('lazy-open-state')).toHaveTextContent('false');
    expect(location.pathname).toBe('/w/t/courses/c1');
    expect(isOverlayEntry(history.state)).toBe(false);

    // Chunk finishes downloading later while closed — must NOT reopen or push a stray entry.
    const childMod = await import('./LazyBackChildDialog.svelte');
    resolveChunk?.(childMod);
    await tick();
    await settle();
    expect(screen.getByTestId('lazy-open-state')).toHaveTextContent('false');
    expect(isOverlayEntry(history.state)).toBe(false);
  });

  it('hands off the single history entry to the mounted child closeOnBack without duplicate pushState or history.back churn', async () => {
    let resolveChunk: ((mod: { default: unknown }) => void) | undefined;
    const chunk = new LazyChunk<unknown>(
      () =>
        new Promise<{ default: unknown }>((resolve) => {
          resolveChunk = resolve;
        }),
    );

    const pushSpy = vi.spyOn(history, 'pushState');
    const backSpy = vi.spyOn(history, 'back');
    try {
      render(LazyDialogBackHarness, { props: { chunk } });
      await fireEvent.click(screen.getByTestId('open-lazy-dialog'));
      flushSync();
      expect(pushSpy).toHaveBeenCalledTimes(1);
      expect(backSpy).toHaveBeenCalledTimes(0);

      // Resolve chunk while dialog is open: child mounts and claims the SAME history entry.
      const childMod = await import('./LazyBackChildDialog.svelte');
      resolveChunk?.(childMod);
      await waitFor(() => {
        expect(screen.getByTestId('lazy-child-dialog')).toBeInTheDocument();
      });
      expect(pushSpy).toHaveBeenCalledTimes(1);
      expect(backSpy).toHaveBeenCalledTimes(0);
      expect(isOverlayEntry(history.state)).toBe(true);

      // Pressing Back once invokes child's close callback and removes the single overlay entry.
      history.back();
      await settle();
      await waitFor(() => {
        expect(screen.getByTestId('lazy-open-state')).toHaveTextContent('false');
        expect(screen.getByTestId('child-back-closes')).toHaveTextContent('1');
      });
      expect(location.pathname).toBe('/w/t/courses/c1');
      expect(isOverlayEntry(history.state)).toBe(false);
    } finally {
      pushSpy.mockRestore();
      backSpy.mockRestore();
    }
  });

  it('registers no overlay history entry when backEntry={false}', async () => {
    const chunk = new LazyChunk<unknown>(() => new Promise(() => undefined));
    const pushSpy = vi.spyOn(history, 'pushState');
    try {
      render(LazyDialogBackHarness, { props: { chunk, backEntry: false } });
      await fireEvent.click(screen.getByTestId('open-lazy-dialog'));
      flushSync();
      expect(pushSpy).not.toHaveBeenCalled();
      expect(isOverlayEntry(history.state)).toBe(false);
    } finally {
      pushSpy.mockRestore();
    }
  });
});
