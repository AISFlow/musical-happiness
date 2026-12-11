/**
 * Where the reader may mean an inline citation (`[@key]`, read by citations.ts):
 * the text of a body under a pointer that rests, or at the caret of a body,
 * holds `[@`. Only then is the library's preview fetched
 * (features/library/CitationPreviewHost.svelte), so that the bodies without a
 * citation cost none of its bytes; the host reads the text the same way.
 * Code, formulas and references are no text a citation is written in.
 */
import { CITATION_ATTRIBUTE } from './citations.ts';

/**
 * How long the pointer or the caret rests before a citation is meant: a reference's
 * preview waits as long (reference-preview.ts `INTENT_MS`, which a test holds equal).
 * Not imported from there: what the shell holds of the references' previews would
 * then be split into a chunk of its own, for the pages that set the citations' previews.
 */
export const INTENT_MS = 250;

/**
 * A narrow screen without a pointer that hovers, where no preview opens: one query, which
 * the shell draws the citations by too (app/CitationPreviews.svelte).
 */
export const NARROW_TOUCH = '(hover: none) and (max-width: 767px)';

/** Whether previews open here: not on a narrow screen without a pointer that hovers. */
export function previewsHere(view: Window): boolean {
  return !view.matchMedia(NARROW_TOUCH).matches;
}

/**
 * The root of a body, editable or only read (BodyEditor.svelte, BodyView.svelte).
 * By the app's own class: the editing library's would put its name in the shell,
 * which carries nothing of the editor until a body is opened (e2e/card.spec.ts).
 */
const BODY = '.doc-body';
/** What is in a body but is no text a citation is read in. */
const NOT_CITING = 'code, pre, .katex, a[href]';
/** An atom of a body (a mention, a reference, a formula): no text of the body's own. */
const ATOM = '[contenteditable="false"]';

/** A place in a text node of a body. */
export interface TextPoint {
  readonly node: Text;
  readonly offset: number;
}

/** A point on screen. */
export interface PointAt {
  readonly x: number;
  readonly y: number;
}

interface CaretFinders {
  caretPositionFromPoint?(x: number, y: number): { offsetNode: Node; offset: number } | null;
  caretRangeFromPoint?(x: number, y: number): Range | null;
}

function inBody(node: Node, offset: number): TextPoint | undefined {
  if (node.nodeType !== Node.TEXT_NODE) return undefined;
  const element = node.parentElement;
  const body = element?.closest(BODY);
  if (!element || !body || element.closest(NOT_CITING)) return undefined;
  // A body that is only read is not editable as a whole: only an atom inside it counts.
  const atom = element.closest(ATOM);
  if (atom && atom !== body && body.contains(atom)) return undefined;
  return { node: node as Text, offset };
}

/** The place of a body's text at the point `x`, `y` of the window, if it is one. */
export function textAtPoint(doc: Document, at: PointAt): TextPoint | undefined {
  // Not `Document`'s own types: WebKit has only the second, which those types call deprecated.
  const finders = doc as unknown as CaretFinders;
  if (typeof finders.caretPositionFromPoint === 'function') {
    const position = finders.caretPositionFromPoint(at.x, at.y);
    return position ? inBody(position.offsetNode, position.offset) : undefined;
  }
  if (typeof finders.caretRangeFromPoint === 'function') {
    const range = finders.caretRangeFromPoint(at.x, at.y);
    return range ? inBody(range.startContainer, range.startOffset) : undefined;
  }
  return undefined;
}

/** The place of the caret in a body's text, if the selection is one there. */
export function caretText(doc: Document): TextPoint | undefined {
  const selection = doc.getSelection();
  if (!selection?.isCollapsed || !selection.anchorNode) return undefined;
  return inBody(selection.anchorNode, selection.anchorOffset);
}

/** Whether the text of `point` may hold a citation. */
export function mayCite(point: TextPoint | undefined): point is TextPoint {
  return point?.node.data.includes('[@') ?? false;
}

/** The keys that open the preview of a citation drawn as a button (citation-keys.ts). */
export const OPENING_KEYS: readonly string[] = ['Enter', ' ', 'ArrowDown'];

/** The citation drawn as a button that a plain opening key was pressed on, if any. */
export function openedCitation(event: KeyboardEvent): HTMLElement | undefined {
  const plain = !event.altKey && !event.ctrlKey && !event.metaKey && !event.shiftKey;
  if (event.isComposing || !plain || !OPENING_KEYS.includes(event.key)) return undefined;
  if (!(event.target instanceof Element)) return undefined;
  return event.target.closest<HTMLElement>(`[${CITATION_ATTRIBUTE}]`) ?? undefined;
}

/**
 * The citation drawn as a button that a click activated, if any: a press of the main
 * button, or what assistive technology sends for one, but not the end of a drag that
 * selected text.
 */
export function clickedCitation(event: MouseEvent): HTMLElement | undefined {
  if (event.button !== 0 || !(event.target instanceof Element)) return undefined;
  if (event.target.ownerDocument.getSelection()?.isCollapsed === false) return undefined;
  return event.target.closest<HTMLElement>(`[${CITATION_ATTRIBUTE}]`) ?? undefined;
}

/**
 * Calls `wake` once, the first time the reader means what may be a citation under
 * `root`: with the point the pointer rests at, none for the caret, or the citation an
 * opening key was pressed on or a click activated, whose preview opens at once. Gives
 * back what stops it.
 */
export function watchCitationIntent(
  root: HTMLElement,
  wake: (at: PointAt | undefined, citation?: HTMLElement) => void,
): () => void {
  const doc = root.ownerDocument;
  const view = doc.defaultView;
  let waiting: ReturnType<typeof setTimeout> | undefined;
  let woken = false;

  const stop = (): void => {
    clearTimeout(waiting);
    root.removeEventListener('pointermove', moved);
    root.removeEventListener('keydown', keyed);
    root.removeEventListener('click', clicked);
    doc.removeEventListener('selectionchange', selected);
  };
  const wakeOnce = (at: PointAt | undefined, citation?: HTMLElement): void => {
    if (woken) return;
    woken = true;
    stop();
    wake(at, citation);
  };
  function moved(event: PointerEvent): void {
    if (event.pointerType === 'touch' || !view || !previewsHere(view)) return;
    clearTimeout(waiting);
    const at = { x: event.clientX, y: event.clientY };
    waiting = setTimeout(() => {
      if (mayCite(textAtPoint(doc, at))) wakeOnce(at);
    }, INTENT_MS);
  }
  function selected(): void {
    clearTimeout(waiting);
    waiting = setTimeout(() => {
      if (mayCite(caretText(doc))) wakeOnce(undefined);
    }, INTENT_MS);
  }
  function keyed(event: KeyboardEvent): void {
    const citation = openedCitation(event);
    if (!citation) return;
    event.preventDefault();
    wakeOnce(undefined, citation);
  }
  function clicked(event: MouseEvent): void {
    const citation = clickedCitation(event);
    if (citation) wakeOnce(undefined, citation);
  }
  root.addEventListener('pointermove', moved, { passive: true });
  root.addEventListener('keydown', keyed);
  root.addEventListener('click', clicked);
  doc.addEventListener('selectionchange', selected);
  return stop;
}
