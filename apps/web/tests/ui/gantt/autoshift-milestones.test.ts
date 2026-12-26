/**
 * UI component and undo-group integration tests for Gantt dependency violation
 * warnings, Auto-shift cascading with single-step undo/redo, permission guards,
 * and Milestone (`◆`) diamond rendering across locales and time zones. What a
 * failed or overtaken shift puts back is in autoshift-rollback.test.ts.
 */
import { cleanup, fireEvent, render } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import ArrowControls from '$lib/features/views/gantt/ArrowControls.svelte';
import Arrows from '$lib/features/views/gantt/Arrows.svelte';
import { BarDrag } from '$lib/features/views/gantt/bar-drag.svelte.ts';
import BarRow from '$lib/features/views/gantt/BarRow.svelte';
import type { ArrowLine, CardLine } from '$lib/features/views/gantt/chart.svelte.ts';
import { planAutoShiftWrites } from '$lib/features/views/gantt/date-change.svelte.ts';
import { setLocale } from '$lib/i18n/paraglide/runtime.js';
import type { CalendarDate } from '$lib/logic/dates.ts';
import { axisOf, MILESTONE_HALF_DIAGONAL } from '$lib/logic/gantt.ts';
import {
  cardProperty,
  relationLink,
  type PropertyTemplate,
  type PropertyValue,
} from '$lib/logic/wire.ts';

import {
  AFTER,
  buildUndoBoard,
  createDateChange,
  datedCard,
  destroyDateChanges,
  DUE,
} from './autoshift-host.ts';
import { ReactiveGate } from './date-change-host.svelte.ts';

const cleanups: (() => void)[] = [];

afterEach(async () => {
  while (cleanups.length > 0) cleanups.pop()?.();
  destroyDateChanges();
  // A drag swallows the click after it until the next timer (lib/drag/pointer-drag.ts): not that of the next test.
  await new Promise((resolve) => setTimeout(resolve));
  cleanup();
  await setLocale('en', { reload: false });
});

const DUE_ALT: PropertyTemplate = { id: 'due2', name: 'Due 2', type: 'date', options: [] };
const CREATED: PropertyTemplate = { id: 'made', name: 'Made', type: 'createdTime', options: [] };

function makeArrowLine(overrides: Partial<ArrowLine> = {}): ArrowLine {
  return {
    key: 'a\u0000b',
    from: 'a',
    to: 'b',
    kind: 'fs',
    lagDays: 0,
    late: false,
    loop: false,
    path: 'M2 0.5L4 1.5',
    head: 'M4 1.5L3.6 1.36L3.6 1.64Z',
    hitPath: 'M2.5 0.5L3.5 1.5',
    labelX: 3,
    labelY: 1,
    badge: '',
    label: 'Alpha to Beta, Finish to start. Out of order.',
    fromTitle: 'Alpha',
    toTitle: 'Beta',
    ...overrides,
  };
}

function makeCardLine(overrides: Partial<CardLine> = {}): CardLine {
  return {
    kind: 'card',
    id: 'm1',
    bar: { x: 4.5, width: 0.75, fromBefore: false, toAfter: false },
    title: 'Launch Milestone',
    number: 12,
    name: 'number 12, Launch Milestone, November 12',
    late: false,
    loop: false,
    milestone: true,
    level: 0,
    hasChildren: false,
    collapsed: false,
    showIndent: false,
    ...overrides,
  };
}

