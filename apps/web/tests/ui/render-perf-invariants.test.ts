/**
 * Rendering and layout invariants for drag scrolling, editor chrome, comment reveal, and wiki trees:
 * - `AutoScroller.step` batches DOM geometry/scroll reads before writes and reuses `measured` rects.
 * - `selectionRect` reads `view.dom.getBoundingClientRect()` at most once on multi-line selections,
 *   and `placeBubble` skips redundant style writes when geometry is unchanged.
 * - `MobileEditorToolbar` coalesces `visualViewport` bursts via rAF, avoids write-before-read
 *   `style.bottom = '0px'` resets, and cancels pending frames on unmount.
 * - `revealComment` coalesces `ResizeObserver` `scrollIntoView` via rAF and cancels cleanly.
 * - `PageTree` mounts per-row `ActionMenu` lazily on click / keyboard shortcut and indexes viewers
 *   once via `viewersByPageOf`.
 */
import { Editor } from '@tiptap/core';
import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { tick } from 'svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { revealComment } from '../../src/app/reveal-comment.ts';
import { AutoScroller } from '$lib/drag/auto-scroll.ts';
import { placeBubble, selectionRect } from '$lib/editor/bubble-place.ts';
import { bodyExtensions } from '$lib/editor/extensions.ts';
import MobileEditorToolbar from '$lib/editor/MobileEditorToolbar.svelte';
import PageTree from '$lib/features/wiki/PageTree.svelte';
import { viewersByPageOf } from '$lib/features/wiki/page-viewers.ts';
import { TreeOpen } from '$lib/features/wiki/tree-open.svelte.ts';
import type { TreeItem, TreeSource } from '$lib/state/tree-source.ts';

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  document.body.replaceChildren();
});

function fakeRaf(): {
  pending: Map<number, FrameRequestCallback>;
  requestSpy: ReturnType<typeof vi.fn>;
  cancelSpy: ReturnType<typeof vi.fn>;
  flushNext: () => void;
} {
  let nextId = 1;
  const pending = new Map<number, FrameRequestCallback>();
  const requestSpy = vi.fn((cb: FrameRequestCallback) => {
    const id = nextId++;
    pending.set(id, cb);
    return id;
  });
  const cancelSpy = vi.fn((id: number) => {
    pending.delete(id);
  });
  vi.stubGlobal('requestAnimationFrame', requestSpy);
  vi.stubGlobal('cancelAnimationFrame', cancelSpy);
  return {
    pending,
    requestSpy,
    cancelSpy,
    flushNext: () => {
      const entries = [...pending.entries()];
      pending.clear();
      for (const [, cb] of entries) cb(performance.now());
    },
  };
}

