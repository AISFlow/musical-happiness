/**
 * The outline of one open course as `TreeContainer` has it: the course and its chapters and
 * units, what each step with them asks of the server, and the units the reader watches.
 * `CourseStore` (`course.svelte.ts`) adds the rest of the course.
 */
import { isEmptyDoc } from '../editor/schema.ts';
import type { PagePlace } from '../logic/page-moves.ts';
import type { Container } from '../logic/wire.ts';

import type { Courses, CourseUnit, CourseUnitDetail, UnitDraft } from './backend.ts';
import { TreeContainer } from './tree-container.svelte.ts';
import type { UnitStore } from './unit.svelte.ts';
import type { Workspace } from './workspace.svelte.ts';

export abstract class CourseOutline extends TreeContainer<
  CourseUnit,
  CourseUnitDetail,
  UnitDraft,
  UnitStore
> {
  readonly courseId: string;

  #watchingIds: Set<string> | undefined;
  #watchingLoad: Promise<Set<string> | undefined> | undefined;
  /** The switches noted since the reading of the list under way began: they win over it. */
  // eslint-disable-next-line svelte/prefer-svelte-reactivity -- nothing that is drawn reads it
  readonly #watchingSwitched = new Map<string, boolean>();

  constructor(workspace: Workspace, courseId: string) {
    super({
      workspace,
      containerId: courseId,
      joinsByWrite: false,
      changeStep: 'changeCourse',
    });
    this.courseId = courseId;
  }

  get course(): Container | undefined {
    return this.container;
  }

  set course(course: Container | undefined) {
    this.container = course;
  }

  get units(): CourseUnit[] {
    return this.items;
  }

  set units(units: CourseUnit[]) {
    this.items = units;
  }

  get pages(): readonly CourseUnit[] {
    return this.items;
  }

  get openUnit(): UnitStore | undefined {
    return this.openItem;
  }

  set openUnit(unit: UnitStore | undefined) {
    this.openItem = unit;
  }

  protected get courses(): Courses {
    const courses = this.workspace.backend.course;
    if (!courses) throw new Error('this backend has no courses');
    return courses;
  }

  page(id: string | undefined): CourseUnit | undefined {
    return this.findItem(id);
  }

  unit(unitId: string | undefined): CourseUnit | undefined {
    return this.findItem(unitId);
  }

  protected override sendCreateItem(draft: UnitDraft): Promise<CourseUnitDetail> {
    return this.courses.createUnit(this.courseId, draft);
  }

  protected override async itemHasBody(unitId: string): Promise<boolean> {
    const { kind, body } = await this.courses.unit(this.courseId, unitId);
    return kind === 'unit' && body !== null && !isEmptyDoc(body);
  }

  protected override sendDeleteItem(unitId: string): Promise<void> {
    return this.courses.deleteUnit(this.courseId, unitId);
  }

  protected override sendRestoreItem(unitId: string): Promise<CourseUnitDetail> {
    return this.courses.restoreUnit(this.courseId, unitId);
  }

  protected override sendMoveItem(unitId: string, to: PagePlace): Promise<CourseUnitDetail> {
    return this.courses.moveUnit(this.courseId, unitId, to);
  }

  protected override sendPatchItemTitle(unitId: string, title: string): Promise<CourseUnitDetail> {
    return this.courses.patchUnit(this.courseId, unitId, { title });
  }

  async isWatchingUnit(unitId: string): Promise<boolean | undefined> {
    if (this.#watchingIds) return this.#watchingIds.has(unitId);
    const workspaceId = this.workspace.info?.id;
    const meId = this.workspace.me?.id;
    if (!workspaceId || !meId) return undefined;
    if (!this.#watchingLoad) {
      this.#watchingSwitched.clear();
      this.#watchingLoad = this.courses
        .watching(workspaceId, meId)
        .then((ids) => {
          // eslint-disable-next-line svelte/prefer-svelte-reactivity -- non-rendered subscription cache
          const set = new Set(ids);
          for (const [id, watching] of this.#watchingSwitched) {
            if (watching) set.add(id);
            else set.delete(id);
          }
          this.#watchingIds = set;
          return set;
        })
        // dropped: unread, whether one watches is unknown: undefined, as the method says
        .catch(() => undefined)
        .finally(() => {
          this.#watchingLoad = undefined;
        });
    }
    const set = await this.#watchingLoad;
    return set?.has(unitId);
  }

  /** Takes a switch of the reader's into the list, and into the reading of it under way. */
  noteWatching(unitId: string, watching: boolean): void {
    if (this.#watchingLoad) this.#watchingSwitched.set(unitId, watching);
    if (!this.#watchingIds) return;
    if (watching) this.#watchingIds.add(unitId);
    else this.#watchingIds.delete(unitId);
  }

  /** The units watched are read anew when next asked for. */
  protected forgetWatching(): void {
    this.#watchingIds = undefined;
  }
}
