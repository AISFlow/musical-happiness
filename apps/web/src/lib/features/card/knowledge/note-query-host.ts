/**
 * What the questions of the notes in a body ask and lead to (editor/note-query.ts):
 * `queryNotes` of the workspace, and the page a row is. What draws them
 * (NoteQueryBlock.svelte) is fetched the first time one is drawn; the block
 * is its text until then, and stays it where the fetch fails.
 */
import type { MountedNoteQuery, NoteQueryHost } from '$lib/editor/note-query.ts';
import { m } from '$lib/i18n/paraglide/messages.js';
import type { NoteQuery, NoteRow, NotesFound } from '$lib/state/knowledge-types.ts';

/** What a question asks, and where what it finds leads. */
export interface NoteQuestions {
  ask(query: NoteQuery, signal: AbortSignal): Promise<NotesFound>;
  /** Where a page found is, for a link to it. */
  href(row: NoteRow): string | undefined;
  /** Opens a page found inside the app. */
  open(row: NoteRow): void;
}

/** The question a block's text is, or what is wrong with it. */
export function parseNoteQuery(
  text: string,
): { ok: true; query: NoteQuery } | { ok: false; problem: string } {
  let read: unknown;
  try {
    read = JSON.parse(text.trim() === '' ? '{}' : text);
  } catch (error) {
    return { ok: false, problem: error instanceof Error ? error.message : String(error) };
  }
  if (typeof read !== 'object' || read === null || Array.isArray(read)) {
    return { ok: false, problem: m.knowledge_note_query_not_object() };
  }
  return { ok: true, query: read };
}

/** Draws what the questions find, once the drawing has been fetched. */
export function noteQueryHost(questions: NoteQuestions): NoteQueryHost {
  return {
    mount(target, source, editable, rewrite, onReady) {
      let mounted: MountedNoteQuery | undefined;
      let gone = false;
      let latest = { source, editable };
      void import('./note-query-mount.svelte.ts').then(
        ({ mountNoteQueryBlock }) => {
          if (gone) return;
          mounted = mountNoteQueryBlock(target, questions, latest.source, latest.editable, rewrite);
          onReady?.();
        },
        (error: unknown) => {
          // The block stays its text, which is what it is: a reload fetches the drawing again.
          console.error(error);
        },
      );
      return {
        update(next, nowEditable) {
          latest = { source: next, editable: nowEditable };
          mounted?.update(next, nowEditable);
        },
        destroy() {
          gone = true;
          mounted?.destroy();
        },
      };
    },
  };
}
