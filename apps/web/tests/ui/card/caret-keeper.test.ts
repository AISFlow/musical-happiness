/**
 * Caret preservation across editor replacement (`features/card/caret-keeper.ts`):
 * verifies that synchronous WebKit `blur` during DOM detachment does not wipe
 * `held`, and that `destroy` flushes a pending `requestAnimationFrame` caret
 * sample before teardown.
 */
import type { Editor } from '@tiptap/core';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { keepCaret } from '$lib/features/card/caret-keeper.ts';

interface FakeEditorControl {
  readonly editor: Editor;
  readonly dom: HTMLDivElement;
  readonly selectedPos: () => number | undefined;
  readonly focusCalls: () => number;
  setFocused: (focused: boolean) => void;
  setEditable: (editable: boolean) => void;
  emit: (event: 'focus' | 'selectionUpdate' | 'blur' | 'destroy') => void;
}

function fakeEditor(caretPoint = { left: 142, top: 210, bottom: 230 }): FakeEditorControl {
  const dom = document.createElement('div');
  document.body.appendChild(dom);
  dom.getBoundingClientRect = () => new DOMRect(100, 200, 400, 120);

  const listeners = new Map<string, (() => void)[]>();
  let focused = false;
  let editable = true;
  let destroyed = false;
  let selected: number | undefined;
  let focusedCount = 0;

  const editor = {
    get isFocused() {
      return focused;
    },
    get isEditable() {
      return editable;
    },
    get isDestroyed() {
      return destroyed;
    },
    state: {
      selection: { head: 6 },
      doc: {
        resolve: () => ({ parent: { inlineContent: true } }),
      },
    },
    view: {
      dom,
      coordsAtPos: () => caretPoint,
      posAtCoords: ({ left, top }: { left: number; top: number }) =>
        Math.round(left) === caretPoint.left &&
        Math.round(top) === (caretPoint.top + caretPoint.bottom) / 2
          ? { pos: 6, inside: 0 }
          : null,
      focus: () => {
        focused = true;
        focusedCount += 1;
      },
    },
    commands: {
      setTextSelection: (pos: number) => {
        selected = pos;
        return true;
      },
    },
    on: (event: string, fn: () => void) => {
      const list = listeners.get(event) ?? [];
      list.push(fn);
      listeners.set(event, list);
      return editor;
    },
  } as unknown as Editor;

  return {
    editor,
    dom,
    selectedPos: () => selected,
    focusCalls: () => focusedCount,
    setFocused: (next) => {
      focused = next;
    },
    setEditable: (next) => {
      editable = next;
    },
    emit: (event) => {
      for (const fn of listeners.get(event) ?? []) fn();
      if (event === 'destroy') destroyed = true;
    },
  };
}

afterEach(() => {
  document.body.innerHTML = '';
  vi.unstubAllGlobals();
});

describe('keepCaret across editor replacement', () => {
  it('keeps the caret when blur fires on a detached editable DOM (WebKit {#key} unmount), and clears it on a connected blur', () => {
    let queuedFrame: FrameRequestCallback | undefined;
    vi.stubGlobal('requestAnimationFrame', (cb: FrameRequestCallback) => {
      queuedFrame = cb;
      return 1;
    });
    vi.stubGlobal('cancelAnimationFrame', vi.fn());

    const keeper = keepCaret();
    const first = fakeEditor();
    keeper.take(first.editor, true);

    first.setFocused(true);
    first.emit('selectionUpdate');
    queuedFrame?.(16);

    // Svelte `{#key doc}` removes the DOM first, firing WebKit `blur` while `isEditable` is still true.
    first.dom.remove();
    first.setFocused(false);
    first.emit('blur');
    first.emit('destroy');

    const second = fakeEditor();
    keeper.take(second.editor, true);
    expect(second.selectedPos()).toBe(6);
    expect(second.focusCalls()).toBe(1);

    // A real blur on a still-connected editable editor clears `held`.
    second.emit('selectionUpdate');
    queuedFrame?.(32);
    second.setFocused(false);
    second.emit('blur');

    const third = fakeEditor();
    keeper.take(third.editor, true);
    expect(third.selectedPos()).toBeUndefined();
    expect(third.focusCalls()).toBe(0);
  });

  it('flushes a pending animation-frame caret sample on destroy before cancelling the frame', () => {
    const cancelSpy = vi.fn();
    vi.stubGlobal('requestAnimationFrame', () => 7);
    vi.stubGlobal('cancelAnimationFrame', cancelSpy);

    const keeper = keepCaret();
    const first = fakeEditor();
    keeper.take(first.editor, true);

    first.setFocused(true);
    first.emit('selectionUpdate');
    // Unmounted before `requestAnimationFrame` ran; `destroy` flushes while connected and focused.
    first.emit('destroy');
    first.emit('blur');
    expect(cancelSpy).toHaveBeenCalledWith(7);

    const second = fakeEditor();
    keeper.take(second.editor, true);
    expect(second.selectedPos()).toBe(6);
    expect(second.focusCalls()).toBe(1);
  });
});
