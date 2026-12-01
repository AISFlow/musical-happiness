/**
 * Pointer drag controller for the calendar time grid:
 * - dragging a timed block across days and times (15-min snap, preserving grab offset),
 * - dragging a timed block's bottom handle to resize duration (15-min snap, min 15 min),
 * - dragging across an empty day column to create a new timed card (`from`~`to`, 15-min snap),
 * - dragging an undated card from the undated panel onto a time slot or all-day cell,
 * - dragging an all-day bar across all-day cells or down onto a time slot.
 *
 * Uses `$lib/drag/pointer-drag.ts` (`immediate: true`, `escapeCancels: true`) so
 * a mouse click without dragging passes through untouched (opening a card or
 * creating a default-duration slot), while touch waits for long-press so vertical
 * swipes scroll the 00:00–24:00 grid cleanly.
 */
import { pointerDrag, type PointerDragSession } from '$lib/drag/pointer-drag.ts';
import { draggedDays, type BarGrip } from '$lib/logic/calendar.ts';
import { daysBetween, type CalendarDate, type DateValue } from '$lib/logic/dates.ts';
import type { Days } from '$lib/logic/dependencies.ts';
import type { Point } from '$lib/logic/drop-target.ts';

import {
  DEFAULT_DURATION_MINUTES,
  MIN_DURATION_MINUTES,
  MINUTES_PER_DAY,
  SNAP_MINUTES,
  minuteFromOffsetY,
  slotRangeFromDrag,
  snapMinute,
  type TimedBlock,
} from './time-grid-layout.ts';

export type TimeGridPreview =
  | {
      kind: 'move' | 'resize';
      id: string;
      date: CalendarDate;
      startMin: number;
      endMin: number;
    }
  | {
      kind: 'create';
      id?: undefined;
      date: CalendarDate;
      startMin: number;
      endMin: number;
    };

export interface AllDayPreview {
  id: string;
  grip: BarGrip;
  days: Days;
}

export interface TimeGridDragSource {
  enabled: () => boolean;
  timeZone: () => string;
  block: (cardId: string, date: CalendarDate) => TimedBlock | undefined;
  days: (cardId: string) => Days | undefined;
  onMoveTime: (cardId: string, date: CalendarDate, startMin: number) => void;
  onResizeTime: (cardId: string, date: CalendarDate, endMin: number) => void;
  onCreateRange: (date: CalendarDate, value: DateValue) => void;
  onDropAllDay: (cardId: string, grip: BarGrip, days: Days) => void;
}

/** Finds the time column element and date under a viewport point, unless occluded. */
function columnAt(
  root: HTMLElement,
  point: Point,
): { element: HTMLElement; date: CalendarDate } | undefined {
  const hits = document.elementsFromPoint(point.x, point.y);
  const top = hits[0];
  if (
    !top ||
    !root.contains(top) ||
    top.closest('[data-testid="undated-panel"], [data-testid="timegrid-sticky"]')
  ) {
    return undefined;
  }
  for (const hit of hits) {
    const col = hit.closest<HTMLElement>('[data-time-column]');
    const date = col?.dataset.timeColumn;
    if (col && date !== undefined && root.contains(col)) {
      return { element: col, date: date as CalendarDate };
    }
  }
  return undefined;
}

/** Finds an all-day cell under a viewport point. */
function allDayAt(root: HTMLElement, point: Point): CalendarDate | undefined {
  const hits = document.elementsFromPoint(point.x, point.y);
  const top = hits[0];
  if (!top || !root.contains(top) || top.closest('[data-testid="undated-panel"]')) {
    return undefined;
  }
  for (const hit of hits) {
    const cell = hit.closest<HTMLElement>('[data-testid="timegrid-allday"] [data-day]');
    const day = cell?.dataset.day;
    if (day !== undefined && root.contains(cell)) return day as CalendarDate;
  }
  return undefined;
}

