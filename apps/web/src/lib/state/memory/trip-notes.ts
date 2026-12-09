/**
 * The notes of the trips in memory, as the server keeps them: pages at the top
 * of their trip (`world.blocks`, type `page`), each with its section and day in
 * its fields and its place in `order`, so that their rooms, versions and
 * comments are a page's. A trip begins with an overview, a note a day (90 at
 * most) and the Plan B; a note added goes where it is put, the others renumbered.
 */
import type { DocNode } from '../../editor/schema.ts';
import type { BodyWrite } from '../backend-model.ts';
import type {
  NewTripNote,
  TripNote,
  TripNoteComments,
  TripNoteDetail,
  TripNotePatch,
  TripSectionKind,
} from '../trip-types.ts';

import { memberRole } from './container-access.ts';
import * as comments from './page-comments.ts';
import { spreadOrders } from './page-tree.ts';
import { withMemoryReactions } from './reactions.ts';
import { fail } from './refuse.ts';
import type { StoredBlock, World } from './world.ts';

/** The most days a trip begins with a note of. */
const MAX_SEEDED_DAYS = 90;
const SECTIONS: readonly TripSectionKind[] = ['overview', 'day', 'plan_b'];
const DATE = /^\d{4}-\d\d-\d\d$/;

interface Counted {
  done: number;
  total: number;
}

function countTasks(node: unknown, into: Counted): void {
  if (!node || typeof node !== 'object') return;
  const { type, attrs, content } = node as {
    type?: string;
    attrs?: { checked?: boolean };
    content?: unknown[];
  };
  if (type === 'taskItem') {
    into.total += 1;
    if (attrs?.checked) into.done += 1;
  }
  for (const child of content ?? []) countTasks(child, into);
}

/** A note as the contract has it, from its page. */
export function noteOf(block: StoredBlock): TripNoteDetail {
  const tasks = { done: 0, total: 0 };
  countTasks(block.body, tasks);
  const day = block.fields.dayDate;
  return {
    id: block.id,
    tripId: block.containerId,
    title: block.title,
    sectionKind: (block.fields.tripSectionKind as TripSectionKind | undefined) ?? 'day',
    ...(typeof day === 'string' ? { dayDate: day } : {}),
    order: typeof block.fields.order === 'string' ? block.fields.order : '',
    body: block.body ?? null,
    tasksDone: tasks.done,
    tasksTotal: tasks.total,
    createdAt: block.createdAt,
    createdBy: block.createdBy,
    modifiedBy: block.modifiedBy,
    updatedAt: block.updatedAt,
  };
}

/** The pages of the trip that are its notes, in their order. */
/** Where a note is among the trip's (`fields.order`, a key of `spreadOrders`). */
function orderOf(block: StoredBlock): string {
  return typeof block.fields.order === 'string' ? block.fields.order : '';
}

function notePages(world: World, tripId: string): StoredBlock[] {
  return [...world.blocks.values()]
    .filter(
      (block) =>
        block.containerId === tripId &&
        block.type === 'page' &&
        block.parentId === '' &&
        block.deletedAt === undefined,
    )
    .sort((a, b) => {
      const [x, y] = [orderOf(a), orderOf(b)];
      return x < y ? -1 : x > y ? 1 : a.createdAt - b.createdAt;
    });
}

/** A note as a trip's read lists it: its body as stored. */
function listed(block: StoredBlock): TripNote {
  const note = noteOf(block);
  return { ...note, body: note.body as TripNote['body'] };
}

/** The trip's notes, in their order. */
export function notesOf(world: World, tripId: string): TripNote[] {
  return notePages(world, tripId).map(listed);
}

/** Gives the pages orders spread in the order given. */
function renumber(pages: readonly StoredBlock[]): void {
  const orders = spreadOrders(pages.length);
  pages.forEach((page, at) => {
    page.fields = { ...page.fields, order: orders[at] };
  });
}

function addDays(date: string, days: number): string {
  const at = new Date(`${date}T00:00:00Z`);
  at.setUTCDate(at.getUTCDate() + days);
  return at.toISOString().slice(0, 10);
}

/** The notes a trip begins with: an overview, a note a day of its dates, and the Plan B. */
export function seedNotes(
  world: World,
  tripId: string,
  userId: string,
  dates: { startDate?: string | undefined; endDate?: string | undefined },
): void {
  const { startDate, endDate } = dates;
  const span =
    startDate && endDate
      ? Math.round((Date.parse(endDate) - Date.parse(startDate)) / 86_400_000)
      : startDate
        ? 0
        : -1;
  const days: [string, string | undefined][] =
    startDate && span >= 0
      ? Array.from({ length: Math.min(span + 1, MAX_SEEDED_DAYS) }, (_, i) => [
          `Day ${i + 1}`,
          addDays(startDate, i),
        ])
      : [['Day 1', undefined]];
  const seeds: [string, TripSectionKind, string | undefined][] = [
    ['개요 · 예약 · 준비', 'overview', undefined],
    ...days.map(([title, day]): [string, TripSectionKind, string | undefined] => [
      title,
      'day',
      day,
    ]),
    ['후보 (Plan B)', 'plan_b', undefined],
  ];
  const pages = seeds.map(([title, section, day]) =>
    newPage(world, tripId, userId, title, section, day),
  );
  renumber(pages);
  for (const page of pages) world.blocks.set(page.id, page);
}

