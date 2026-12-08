/**
 * When the preview of a reference opens and closes (editor/reference-preview.ts):
 * a pointer that rests 250ms over a reference, or the focus on it, opens it;
 * one that only passes opens none; Escape, a press and leaving close it; a
 * finger on a narrow screen opens none.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { INTENT_MS, watchPreviewIntent } from '$lib/editor/reference-preview.ts';

const ID = '0190a5b4-4f8b-7c3d-9e2f-0123456789ab';

function page(): { root: HTMLElement; chip: HTMLElement; link: HTMLAnchorElement } {
  const root = document.createElement('div');
  root.innerHTML = `<p>See <span data-reference data-block-id="${ID}"><a href="/x">Plan</a></span>.</p>`;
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

describe('the preview of a reference', () => {
  beforeEach(() => {
    vi.useFakeTimers();
    narrow(false);
  });
  afterEach(() => {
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
