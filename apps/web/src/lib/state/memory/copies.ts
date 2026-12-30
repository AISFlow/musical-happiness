/**
 * What a copy of a board or a wiki takes (`duplicateContainer`), as the server
 * copies: its blocks but the comments, with what is typed in them now, and
 * the files they show given copies of their own on the copy; and how a copy,
 * or the board of an archive, is stored.
 */
import type { DocNode } from '../../editor/schema.ts';
import { studyDaysIncludes, todayInTimeZone } from '../../logic/course-schedule.ts';
import { parseCalendarDate, type CalendarDate } from '../../logic/dates.ts';
import { nextStudyDay } from '../../logic/lecture-pacing.ts';
import type { Container } from '../../logic/wire.ts';
import { effectiveTimeZone } from '../schedule-day.svelte.ts';

import { settingsOf } from './account.ts';
import { parseIsoDateDays } from './archive.ts';
import { flushContainers } from './bodies.ts';
import { numberBlock } from './card-numbers.ts';
import { fileAsNew } from './categories.ts';
import { roleOn } from './comments.ts';
import { renameCopied } from './references.ts';
import { copy, memberOf, namesFile } from './shapes.ts';
import { oldestFirst, type StoredBlock, type World } from './world.ts';

/**
 * The blocks a copy of the board or wiki takes: all but its comments, in the
 * order the server copies them (`oldestFirst`), which is the order the cards
 * of the copy take their numbers in.
 */
export function copiedBlocks(world: World, container: { id: string }): StoredBlock[] {
  flushContainers(world, [container]);
  return world
    .blocksOf(container.id)
    .filter((block) => block.type !== 'comment')
    .sort(oldestFirst);
}

/** The language of a tag among the two the server writes its own words in. */
function writtenIn(tag: string): 'en' | 'ko' | undefined {
  const language = tag.split('-')[0]?.toLowerCase();
  return language === 'ko' || language === 'en' ? language : undefined;
}

/**
 * The title of a copy, as the server titles it: a copy of the same kind is
 * the source's with "copy" after it, a template made from a board "New
 * board template", and a board made from a template keeps the title. The
 * words are English or Korean: by the account's `language`; where that is
 * left to the device or is another language, by the first of the two the
 * browser asks for (its `Accept-Language`); failing both, English.
 */
const TEMPLATE_MARKS = new Set([
  'onboarding',
  'templateKey',
  'templateLanguage',
  'templateBaseDate',
  'templateSchedule',
]);

function isKorean(language: string): boolean {
  const asked = typeof navigator === 'undefined' ? [] : navigator.languages;
  return (writtenIn(language) ?? asked.map(writtenIn).find(Boolean)) === 'ko';
}

export function copyTitle(
  source: { title: string; isTemplate: boolean; kind?: Container['kind'] },
  asTemplate: boolean,
  language: string,
): string {
  if (source.isTemplate !== asTemplate && !asTemplate) return source.title;
  const korean = isKorean(language);
  if (source.isTemplate !== asTemplate) {
    if (source.kind === 'course') return korean ? '새 학습 템플릿' : 'New course template';
    return korean ? '새 보드 템플릿' : 'New board template';
  }
  return `${source.title} ${korean ? '사본' : 'copy'}`;
}

/**
 * Replaces an uncopied transclusion during a cross-workspace copy with a title paragraph
 * matching server `cross_workspace_copy/sanitize.rs`: readable member targets use their
 * title, and unreadable/diary/missing targets fall back to the locale's untitled label.
 */
function crossWorkspaceTransclusion(
  world: World,
  userId: string,
  sourceWorkspaceId: string,
): (id: string) => DocNode {
  const untitled = isKorean(settingsOf(world, userId).language) ? '제목 없음' : 'Untitled';
  return (id) => {
    const target = world.blocks.get(id);
    const container = target ? world.containers.get(target.containerId) : undefined;
    const readable =
      target !== undefined &&
      (target.type === 'card' || target.type === 'page' || target.type === 'unit') &&
      container !== undefined &&
      container.kind !== 'diary' &&
      container.workspaceId === sourceWorkspaceId &&
      roleOn(world.members.get(target.containerId) ?? [], userId) !== '';
    const rawTitle = readable ? target.title.replaceAll('\0', '') : '';
    const label = rawTitle.trim() === '' ? untitled : rawTitle;
    return { type: 'paragraph', content: [{ type: 'text', text: label }] };
  };
}