function newPage(
  world: World,
  tripId: string,
  userId: string,
  title: string,
  section: TripSectionKind,
  day: string | undefined,
): StoredBlock {
  const now = world.now();
  return {
    id: world.newId(),
    containerId: tripId,
    parentId: '',
    createdBy: userId,
    modifiedBy: userId,
    type: 'page',
    title,
    fields: { tripSectionKind: section, ...(day ? { dayDate: day } : {}) },
    body: null,
    createdAt: now,
    updatedAt: now,
  };
}

function checkNote(section: TripSectionKind, day: string | null | undefined): void {
  if (!SECTIONS.includes(section)) fail(400, 'no such section', { field: 'sectionKind' });
  if (day !== null && day !== undefined && (section !== 'day' || !DATE.test(day))) {
    fail(400, 'a day only of a day note, as YYYY-MM-DD', { field: 'dayDate' });
  }
}

/** Puts `page` after `after` (empty: first; none: last) among the trip's other notes. */
function place(world: World, page: StoredBlock, after: string | null | undefined): void {
  const others = notePages(world, page.containerId).filter((one) => one.id !== page.id);
  const at =
    after === undefined || after === null
      ? others.length
      : after === ''
        ? 0
        : others.findIndex((one) => one.id === after) + 1;
  if (at === 0 && after) fail(400, 'no such note to go after', { field: 'after' });
  renumber([...others.slice(0, at), page, ...others.slice(at)]);
}

/** The notes' calls of the memory backend, for who may read or edit the trip. */
export class MemoryTripNoteWrites {
  readonly #world: World;
  readonly #userId: string;

  constructor(world: World, userId: string) {
    this.#world = world;
    this.#userId = userId;
  }

  page(tripId: string, noteId: string): StoredBlock {
    const page = this.#world.blocks.get(noteId);
    if (page?.type !== 'page' || page.containerId !== tripId || page.deletedAt !== undefined) {
      fail(404, 'no such note');
    }
    return page;
  }

  add(tripId: string, draft: NewTripNote): TripNote {
    const section = draft.sectionKind ?? 'day';
    checkNote(section, draft.dayDate);
    const title = draft.title?.trim() || 'Day';
    const page = newPage(
      this.#world,
      tripId,
      this.#userId,
      title,
      section,
      draft.dayDate ?? undefined,
    );
    this.#world.blocks.set(page.id, page);
    place(this.#world, page, draft.after);
    return listed(page);
  }

  patch(tripId: string, noteId: string, patch: TripNotePatch): TripNote {
    const page = this.page(tripId, noteId);
    const section = patch.sectionKind ?? (page.fields.tripSectionKind as TripSectionKind);
    const day =
      section !== 'day'
        ? undefined
        : patch.dayDate === null
          ? undefined
          : (patch.dayDate ?? (page.fields.dayDate as string | undefined));
    checkNote(section, day);
    if (patch.body !== undefined) {
      if (patch.readAt === undefined || patch.readAt === null) {
        fail(400, 'a body is written with readAt', { field: 'readAt' });
      }
      if (patch.readAt < page.updatedAt) fail(409, 'the note changed since it was read');
      page.body = (patch.body ?? null) as DocNode | null;
    }
    if (patch.title !== undefined && patch.title !== null) {
      if (!patch.title.trim()) fail(400, 'title is required', { field: 'title' });
      page.title = patch.title;
    }
    const { dayDate: _day, ...fields } = page.fields;
    page.fields = { ...fields, tripSectionKind: section, ...(day ? { dayDate: day } : {}) };
    page.modifiedBy = this.#userId;
    page.updatedAt = this.#world.now();
    if (patch.after !== undefined) place(this.#world, page, patch.after);
    return listed(page);
  }

  remove(tripId: string, noteId: string): void {
    const page = this.page(tripId, noteId);
    page.deletedAt = this.#world.now();
  }

  /** The comments of the notes, as a page's, by the role on the trip; each call after `gate`. */
  comments(gate: () => Promise<void>): TripNoteComments {
    const on = (tripId: string, noteId: string) => ({
      world: this.#world,
      userId: this.#userId,
      wikiId: tripId,
      pageId: noteId,
      containerKind: 'trip' as const,
    });
    return {
      comments: async (tripId, noteId) => {
        await gate();
        return comments
          .commentsOf(on(tripId, noteId))
          .map((comment) => withMemoryReactions(this.#world, comment));
      },
      createComment: async (tripId, noteId, body: DocNode) => {
        await gate();
        return comments.createComment(on(tripId, noteId), body);
      },
      patchComment: async (tripId, noteId, id, write: BodyWrite) => {
        await gate();
        return comments.patchComment(on(tripId, noteId), id, write);
      },
      deleteComment: async (tripId, noteId, id) => {
        await gate();
        comments.deleteComment(on(tripId, noteId), id);
      },
      restoreComment: async (tripId, noteId, id) => {
        await gate();
        return comments.restoreComment(on(tripId, noteId), id);
      },
      commentVersions: async (tripId, noteId, id) => {
        await gate();
        return comments.versionsOf(on(tripId, noteId), id);
      },
    };
  }

  /** Who may edit the trip: refused (403) to the others. */
  mayWrite(tripId: string): void {
    const role = memberRole(this.#world, this.#userId, tripId, 'trip');
    if (role !== 'admin' && role !== 'editor') fail(403, 'access denied to trip');
  }
}
