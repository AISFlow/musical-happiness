/**
 * One open unit of a course: its body, edited together in its room, its
 * comment thread (`CommentThreadStore`), and personal watch state, built on
 * `OpenTreeItem`.
 */
import {
  isBackendError,
  isOwnSpace,
  type Courses,
  type CourseUnit,
  type CourseUnitDetail,
  type UploadedFile,
} from './backend.ts';
import type { CommentThreadApi } from './comment-thread.svelte.ts';
import type { CourseStore } from './course.svelte.ts';
import { OpenTreeItem } from './open-tree-item.svelte.ts';
import type { WithReactions } from './reaction-types.ts';
import type { TransferOptions } from './transfers.svelte.ts';

function coursesOf(course: CourseStore): Courses {
  const courses = course.workspace.backend.course;
  if (!courses) throw new Error('this backend has no courses');
  return courses;
}

function unitCommentApi(course: CourseStore, unitId: string): CommentThreadApi {
  const courseId = course.courseId;
  return {
    list: () => coursesOf(course).comments(courseId, unitId),
    create: (body) => coursesOf(course).createComment(courseId, unitId, body),
    patch: (commentId, write) => coursesOf(course).patchComment(courseId, unitId, commentId, write),
    remove: (commentId) => coursesOf(course).deleteComment(courseId, unitId, commentId),
    restore: (commentId) => coursesOf(course).restoreComment(courseId, unitId, commentId),
    versions: (commentId) => coursesOf(course).commentVersions(courseId, unitId, commentId),
  };
}

export class UnitStore extends OpenTreeItem<CourseUnit, CourseUnitDetail> {
  readonly course: CourseStore;
  readonly unitId: string;

  watching = $state<boolean | undefined>(undefined);
  watchingBusy = $state(false);

  #watchGen = 0;

  constructor(course: CourseStore, unitId: string, options: { speculative?: boolean } = {}) {
    super({
      workspace: course.workspace,
      containerId: course.courseId,
      itemId: unitId,
      speculative: options.speculative,
      commentHost: {
        role: () => course.role,
        permissions: () => course.shownPermissions,
        joinable: () => course.joinable,
        api: unitCommentApi(course, unitId),
      },
    });
    this.course = course;
    this.unitId = unitId;
  }

  get canWatch(): boolean {
    const { info, me } = this.course.workspace;
    return Boolean(info?.id && me?.id && !isOwnSpace(info));
  }

  protected override readItem(): Promise<WithReactions<CourseUnitDetail>> {
    const courses = this.course.workspace.backend.course;
    if (!courses) return Promise.reject(new Error('this backend has no courses'));
    return courses.unit(this.course.courseId, this.unitId);
  }

  protected override isStillSpeculative(): boolean {
    return this.course.isSpeculativeUnit(this.unitId);
  }

  protected override onSpeculativeFailed(): void {
    this.course.clearSpeculativeUnit(this.unitId);
  }

  protected override isNonBodyItem(detail: CourseUnitDetail): boolean {
    return detail.kind === 'chapter';
  }

  protected override onCommented(): void {
    if (this.canWatch) this.#noteWatching(true);
  }

  protected override extraRead(): Promise<void> {
    return this.#readWatch();
  }

  protected override sendUpload(file: File, options: TransferOptions): Promise<UploadedFile> {
    return this.course.workspace.backend.upload(this.course.courseId, file, options);
  }

  /** Reads whether the reader watches the unit; a switch under way wins over what it says. */
  async #readWatch(): Promise<void> {
    if (!this.canWatch) return;
    this.#watchGen += 1;
    const gen = this.#watchGen;
    const isWatching = await this.course.isWatchingUnit(this.unitId);
    if (
      !this.isClosed &&
      gen === this.#watchGen &&
      isWatching !== undefined &&
      !this.watchingBusy
    ) {
      this.watching = isWatching;
    }
  }

  /**
   * Switches watching: shown at once, and taken again once the server has it,
   * over a reading answered meanwhile. Refused, it goes back, in the course's
   * list too, which outlives the unit, and is reported while the course is
   * open, the unit left or not. Ending a watch that is gone already (404)
   * leaves it ended.
   */
  async setWatching(next: boolean): Promise<void> {
    if (!this.canWatch || this.watchingBusy) return;
    const courses = this.course.workspace.backend.course;
    const workspaceId = this.course.workspace.info?.id;
    const meId = this.course.workspace.me?.id;
    const before = this.watching;
    if (!courses || !workspaceId || !meId || before === undefined) return;
    this.#noteWatching(next);
    this.watchingBusy = true;
    try {
      if (next) await courses.watchUnit(workspaceId, this.unitId, meId);
      else await courses.unwatchUnit(workspaceId, this.unitId, meId);
      this.#noteWatching(next);
    } catch (error) {
      if (!next && isBackendError(error) && error.status === 404) {
        this.#noteWatching(false);
      } else {
        this.#noteWatching(before);
        // Not once the course is closed: the workspace has moved on, and a late 401 would
        // sign it out.
        if (!this.course.isClosed()) this.course.workspace.report('save', error);
      }
    } finally {
      this.watchingBusy = false;
    }
  }

  /** Takes `watching` here and in the course's list, over any reading under way. */
  #noteWatching(watching: boolean): void {
    this.#watchGen += 1;
    this.watching = watching;
    this.course.noteWatching(this.unitId, watching);
  }

  /** Applies an authoritative restored `CourseUnitDetail` immediately (W1.4). */
  applyRestored(detail: CourseUnitDetail): void {
    if (this.isClosed || detail.kind === 'chapter') return;
    this.applyDetail(detail);
    const { body: _body, createdBy: _cb, modifiedBy: _mb, ...summary } = detail;
    this.course.receiveUnit(summary);
  }

  unitChanged(unit: CourseUnit): void {
    this.itemChanged(unit);
  }
}