/** The body with the files its images and file blocks name renamed, where `rename` has another name. */
function renameFiles(node: DocNode, rename: (id: string) => string): DocNode {
  const attrs = namesFile(node)
    ? { attrs: { ...node.attrs, fileId: rename(String(node.attrs?.fileId)) } }
    : {};
  const content = node.content
    ? { content: node.content.map((each) => renameFiles(each, rename)) }
    : {};
  return { ...node, ...attrs, ...content };
}

/**
 * Gives the blocks of the copy `copyId` copies of their own of the files of
 * `sourceId` they show or attach, as the server does: a body of the copy
 * that showed the source's files could not be written again.
 */
export function giveCopiesFiles(world: World, sourceId: string, copyId: string): void {
  const copies = new Map<string, string>();
  const renamed = (fileId: string): string => {
    const file = world.files.get(fileId);
    if (file?.containerId !== sourceId) return fileId;
    let made = copies.get(fileId);
    if (made === undefined) {
      made = world.newId();
      copies.set(fileId, made);
      // The newest version alone, by nobody, as the server copies a file.
      const copied = { ...file, fileId: made, containerId: copyId, createdBy: '' };
      delete copied.versions;
      world.files.set(made, copied);
    }
    return made;
  };
  for (const block of world.blocksOf(copyId)) {
    if (block.body) block.body = renameFiles(block.body, renamed);
    if (block.file) block.file = { ...block.file, fileId: renamed(block.file.fileId) };
  }
}

/** What is copied: a board and its blocks, into a workspace. */
export interface Copied {
  source: Container;
  blocks: readonly StoredBlock[];
  workspaceId: string;
  /** Optional shared schedule to store on the copied course. */
  schedule?: { startDate: string; targetDate: string; studyDays: number } | undefined;
}

function templateScheduleOf(
  properties: Record<string, unknown>,
): { startDate: string; targetDate: string; studyDays: number } | undefined {
  const raw = properties.templateSchedule;
  if (typeof raw !== 'object' || raw === null) return undefined;
  const obj = raw as Record<string, unknown>;
  if (
    typeof obj.startDate === 'string' &&
    typeof obj.targetDate === 'string' &&
    typeof obj.studyDays === 'number'
  ) {
    return { startDate: obj.startDate, targetDate: obj.targetDate, studyDays: obj.studyDays };
  }
  return undefined;
}

function shiftIsoDate(value: string, days: number): CalendarDate | undefined {
  const parsed = parseIsoDateDays(value);
  if (parsed === undefined) return undefined;
  const shifted = new Date((parsed + days) * 86_400_000);
  const year = shifted.getUTCFullYear();
  if (year < 1 || year > 9999) return undefined;
  return parseCalendarDate(shifted.toISOString().slice(0, 10));
}

function builtinCourseDayShift(source: Container, today: CalendarDate): number {
  if (!source.isBuiltin || source.kind !== 'course') return 0;
  const base = source.properties.templateBaseDate;
  if (typeof base !== 'string') return 0;
  const baseDays = parseIsoDateDays(base);
  const todayDays = parseIsoDateDays(today);
  return baseDays !== undefined && todayDays !== undefined ? todayDays - baseDays : 0;
}

/**
 * The study day for each of `dates`: the first from it on that no earlier one of them has. A
 * date the calendar has no study day left for is not among them.
 */
function studyDaysFrom(
  dates: readonly CalendarDate[],
  studyDays: number,
): Map<CalendarDate, CalendarDate> {
  const given = new Map<CalendarDate, CalendarDate>();
  let last: CalendarDate | undefined;
  for (const date of [...new Set(dates)].sort()) {
    const taken = last !== undefined && last >= date ? last : undefined;
    const isFree = taken === undefined && studyDaysIncludes(studyDays, date);
    const day = isFree ? date : nextStudyDay(taken ?? date, studyDays);
    if (!day) break;
    given.set(date, day);
    last = day;
  }
  return given;
}

/**
 * Stores the schedule of the course `courseId`, a copy of `source` with `blocks`, and answers
 * the dates its units are given for the ones they have, as the server does
 * (`CopiedSchedule::move_days`): those of a built-in template move to `today`, each unit to a
 * study day, and the target date goes on to the last of them. All others are kept.
 */
