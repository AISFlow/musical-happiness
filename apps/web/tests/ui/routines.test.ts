/**
 * UI regression tests for routines components: team participant user-name
 * resolution, guest route gating, midnight rollover, TodayRoutinesStrip
 * unmount/optimistic-reload hygiene, GrassHeatmap roving tabindex and 390px
 * tooltip clamping, and RoutineDayEditor draft preservation plus SVG focus
 * return in desktop Dialog mode.
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import WorkspacePane from '../../src/app/WorkspacePane.svelte';
import { Router } from '../../src/app/router.svelte.ts';
import GrassHeatmap from '$lib/features/routines/GrassHeatmap.svelte';
import RoutineDayEditor from '$lib/features/routines/RoutineDayEditor.svelte';
import RoutineTeamPanel from '$lib/features/routines/RoutineTeamPanel.svelte';
import RoutinesScreen from '$lib/features/routines/RoutinesScreen.svelte';
import TodayRoutinesStrip from '$lib/features/routines/TodayRoutinesStrip.svelte';
import { RoutinesStore } from '$lib/features/routines/routines.svelte.ts';
import { addDays } from '$lib/logic/routine-days.ts';
import type {
  PutRoutineLogRequest,
  RoutineList,
  RoutineParticipants,
  RoutinesApi,
  RoutineView,
  TodayRoutine,
  TodayRoutines,
} from '$lib/state/routine-types.ts';

import { setup } from '../state/support.ts';

const TODAY = '2026-12-08';
const YESTERDAY = '2026-12-07';

class NoResize {
  observe(): void {
    // jsdom test stub
  }
  unobserve(): void {
    // jsdom test stub
  }
  disconnect(): void {
    // jsdom test stub
  }
}

beforeEach(() => {
  vi.stubGlobal('ResizeObserver', NoResize);
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (error: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

function sampleRoutine(over: Partial<RoutineView> = {}): RoutineView {
  return {
    id: 'r1',
    workspaceId: 'ws1',
    title: 'Run',
    icon: '🏃',
    color: 'green',
    kind: 'check',
    unit: '',
    targetValue: 1,
    targetDaysPerWeek: 2,
    sortOrder: 0,
    createdAt: 1,
    updatedAt: 1,
    canEdit: true,
    logs: [],
    todayLog: null,
    currentWeeklyStreak: 0,
    bestWeeklyStreak: 0,
    thisWeekDone: 0,
    team: { participants: 0, checkedInToday: 0 },
    ...over,
  };
}

function sampleTodayRoutine(over: Partial<TodayRoutine> = {}): TodayRoutine {
  return {
    id: 'a',
    title: 'Stretch',
    icon: '',
    color: 'green',
    kind: 'check',
    unit: '',
    targetValue: 1,
    targetDaysPerWeek: 3,
    todayValue: 0,
    thisWeekDone: 0,
    currentWeeklyStreak: 0,
    ...over,
  };
}

function sampleList(routines: RoutineView[], today = TODAY): RoutineList {
  return {
    today,
    weekStart: '2026-12-07',
    from: addDays(today, -364),
    to: today,
    shared: true,
    routines,
  };
}

function mockApi(over: Partial<RoutinesApi> = {}): RoutinesApi {
  return {
    list: vi.fn(async () => sampleList([sampleRoutine()])),
    today: vi.fn(async () => ({ today: TODAY, routines: [] })),
    create: vi.fn(async () => sampleRoutine({ id: 'created' })),
    patch: vi.fn(async () => sampleRoutine()),
    remove: vi.fn(async () => undefined),
    putLog: vi.fn(async () => sampleRoutine()),
    deleteLog: vi.fn(async () => sampleRoutine()),
    participants: vi.fn(async () => ({
      today: TODAY,
      from: addDays(TODAY, -29),
      participants: [],
    })),
    ...over,
  };
}

async function withMockRoutines(api: RoutinesApi) {
  const made = setup();
  await made.workspace.load();
  vi.spyOn(made.backend, 'routines').mockResolvedValue(api);
  return made;
}

describe('RoutineTeamPanel, WorkspacePane guest guard, and RoutinesScreen', () => {
  it('calls workspace.learnUsers for team participants outside the initial user cache', async () => {
    const made = await withMockRoutines(
      mockApi({
        participants: vi.fn(async (): Promise<RoutineParticipants> => ({
          today: TODAY,
          from: addDays(TODAY, -29),
          participants: [
            { userId: 'u-member-11', thisWeekDone: 2, checkedInToday: true, days: [] },
          ],
        })),
      }),
    );
    const learnSpy = vi.spyOn(made.workspace, 'learnUsers').mockResolvedValue(undefined);
    const store = new RoutinesStore(made.workspace, made.world.workspace.id);
    render(RoutineTeamPanel, {
      workspace: made.workspace,
      store,
      routines: [sampleRoutine()],
      today: TODAY,
      locale: 'en-US',
    });

    await waitFor(() => {
      expect(learnSpy).toHaveBeenCalledWith(['u-member-11'], { members: true });
    });
    store.dispose();
  });

  it('renders NotFound for guests navigating directly to /w/{id}/routines', async () => {
    const made = setup();
    made.world.workspace.role = 'guest';
    await made.workspace.load();
    history.replaceState(null, '', `/w/${made.world.workspace.id}/routines`);
    const router = new Router('');

    render(WorkspacePane, {
      workspace: made.workspace,
      router,
      refused: null,
      onGoOn: () => undefined,
      onOpenLinked: () => undefined,
      openWorkspaces: [],
      onSso: async () => undefined,
    });

    await waitFor(() => {
      expect(screen.getByTestId('not-found')).toBeInTheDocument();
    });
    expect(screen.queryByTestId('routines-page')).toBeNull();
  });

  it('disables New routine while initial list is not loaded', async () => {
    const pending = deferred<RoutineList>();
    const made = await withMockRoutines(mockApi({ list: vi.fn(() => pending.promise) }));
    render(RoutinesScreen, { workspace: made.workspace, workspaceId: made.world.workspace.id });

    const button = screen.getByTestId('routine-new');
    expect(button).toBeDisabled();

    pending.resolve(sampleList([]));
    await waitFor(() => {
      expect(button).not.toBeDisabled();
    });
  });

  it('reloads RoutinesScreen automatically when DeviceToday crosses midnight', async () => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date('2026-12-08T23:59:59.000Z'));
    let calls = 0;
    const api = mockApi({
      list: vi.fn(async () => {
        calls += 1;
        return sampleList([], calls === 1 ? TODAY : '2026-12-09');
      }),
    });
    const made = await withMockRoutines(api);
    made.workspace.settings = { ...made.workspace.settings, timeZone: 'UTC' };
    render(RoutinesScreen, { workspace: made.workspace, workspaceId: made.world.workspace.id });

    await vi.advanceTimersByTimeAsync(10);
    expect(calls).toBe(1);
    await vi.advanceTimersByTimeAsync(2_000);
    expect(calls).toBe(2);
  });
});

describe('TodayRoutinesStrip disposal, concurrent taps, rounding, and rollover', () => {
  it('preserves pending tap B across reload triggered by failed tap A and rounds metric steps', async () => {
    const failA = deferred<RoutineView>();
    const okB = deferred<RoutineView>();
    const reload = deferred<TodayRoutines>();
    let todayCalls = 0;
    const putBodies: { id: string; value: number }[] = [];
    const stripData: TodayRoutines = {
      today: TODAY,
      routines: [
        sampleTodayRoutine({ id: 'a', title: 'Stretch' }),
        sampleTodayRoutine({
          id: 'b',
          title: 'Water',
          color: 'blue',
          kind: 'metric',
          unit: 'L',
          targetValue: 1,
          todayValue: 0.07,
        }),
      ],
    };
    const api = mockApi({
      today: vi.fn(() => {
        todayCalls += 1;
        return todayCalls === 1 ? Promise.resolve(stripData) : reload.promise;
      }),
      putLog: vi.fn<RoutinesApi['putLog']>((_ws, routineId, _date, body) => {
        putBodies.push({ id: routineId, value: body.value });
        return routineId === 'a' ? failA.promise : okB.promise;
      }),
    });
    const made = await withMockRoutines(api);
    vi.spyOn(made.workspace, 'report').mockImplementation(() => undefined);

    render(TodayRoutinesStrip, {
      workspace: made.workspace,
      workspaceId: made.world.workspace.id,
      href: '/routines',
      onOpenAll: () => undefined,
    });

    const [firstBtn, secondBtn] = await screen.findAllByTestId('today-routine');
    if (!firstBtn || !secondBtn) throw new Error('expected two routine buttons');
    await fireEvent.click(firstBtn);
    await fireEvent.click(secondBtn);
    expect(putBodies.find((entry) => entry.id === 'b')?.value).toBe(0.57);

    // Fail A -> triggers reload; resolve reload BEFORE B finishes -> B keeps 0.57 optimistically.
    failA.reject(new Error('404'));
    await waitFor(() => {
      expect(todayCalls).toBe(2);
    });
    reload.resolve(stripData);
    await waitFor(() => {
      expect(screen.getAllByTestId('today-routine')[1]).toHaveTextContent('0.57');
    });

    okB.resolve(
      sampleRoutine({
        id: 'b',
        kind: 'metric',
        targetValue: 1,
        todayLog: { date: TODAY, value: 0.57, note: '' },
        thisWeekDone: 0,
      }),
    );
  });

  it('does not call workspace.report if a write rejects after unmount and reloads past midnight', async () => {
    vi.useFakeTimers();
    vi.setSystemTime(new Date('2026-12-08T23:59:59.000Z'));
    const pending = deferred<RoutineView>();
    let todayCalls = 0;
    const api = mockApi({
      today: vi.fn(async () => {
        todayCalls += 1;
        return {
          today: todayCalls === 1 ? TODAY : '2026-12-09',
          routines: [sampleTodayRoutine({ id: 'a', title: 'Run' })],
        };
      }),
      putLog: vi.fn(() => pending.promise),
    });
    const made = await withMockRoutines(api);
    made.workspace.settings = { ...made.workspace.settings, timeZone: 'UTC' };
    const reportSpy = vi.spyOn(made.workspace, 'report').mockImplementation(() => undefined);

    const view = render(TodayRoutinesStrip, {
      workspace: made.workspace,
      workspaceId: made.world.workspace.id,
      href: '/routines',
      onOpenAll: () => undefined,
    });

    await vi.advanceTimersByTimeAsync(10);
    expect(todayCalls).toBe(1);
    await vi.advanceTimersByTimeAsync(2_000);
    expect(todayCalls).toBe(2);

    await fireEvent.click(screen.getByTestId('today-routine'));
    view.unmount();
    pending.reject(new Error('network'));
    await Promise.resolve();
    await Promise.resolve();
    expect(reportSpy).not.toHaveBeenCalled();
  });
});

describe('GrassHeatmap roving tabindex & tooltip clamp, RoutineDayEditor draft & focus return', () => {
  it('keeps one cell with tabindex=0 when today shifts westward and clamps tooltip at 324px', async () => {
    const routine = sampleRoutine({
      logs: [{ date: TODAY, value: 1, note: 'A very long note that should not overflow the card' }],
    });
    const view = render(GrassHeatmap, {
      routine,
      today: TODAY,
      locale: 'en-US',
      onPick: () => undefined,
    });

    const todayCell = screen
      .getByTestId('routine-grass')
      .querySelector(`rect[data-date="${TODAY}"]`);
    const grass = screen.getByTestId('routine-grass').closest('.grass');
    if (!todayCell || !grass) throw new Error('expected grass container and today cell');
    vi.spyOn(grass, 'getBoundingClientRect').mockReturnValue({
      left: 0,
      top: 0,
      right: 324,
      bottom: 120,
      width: 324,
      height: 120,
      x: 0,
      y: 0,
      toJSON: () => ({}),
    });
    vi.spyOn(todayCell, 'getBoundingClientRect').mockReturnValue({
      left: 310,
      top: 60,
      right: 320,
      bottom: 70,
      width: 10,
      height: 10,
      x: 310,
      y: 60,
      toJSON: () => ({}),
    });

    await fireEvent.focus(todayCell);
    const tip = screen.getByTestId('routine-grass-tip');
    expect(parseFloat(tip.style.left)).toBeLessThanOrEqual(324 - 128);

    // Shift today backward (westward timezone): active 2026-12-08 is now future -> clamp to 2026-12-07.
    await view.rerender({ routine, today: YESTERDAY, locale: 'en-US', onPick: () => undefined });
    const tabStops = screen.getByTestId('routine-grass').querySelectorAll('rect[tabindex="0"]');
    expect(tabStops).toHaveLength(1);
    expect(tabStops[0]?.getAttribute('data-date')).toBe(YESTERDAY);
  });

  it('preserves draft across background reload, disables note at 0, strips tabs, and returns focus to SVG rect', async () => {
    const putBodies: PutRoutineLogRequest[] = [];
    const base = sampleRoutine({ id: 'r1', kind: 'check', logs: [] });
    const api = mockApi({
      list: vi.fn(async () => sampleList([base])),
      putLog: vi.fn<RoutinesApi['putLog']>(async (_ws, _id, date, body) => {
        putBodies.push(body);
        return sampleRoutine({
          ...base,
          logs: [{ date, value: body.value, note: body.note ?? '' }],
          todayLog: { date, value: body.value, note: body.note ?? '' },
        });
      }),
    });
    const made = await withMockRoutines(api);
    const store = new RoutinesStore(made.workspace, made.world.workspace.id);
    await store.load();

    const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
    const rect = document.createElementNS('http://www.w3.org/2000/svg', 'rect');
    rect.setAttribute('tabindex', '0');
    svg.append(rect);
    document.body.append(svg);

    try {
      const view = render(RoutineDayEditor, {
        open: true,
        store,
        routine: store.routine('r1'),
        date: TODAY,
        locale: 'en-US',
        returnFocus: () => rect,
      });

      const noteInput = await screen.findByTestId('routine-day-note');
      expect(noteInput).toBeDisabled();

      await fireEvent.click(screen.getByTestId('routine-day-done'));
      expect(noteInput).not.toBeDisabled();
      await fireEvent.input(noteInput, { target: { value: 'Draft\r\n\tkept' } });

      await store.load();
      await view.rerender({
        open: true,
        store,
        routine: store.routine('r1'),
        date: TODAY,
        locale: 'en-US',
        returnFocus: () => rect,
      });
      expect(screen.getByTestId<HTMLTextAreaElement>('routine-day-note').value).toBe(
        'Draft\n\tkept',
      );

      await fireEvent.click(screen.getByTestId('routine-day-save'));
      await waitFor(() => {
        expect(putBodies[0]).toEqual({ value: 1, note: 'Draft\n kept' });
        expect(document.activeElement).toBe(rect);
      });
    } finally {
      svg.remove();
      store.dispose();
    }
  });
});
