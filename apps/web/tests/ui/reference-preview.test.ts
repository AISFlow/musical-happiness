/**
 * When the preview of a reference opens and closes (editor/reference-preview.ts):
 * a pointer that rests 250ms over a reference, or the focus on it, opens it;
 * one that only passes opens none; Escape, a press and leaving close it; a
 * finger on a narrow screen opens none.
 */
import { cleanup, render, screen } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import ReferencePreviewHost from '../../src/app/embedded/ReferencePreviewHost.svelte';
import { INTENT_MS, watchPreviewIntent } from '$lib/editor/reference-preview.ts';
import type { DocNode } from '$lib/editor/schema.ts';
import { referenceTitles } from '$lib/state/reference-titles.svelte.ts';

import { openFirstBoard } from '../state/support.ts';

const ID = '0190a5b4-4f8b-7c3d-9e2f-0123456789ab';

function page(state?: string): { root: HTMLElement; chip: HTMLElement; link: HTMLAnchorElement } {
  const root = document.createElement('div');
  const attr = state ? ` data-state="${state}"` : '';
  root.innerHTML = `<p>See <span data-reference data-block-id="${ID}"${attr}><a href="/x">Plan</a></span>.</p>`;
  document.body.append(root);
  const chip = root.querySelector<HTMLElement>('span[data-reference]');
  const link = root.querySelector<HTMLAnchorElement>('a');
  if (!chip || !link) throw new Error('no reference');
  return { root, chip, link };
}

function narrow(touch: boolean): void {
  window.matchMedia = ((query: string) => ({
    matches: touch && (query.includes('hover: none') || query.includes('max-width')),
    media: query,
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
  })) as unknown as typeof window.matchMedia;
}

const pointer = (type: string, init: PointerEventInit = {}): Event =>
  new PointerEvent(type, { bubbles: true, pointerType: 'mouse', ...init });

const flushMicrotasks = async (): Promise<void> => {
  for (let i = 0; i < 8; i += 1) await Promise.resolve();
  await tick();
};

describe('the preview of a reference', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    narrow(false);
  });
  afterEach(() => {
    cleanup();
    vi.useRealTimers();
    document.body.replaceChildren();
  });

  it('opens after the pointer rests, and not for one that passes', () => {
    const { root, chip, link } = page();
    const show = vi.fn();
    const hide = vi.fn();
    const stop = watchPreviewIntent(root, { show, hide });
    link.dispatchEvent(pointer('pointerover'));
    vi.advanceTimersByTime(INTENT_MS - 50);
    link.dispatchEvent(pointer('pointerout', { relatedTarget: root }));
    vi.advanceTimersByTime(200);
    expect(show).not.toHaveBeenCalled();

    link.dispatchEvent(pointer('pointerover'));
    vi.advanceTimersByTime(INTENT_MS);
    expect(show).toHaveBeenCalledWith(chip, ID);
    root.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    expect(hide).toHaveBeenCalledTimes(1);
    stop();
  });

  it('skips chips marked unseen on hover and focus', () => {
    const { root, link } = page('unseen');
    const show = vi.fn();
    const stop = watchPreviewIntent(root, { show, hide: vi.fn() });
    link.dispatchEvent(pointer('pointerover'));
    vi.advanceTimersByTime(INTENT_MS * 2);
    link.dispatchEvent(new FocusEvent('focusin', { bubbles: true }));
    expect(show).not.toHaveBeenCalled();
    stop();
  });

  it('opens on focus and closes when the focus leaves', () => {
    const { root, chip, link } = page();
    const show = vi.fn();
    const hide = vi.fn();
    const stop = watchPreviewIntent(root, { show, hide });
    link.dispatchEvent(new FocusEvent('focusin', { bubbles: true }));
    expect(show).toHaveBeenCalledWith(chip, ID);
    link.dispatchEvent(new FocusEvent('focusout', { bubbles: true }));
    expect(hide).toHaveBeenCalledTimes(1);
    stop();
  });

  it('opens none for a finger, nor on a narrow screen without hover', () => {
    const { root, link } = page();
    const show = vi.fn();
    const stop = watchPreviewIntent(root, { show, hide: vi.fn() });
    link.dispatchEvent(pointer('pointerover', { pointerType: 'touch' }));
    vi.advanceTimersByTime(INTENT_MS * 2);
    narrow(true);
    link.dispatchEvent(new FocusEvent('focusin', { bubbles: true }));
    expect(show).not.toHaveBeenCalled();
    stop();
  });
});

describe('ReferencePreviewHost cache, revocation, mentions and async race safety', () => {
  beforeEach(() => {
    narrow(false);
    vi.stubGlobal(
      'ResizeObserver',
      class {
        observe = vi.fn();
        unobserve = vi.fn();
        disconnect = vi.fn();
      },
    );
  });
  afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
    document.body.replaceChildren();
  });

  it('resolves mentions, clears cache on revocation/workspace switch, and prevents cache-hit show/hide race', async () => {
    const { workspace, backend, world } = await openFirstBoard();
    const alpha = [...world.blocks.values()].find((b) => b.type === 'card' && b.title === 'Alpha');
    if (!alpha) throw new Error('no alpha');
    const me = world.users.get(backend.userId);
    if (!me) throw new Error('no user');
    const now = await backend.card(alpha.containerId, alpha.id);
    const body: DocNode = {
      type: 'doc',
      content: [
        {
          type: 'paragraph',
          content: [
            { type: 'text', text: 'Ask ' },
            { type: 'mention', attrs: { userId: me.id } },
          ],
        },
      ],
    };
    await backend.writeCardBody(alpha.containerId, alpha.id, { body, readAt: now.updatedAt });

    render(ReferencePreviewHost, { props: { workspace } });
    const host = document.createElement('div');
    host.innerHTML = `<span data-reference data-state="shown" data-block-id="${alpha.id}"><a href="/x">Alpha</a></span>`;
    document.body.append(host);
    const link = host.querySelector<HTMLAnchorElement>('a');
    if (!link) throw new Error('no link');

    // First focus fetches and caches, resolving the user mention rather than exposing raw UUID.
    link.dispatchEvent(new FocusEvent('focusin', { bubbles: true }));
    await vi.waitFor(() => {
      expect(screen.getByTestId('reference-preview').textContent).toContain(me.name ?? me.username);
    });
    expect(screen.getByTestId('reference-preview').textContent).not.toContain(me.id);

    // Dismissing synchronously right after a cached focusin must not reopen on the microtask.
    link.dispatchEvent(new FocusEvent('focusout', { bubbles: true }));
    await flushMicrotasks();
    expect(screen.queryByTestId('reference-preview')).toBeNull();
    link.dispatchEvent(new FocusEvent('focusin', { bubbles: true }));
    document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }));
    await flushMicrotasks();
    expect(screen.queryByTestId('reference-preview')).toBeNull();

    // Evicting the container prevents serving the cached entry even within 30s.
    referenceTitles(workspace).evictContainer(alpha.containerId);
    await flushMicrotasks();
    link.dispatchEvent(new FocusEvent('focusin', { bubbles: true }));
    await flushMicrotasks();
    expect(screen.queryByTestId('reference-preview')).toBeNull();

    // Switching workspace or leaving ready state clears any open preview immediately.
    const info = workspace.info;
    workspace.entered = 'password';
    await flushMicrotasks();
    expect(screen.queryByTestId('reference-preview')).toBeNull();
    workspace.info = info;
  });
});
