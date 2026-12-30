/**
 * Chapters and lectures of a list made one after the other (`BulkLectureDialog`), as one step
 * of undo.
 *
 * Once something of the list is made, what is left of it is kept here, with the chapter it goes
 * in: read again from where the list came from, it would have what is made in it once more. A
 * create whose answer was lost may have been carried out all the same: before it is sent again
 * the outline is read, and what it made is taken for made.
 */
import { comparePlaces } from '$lib/logic/page-tree.ts';
import type { SyllabusItem } from '$lib/logic/lecture-syllabus.ts';
import type { CourseUnit } from '$lib/state/course-types.ts';
import type { CourseStore } from '$lib/state/course.svelte.ts';

/** What there is to make, and the chapter its first lectures go in; empty for none. */
export interface Listed {
  readonly items: readonly SyllabusItem[];
  readonly parentId: string;
}

/** One opening of the dialog: what a batch begun in an earlier one answers is not told in it. */
interface Opening {
  /** The units there were as its first batch began, and those it has made since. */
  known: string[] | undefined;
  stopping: boolean;
  /** The last create failed, and it is not known whether the server carried it out. */
  unsure: boolean;
}

const opened = (): Opening => ({ known: undefined, stopping: false, unsure: false });

/** Whether `unit` is what making `item` leaves. */
const isMadeOf = (unit: CourseUnit, item: SyllabusItem): boolean =>
  unit.kind === item.kind &&
  unit.title === item.title.trim() &&
  (unit.amount ?? null) === item.amount &&
  (item.amount === null || unit.amountUnit === (item.amountUnit ?? 'minutes'));

/**
 * Many units made by `work`, with the `groupId` it is given: one step of undo. What is read
 * again after each new unit, the reader's progress and the schedule, is read once at the end.
 */
async function inOneStep(
  course: CourseStore,
  work: (groupId: string) => Promise<void>,
): Promise<void> {
  const releases = [course.progress.hold(), course.schedule.hold()];
  try {
    await course.workspace.undo.group(work);
  } finally {
    void course.progress.refreshMine();
    void course.schedule.refresh();
    for (const release of releases) release();
  }
}

export class LectureBatch {
  /** What is left of a list of which something is made; undefined before that. */
  rest = $state.raw<Listed | undefined>(undefined);
  /** How far a batch under way is. */
  adding = $state.raw<{ done: number; total: number } | undefined>(undefined);
  /** What a batch that did not come to its end did. */
  partial = $state.raw<{ done: number; left: number } | undefined>(undefined);
  #opening = opened();

  /** Begins anew: a batch under way stops after the unit it is making, and is not told of here. */
  reset(): void {
    this.#opening.stopping = true;
    this.#opening = opened();
    this.rest = undefined;
    this.adding = undefined;
    this.partial = undefined;
  }

  /** Stops the batch under way after the unit it is making. */
  stop(): void {
    this.#opening.stopping = true;
  }

  /** Makes what is `listed`: true once all of it is made, and is still asked for. */
  async add(course: CourseStore, listed: Listed): Promise<boolean> {
    if (this.adding) return false;
    const opening = this.#opening;
    const { items } = listed;
    const total = items.length;
    let { parentId } = listed;
    let done = 0;
    opening.stopping = false;
    opening.known ??= course.units.map((unit) => unit.id);
    const { known } = opening;
    this.partial = undefined;
    this.adding = { done, total };
    await inOneStep(course, async (groupId) => {
      for (const item of items) {
        const madeId = await this.#make(course, opening, item, parentId, groupId);
        if (madeId === undefined) return;
        known.push(madeId);
        if (item.kind === 'chapter') parentId = madeId;
        done += 1;
        if (opening === this.#opening) this.adding = { done, total };
        if (opening.stopping) return;
      }
    });
    if (opening !== this.#opening) return false;
    this.adding = undefined;
    if (done === total) return true;
    if (done > 0 || this.rest) this.rest = { items: items.slice(done), parentId };
    this.partial = { done, left: total - done };
    return false;
  }

  /** The identifier of the unit `item` is now; undefined (told) where it could not be made. */
  async #make(
    course: CourseStore,
    opening: Opening,
    item: SyllabusItem,
    parentId: string,
    groupId: string,
  ): Promise<string | undefined> {
    const { kind, amount } = item;
    const under = kind === 'chapter' ? '' : parentId;
    if (opening.unsure) {
      let units: readonly CourseUnit[];
      try {
        units = await course.rereadUnits();
      } catch (error) {
        course.workspace.report('save', error);
        return undefined;
      }
      opening.unsure = false;
      const last = units
        .filter((unit) => unit.parentId === under)
        .sort(comparePlaces)
        .at(-1);
      if (last && !opening.known?.includes(last.id) && isMadeOf(last, item)) return last.id;
    }
    const made = await course.createUnit(
      {
        kind,
        title: item.title.trim(),
        ...(under === '' ? {} : { parentId: under }),
        ...(kind === 'chapter' || amount === null
          ? {}
          : { amount, amountUnit: item.amountUnit ?? 'minutes' }),
      },
      groupId,
    );
    opening.unsure = made === undefined;
    return made?.id;
  }
}