/** Raw minute of day at `point.y` inside `column`. */
function minuteInColumn(column: HTMLElement, y: number): number {
  const rect = column.getBoundingClientRect();
  return minuteFromOffsetY(y - rect.top, rect.height);
}

/** Grip end (`start` or `end`) on an all-day bar, if the pointer is on one. */
function barGripAt(bar: HTMLElement, point: Point): BarGrip | undefined {
  for (const grip of bar.querySelectorAll<HTMLElement>('[data-grip]')) {
    const box = grip.getBoundingClientRect();
    if (point.x >= box.left && point.x <= box.right) {
      return grip.dataset.grip === 'start' ? 'start' : 'end';
    }
  }
  return undefined;
}

export class TimeGridDrag {
  readonly #source: TimeGridDragSource;
  preview = $state.raw<TimeGridPreview | undefined>(undefined);
  allDayPreview = $state.raw<AllDayPreview | undefined>(undefined);
  at = $state.raw<Point | undefined>(undefined);
  /** True while dragging a card from the undated panel (fades the panel out of the way). */
  fromUndated = $state(false);
  #root: HTMLElement | undefined;

  constructor(source: TimeGridDragSource) {
    this.#source = source;
  }

  readonly attach = (root: HTMLElement): (() => void) => {
    this.#root = root;
    const handle = pointerDrag(root, this.#press, { immediate: true, escapeCancels: true });
    return () => {
      handle.destroy();
      this.#root = undefined;
    };
  };

  #clear(): void {
    this.preview = undefined;
    this.allDayPreview = undefined;
    this.at = undefined;
    this.fromUndated = false;
  }

  readonly #press = (event: PointerEvent): PointerDragSession | undefined => {
    const root = this.#root;
    if (!root || !this.#source.enabled()) return undefined;
    const target = event.target instanceof Element ? event.target : null;
    if (!target || target.closest('[data-card-menu], [data-new-card], [data-more]')) {
      return undefined;
    }

    const resizeEl = target.closest<HTMLElement>('[data-time-resize]');
    if (resizeEl?.dataset.timeResize) {
      return this.#resizeSession(root, resizeEl);
    }

    const blockEl = target.closest<HTMLElement>('[data-time-block]');
    if (blockEl?.dataset.timeBlock) {
      return this.#moveBlockSession(root, blockEl, event.pointerType !== 'mouse');
    }

    const undatedLine = target.closest<HTMLElement>('[data-testid="undated-list"] [data-card]');
    if (undatedLine?.dataset.card) {
      return this.#undatedSession(root, undatedLine.dataset.card, event.pointerType !== 'mouse');
    }

    const allDayBar = target.closest<HTMLElement>('[data-testid="timegrid-allday"] [data-bar]');
    if (allDayBar?.dataset.bar) {
      const point = { x: event.clientX, y: event.clientY };
      return this.#allDaySession(
        root,
        allDayBar.dataset.bar,
        barGripAt(allDayBar, point) ?? 'move',
        event.pointerType !== 'mouse',
      );
    }