describe('AutoScroller read-before-write batching', () => {
  it('reads all scroll boxes before mutating any scroll offset and reuses measured rects', () => {
    const log: string[] = [];
    const makeBox = (
      name: string,
      rect: DOMRect,
    ): { el: HTMLElement; rectSpy: ReturnType<typeof vi.fn> } => {
      const el = document.createElement('div');
      let top = 100;
      let left = 100;
      Object.defineProperty(el, 'scrollTop', {
        get: () => {
          log.push(`read:${name}:scrollTop`);
          return top;
        },
        set: (value: number) => {
          log.push(`write:${name}:scrollTop`);
          top = value;
        },
      });
      Object.defineProperty(el, 'scrollLeft', {
        get: () => {
          log.push(`read:${name}:scrollLeft`);
          return left;
        },
        set: (value: number) => {
          log.push(`write:${name}:scrollLeft`);
          left = value;
        },
      });
      const rectSpy = vi.fn(() => {
        log.push(`read:${name}:rect`);
        return rect;
      });
      el.getBoundingClientRect = rectSpy;
      return { el, rectSpy };
    };

    const outer = makeBox('outer', new DOMRect(0, 0, 500, 500));
    const inner = makeBox('inner', new DOMRect(0, 0, 500, 500));
    const scroller = new AutoScroller({ edge: 50, maxSpeed: 600 });

    // Without pre-measured map: all rect + scroll reads precede all scroll writes.
    expect(
      scroller.step(
        { x: 495, y: 495 },
        [
          { element: outer.el, axis: 'x' },
          { element: inner.el, axis: 'y' },
        ],
        50,
      ),
    ).toBe(true);
    const firstWrite = log.findIndex((entry) => entry.startsWith('write:'));
    const lastRectRead = log.findLastIndex((entry) => entry.endsWith(':rect'));
    expect(firstWrite).toBeGreaterThan(0);
    expect(lastRectRead).toBeLessThan(firstWrite);
    // Phase 1 reads both boxes before Phase 2 writes either box.
    expect(log.slice(0, firstWrite)).toContain('read:outer:scrollLeft');
    expect(log.slice(0, firstWrite)).toContain('read:inner:scrollTop');

    // With pre-measured rects from same-frame retargeting: zero getBoundingClientRect calls.
    outer.rectSpy.mockClear();
    inner.rectSpy.mockClear();
    const measured = new Map<HTMLElement, DOMRect>([
      [outer.el, new DOMRect(0, 0, 500, 500)],
      [inner.el, new DOMRect(0, 0, 500, 500)],
    ]);
    expect(
      scroller.step(
        { x: 495, y: 495 },
        [
          { element: outer.el, axis: 'x' },
          { element: inner.el, axis: 'y' },
        ],
        50,
        measured,
      ),
    ).toBe(true);
    expect(outer.rectSpy).not.toHaveBeenCalled();
    expect(inner.rectSpy).not.toHaveBeenCalled();
  });
});

describe('selectionRect and placeBubble reflow avoidance', () => {
  it('reads view.dom.getBoundingClientRect once on multi-line selections', () => {
    const dom = document.createElement('div');
    const rectSpy = vi
      .spyOn(dom, 'getBoundingClientRect')
      .mockReturnValue(new DOMRect(40, 0, 300, 200));
    const fakeEditor = {
      state: { selection: { from: 2, to: 18 } },
      view: {
        dom,
        coordsAtPos: (pos: number) =>
          pos === 2
            ? { left: 80, right: 90, top: 20, bottom: 38 }
            : { left: 120, right: 130, top: 60, bottom: 78 },
      },
    } as unknown as Editor;

    const rect = selectionRect(fakeEditor);
    expect(rectSpy).toHaveBeenCalledTimes(1);
    expect(rect).toEqual(new DOMRect(40, 20, 300, 58));
  });

  it('skips redundant style.maxWidth / left / top writes when geometry is unchanged', () => {
    const frame = document.createElement('div');
    const bubble = document.createElement('div');
    frame.appendChild(bubble);
    document.body.appendChild(frame);

    vi.spyOn(frame, 'getBoundingClientRect').mockReturnValue(new DOMRect(0, 0, 800, 600));
    Object.defineProperty(bubble, 'offsetParent', { value: frame, configurable: true });
    Object.defineProperty(bubble, 'offsetWidth', { value: 160, configurable: true });
    Object.defineProperty(bubble, 'offsetHeight', { value: 36, configurable: true });

    const target = new DOMRect(200, 120, 80, 20);
    placeBubble(bubble, target, false, null);

    let maxWidthWrites = 0;
    let leftWrites = 0;
    let topWrites = 0;
    const styleDesc = Object.getOwnPropertyDescriptor(CSSStyleDeclaration.prototype, 'maxWidth');
    const leftDesc = Object.getOwnPropertyDescriptor(CSSStyleDeclaration.prototype, 'left');
    const topDesc = Object.getOwnPropertyDescriptor(CSSStyleDeclaration.prototype, 'top');
    const spyProp = (
      prop: 'maxWidth' | 'left' | 'top',
      desc: PropertyDescriptor | undefined,
      inc: () => void,
    ): void => {
      let current = bubble.style[prop];
      Object.defineProperty(bubble.style, prop, {
        configurable: true,
        get: () => current,
        set: (next: string) => {
          inc();
          current = next;
          desc?.set?.call(bubble.style, next);
        },
      });
    };
    spyProp('maxWidth', styleDesc, () => {
      maxWidthWrites += 1;
    });
    spyProp('left', leftDesc, () => {
      leftWrites += 1;
    });
    spyProp('top', topDesc, () => {
      topWrites += 1;
    });

    // Steady-state scroll with unchanged coordinates must perform zero style mutations.
    placeBubble(bubble, target, false, null);
    expect(maxWidthWrites).toBe(0);
    expect(leftWrites).toBe(0);
    expect(topWrites).toBe(0);
  });
});

