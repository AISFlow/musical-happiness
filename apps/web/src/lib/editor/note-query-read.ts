/**
 * What a question of the notes in a body is where the body is only shown
 * (note-query.ts): the code block of its language, and what draws what it
 * finds in its place. Imports nothing, as the rest of what draws a body that
 * is shown: no part of the editor comes with it.
 */

/** The language of a code block that is a question of the notes. */
export const NOTE_QUERY_LANGUAGE = 'notes-query';

/** The code of one, as a code block's language is written. */
export const NOTE_QUERY_SELECTOR = `pre > code.language-${NOTE_QUERY_LANGUAGE}`;

/** A question drawn into a block: told its text anew, and taken away. */
export interface MountedNoteQuery {
  update(source: string, editable: boolean): void;
  destroy(): void;
}

/** What draws what a question finds, given by the page the body is of. */
export interface NoteQueryHost {
  /**
   * Draws into `target` what the question `source` finds; `rewrite` writes
   * the block's text anew, where the body can be written.
   */
  mount(
    target: HTMLElement,
    source: string,
    editable: boolean,
    rewrite?: (source: string) => void,
    onReady?: () => void,
  ): MountedNoteQuery;
}

/**
 * Draws, in a body that is only shown, what each question of the notes finds
 * in the place of its text; gives back what takes them away and shows the
 * text again. Without `host` they stay their text.
 */
export function mountNoteQueries(
  element: HTMLElement,
  host: NoteQueryHost | undefined,
  ..._drawn: unknown[]
): (() => void) | undefined {
  if (!host) return undefined;
  const drawn: (() => void)[] = [];
  for (const code of element.querySelectorAll<HTMLElement>(NOTE_QUERY_SELECTOR)) {
    const pre = code.parentElement;
    if (!pre) continue;
    const place = element.ownerDocument.createElement('div');
    place.dataset.noteQuery = '';
    pre.before(place);
    let undone = false;
    const mounted = host.mount(place, code.textContent, false, undefined, () => {
      if (!undone) pre.hidden = true;
    });
    drawn.push(() => {
      undone = true;
      mounted.destroy();
      place.remove();
      pre.hidden = false;
    });
  }
  return () => {
    for (const undo of drawn) undo();
  };
}
