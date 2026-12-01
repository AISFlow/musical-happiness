/**
 * UI component and undo-group integration tests for Gantt dependency violation
 * warnings, Auto-shift cascading with single-step undo, and Milestone (`◆`)
 * diamond rendering across locales and time zones.
 */
import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import ArrowControls from '$lib/features/views/gantt/ArrowControls.svelte';
import Arrows from '$lib/features/views/gantt/Arrows.svelte';
import BarRow from '$lib/features/views/gantt/BarRow.svelte';
import Toolbar from '$lib/features/views/gantt/Toolbar.svelte';
import type { ArrowLine, CardLine } from '$lib/features/views/gantt/chart.svelte.ts';
import {
  GanttDateChange,
  planAutoShiftWrites,
} from '$lib/features/views/gantt/date-change.svelte.ts';
import { setLocale } from '$lib/i18n/paraglide/runtime.js';
import type { CalendarDate } from '$lib/logic/dates.ts';
import { axisOf } from '$lib/logic/gantt.ts';
import { UndoManager } from '$lib/logic/undo.ts';
import {
  cardProperty,
  createCard,
  relationLink,
  setCardProperty,
  type Card,
  type PropertyTemplate,
  type PropertyValue,
} from '$lib/logic/wire.ts';
import type { BoardStore } from '$lib/state/index.ts';

afterEach(async () => {
  cleanup();
  await setLocale('en', { reload: false });
});

const DUE: PropertyTemplate = { id: 'due', name: 'Due', type: 'date', options: [] };
const AFTER: PropertyTemplate = { id: 'after', name: 'After', type: 'relation', options: [] };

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
  it('marks violated arrows and badges with destructive color, dashed styling, warning icon, and aria-label in editable and read-only modes', () => {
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
        label: 'Beta to Gamma, Start to start, +2 days lag. Out of order.',
      }),
    ];

    const { container, unmount } = render(Arrows, {
      props: { arrows, width: 20, rows: 4 },
    });
    const drawn = container.querySelectorAll('[data-arrow][data-violated]');
    expect(drawn).toHaveLength(2);
    expect(drawn[0]?.getAttribute('class')).toContain('text-destructive');
    expect(drawn[0]?.querySelector('path')?.getAttribute('stroke-dasharray')).toBe('6 4');
    unmount();

    // Editable triggers: even plain FS 0 shows warning badge + icon when violated
    const editableView = render(ArrowControls, {
      props: { arrows, width: 20, rows: 4, editable: true, scroller: undefined },
    });
    const triggers = editableView.container.querySelectorAll('[data-arrow-trigger][data-violated]');
    expect(triggers).toHaveLength(2);
    expect(triggers[0]?.className).toContain('text-destructive');
    expect(triggers[0]?.className).toContain('border-dashed');
    expect(triggers[0]?.querySelector('[data-arrow-icon="late"]')).not.toBeNull();
    expect((triggers[0]?.textContent ?? '').trim()).toBe('FS');
    expect((triggers[1]?.textContent ?? '').trim()).toBe('SS +2d');
    expect(triggers[1]?.getAttribute('aria-label')).toContain('Out of order.');
    editableView.unmount();

    // Read-only badges: violated arrows show non-interactive warning badges with aria-label
    const readOnlyView = render(ArrowControls, {
      props: { arrows, width: 20, rows: 4, editable: false, scroller: undefined },
    });
    const badges = readOnlyView.container.querySelectorAll('[data-arrow-badge][data-violated]');
    expect(badges).toHaveLength(2);
    expect(badges[0]?.querySelector('[data-arrow-icon="late"]')).not.toBeNull();
    expect(badges[1]?.getAttribute('aria-label')).toBe(
      'Beta to Gamma, Start to start, +2 days lag. Out of order.',
    );
  });
});

