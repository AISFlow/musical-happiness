/**
 * What a body (CardBody.svelte) hears of the page around its editor: ⌘S or Ctrl+S
 * pressed outside the editor keeps a version, and a press in an editor that only reads,
 * by a reader who may write, joins the room to write. Nothing here imports the editor's
 * code: this is part of the first screen, and the editor is not (editor-chunk.svelte.ts).
 */
import { on } from 'svelte/events';

import { isSaveKey } from '$lib/keys.ts';

/**
 * The keys pressed in the body but not in its editor (which takes them itself), heard
 * from the page while the body is there: on something in it, or on what holds it (the
 * card's dialog, the page, where the focus goes from a body that takes none) with what
 * is selected in it. Not on anything beside it: a dialog over it, another field.
 */
export function keysOutside(body: HTMLElement, keep: () => void): () => void {
  return on(document, 'keydown', (event) => {
    const target = event.target;
    if (event.defaultPrevented || !isSaveKey(event) || !(target instanceof Node)) return;
    const selected = document.getSelection()?.focusNode ?? null;
    const inBody =
      body.contains(target) ||
      (target.contains(body) && selected !== null && body.contains(selected));
    if (!inBody) return;
    event.preventDefault();
    if (!event.repeat) keep();
  });
}

/**
 * Pressed in the editor to put the caret there, where the reader may write once joined and the
 * room still reads: joins. Not a press that selected words (to copy them), nor one on a control
 * in the body (a link, a file's buttons), nor the focus passing through by the keyboard. The
 * editor that reads takes no focus: the keyboard joins by a write elsewhere (a title, a comment).
 */
export function joinOnPress(body: HTMLElement, join: () => void): () => void {
  return on(body, 'click', (event) => {
    const target = event.target;
    // The editor's root, by its own mark: its library's class would carry the library's name
    // into this piece, which is fetched before the editor (e2e/card.spec.ts).
    if (!(target instanceof Element) || !target.closest('[data-body-editor]')) return;
    if (target.closest('a[href], button, input, select, textarea, [role="button"]')) return;
    if (document.getSelection()?.isCollapsed === false) return;
    join();
  });
}