describe('MobileEditorToolbar rAF coalescing and zero write-before-read reset', () => {
  it('coalesces burst visualViewport events and avoids resetting style.bottom before reading rect', () => {
    const raf = fakeRaf();
    const viewport = Object.assign(new EventTarget(), {
      scale: 1,
      offsetTop: 0,
      height: 500,
    });
    vi.stubGlobal('visualViewport', viewport);

    const editor = new Editor({
      element: document.createElement('div'),
      extensions: bodyExtensions(),
      content: { type: 'doc', content: [{ type: 'paragraph' }] },
    });
    try {
      const { container, unmount } = render(MobileEditorToolbar, {
        editor,
        changes: 0,
        uploads: false,
      });
      const bar = container.querySelector<HTMLElement>('.doc-keyboard-bar');
      if (!bar) throw new Error('missing mobile toolbar');

      const ops: string[] = [];
      let bottomPx = 0;
      Object.defineProperty(bar.style, 'bottom', {
        configurable: true,
        get: () => `${String(bottomPx)}px`,
        set: (value: string) => {
          ops.push(`write:${value}`);
          bottomPx = Number.parseFloat(value) || 0;
        },
      });
      vi.spyOn(bar, 'getBoundingClientRect').mockImplementation(() => {
        ops.push('read:rect');
        // Fixed bottom bar shifts upward by `bottomPx` from resting frame bottom 800.
        const bottom = 800 - bottomPx;
        return new DOMRect(0, bottom - 44, 390, 44);
      });

      // Burst 5 resize/scroll events -> coalesced into a single animation frame.
      viewport.height = 480;
      for (let i = 0; i < 5; i += 1) {
        viewport.dispatchEvent(new Event(i % 2 === 0 ? 'resize' : 'scroll'));
      }
      expect(raf.requestSpy).toHaveBeenCalledTimes(1);

      raf.flushNext();
      expect(ops[0]).toBe('read:rect');
      expect(ops).not.toContain('write:0px');
      expect(bottomPx).toBe(320);

      // Queue another update and unmount before rAF runs -> cleanly cancelled.
      viewport.height = 460;
      viewport.dispatchEvent(new Event('resize'));
      expect(raf.pending.size).toBe(1);
      unmount();
      expect(raf.cancelSpy).toHaveBeenCalledTimes(1);
      expect(raf.pending.size).toBe(0);
    } finally {
      editor.destroy();
    }
  });
});

