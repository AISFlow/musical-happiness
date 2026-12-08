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

import { NOTE_QUERY_LANGUAGE } from './note-query-read.ts';
import type { SlashEntry } from './slash-menu.ts';

export {
  NOTE_QUERY_LANGUAGE,
  NOTE_QUERY_SELECTOR,
  mountNoteQueries,
  type MountedNoteQuery,
  type NoteQueryHost,
} from './note-query-read.ts';

/** What a new one asks: the pages changed last. */
export const NEW_NOTE_QUERY = '{\n  "tagPrefix": "",\n  "sortBy": "updated_at",\n  "limit": 20\n}';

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
