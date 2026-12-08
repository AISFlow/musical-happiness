/**
 * What the bodies of a board's cards, and of a wiki's pages, are given to
 * draw and to put their references with (`BodyReferences`): the titles the
 * workspace holds (`referenceTitles`), the places the app leads to, and what
 * `[[` and `#` offer.
 */
import { cardNumberText } from '$lib/logic/card-numbers.ts';
import { titleKey } from '$lib/logic/title-links.ts';
import type { BodyReferences } from '$lib/editor/body-editor.ts';
import { STUB_VALUE_PREFIX } from '$lib/editor/stub-links.ts';
import { m } from '$lib/i18n/paraglide/messages.js';
import type { BoardStore } from '$lib/state/board.svelte.ts';
import { referenceTitles } from '$lib/state/reference-titles.svelte.ts';
import type { NoteRow } from '$lib/state/knowledge-types.ts';
import type { LinkedBlock } from '$lib/state/references.ts';
import type { Workspace } from '$lib/state/workspace.svelte.ts';

import { noteQueryHost } from './knowledge/note-query-host.ts';

/** Where the bodies are: a board, whose cards `[[` offers before anything is typed, or a wiki. */
export type BodiesPlace = BoardStore | { workspace: Workspace };

/**
 * What the list after `[[` or `#` says of a card or a page: a card's number,
 * its icon and title, and where it is when that is elsewhere.
 */
function offered(place: BodiesPlace, linked: LinkedBlock): string {
  const number = linked.number === undefined ? '' : `${cardNumberText(linked.number)} `;
  const title = linked.title || m.editor_reference_untitled();
  const called = linked.alias ? m.editor_reference_alias({ alias: linked.alias, title }) : title;
  const name = `${number}${linked.icon === '' ? '' : `${linked.icon} `}${called}`;
  if (linked.kind === 'page') return `${name} · ${m.editor_reference_page()}`;
  if (linked.kind === 'unit') return `${name} · ${m.editor_reference_unit()}`;
  if ('boardId' in place && linked.containerId === place.boardId) return name;
  const where = place.workspace.containers.find((each) => each.id === linked.containerId);
  return where ? `${name} · ${where.title || m['Sidebar.untitled-board']()}` : name;
}

/** A page a question of the notes found, as a reference names it. */
function linkedOfNote(row: NoteRow): LinkedBlock {
  const { id, title, icon, containerId } = row;
  return { id, kind: 'page', title, icon, containerId, containerKind: 'wiki' };
}

/** What is drawn of the references in the bodies of `place`; `around` is the card or the page the bodies are of, which `[[` does not offer. */
export function bodyReferences(place: BodiesPlace, around?: string): BodyReferences {
  const board = 'realCards' in place ? place : undefined;
  const titles = referenceTitles(place.workspace);
  const wikiId = 'wikiId' in place && typeof place.wikiId === 'string' ? place.wikiId : undefined;
  const knowledge = place.workspace.backend.knowledge;
  /** A link by title is put, waiting for its page, in a wiki's page alone. */
  const waiting = (query: string, found: readonly LinkedBlock[]) => {
    const title = query.trim();
    if (!wikiId || !knowledge || title === '') return [];
    const named = found.some(
      (linked) =>
        titleKey(linked.title) === titleKey(title) ||
        (linked.alias !== undefined && titleKey(linked.alias) === titleKey(title)),
    );
    if (named || /[[\]|\n]/.test(title)) return [];
    return [{ value: `${STUB_VALUE_PREFIX}${title}`, label: m.editor_reference_stub({ title }) }];
  };
  return {
    shown: (id) => {
      const linked = titles.of(id);
      if (!linked) return linked;
      // No reference names a view: one that holds a view's identifier names nothing.
      if (linked.kind === 'view') return null;
      const { title, icon, kind } = linked;
      return { title, icon, kind, href: titles.places?.href(linked) };
    },
    open: (id) => {
      const linked = titles.of(id);
      if (linked && linked.kind !== 'view') titles.places?.open(linked);
    },
    search: async (query) => {
      const found = await titles.search(query, board);
      return [
        ...found
          .filter((linked) => linked.id !== around)
          .map((linked) => ({ value: linked.id, label: offered(place, linked) })),
        ...waiting(query, found),
      ];
    },
    // In a wiki there is no board whose cards `#` would name.
    ...(board && {
      numbered: (typed: string) =>
        titles
          .onBoard(typed, board, around)
          .map((linked) => ({ value: linked.id, label: offered(place, linked) })),
    }),
    ...(wikiId &&
      knowledge && {
        stub: (title: string) => {
          void knowledge.pageFromStub(wikiId, title).then(
            (made) => {
              titles.places?.open({
                id: made.pageId,
                kind: 'page',
                title: made.title,
                icon: '',
                containerId: wikiId,
                containerKind: 'wiki',
              });
            },
            (error: unknown) => {
              place.workspace.report('save', error);
            },
          );
        },
      }),
    ...(knowledge && {
      notes: noteQueryHost({
        ask: (query, signal) => knowledge.queryNotes(place.workspace.info?.id ?? '', query, signal),
        href: (row) => titles.places?.href(linkedOfNote(row)),
        open: (row) => {
          titles.places?.open(linkedOfNote(row));
        },
      }),
    }),
    named: (address) => titles.places?.named(address),
    // What a pasted address names becomes a reference only if it is no view.
    seen: async (id) => (await titles.seen(id)) && titles.of(id)?.kind !== 'view',
  };
}