describe('Gantt violated dependency visual warnings', () => {
  it('marks violated arrows and badges with destructive color, dashed styling, warning icon, and hoverable read-only tooltips', () => {
    const arrows: ArrowLine[] = [
      makeArrowLine({ key: 'a\u0000b', from: 'a', to: 'b', kind: 'fs', lagDays: 0, late: true }),
      makeArrowLine({
        key: 'b\u0000c',
        from: 'b',
        to: 'c',
        kind: 'ss',
        lagDays: 2,
        badge: 'SS +2d',
        late: true,
        loop: true,
        label: 'Beta to Gamma, Start to start, +2 days lag. Out of order. On a loop.',
      }),
    ];

    const { container, unmount } = render(Arrows, {
      props: { arrows, width: 20, rows: 4 },
    });
    const drawn = container.querySelectorAll('[data-arrow][data-violated]');
    expect(drawn).toHaveLength(2);
    expect(drawn[0]?.getAttribute('class')).toContain('text-destructive');
    expect(drawn[0]?.querySelector('path')?.getAttribute('stroke-dasharray')).toBe('6 4');
    expect(drawn[1]?.querySelector('path')?.getAttribute('stroke-dasharray')).toBe('6 4.5 0.1 4.5');
    unmount();

    // Editable triggers: even plain FS 0 shows warning badge + icon; late && loop shows BOTH icons
    const editableView = render(ArrowControls, {
      props: { arrows, width: 20, rows: 4, editable: true, scroller: undefined },
    });
    const triggers = editableView.container.querySelectorAll('[data-arrow-trigger][data-violated]');
    expect(triggers).toHaveLength(2);
    expect(triggers[0]?.className).toContain('text-destructive');
    expect(triggers[0]?.className).toContain('border-dashed');
    expect(triggers[0]?.querySelector('[data-arrow-icon="late"]')).not.toBeNull();
    expect(triggers[0]?.querySelector('[data-arrow-icon="loop"]')).toBeNull();
    expect(triggers[1]?.querySelector('[data-arrow-icon="late"]')).not.toBeNull();
    expect(triggers[1]?.querySelector('[data-arrow-icon="loop"]')).not.toBeNull();
    expect((triggers[0]?.textContent ?? '').trim()).toBe('FS');
    expect((triggers[1]?.textContent ?? '').trim()).toBe('SS +2d');
    expect(triggers[1]?.getAttribute('aria-label')).toContain('Out of order.');
    editableView.unmount();

    // Read-only badges: hoverable (`pointer-events-auto`) with title tooltip and both late+loop icons
    const readOnlyView = render(ArrowControls, {
      props: { arrows, width: 20, rows: 4, editable: false, scroller: undefined },
    });
    const badges = readOnlyView.container.querySelectorAll('[data-arrow-badge][data-violated]');
    expect(badges).toHaveLength(2);
    expect(badges[0]?.className).toContain('pointer-events-auto');
    expect(badges[0]?.className).not.toContain('pointer-events-none');
    expect(badges[0]?.getAttribute('title')).toBe(arrows[0]?.label);
    expect(badges[0]?.querySelector('[data-arrow-icon="late"]')).not.toBeNull();
    expect(badges[1]?.querySelector('[data-arrow-icon="late"]')).not.toBeNull();
    expect(badges[1]?.querySelector('[data-arrow-icon="loop"]')).not.toBeNull();
    expect(badges[1]?.getAttribute('aria-label')).toBe(arrows[1]?.label);
  });
});

