/** What the units due today and overdue come to, and the courses shown alone (`LearningTodayView`). */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, describe, expect, it, vi } from 'vitest';

import { amountTotals, coursePaces } from '$lib/features/course/learning-pace.ts';
import LearningTodayView from '$lib/features/course/LearningTodayView.svelte';
import type { LearningTodayItem } from '$lib/state/course-types.ts';
import { LearningTodayStore } from '$lib/state/learning-today.svelte.ts';

import { setup } from '../../state/support.ts';

afterEach(() => {
  cleanup();
});

const unit = (
  courseTitle: string,
  title: string,
  amount: number | null = null,
  amountUnit: LearningTodayItem['amountUnit'] = null,
): LearningTodayItem => ({
  courseId: courseTitle.toLowerCase() || 'unnamed',
  courseTitle,
  unitId: title,
  parentId: '',
  title,
  amount,
  amountUnit,
  scheduledDate: '2026-12-02',
  myPlannedDate: null,
  effectiveDate: '2026-12-02',
});

describe('the pace of the units', () => {
  it('counts each course once, by name, and keeps two of one name apart', () => {
    const twin = { ...unit('Rust', 'r9'), courseId: 'another' };
    expect(coursePaces([unit('Rust', 'r1'), unit('', 'u1')], [unit('Go', 'g1'), twin])).toEqual([
      { courseId: 'unnamed', courseTitle: '', overdue: 1, today: 0 },
      { courseId: 'go', courseTitle: 'Go', overdue: 0, today: 1 },
      { courseId: 'another', courseTitle: 'Rust', overdue: 0, today: 1 },
      { courseId: 'rust', courseTitle: 'Rust', overdue: 1, today: 0 },
    ]);
  });

  it('adds amounts up by their unit, and nothing that is no amount', () => {
    const items = [
      unit('A', '1', 20, 'pages'),
      unit('A', '2', 30, 'minutes'),
      unit('B', '3', 12, 'pages'),
      unit('B', '4', 4),
      unit('B', '5', Number.NaN, 'problems'),
      unit('B', '6', Infinity, 'minutes'),
      unit('B', '7', -3, 'pages'),
      unit('B', '8', null, 'pages'),
    ];
    expect(amountTotals(items)).toEqual([
      { unit: 'minutes', total: 30 },
      { unit: 'pages', total: 32 },
      { unit: null, total: 4 },
    ]);
  });
});

describe('the courses of today’s learning', () => {
  function shown(overdue: LearningTodayItem[], today: LearningTodayItem[]) {
    const { workspace } = setup();
    const store = new LearningTodayStore(workspace);
    Object.assign(store, { status: 'ready', overdueUnits: overdue, todayUnits: today });
    vi.spyOn(store, 'completeUnit').mockImplementation(({ unitId }) => {
      store.overdueUnits = store.overdueUnits.filter((one) => one.unitId !== unitId);
      store.todayUnits = store.todayUnits.filter((one) => one.unitId !== unitId);
      return Promise.resolve(true);
    });
    render(LearningTodayView, {
      props: {
        store,
        workspaceId: 'w',
        timeZone: 'UTC',
        unitHref: () => '#',
        onOpenUnit: vi.fn(),
        onRefresh: vi.fn(),
      },
    });
    return store;
  }
  const titles = () =>
    screen.getAllByTestId('learning-item-title').map((one) => one.textContent.trim());
  const chips = () => screen.queryAllByTestId('learning-course-chip');
  const chip = (id: string): HTMLElement => {
    const found = chips().find((one) => one.dataset.course === id);
    if (!found) throw new Error(`no course ${id}`);
    return found;
  };
  const complete = async (title: string) => {
    await fireEvent.click(screen.getByRole('button', { name: `Mark ${title} complete` }));
  };
  const amounts = () => screen.queryByTestId('learning-pace-amounts')?.textContent.trim();

  it('shows one course alone, its counts and its amounts, and all of them again', async () => {
    shown(
      [unit('Rust', 'Traits', 20, 'pages'), unit('Go', 'Channels', 30, 'minutes')],
      [unit('Rust', 'Macros', 5, 'pages')],
    );
    expect(chips().map((one) => one.textContent.replace(/\s+/g, ' ').trim())).toEqual([
      'All courses',
      'Go Overdue 1',
      'Rust Overdue 1 · Today 1',
    ]);
    expect(chip('all')).toHaveAttribute('aria-pressed', 'true');
    expect(amounts()).toBe('Study amount: 30 min · 25 pages');

    await fireEvent.click(chip('go'));
    expect(titles()).toEqual(['Channels']);
    expect(chip('go')).toHaveAttribute('aria-pressed', 'true');
    expect(chip('all')).toHaveAttribute('aria-pressed', 'false');
    expect(amounts()).toBe('Study amount: 30 min');
    expect(screen.queryByTestId('learning-today-section')).toBeNull();
    // The summary above goes on telling the whole of the day.
    expect(screen.getByTestId('learning-today-overdue-summary')).toHaveTextContent('Overdue 2');

    await fireEvent.click(chip('all'));
    expect(titles()).toEqual(['Traits', 'Channels', 'Macros']);
  });

  it('keeps the course and the focus as units are ticked off, and shows all after its last', async () => {
    const store = shown(
      [unit('Go', 'Channels'), unit('Rust', 'Traits')],
      [unit('Rust', 'Macros'), unit('C', 'Pointers')],
    );
    await fireEvent.click(chip('rust'));
    await complete('Traits');
    await waitFor(() => {
      expect(titles()).toEqual(['Macros']);
    });
    expect(screen.getByTestId('learning-item-complete')).toHaveFocus();
    await complete('Macros');
    await waitFor(() => {
      expect(titles()).toEqual(['Channels', 'Pointers']);
    });
    expect(chip('all')).toHaveAttribute('aria-pressed', 'true');
    expect(screen.getAllByTestId('learning-item-complete')[0]).toHaveFocus();
    // A unit the course is given later does not hide the others again.
    store.todayUnits = [...store.todayUnits, unit('Rust', 'Unsafe')];
    await waitFor(() => {
      expect(titles()).toEqual(['Channels', 'Pointers', 'Unsafe']);
    });
  });

  it('offers no choice of one course, and no amounts where none was given', () => {
    shown([unit('Rust', 'Traits', 3, 'problems')], [unit('Rust', 'Macros')]);
    expect(chips()).toEqual([]);
    expect(amounts()).toBe('Study amount: 3 problems');
    cleanup();
    shown([], [unit('Rust', 'Macros')]);
    expect(screen.queryByTestId('learning-pace')).toBeNull();
  });
});
