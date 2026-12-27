/**
 * When the preview of a reference opens and closes (the app's
 * ReferencePreviewHost.svelte reads what it shows, ReferencePreviewPopover.svelte
 * draws it): over a reference of a body on screen (reference-chip.ts), a
 * pointer that rests `INTENT_MS`, or the keyboard's focus on its link, opens
 * it; the pointer leaving the reference, the focus leaving it, Escape, a press
 * anywhere and a scroll close it. A pointer that only passes over opens none.
 *
 * Where the screen is narrow and nothing on it hovers (a phone: `previewsHere`),
 * none opens: a finger opens what a reference names. What the reader may not
 * see opens none either; that is the host's to know, which is told the
 * identifier and decides. None opens in what is marked `NO_PREVIEWS_ATTRIBUTE`:
 * the slides of a talk, where a preview would show the room a page as it is
 * written, the speaker's notes in it too.
 */
import { REFERENCE_ID_ATTRIBUTE } from './drawing.ts';
import { REFERENCE_SELECTOR } from './reference-chip.ts';
import { isBlockId } from './schema-rules.ts';

/** On an element: no preview opens for a reference in it. */
export const NO_PREVIEWS_ATTRIBUTE = 'data-no-previews';

/** How long a pointer rests over a reference before its preview opens, in milliseconds. */
export const INTENT_MS = 250;

/** What opens and closes a preview. */
export interface PreviewIntent {
  /** Opens the preview of the reference `anchor`, which names `id`. */
  show(anchor: HTMLElement, id: string): void;
  /** Closes the preview open. */
  hide(): void;
}

/** Whether previews open here: not on a narrow screen without a pointer that hovers. */
export function previewsHere(view: Window): boolean {
  const narrowTouch =
    view.matchMedia('(hover: none)').matches && view.matchMedia('(max-width: 767px)').matches;
  return !narrowTouch;
}

/** The reference an event is on, if any. */
function referenceOf(target: EventTarget | null): HTMLElement | null {
  return target instanceof Element ? target.closest<HTMLElement>(REFERENCE_SELECTOR) : null;
}

/** Opens and closes the previews of the references under `root`; gives back what stops it. */
export function watchPreviewIntent(root: HTMLElement, intent: PreviewIntent): () => void {
  const view = root.ownerDocument.defaultView;
  let waiting: ReturnType<typeof setTimeout> | undefined;
  let shown: HTMLElement | undefined;

  const open = (anchor: HTMLElement): void => {
    if (anchor.dataset.state === 'unseen') return;
    if (anchor.closest(`[${NO_PREVIEWS_ATTRIBUTE}]`)) return;
    const id = anchor.getAttribute(REFERENCE_ID_ATTRIBUTE);
    if (!id || !isBlockId(id) || !view || !previewsHere(view)) return;
    shown = anchor;
    intent.show(anchor, id);
  };
  const close = (): void => {
    clearTimeout(waiting);
    waiting = undefined;
    if (!shown) return;
    shown = undefined;
    intent.hide();
  };

  const over = (event: PointerEvent): void => {
    if (event.pointerType === 'touch') return;
    const anchor = referenceOf(event.target);
    if (!anchor || anchor === shown) return;
    clearTimeout(waiting);
    waiting = setTimeout(() => {
      open(anchor);
    }, INTENT_MS);
  };
  const out = (event: PointerEvent): void => {
    const anchor = referenceOf(event.target);
    if (!anchor) return;
    if (event.relatedTarget instanceof Node && anchor.contains(event.relatedTarget)) return;
    clearTimeout(waiting);
    if (shown === anchor) close();
  };
  const focused = (event: FocusEvent): void => {
    const anchor = referenceOf(event.target);
    if (!anchor) return;
    clearTimeout(waiting);
    open(anchor);
  };
  const left = (event: FocusEvent): void => {
    if (referenceOf(event.target) === shown) close();
  };
  const keyed = (event: KeyboardEvent): void => {
    if (event.key === 'Escape' && shown) close();
  };

  root.addEventListener('pointerover', over);
  root.addEventListener('pointerout', out);
  root.addEventListener('focusin', focused);
  root.addEventListener('focusout', left);
  root.addEventListener('keydown', keyed);
  root.addEventListener('pointerdown', close, true);
  view?.addEventListener('scroll', close, true);
  return () => {
    close();
    root.removeEventListener('pointerover', over);
    root.removeEventListener('pointerout', out);
    root.removeEventListener('focusin', focused);
    root.removeEventListener('focusout', left);
    root.removeEventListener('keydown', keyed);
    root.removeEventListener('pointerdown', close, true);
    view?.removeEventListener('scroll', close, true);
  };
}