describe('Gantt Auto-shift cascade, permission guards, and UndoManager', () => {
  it('cascades topological date shifts across FS/SS/FF/SF with single-step undo and redo', async () => {
    for (const tz of ['Asia/Seoul', 'UTC', 'America/Los_Angeles']) {
      const a = datedCard('a', { from: '2026-11-10', to: '2026-11-12' });
      const b = datedCard('b', { from: '2026-11-13', to: '2026-11-16' }, [
        relationLink('a', 'fs', 1),
      ]);
      const c = datedCard('c', { from: '2026-11-15' }, [relationLink('b', 'ss', 2)]);
      const d = datedCard('d', { from: '2026-11-14', to: '2026-11-16' }, [
        relationLink('c', 'ff', 0),
      ]);
      const e = datedCard('e', { from: '2026-11-17', to: '2026-11-18' }, [
        relationLink('d', 'sf', 4),
      ]);

      const { board, undo, store } = buildUndoBoard([a, b, c, d, e], { timeZone: tz });
      const dueOf = (id: string): PropertyValue | undefined => {
        const found = store.card(id);
        return found ? cardProperty(found, DUE.id) : undefined;
      };
      const dateChange = createDateChange(board);

      // Default off: only `a` moves
      dateChange.drop('a', 'move', {
        first: '2026-11-11' as CalendarDate,
        last: '2026-11-13' as CalendarDate,
      });
      await vi.waitFor(() => {
        expect(dateChange.writing).toBe(0);
      });
      expect(dueOf('a')).toEqual({ from: '2026-11-11', to: '2026-11-13' });
      expect(dueOf('b')).toEqual({ from: '2026-11-13', to: '2026-11-16' });
      await undo.undo();

      // Enable Auto-shift and delay `a` to Nov 15..17 (+5 days):
      // b (FS +1) -> Nov 18..21 (duration 3 days preserved)
      // c (SS +2) -> Nov 20 (milestone preserved)
      // d (FF 0)  -> Nov 18..20 (duration 2 days preserved)
      // e (SF +4) -> must end >= Nov 18 + 4 = Nov 22 -> Nov 21..22 (duration 1 day preserved)
      dateChange.setAutoShift(true);
      dateChange.drop('a', 'move', {
        first: '2026-11-15' as CalendarDate,
        last: '2026-11-17' as CalendarDate,
      });
      await vi.waitFor(() => {
        expect(dateChange.writing).toBe(0);
      });

      expect(dueOf('a'), tz).toEqual({ from: '2026-11-15', to: '2026-11-17' });
      expect(dueOf('b'), tz).toEqual({ from: '2026-11-18', to: '2026-11-21' });
      expect(dueOf('c'), tz).toEqual({ from: '2026-11-20' });
      expect(dueOf('d'), tz).toEqual({ from: '2026-11-18', to: '2026-11-20' });
      expect(dueOf('e'), tz).toEqual({ from: '2026-11-21', to: '2026-11-22' });
      expect(dateChange.status).toBe('Auto-shifted 4 dependent cards.');

      // Single undo restores all 5 cards at once
      await undo.undo();
      expect(dueOf('a'), tz).toEqual({ from: '2026-11-10', to: '2026-11-12' });
      expect(dueOf('b'), tz).toEqual({ from: '2026-11-13', to: '2026-11-16' });
      expect(dueOf('c'), tz).toEqual({ from: '2026-11-15' });
      expect(dueOf('d'), tz).toEqual({ from: '2026-11-14', to: '2026-11-16' });
      expect(dueOf('e'), tz).toEqual({ from: '2026-11-17', to: '2026-11-18' });

      // Single redo re-applies all 5 cards at once
      await undo.redo();
      expect(dueOf('a'), tz).toEqual({ from: '2026-11-15', to: '2026-11-17' });
      expect(dueOf('b'), tz).toEqual({ from: '2026-11-18', to: '2026-11-21' });
      expect(dueOf('c'), tz).toEqual({ from: '2026-11-20' });
      expect(dueOf('d'), tz).toEqual({ from: '2026-11-18', to: '2026-11-20' });
      expect(dueOf('e'), tz).toEqual({ from: '2026-11-21', to: '2026-11-22' });
    }
  });

  it('uses singular wording when 1 card shifts and honors pickerBoard DayPicker auto-shift + redo', async () => {
    const a = datedCard('a', { from: '2026-11-10', to: '2026-11-12' });
    const b = datedCard('b', { from: '2026-11-13', to: '2026-11-14' }, [
      relationLink('a', 'fs', 0),
    ]);
    const { board, undo, dueOf } = buildUndoBoard([a, b], { timeZone: 'Asia/Seoul' });
    const dateChange = createDateChange(board);
    dateChange.setAutoShift(true);

    // DayPicker writes through `pickerBoard.setCardProperty`
    await dateChange.pickerBoard.setCardProperty('a', DUE.id, {
      from: '2026-11-14',
      to: '2026-11-16',
    });
    expect(dueOf('a')).toEqual({
      from: '2026-11-14',
      to: '2026-11-16',
    });
    expect(dueOf('b')).toEqual({
      from: '2026-11-16',
      to: '2026-11-17',
    });
    expect(dateChange.status).toBe('Auto-shifted 1 dependent card.');

    await undo.undo();
    expect(dueOf('a')).toEqual({
      from: '2026-11-10',
      to: '2026-11-12',
    });
    expect(dueOf('b')).toEqual({
      from: '2026-11-13',
      to: '2026-11-14',
    });

    await undo.redo();
    expect(dueOf('a')).toEqual({
      from: '2026-11-14',
      to: '2026-11-16',
    });
    expect(dueOf('b')).toEqual({
      from: '2026-11-16',
      to: '2026-11-17',
    });

    await setLocale('ko', { reload: false });
    await dateChange.pickerBoard.setCardProperty('a', DUE.id, {
      from: '2026-11-18',
      to: '2026-11-20',
    });
    expect(dateChange.status).toBe('연쇄 이동으로 후행 카드 1개의 일정을 함께 미뤘습니다.');
  });

  it('preserves successor timestamp wall-clock time across spring-forward and fall-back DST transitions', async () => {
    // US Eastern (America/New_York): DST springs forward 2026-03-08, falls back 2026-11-01
    const springA = datedCard('a', { from: '2026-03-06' });
    // 2026-03-07 09:30 EST (UTC-5) = 14:30Z
    const springB = datedCard('b', { from: Date.UTC(2026, 2, 7, 14, 30) }, [
      relationLink('a', 'fs', 1),
    ]);
    const spring = buildUndoBoard([springA, springB], { timeZone: 'America/New_York' });
    const springDc = createDateChange(spring.board);
    springDc.setAutoShift(true);
    springDc.drop('a', 'move', {
      first: '2026-03-08' as CalendarDate,
      last: '2026-03-08' as CalendarDate,
    });
    await vi.waitFor(() => {
      expect(springDc.writing).toBe(0);
    });
    // 2026-03-09 09:30 EDT (UTC-4) = 13:30Z
    expect(spring.dueOf('b')).toEqual({
      from: Date.UTC(2026, 2, 9, 13, 30),
    });

    const fallA = datedCard('a', { from: '2026-10-30' });
    // 2026-10-31 09:30 EDT (UTC-4) = 13:30Z
    const fallB = datedCard('b', { from: Date.UTC(2026, 9, 31, 13, 30) }, [
      relationLink('a', 'fs', 1),
    ]);
    const fall = buildUndoBoard([fallA, fallB], { timeZone: 'America/New_York' });
    const fallDc = createDateChange(fall.board);
    fallDc.setAutoShift(true);
    fallDc.drop('a', 'move', {
      first: '2026-11-01' as CalendarDate,
      last: '2026-11-01' as CalendarDate,
    });
    await vi.waitFor(() => {
      expect(fallDc.writing).toBe(0);
    });
    // 2026-11-02 09:30 EST (UTC-5) = 14:30Z
    expect(fall.dueOf('b')).toEqual({
      from: Date.UTC(2026, 10, 2, 14, 30),
    });
  });

  it('refuses writes when !board.canEdit or template is createdTime, and reconciles open DayPicker', async () => {
    const a = datedCard('a', { from: '2026-11-10', to: '2026-11-12' });
    const b = datedCard('b', { from: '2026-11-12' }, [relationLink('a', 'fs', 0)]);

    // `planAutoShiftWrites` rejects non-writable `createdTime`
    expect(
      planAutoShiftWrites([a, b], CREATED, AFTER.id, a, { from: '2026-11-15' }, 'UTC'),
    ).toEqual({ writes: [], cycleDetected: false });

    // `canEdit: false` blocks drop, pickerBoard (autoShift false AND true), and change()
    const readOnly = buildUndoBoard([a, b], { canEdit: false });
    const roDc = createDateChange(readOnly.board);
    roDc.drop('a', 'move', {
      first: '2026-11-15' as CalendarDate,
      last: '2026-11-17' as CalendarDate,
    });
    await roDc.pickerBoard.setCardProperty('a', DUE.id, { from: '2026-11-15' });
    roDc.setAutoShift(true);
    await roDc.pickerBoard.setCardProperty('a', DUE.id, { from: '2026-11-15' });
    await roDc.change('a');
    expect(readOnly.writes).toEqual([]);
    expect(roDc.open).toBe(false);
    expect(roDc.cardId).toBeUndefined();

    // `createdTime` blocks drop, pickerBoard (autoShift false AND true), and change()
    const createdOnly = buildUndoBoard([a, b], { canEdit: true });
    const ctDc = createDateChange(createdOnly.board, () => CREATED);
    ctDc.drop('a', 'move', {
      first: '2026-11-15' as CalendarDate,
      last: '2026-11-17' as CalendarDate,
    });
    await ctDc.pickerBoard.setCardProperty('a', CREATED.id, { from: '2026-11-15' });
    ctDc.setAutoShift(true);
    await ctDc.pickerBoard.setCardProperty('a', CREATED.id, { from: '2026-11-15' });
    await ctDc.change('a');
    expect(createdOnly.writes).toEqual([]);
    expect(ctDc.open).toBe(false);

    // Reconciliation `$effect`: flipping `canEdit` or switching `template` to `createdTime` closes open DayPicker
    const gate = new ReactiveGate(true, DUE);
    const live = buildUndoBoard([a, b], { gate });
    const liveDc = createDateChange(live.board, () => gate.template);
    await liveDc.change('a');
    expect(liveDc.open).toBe(true);
    expect(liveDc.cardId).toBe('a');
    gate.setCanEdit(false);
    expect(liveDc.open).toBe(false);
    expect(liveDc.cardId).toBeUndefined();

    gate.setCanEdit(true);
    await liveDc.change('a');
    expect(liveDc.open).toBe(true);
    gate.setTemplate(CREATED);
    expect(liveDc.open).toBe(false);
    expect(liveDc.cardId).toBeUndefined();

    // Mismatched pinned `expectedTemplateId` is ignored on `drop`
    gate.setTemplate(DUE_ALT);
    liveDc.drop(
      'a',
      'move',
      { first: '2026-11-15' as CalendarDate, last: '2026-11-17' as CalendarDate },
      DUE.id,
    );
    expect(live.writes).toEqual([]);
  });

  it('pins templateId at BarDrag start and cancels drop if templateId or enabled changes mid-drag', () => {
    const axis = axisOf({
      zoom: 'week',
      weekStart: 7,
      today: '2026-11-10' as CalendarDate,
      spans: [{ first: '2026-11-10' as CalendarDate, last: '2026-11-12' as CalendarDate }],
    });
    const scroller = document.createElement('div');
    scroller.setPointerCapture = () => undefined;
    scroller.hasPointerCapture = () => false;
    scroller.releasePointerCapture = () => undefined;
    const row = document.createElement('div');
    row.dataset.row = 'a';
    const barEl = document.createElement('button');
    barEl.dataset.bar = 'a';
    row.appendChild(barEl);
    scroller.appendChild(row);
    document.body.appendChild(scroller);
    cleanups.push(() => {
      scroller.remove();
    });
    vi.spyOn(scroller, 'getBoundingClientRect').mockReturnValue({
      left: 0,
      top: 0,
      right: 800,
      bottom: 400,
      width: 800,
      height: 400,
      x: 0,
      y: 0,
      toJSON: () => ({}),
    });
    vi.spyOn(barEl, 'getBoundingClientRect').mockReturnValue({
      left: 100,
      top: 10,
      right: 136,
      bottom: 34,
      width: 36,
      height: 24,
      x: 100,
      y: 10,
      toJSON: () => ({}),
    });

    let activeTemplate = DUE.id;
    let enabled = true;
    const ondrop = vi.fn();
    const drag = new BarDrag({
      axis: () => axis,
      days: () => ({ first: '2026-11-10' as CalendarDate, last: '2026-11-12' as CalendarDate }),
      enabled: () => enabled,
      templateId: () => activeTemplate,
      scroller: () => scroller,
      titles: () => 0,
      room: () => 800,
      rem: () => 16,
      ondrop,
    });
    const detach = drag.attach(scroller);
    cleanups.push(detach);

    const pointer = (type: string, clientX: number, target: EventTarget) => {
      const event = new MouseEvent(type, { bubbles: true, button: 0, clientX, clientY: 20 });
      Object.defineProperty(event, 'pointerId', { value: 1 });
      Object.defineProperty(event, 'pointerType', { value: 'mouse' });
      Object.defineProperty(event, 'isPrimary', { value: true });
      target.dispatchEvent(event);
    };

    // Switch dateProperty mid-drag: drop must NOT fire
    pointer('pointerdown', 110, barEl);
    pointer('pointermove', 134, window);
    expect(drag.preview).toBeDefined();
    activeTemplate = DUE_ALT.id;
    pointer('pointerup', 158, window);
    expect(ondrop).not.toHaveBeenCalled();
    expect(drag.preview).toBeUndefined();

    // Flip enabled -> false mid-drag: drop must NOT fire
    pointer('pointerdown', 110, barEl);
    pointer('pointermove', 134, window);
    expect(drag.preview).toBeDefined();
    enabled = false;
    pointer('pointerup', 158, window);
    expect(ondrop).not.toHaveBeenCalled();
    expect(drag.preview).toBeUndefined();

    // Stable drag passes the pinned templateId to ondrop
    enabled = true;
    pointer('pointerdown', 110, barEl);
    pointer('pointermove', 146, window);
    pointer('pointerup', 146, window);
    expect(ondrop).toHaveBeenCalledOnce();
    expect(ondrop.mock.calls[0]?.[3]).toBe(DUE_ALT.id);
  });

  it('does not propagate unencodable year-9999 timestamp moves to downstream successors', () => {
    // In America/Los_Angeles (UTC-8), 9999-12-30 20:00 PST is 9999-12-31T04:00:00Z.
    // Shifting by +1 day to 9999-12-31 20:00 PST overflows year 9999 in UTC and cannot be encoded.
    const a = datedCard('a', { from: '9999-12-29' });
    const b = datedCard('b', { from: Date.UTC(9999, 11, 31, 4, 0) }, [relationLink('a', 'fs', 1)]);
    const c = datedCard('c', { from: '9999-12-30' }, [relationLink('b', 'fs', 0)]);

    const plan = planAutoShiftWrites(
      [a, b, c],
      DUE,
      AFTER.id,
      a,
      { from: '9999-12-30' },
      'America/Los_Angeles',
    );
    expect(plan).toEqual({ writes: [], cycleDetected: false });
  });

  it('stops safely at cycles in planAutoShiftWrites without infinite loops', () => {
    const a = datedCard('a', { from: '2026-11-10' }, [relationLink('b', 'fs', 0)]);
    const b = datedCard('b', { from: '2026-11-11' }, [relationLink('a', 'fs', 0)]);
    const plan = planAutoShiftWrites(
      [a, b],
      DUE,
      AFTER.id,
      a,
      { from: '2026-11-15' },
      'Asia/Seoul',
    );
    expect(plan).toEqual({ writes: [], cycleDetected: true });
  });
});

