/**
 * `TreeDrag` horizontal depth calculation when dropping after a nested row:
 * matches `PageTree`'s `0.25rem + depth * 0.75rem` (4px + depth * 12px) indent
 * so dragging at depth `j`'s indent selects exact depth `j`.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import { DRAG_SETTINGS } from '$lib/drag/settings.ts';
import type { Point } from '$lib/logic/drop-target.ts';
import { pageRows, pageTree } from '$lib/logic/page-tree.ts';
import type { TreeItem } from '$lib/state/tree-source.ts';
import { TreeDrag } from '$lib/features/wiki/tree-drag.svelte.ts';

function item(id: string, parentId: string, order: string): TreeItem {
  return { id, parentId, order, title: id, icon: '' };
}

function pointer(type: string, target: EventTarget, at: Point): void {
  const event = new MouseEvent(type, {
    bubbles: true,
    cancelable: true,
    button: 0,
    clientX: at.x,
    clientY: at.y,
  });
  Object.defineProperties(event, {
    pointerId: { value: 1 },
    pointerType: { value: 'mouse' },
    isPrimary: { value: true },
  });
  target.dispatchEvent(event);
}

describe('TreeDrag 0.75rem (12px) depth calculation', () => {
  let root: HTMLUListElement;
  let detach: (() => void) | undefined;
  let originalElementFromPoint: PropertyDescriptor | undefined;

  beforeEach(() => {
    originalElementFromPoint = Object.getOwnPropertyDescriptor(document, 'elementFromPoint');
    root = document.createElement('ul');
    document.body.replaceChildren(root);
    const captured = new Set<number>();
    root.setPointerCapture = (id: number) => captured.add(id);
    root.releasePointerCapture = (id: number) => captured.delete(id);
    root.hasPointerCapture = (id: number) => captured.has(id);
  });

  afterEach(() => {
    detach?.();
    detach = undefined;
    if (originalElementFromPoint) {
      Object.defineProperty(document, 'elementFromPoint', originalElementFromPoint);
    } else {
      Reflect.deleteProperty(document, 'elementFromPoint');
    }
    vi.restoreAllMocks();
    document.body.replaceChildren();
  });

  it('calculates exact depth j when dropping after a nested row aligned to PageTree 12px steps', () => {
    const pages: TreeItem[] = [
      item('root', '', 'a'),
      item('child', 'root', 'a'),
      item('grand', 'child', 'a'),
      item('mover', '', 'b'),
    ];
    const rows = pageRows(pageTree(pages), () => true);

    const rowEls = new Map<string, HTMLLIElement>();
    const rowLeft = 20;
    const rowHeight = 32;
    rows.forEach((row, index) => {
      const li = document.createElement('li');
      li.dataset.page = row.page.id;
      const top = index * rowHeight;
      li.getBoundingClientRect = () => ({
        left: rowLeft,
        top,
        right: rowLeft + 240,
        bottom: top + rowHeight,
        width: 240,
        height: rowHeight,
        x: rowLeft,
        y: top,
        toJSON: () => ({}),
      });
      root.appendChild(li);
      rowEls.set(row.page.id, li);
    });

    const grandEl = rowEls.get('grand');
    const moverEl = rowEls.get('mover');
    if (!grandEl || !moverEl) throw new Error('expected rows');

    document.elementFromPoint = (_x: number, y: number) => {
      const idx = Math.floor(y / rowHeight);
      const id = rows[idx]?.page.id;
      return id ? (rowEls.get(id) ?? null) : null;
    };

    const ondrop = vi.fn();
    const drag = new TreeDrag<TreeItem>({
      rows: () => rows,
      pages: () => pages,
      enabled: () => true,
      unfold: vi.fn(),
      ondrop,
    });
    detach = drag.attach(root);

    // Start dragging `mover` (index 3) and hover the lower quarter of `grand` (index 2, depth 2).
    const moverY = 3 * rowHeight + 16;
    const afterGrandY = 2 * rowHeight + 28;
    pointer('pointerdown', moverEl, { x: rowLeft + 40, y: moverY });
    pointer('pointermove', root, { x: rowLeft + 40, y: moverY - DRAG_SETTINGS.mouseDistance - 2 });

    // Depth 2 indent: 4px base + 2 * 12px = 28px from rowLeft.
    pointer('pointermove', root, { x: rowLeft + 4 + 2 * 12, y: afterGrandY });
    expect(drag.mark).toEqual({
      pageId: 'grand',
      zone: 'after',
      depth: 2,
      to: { parentId: 'child', after: 'grand' },
    });

    // Depth 1 indent: 4px base + 1 * 12px = 16px from rowLeft.
    pointer('pointermove', root, { x: rowLeft + 4 + 1 * 12, y: afterGrandY });
    expect(drag.mark).toEqual({
      pageId: 'grand',
      zone: 'after',
      depth: 1,
      to: { parentId: 'root', after: 'child' },
    });

    // Depth 0 indent: 4px base + 0 * 12px = 4px from rowLeft.
    pointer('pointermove', root, { x: rowLeft + 4, y: afterGrandY });
    expect(drag.mark).toEqual({
      pageId: 'grand',
      zone: 'after',
      depth: 0,
      to: { parentId: '', after: 'root' },
    });

    // Drop at depth 1 indent: moves `mover` directly after `child` under `root`.
    pointer('pointerup', root, { x: rowLeft + 4 + 12, y: afterGrandY });
    expect(ondrop).toHaveBeenCalledWith('mover', { parentId: 'root', after: 'child' });
  });
});