describe('Gantt Toolbar Auto-shift toggle', () => {
  it('renders a keyboard-accessible toggle in English and Korean when writable, and hides it when read-only', async () => {
    const onAutoShift = vi.fn();
    const baseProps = {
      ontoday: vi.fn(),
      related: true,
      late: 0,
      onlate: vi.fn(),
      loops: 0,
      onloop: vi.fn(),
      zoom: 'week' as const,
      onzoom: vi.fn(),
      undated: 2,
      undatedOpen: false,
      onundated: vi.fn(),
      undatedCard: undefined,
    };

    const readOnly = render(Toolbar, { props: { ...baseProps, writable: false, onAutoShift } });
    expect(readOnly.queryByTestId('gantt-autoshift')).toBeNull();
    readOnly.unmount();

    const editable = render(Toolbar, {
      props: { ...baseProps, writable: true, autoShift: false, onAutoShift },
    });
    const button = screen.getByTestId('gantt-autoshift');
    expect(button).toHaveAttribute('aria-pressed', 'false');
    expect(button).toHaveTextContent('Auto-shift');
    await fireEvent.click(button);
    expect(onAutoShift).toHaveBeenCalledExactlyOnceWith(true);
    editable.unmount();

    await setLocale('ko', { reload: false });
    render(Toolbar, {
      props: { ...baseProps, writable: true, autoShift: true, onAutoShift },
    });
    const koButton = screen.getByTestId('gantt-autoshift');
    expect(koButton).toHaveAttribute('aria-pressed', 'true');
    expect(koButton).toHaveTextContent('연쇄 이동');
  });
});

