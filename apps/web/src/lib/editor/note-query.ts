/**
 * A question of the notes in a body (`/노트 쿼리`, `/bases`): a code block
 * whose language is `notes-query` and whose text is the question as
 * `queryNotes` takes it, in JSON (`tagPrefix`, `propertyFilters`, `sortBy`,
 * `sortDir`, `limit`). The block is the code block it always was, kept and
 * written out as one (a vault holds it as a fenced block); what it finds is
 * drawn with it by what the page the body is of gives (`NoteQueryHost`), and
 * asked again as its text changes. Where nothing is given (a reader by a
 * link, a diary's entry) it shows as its text.
 */
import type { Editor } from '@tiptap/core';
import type { Node as ProseMirrorNode } from '@tiptap/pm/model';

import { m } from '$lib/i18n/paraglide/messages.js';

import type { SlashEntry } from './slash-menu.ts';

/** The language of a code block that is a question of the notes. */
export const NOTE_QUERY_LANGUAGE = 'notes-query';

/** The code of one, as a code block's language is written. */
export const NOTE_QUERY_SELECTOR = `pre > code.language-${NOTE_QUERY_LANGUAGE}`;

/** What a new one asks: the pages changed last. */
export const NEW_NOTE_QUERY = '{\n  "tagPrefix": "",\n  "sortBy": "updated_at",\n  "limit": 20\n}';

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
  ): MountedNoteQuery;
}

export function isNoteQueryNode(node: ProseMirrorNode): boolean {
  return node.type.name === 'codeBlock' && node.attrs.language === NOTE_QUERY_LANGUAGE;
}

/** The slash menu's entry that puts one, where the body asks them. */
export function noteQueryEntry(): SlashEntry {
  return {
    value: 'notes-query',
    label: m.editor_slash_note_query(),
    words: ['bases', 'base', 'query', 'notes', 'dataview', '노트', '쿼리', '노트 쿼리', '베이스'],
    run: (editor: Editor) =>
      editor
        .chain()
        .focus()
        .insertContent({
          type: 'codeBlock',
          attrs: { language: NOTE_QUERY_LANGUAGE },
          content: [{ type: 'text', text: NEW_NOTE_QUERY }],
        })
        .run(),
  };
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
    pre.hidden = true;
    const mounted = host.mount(place, code.textContent, false);
    drawn.push(() => {
      mounted.destroy();
      place.remove();
      pre.hidden = false;
    });
  }
  return () => {
    for (const undo of drawn) undo();
  };
}