function storeCopiedSchedule(
  world: World,
  courseId: string,
  { source, blocks }: Copied,
  schedule: Copied['schedule'],
  today: CalendarDate,
): Map<unknown, string> {
  const days = builtinCourseDayShift(source, today);
  const startDate = schedule && shiftIsoDate(schedule.startDate, days);
  const targetDate = schedule && shiftIsoDate(schedule.targetDate, days);
  const isStuck = schedule !== undefined && !(startDate && targetDate);
  const shifted = new Map<string, CalendarDate>();
  for (const { type, fields } of days === 0 || isStuck ? [] : blocks) {
    const date = type === 'unit' ? fields.scheduledDate : undefined;
    const later = typeof date === 'string' ? shiftIsoDate(date, days) : undefined;
    if (typeof date === 'string' && later) shifted.set(date, later);
  }
  const onto = schedule ? studyDaysFrom([...shifted.values()], schedule.studyDays) : undefined;
  const moved = new Map([...shifted].map(([date, later]) => [date, onto?.get(later) ?? later]));
  if (schedule) {
    const period = startDate && targetDate ? { startDate, targetDate } : schedule;
    const [last = ''] = [...moved.values()].sort().reverse();
    world.courseSchedules.set(courseId, {
      startDate: period.startDate,
      targetDate: last > period.targetDate ? last : period.targetDate,
      studyDays: schedule.studyDays,
      updatedAt: world.now(),
    });
  }
  return moved;
}

/**
 * Stores a board and its blocks under new identifiers, `userId` its admin,
 * and answers the board. As on the server, only the references it renames
 * follow: a block's board and parent, and what `renameCopied` renames. Its
 * cards are new cards: they are numbered from 1, in the order they come.
 */
export function insertCopy(world: World, userId: string, copied: Copied): Container {
  const { source, blocks, workspaceId } = copied;
  const now = world.now();
  const ids = new Map<string, string>([[source.id, world.newId()]]);
  for (const block of blocks) ids.set(block.id, world.newId());
  const renamed = (id: string): string => ids.get(id) ?? id;
  const cardIds = new Set(blocks.filter((block) => block.type === 'card').map(({ id }) => id));
  const copiedProps = copy(source.properties);
  const builtinSchedule = source.isBuiltin ? templateScheduleOf(copiedProps) : undefined;
  const properties = source.isBuiltin
    ? Object.fromEntries(Object.entries(copiedProps).filter(([key]) => !TEMPLATE_MARKS.has(key)))
    : copiedProps;
  const board: Container = {
    ...copy(source),
    properties,
    id: renamed(source.id),
    workspaceId,
    createdBy: userId,
    modifiedBy: userId,
    visibility: 'private',
    isBuiltin: false,
    createdAt: now,
    updatedAt: now,
  };
  delete board.deletedAt;
  world.containers.set(board.id, board);
  world.members.set(board.id, [memberOf(board.id, userId, 'admin')]);
  fileAsNew(world, userId, board);
  const rawSchedule =
    copied.schedule ??
    (source.kind === 'course'
      ? (builtinSchedule ?? world.courseSchedules.get(source.id))
      : undefined);
  const today = todayInTimeZone(now, effectiveTimeZone(settingsOf(world, userId).timeZone));
  const movedDates =
    board.kind === 'course'
      ? storeCopiedSchedule(world, board.id, copied, rawSchedule, today)
      : undefined;
  const externalTransclusion =
    !source.isBuiltin && source.workspaceId !== '' && source.workspaceId !== workspaceId
      ? crossWorkspaceTransclusion(world, userId, source.workspaceId)
      : undefined;
  for (const block of blocks) {
    const made = copy(block);
    renameCopied(source, made, ids, cardIds, externalTransclusion);
    const movedDate = made.type === 'unit' && movedDates?.get(made.fields.scheduledDate);
    if (movedDate) made.fields.scheduledDate = movedDate;
    const stored: StoredBlock = {
      ...made,
      id: renamed(block.id),
      containerId: board.id,
      parentId: renamed(made.parentId),
      createdAt: now,
      updatedAt: now,
    };
    delete stored.deletedAt;
    numberBlock(world, stored);
    world.blocks.set(stored.id, stored);
  }
  giveCopiesFiles(world, source.id, board.id);
  return board;
}
