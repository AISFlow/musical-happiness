/**
 * A lens of the reader's work as the one list that is drawn: its cards in the order chosen,
 * under a heading for each group, headings and cards alike an entry.
 */
import {
  DUE_WINDOWS,
  dueWindow,
  type DueWindow,
  type WorkGrouping,
  type WorkItem,
  type WorkReader,
  type WorkSorting,
} from './my-work.ts';
import { foldCase } from './text.ts';
import type { Container, PropertyOption } from './wire.ts';

/** What a group is of; a status is told by its label, which boards share, not by its option. */
export type WorkGroupOf =
  | { readonly by: 'due'; readonly window: DueWindow }
  | { readonly by: 'board'; readonly board: Container }
  | { readonly by: 'status'; readonly status: PropertyOption | undefined }
  | { readonly by: 'done' };

export type WorkEntry =
  | {
      readonly kind: 'group';
      readonly key: string;
      readonly of: WorkGroupOf;
      readonly count: number;
    }
  | { readonly kind: 'card'; readonly key: string; readonly item: WorkItem };

interface Group {
  readonly key: string;
  readonly of: WorkGroupOf;
  /** Where it stands among the groups, before its name does. */
  readonly rank: number;
  readonly name: string;
}

type Compare = (first: string, second: string) => number;

const collators = new Map<string, Compare>();

/** Names in the order of the reader's language, `Card 2` before `Card 10`. */
function byName(locale: string): Compare {
  let compare = collators.get(locale);
  if (!compare) {
    compare = new Intl.Collator(locale, { numeric: true }).compare;
    collators.set(locale, compare);
  }
  return compare;
}

/** By their characters, which for days is the earlier first; none after every other. */
function byText(first: string | undefined, second: string | undefined): number {
  if (first === second) return 0;
  if (first === undefined) return 1;
  if (second === undefined) return -1;
  return first < second ? -1 : 1;
}

export function sortWork(
  items: readonly WorkItem[],
  sorting: WorkSorting,
  locale: string,
): WorkItem[] {
  const names = byName(locale);
  return items.toSorted((first, second) => {
    const a = first.card;
    const b = second.card;
    const primary = {
      due: () => byText(first.dueDay, second.dueDay),
      updated: () => b.updatedAt - a.updatedAt,
      board: () => names(first.on.board.title, second.on.board.title),
    }[sorting]();
    // The identifier last, so that cards alike in all else keep their places.
    return primary || names(a.title, b.title) || byText(a.id, b.id);
  });
}

function groupOf(item: WorkItem, grouping: WorkGrouping, reader: WorkReader): Group {
  if (grouping === 'due') {
    const window = dueWindow(item, reader);
    const rank = DUE_WINDOWS.indexOf(window);
    return { key: `due:${window}`, of: { by: 'due', window }, rank, name: '' };
  }
  const { on, done, status } = item;
  if (grouping === 'board') {
    const { board } = on;
    return { key: `board:${board.id}`, of: { by: 'board', board }, rank: 0, name: board.title };
  }
  if (done) return { key: 'done', of: { by: 'done' }, rank: Infinity, name: '' };
  const label = status ? foldCase(status.label) : '';
  // By how far along its board a status is; those without one after them.
  const rank = status && on.status ? on.status.options.indexOf(status) : Number.MAX_SAFE_INTEGER;
  return { key: `status:${label}`, of: { by: 'status', status }, rank, name: label };
}

/** The items in groups, each under its heading, in the order the items came in within one. */
export function workEntries(
  items: readonly WorkItem[],
  grouping: WorkGrouping,
  reader: WorkReader,
  locale: string,
): WorkEntry[] {
  const groups = new Map<string, { group: Group; items: WorkItem[] }>();
  for (const item of items) {
    const group = groupOf(item, grouping, reader);
    const there = groups.get(group.key);
    if (!there) groups.set(group.key, { group, items: [item] });
    else {
      there.items.push(item);
      if (group.rank < there.group.rank) there.group = group;
    }
  }
  const names = byName(locale);
  return [...groups.values()]
    .toSorted((first, second) => {
      const a = first.group;
      const b = second.group;
      if (a.rank !== b.rank) return a.rank < b.rank ? -1 : 1;
      return names(a.name, b.name) || byText(a.key, b.key);
    })
    .flatMap(({ group, items }): WorkEntry[] => [
      { kind: 'group', key: group.key, of: group.of, count: items.length },
      ...items.map((item): WorkEntry => ({ kind: 'card', key: item.card.id, item })),
    ]);
}