describe('Gantt Milestone diamond (`◆`) rendering in BarRow', () => {
  it('renders diamond hit area, grips outside diamond tips, finite max-width guard, and dragged late/loop color', async () => {
    const onopen = vi.fn();
    const onkeys = vi.fn();
    const line = makeCardLine();

    const { container, rerender } = render(BarRow, {
      props: {
        line,
        current: true,
        href: '/card/m1',
        viaTitle: false,
        pointed: false,
        onopen,
        onopentitle: vi.fn(),
        onkeys,
        onfocused: vi.fn(),
        draggable: true,
      },
    });

    const barBtn = container.querySelector<HTMLButtonElement>('[data-bar="m1"]');
    if (!barBtn) throw new Error('missing milestone button');
    expect(barBtn).toHaveAttribute('data-milestone', '');
    expect(barBtn).toHaveAttribute('aria-roledescription', 'Milestone');
    expect(barBtn.className).toContain('z-2');
    expect(barBtn.querySelector('[data-milestone-hit]')).not.toBeNull();
    expect(container.querySelector('[data-milestone-diamond]')).not.toBeNull();

    // Grips sit outside the rotated diamond tips (`center ± MILESTONE_HALF_DIAGONAL`) with lower z-index
    const center = line.bar.x + line.bar.width / 2;
    const startGrip = container.querySelector<HTMLElement>('[data-grip="start"]');
    const endGrip = container.querySelector<HTMLElement>('[data-grip="end"]');
    expect(startGrip?.className).toContain('z-1');
    expect(endGrip?.className).toContain('z-1');
    expect(startGrip?.style.left).toBe(`${center - MILESTONE_HALF_DIAGONAL}rem`);
    expect(endGrip?.style.left).toBe(`${center + MILESTONE_HALF_DIAGONAL}rem`);

    // Default `axisWidth = Infinity` must NOT emit invalid `max-width: Infinityrem`
    const label = container.querySelector<HTMLElement>('[data-milestone-label]');
    expect(label).not.toBeNull();
    expect((label?.textContent ?? '').trim()).toBe('Launch Milestone');
    expect(label?.getAttribute('style') ?? '').not.toContain('Infinity');

    // Keyboard navigation and click open work identically to regular bars
    await fireEvent.keyDown(barBtn, { key: 'ArrowDown' });
    expect(onkeys).toHaveBeenCalledTimes(1);
    await fireEvent.click(barBtn);
    expect(onopen).toHaveBeenCalledExactlyOnceWith('m1');

    // Dragging a late milestone keeps destructive colors instead of flipping to primary
    await rerender({
      line: makeCardLine({ late: true }),
      axisWidth: 30,
      current: true,
      href: '/card/m1',
      viaTitle: false,
      pointed: false,
      onopen,
      onopentitle: vi.fn(),
      onkeys,
      onfocused: vi.fn(),
      draggable: true,
      dragged: {
        first: '2026-11-14',
        milestone: true,
        box: { x: 6, width: 0.75, fromBefore: false, toAfter: false },
        days: 'November 14',
        label: () => ({ x: 6.4, part: 0.5 }),
      },
    });
    const draggedDiamond = container.querySelector('[data-milestone-diamond]');
    expect(draggedDiamond?.className).toContain('bg-destructive');
    expect(draggedDiamond?.className).not.toContain('bg-primary');

    // When dragged out to a multi-day range (`milestone: false`), morphs into a regular bar
    await rerender({
      line,
      axisWidth: 30,
      current: true,
      href: '/card/m1',
      viaTitle: false,
      pointed: false,
      onopen,
      onopentitle: vi.fn(),
      onkeys,
      onfocused: vi.fn(),
      draggable: true,
      dragged: {
        first: '2026-11-12',
        milestone: false,
        box: { x: 4.5, width: 3.75, fromBefore: false, toAfter: false },
        days: 'November 12 – November 16',
        label: () => ({ x: 6, part: 0.5 }),
      },
    });
    expect(barBtn).not.toHaveAttribute('data-milestone');
    expect(container.querySelector('[data-milestone-diamond]')).toBeNull();
  });
});
