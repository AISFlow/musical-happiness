/**
 * What the field of a body's Markdown source (MarkdownSourceEditor.svelte) does by itself:
 * indenting the lines selected, being given the focus only if the reader stayed for it, and
 * asking before the page is left with what is written in it.
 */
import { on } from 'svelte/events';

const INDENT = '  ';

/** ⌘⇧M, Ctrl+Shift+M: between rich text and source, on every layout. */
export const isModeShortcut = (event: KeyboardEvent): boolean =>
  event.code === 'KeyM' && event.shiftKey && (event.metaKey || event.ctrlKey);

/** The browser asks before the page is left, until what this answers is called. */
export const askBeforeUnload = (): (() => void) =>
  on(window, 'beforeunload', (event) => {
    event.preventDefault();
  });

/** A text, and the selection in it. */
export interface Selected {
  text: string;
  start: number;
  end: number;
}

/** Indents or outdents the lines the selection is on. */
export function indented({ text, start, end }: Selected, outdent: boolean): Selected {
  if (!outdent && start === end) {
    const at = start + INDENT.length;
    return { text: `${text.slice(0, start)}${INDENT}${text.slice(end)}`, start: at, end: at };
  }
  // `lastIndexOf` takes a place before the text for its start, where a line break may be.
  const lineStart = start === 0 ? 0 : text.lastIndexOf('\n', start - 1) + 1;
  const lines = text.slice(lineStart, end).split('\n');
  const moved = lines.map((line) => (outdent ? line.replace(/^ {1,2}/, '') : `${INDENT}${line}`));
  const block = moved.join('\n');
  return {
    text: `${text.slice(0, lineStart)}${block}${text.slice(end)}`,
    start: Math.max(lineStart, start + (moved[0]?.length ?? 0) - (lines[0]?.length ?? 0)),
    end: lineStart + block.length,
  };
}

export interface FocusWatch {
  stop: () => void;
  /** Whether the focus is where it was, or in what is the editor's, and was nowhere else. */
  stayed: () => boolean;
}

/**
 * Watches the focus from a press on `trigger` until what it asked for is here: `owns` tells
 * what is the editor's. Safari gives a pressed button no focus, so the press counts as well.
 */
export function watchFocus(
  owns: (node: Element | null) => boolean,
  trigger?: EventTarget | null,
): FocusWatch {
  const before = document.activeElement;
  const owned = owns(before);
  const startedHere = owned || (trigger instanceof Element && owns(trigger));
  let left = false;
  const stop = on(
    document,
    'focusin',
    (event) => {
      if (!owns(event.target instanceof Element ? event.target : null)) left = true;
    },
    { capture: true },
  );
  return {
    stop,
    stayed: () => {
      const now = document.activeElement;
      return !left && startedHere && (owns(now) || (!owned && now === before));
    },
  };
}