    const column = target.closest<HTMLElement>('[data-time-column]');
    if (column?.dataset.timeColumn && !target.closest('a, button')) {
      return this.#createSlotSession(
        column,
        column.dataset.timeColumn as CalendarDate,
        event.pointerType !== 'mouse',
      );
    }

    return undefined;
  };

  #resizeSession(root: HTMLElement, handle: HTMLElement): PointerDragSession | undefined {
    const id = handle.dataset.timeResize;
    const col = handle.closest<HTMLElement>('[data-time-column]');
    const date = col?.dataset.timeColumn as CalendarDate | undefined;
    if (!id || !col || !date) return undefined;
    const initial = this.#source.block(id, date);
    if (!initial) return undefined;

    const update = (point: Point): void => {
      const activeCol = root.querySelector<HTMLElement>(`[data-time-column="${date}"]`) ?? col;
      const raw = minuteInColumn(activeCol, point.y);
      const snapped = snapMinute(raw, SNAP_MINUTES);
      const endMin = Math.min(
        MINUTES_PER_DAY,
        Math.max(initial.startMin + MIN_DURATION_MINUTES, snapped),
      );
      this.at = point;
      const prev = this.preview;
      if (prev?.kind === 'resize' && prev.id === id && prev.endMin === endMin) return;
      this.preview = { kind: 'resize', id, date, startMin: initial.startMin, endMin };
    };

    return {
      start: () => undefined,
      move: update,
      drop: (point) => {
        update(point);
        const shown = this.preview;
        this.#clear();
        if (shown?.kind !== 'resize') return;
        if (shown.endMin === initial.endMin && initial.hasExplicitEnd) return;
        this.#source.onResizeTime(id, date, shown.endMin);
      },
      cancel: () => {
        this.#clear();
      },
    };
  }

  #moveBlockSession(
    root: HTMLElement,
    blockEl: HTMLElement,
    showAtOnce: boolean,
  ): PointerDragSession | undefined {
    const id = blockEl.dataset.timeBlock;
    const originCol = blockEl.closest<HTMLElement>('[data-time-column]');
    const originDate = originCol?.dataset.timeColumn as CalendarDate | undefined;
    if (!id || !originCol || !originDate) return undefined;
    const initial = this.#source.block(id, originDate);
    if (!initial) return undefined;

    const duration = Math.max(MIN_DURATION_MINUTES, initial.endMin - initial.startMin);
    let grabOffsetMin = 0;

    const update = (point: Point): void => {
      const hit = columnAt(root, point);
      this.at = point;
      if (!hit) {
        this.preview = undefined;
        return;
      }
      const rawStart = minuteInColumn(hit.element, point.y) - grabOffsetMin;
      const startMin = Math.max(
        0,
        Math.min(MINUTES_PER_DAY - MIN_DURATION_MINUTES, snapMinute(rawStart, SNAP_MINUTES)),
      );
      const endMin = Math.min(MINUTES_PER_DAY, startMin + duration);
      const prev = this.preview;
      if (
        prev?.kind === 'move' &&
        prev.id === id &&
        prev.date === hit.date &&
        prev.startMin === startMin
      ) {
        return;
      }
      this.preview = { kind: 'move', id, date: hit.date, startMin, endMin };
    };

    return {
      start: (point) => {
        const pointerMin = minuteInColumn(originCol, point.y);
        grabOffsetMin = Math.max(0, Math.min(duration, pointerMin - initial.startMin));
        if (showAtOnce) update(point);
      },
      move: update,
      drop: (point) => {
        update(point);
        const shown = this.preview;
        this.#clear();
        if (shown?.kind !== 'move') return;
        if (shown.date === initial.date && shown.startMin === initial.startMin) return;
        this.#source.onMoveTime(id, shown.date, shown.startMin);
      },
      cancel: () => {
        this.#clear();
      },
    };
  }

  #createSlotSession(
    column: HTMLElement,
    date: CalendarDate,
    showAtOnce: boolean,
  ): PointerDragSession {
    let anchorMin = 0;

    const update = (point: Point): void => {
      const currentMin = minuteInColumn(column, point.y);
      const range = slotRangeFromDrag(
        date,
        anchorMin,
        currentMin,
        this.#source.timeZone(),
        SNAP_MINUTES,
      );
      this.at = point;
      const prev = this.preview;
      if (
        prev?.kind === 'create' &&
        prev.date === date &&
        prev.startMin === range.startMin &&
        prev.endMin === range.endMin
      ) {
        return;
      }
      this.preview = { kind: 'create', date, startMin: range.startMin, endMin: range.endMin };
    };

    return {
      start: (point) => {
        anchorMin = minuteInColumn(column, point.y);
        if (showAtOnce) update(point);
      },
      move: update,
      drop: (point) => {
        const currentMin = minuteInColumn(column, point.y);
        const range = slotRangeFromDrag(
          date,
          anchorMin,
          currentMin,
          this.#source.timeZone(),
          SNAP_MINUTES,
        );
        this.#clear();
        this.#source.onCreateRange(date, range.value);
      },
      cancel: () => {
        this.#clear();
      },
    };
  }

  #undatedSession(root: HTMLElement, id: string, showAtOnce: boolean): PointerDragSession {
    const update = (point: Point): void => {
      this.fromUndated = true;
      this.at = point;
      const hit = columnAt(root, point);
      if (hit) {
        const raw = minuteInColumn(hit.element, point.y);
        const startMin = Math.max(
          0,
          Math.min(
            MINUTES_PER_DAY - DEFAULT_DURATION_MINUTES,
            Math.floor(raw / SNAP_MINUTES) * SNAP_MINUTES,
          ),
        );
        this.allDayPreview = undefined;
        this.preview = {
          kind: 'move',
          id,
          date: hit.date,
          startMin,
          endMin: Math.min(MINUTES_PER_DAY, startMin + DEFAULT_DURATION_MINUTES),
        };
        return;
      }
      const day = allDayAt(root, point);
      this.preview = undefined;
      this.allDayPreview = day ? { id, grip: 'move', days: { first: day, last: day } } : undefined;
    };

    return {
      start: (point) => {
        if (showAtOnce) update(point);
      },
      move: update,
      drop: (point) => {
        update(point);
        const timed = this.preview;
        const allDay = this.allDayPreview;
        this.#clear();
        if (timed?.kind === 'move') {
          this.#source.onMoveTime(id, timed.date, timed.startMin);
        } else if (allDay) {
          this.#source.onDropAllDay(id, 'move', allDay.days);
        }
      },
      cancel: () => {
        this.#clear();
      },
    };
  }

  #allDaySession(
    root: HTMLElement,
    id: string,
    grip: BarGrip,
    showAtOnce: boolean,
  ): PointerDragSession | undefined {
    const initialDays = this.#source.days(id);
    if (!initialDays) return undefined;
    let originDay: CalendarDate | undefined;

    const update = (point: Point): void => {
      this.at = point;
      const day = allDayAt(root, point);
      if (day && originDay) {
        this.preview = undefined;
        this.allDayPreview = {
          id,
          grip,
          days: draggedDays(initialDays, grip, daysBetween(originDay, day)),
        };
        return;
      }
      if (grip === 'move') {
        const hit = columnAt(root, point);
        if (hit) {
          const raw = minuteInColumn(hit.element, point.y);
          const startMin = Math.max(
            0,
            Math.min(
              MINUTES_PER_DAY - DEFAULT_DURATION_MINUTES,
              Math.floor(raw / SNAP_MINUTES) * SNAP_MINUTES,
            ),
          );
          this.allDayPreview = undefined;
          this.preview = {
            kind: 'move',
            id,
            date: hit.date,
            startMin,
            endMin: Math.min(MINUTES_PER_DAY, startMin + DEFAULT_DURATION_MINUTES),
          };
          return;
        }
      }
      this.preview = undefined;
      this.allDayPreview = undefined;
    };

    return {
      start: (point) => {
        originDay = allDayAt(root, point);
        if (showAtOnce) update(point);
      },
      move: update,
      drop: (point) => {
        update(point);
        const timed = this.preview;
        const allDay = this.allDayPreview;
        this.#clear();
        if (timed?.kind === 'move') {
          this.#source.onMoveTime(id, timed.date, timed.startMin);
        } else if (
          allDay &&
          (allDay.days.first !== initialDays.first || allDay.days.last !== initialDays.last)
        ) {
          this.#source.onDropAllDay(id, grip, allDay.days);
        }
      },
      cancel: () => {
        this.#clear();
      },
    };
  }
}