describe('revealComment ResizeObserver rAF coalescing', () => {
  it('coalesces ResizeObserver notifications into one rAF scrollIntoView and cancels on teardown', () => {
    const raf = fakeRaf();
    let observerCallback: ResizeObserverCallback | undefined;
    vi.stubGlobal(
      'ResizeObserver',
      class {
        constructor(cb: ResizeObserverCallback) {
          observerCallback = cb;
        }
        observe = vi.fn();
        disconnect = vi.fn();
      },
    );

    const flow = document.createElement('div');
    const scroller = document.createElement('div');
    scroller.style.overflowY = 'auto';
    const comment = document.createElement('article');
    comment.dataset.comment = 'c-1';
    flow.appendChild(comment);
    scroller.appendChild(flow);
    document.body.appendChild(scroller);

    const scrollSpy = vi.fn();
    comment.scrollIntoView = scrollSpy;
    vi.spyOn(flow, 'getBoundingClientRect').mockReturnValue(new DOMRect(0, 0, 300, 100));

    const stop = revealComment('c-1');
    // Initial scroll runs immediately once.
    expect(scrollSpy).toHaveBeenCalledTimes(1);
    scrollSpy.mockClear();

    // Three ResizeObserver height growths coalesce into one deferred rAF scroll.
    const fireResize = (blockSize: number): void => {
      observerCallback?.(
        [{ borderBoxSize: [{ blockSize, inlineSize: 300 }] } as unknown as ResizeObserverEntry],
        {} as ResizeObserver,
      );
    };
    fireResize(140);
    fireResize(180);
    fireResize(220);
    expect(scrollSpy).not.toHaveBeenCalled();
    expect(raf.requestSpy).toHaveBeenCalledTimes(1);

    raf.flushNext();
    expect(scrollSpy).toHaveBeenCalledTimes(1);

    // Teardown cancels any queued rAF cleanly.
    scrollSpy.mockClear();
    fireResize(260);
    expect(raf.pending.size).toBe(1);
    stop();
    expect(raf.cancelSpy).toHaveBeenCalledTimes(1);
    expect(raf.pending.size).toBe(0);
  });
});

describe('PageTree lazy ActionMenu mount and single-pass viewers index', () => {
  interface StubPage extends TreeItem {
    id: string;
    parentId: string;
    order: string;
    title: string;
  }

  function stubWiki(pages: readonly StubPage[]): TreeSource<StubPage> {
    const byId = new Map(pages.map((p) => [p.id, p]));
    return {
      pages,
      tree: pages.map((page) => ({ page, children: [] })),
      canEdit: true,
      settling: false,
      page: (id: string | undefined) => (id ? byId.get(id) : undefined),
      presence: {
        others: [
          { userId: 'u1', cardIds: ['p-0', 'p-2'] },
          { userId: 'u2', cardIds: ['p-2'] },
        ],
      },
      workspace: {
        userName: (id: string) => (id === 'u1' ? 'Alice' : 'Bob'),
      },
    } as unknown as TreeSource<StubPage>;
  }

  it('indexes viewers in one pass and mounts row ActionMenus only when opened', async () => {
    const pages: StubPage[] = Array.from({ length: 12 }, (_, i) => ({
      id: `p-${String(i)}`,
      parentId: '',
      order: String(i).padStart(4, '0'),
      title: `Page ${String(i)}`,
    }));
    const wiki = stubWiki(pages);

    const indexed = viewersByPageOf(wiki);
    expect(indexed.get('p-0')).toEqual(['u1']);
    expect(indexed.get('p-2')).toEqual(['u1', 'u2']);
    expect(indexed.get('p-1')).toBeUndefined();

    const open = new TreeOpen('', 'wiki-1');
    render(PageTree, {
      wiki,
      currentId: 'p-0',
      open,
      pageHref: (id: string) => `#${id}`,
      onOpenPage: () => undefined,
      onCreate: () => undefined,
      onDelete: () => undefined,
    });

    // Zero Bits UI dropdown triggers are mounted eagerly across 12 rows.
    expect(document.querySelectorAll('[data-dropdown-menu-trigger]').length).toBe(0);
    expect(document.querySelectorAll('[data-page-menu]').length).toBe(12);

    // Clicking a row's menu button mounts its ActionMenu on demand and opens it.
    const firstRowMenu = document.querySelector<HTMLButtonElement>(
      '[data-page="p-1"] [data-page-menu]',
    );
    if (!firstRowMenu) throw new Error('missing p-1 menu button');
    await fireEvent.click(firstRowMenu);
    await tick();
    expect(await screen.findByRole('menu')).toBeTruthy();

    // ContextMenu keyboard shortcut on another row mounts and opens that row's ActionMenu too.
    const thirdRow = document.querySelector<HTMLElement>('[data-page="p-2"]');
    if (!thirdRow) throw new Error('missing p-2 treeitem');
    thirdRow.focus();
    await fireEvent.keyDown(thirdRow, { key: 'ContextMenu' });
    await tick();
    expect(await screen.findByRole('menu')).toBeTruthy();
  });
});
