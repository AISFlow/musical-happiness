/**
 * Where the reader may mean an inline citation (`[@key]`, read by citations.ts):
 * the text of a body under a pointer that rests, or at the caret of a body,
 * holds `[@`. Only then is the library's preview fetched
 * (features/library/CitationPreviewHost.svelte), so that the bodies without a
 * citation cost none of its bytes; the host reads the text the same way.
 * Code, formulas and references are no text a citation is written in.
 */
/**
 * How long the pointer or the caret rests before a citation is meant: a reference's
 * preview waits as long (reference-preview.ts `INTENT_MS`, which a test holds equal).
 * Not imported from there: what the shell holds of the references' previews would
 * then be split into a chunk of its own, for the pages that set the citations' previews.
 */
export const INTENT_MS = 250;

/** Whether previews open here: not on a narrow screen without a pointer that hovers. */
export function previewsHere(view: Window): boolean {
  const narrowTouch =
    view.matchMedia('(hover: none)').matches && view.matchMedia('(max-width: 767px)').matches;
  return !narrowTouch;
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

/**
 * Calls `wake` once, the first time the reader means what may be a citation under
 * `root`: with the point the pointer rests at, or none for the caret. Gives back
 * what stops it.
 */
export function watchCitationIntent(
  root: HTMLElement,
  wake: (at: PointAt | undefined) => void,
): () => void {
  const doc = root.ownerDocument;
  const view = doc.defaultView;
  let waiting: ReturnType<typeof setTimeout> | undefined;
  let woken = false;

  const stop = (): void => {
    clearTimeout(waiting);
    root.removeEventListener('pointermove', moved);
    doc.removeEventListener('selectionchange', selected);
  };
  const wakeOnce = (at: PointAt | undefined): void => {
    if (woken) return;
    woken = true;
    stop();
    wake(at);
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
  root.addEventListener('pointermove', moved, { passive: true });
  doc.addEventListener('selectionchange', selected);
  return stop;
}