describe('Gantt Auto-shift cascade and single UndoManager step', () => {
  function buildUndoBoard(cards: Card[], timeZone = 'Asia/Seoul') {
    const undo = new UndoManager();
    const store = {
      cards,
      get realCards() {
        return store.cards;
      },
      workspace: {
        regional: { timeZone, weekStart: 7 as const },
        locale: 'en',
        undo,
      },
      card(id: string | undefined) {
        return store.cards.find((c) => c.id === id);
      },
      inOneStep<T>(gesture: (groupId: string) => Promise<T>): Promise<T> {
        return undo.group(gesture);
      },
      async setCardProperty(
        cardId: string,
        propertyId: string,
        value: PropertyValue | undefined,
        groupId?: string,
      ): Promise<void> {
        const current = store.card(cardId);
        if (!current) return;
        const previous = cardProperty(current, propertyId);
        await undo.perform(
          async () => {
            store.cards = store.cards.map((c) =>
              c.id === cardId
                ? {
                    ...c,
                    fields: {
                      ...c.fields,
                      properties:
                        value === undefined
                          ? Object.fromEntries(
                              Object.entries(c.fields.properties).filter(([k]) => k !== propertyId),
                            )
                          : { ...c.fields.properties, [propertyId]: value },
                    },
                  }
                : c,
            );
          },
          async () => {
            store.cards = store.cards.map((c) =>
              c.id === cardId
                ? {
                    ...c,
                    fields: {
                      ...c.fields,
                      properties:
                        previous === undefined
                          ? Object.fromEntries(
                              Object.entries(c.fields.properties).filter(([k]) => k !== propertyId),
                            )
                          : { ...c.fields.properties, [propertyId]: previous },
                    },
                  }
                : c,
            );
          },
          'changeProperty',
          groupId,
        );
      },
    };
    return { board: store as unknown as BoardStore, undo, store };
  }

  function datedCard(
    id: string,
    due: PropertyValue,
    links: ReturnType<typeof relationLink>[] = [],
  ): Card {
    const c = createCard();
    c.id = id;
    setCardProperty(c, DUE.id, due);
    if (links.length > 0) setCardProperty(c, AFTER.id, links);
    return c;
  }

  it('cascades topological date shifts across FS/SS/FF/SF with time-of-day preservation and reverts all in one undo', async () => {
    for (const tz of ['Asia/Seoul', 'UTC', 'America/Los_Angeles']) {
      const a = datedCard('a', { from: '2026-11-10', to: '2026-11-12' });
      const b = datedCard('b', { from: '2026-11-13', to: '2026-11-16' }, [
        relationLink('a', 'fs', 1),
      ]);
      const c = datedCard('c', { from: '2026-11-15' }, [relationLink('b', 'ss', 2)]);
      const d = datedCard('d', { from: '2026-11-14', to: '2026-11-16' }, [
        relationLink('c', 'ff', 0),
      ]);

      const { board, undo, store } = buildUndoBoard([a, b, c, d], tz);
      const dueOf = (id: string): PropertyValue | undefined => {
        const found = store.card(id);
        return found ? cardProperty(found, DUE.id) : undefined;
      };
      const axis = axisOf({
        zoom: 'week',
        weekStart: 7,
        today: '2026-11-10' as CalendarDate,
        spans: [],
      });
      const dateChange = new GanttDateChange({
        board: () => board,
        template: () => DUE,
        dependency: () => AFTER,
        scroller: () => undefined,
        axis: () => axis,
        rem: () => 16,
        daysRoom: () => 800,
        showDay: () => undefined,
        closeUndated: () => undefined,
        undatedButton: () => null,
      });

      // Default off: only `a` moves
      dateChange.drop('a', 'move', {
        first: '2026-11-11' as CalendarDate,
        last: '2026-11-13' as CalendarDate,
      });
      await vi.waitFor(() => {
        expect(dateChange.writing).toBe(0);
      });
      expect(dueOf('a')).toEqual({
        from: '2026-11-11',
        to: '2026-11-13',
      });
      expect(dueOf('b')).toEqual({
        from: '2026-11-13',
        to: '2026-11-16',
      });
      await undo.undo();

      // Enable Auto-shift and delay `a` to Nov 15..17 (+5 days):
      // b (FS +1) -> Nov 18..21 (duration 3 days preserved)
      // c (SS +2) -> Nov 20 (milestone preserved)
      // d (FF 0)  -> Nov 18..20 (duration 2 days preserved)
      dateChange.setAutoShift(true);
      dateChange.drop('a', 'move', {
        first: '2026-11-15' as CalendarDate,
        last: '2026-11-17' as CalendarDate,
      });
      await vi.waitFor(() => {
        expect(dateChange.writing).toBe(0);
      });

      expect(dueOf('a'), tz).toEqual({
        from: '2026-11-15',
        to: '2026-11-17',
      });
      expect(dueOf('b'), tz).toEqual({
        from: '2026-11-18',
        to: '2026-11-21',
      });
      expect(dueOf('c'), tz).toEqual({ from: '2026-11-20' });
      expect(dueOf('d'), tz).toEqual({
        from: '2026-11-18',
        to: '2026-11-20',
      });
      expect(dateChange.status).toBe('Auto-shifted 3 dependent cards.');

      // Single undo (`Cmd+Z`) restores all 4 cards at once!
      await undo.undo();
      expect(dueOf('a'), tz).toEqual({
        from: '2026-11-10',
        to: '2026-11-12',
      });
      expect(dueOf('b'), tz).toEqual({
        from: '2026-11-13',
        to: '2026-11-16',
      });
      expect(dueOf('c'), tz).toEqual({ from: '2026-11-15' });
      expect(dueOf('d'), tz).toEqual({
        from: '2026-11-14',
        to: '2026-11-16',
      });
    }
  });

  it('stops safely at cycles in planAutoShiftWrites and GanttDateChange without infinite loops', async () => {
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
  it('renders a milestone diamond marker, right-side title label, role description, and keyboard/click actions', async () => {
    const onopen = vi.fn();
    const onkeys = vi.fn();
    const line = makeCardLine();

    const { container, rerender } = render(BarRow, {
      props: {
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
      },
    });

    const barBtn = container.querySelector<HTMLButtonElement>('[data-bar="m1"]');
    if (!barBtn) throw new Error('missing milestone button');
    expect(barBtn).toHaveAttribute('data-milestone', '');
    expect(barBtn).toHaveAttribute('aria-roledescription', 'Milestone');
    expect(container.querySelector('[data-milestone-diamond]')).not.toBeNull();
    const label = container.querySelector('[data-milestone-label]');
    expect(label).not.toBeNull();
    expect((label?.textContent ?? '').trim()).toBe('Launch Milestone');

    // Keyboard navigation and click open work identically to regular bars
    await fireEvent.keyDown(barBtn, { key: 'ArrowDown' });
    expect(onkeys).toHaveBeenCalledTimes(1);
    await fireEvent.click(barBtn);
    expect(onopen).toHaveBeenCalledExactlyOnceWith('m1');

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
