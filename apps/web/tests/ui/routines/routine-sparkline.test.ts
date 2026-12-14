import { cleanup, fireEvent, render, screen } from '@testing-library/svelte';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

import RoutineSparkline from '$lib/features/routines/RoutineSparkline.svelte';
import type { RoutineView } from '$lib/state/routine-types.ts';

class NoResize {
  observe = vi.fn();
  unobserve = vi.fn();
  disconnect = vi.fn();
}

beforeEach(() => {
  vi.stubGlobal('ResizeObserver', NoResize);
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const ROUTINE: RoutineView = {
  id: 'r1',
  workspaceId: 'w1',
  title: 'Reading',
  icon: '',
  color: 'green',
  kind: 'metric',
  unit: 'min',
  targetValue: 30,
  targetDaysPerWeek: 5,
  sortOrder: 0,
  createdAt: 1,
  updatedAt: 1,
  canEdit: true,
  logs: [
    { date: '2026-11-20', value: 35, note: '' },
    { date: '2026-11-21', value: 40, note: '' },
  ],
  currentWeeklyStreak: 1,
  bestWeeklyStreak: 2,
  thisWeekDone: 2,
};

describe('RoutineSparkline span switcher', () => {
  it('switches between 30-day and 90-day spans cleanly', async () => {
    render(RoutineSparkline, {
      props: { routine: ROUTINE, today: '2026-11-21', locale: 'en' },
    });
    const span30 = screen.getByTestId('routine-span-30');
    const span90 = screen.getByTestId('routine-span-90');
    expect(span30).toHaveAttribute('aria-pressed', 'true');
    expect(span90).toHaveAttribute('aria-pressed', 'false');

    await fireEvent.click(span90);
    expect(span30).toHaveAttribute('aria-pressed', 'false');
    expect(span90).toHaveAttribute('aria-pressed', 'true');
  });
});
