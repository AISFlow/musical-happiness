/**
 * Draws NoteQueryBlock.svelte into a block of a body (editor/note-query.ts),
 * with props that follow the block's text as it changes: the chunk of the
 * questions of the notes, fetched the first time one is drawn.
 */
import { mount, unmount } from 'svelte';

import type { MountedNoteQuery } from '$lib/editor/note-query.ts';

import NoteQueryBlock from './NoteQueryBlock.svelte';
import type { NoteQuestions } from './note-query-host.ts';

export function mountNoteQueryBlock(
  target: HTMLElement,
  questions: NoteQuestions,
  source: string,
  editable: boolean,
  rewrite?: (source: string) => void,
): MountedNoteQuery {
  const props = $state({ questions, source, editable, rewrite });
  const block = mount(NoteQueryBlock, { target, props });
  return {
    update(next, nowEditable) {
      props.source = next;
      props.editable = nowEditable;
    },
    destroy() {
      void unmount(block);
    },
  };
}
