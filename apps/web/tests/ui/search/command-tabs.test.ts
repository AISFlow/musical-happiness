/**
 * The tabs of the course or the trip shown, as commands of the search (⌘K): those its own bar
 * has, what is open there staying open, and none of a course that is not the one shown.
 */
import { cleanup, screen, waitFor } from '@testing-library/svelte';
import { afterEach, beforeAll, describe, expect, it, vi } from 'vitest';

import { CourseStore } from '$lib/state/course.svelte.ts';
import { TripStore } from '$lib/state/trip.svelte.ts';

import {
  chosen,
  field,
  openPalette,
  paletteWorld,
  placesIn,
  press,
  typeIn,
} from './palette-support.ts';

beforeAll(() => {
  // jsdom lays nothing out: the chosen row is scrolled to in a browser alone.
  Element.prototype.scrollIntoView = vi.fn();
});

const closing: (() => void)[] = [];
afterEach(() => {
  cleanup();
  for (const close of closing.splice(0)) close();
  vi.restoreAllMocks();
});

const tabs = (): (string | undefined)[] =>
  Array.from(document.querySelectorAll<HTMLElement>('[data-command^="tab-"]')).map(
    (row) => row.dataset.command,
  );

/** A course of one unit, on the page at that unit. */
async function onCourse(scheduledDate?: string) {
  const made = await paletteWorld();
  await made.workspace.load(made.shared);
  const { course: courses } = made.backend;
  const { id: courseId } = await courses.createCourse(made.shared, {
    title: '수학 I',
    visibility: 'open',
  });
  const lecture = { kind: 'unit', title: '01강 극한' } as const;
  const { id: unitId } = await courses.createUnit(courseId, { ...lecture, scheduledDate });
  const store = new CourseStore(made.workspace, courseId);
  closing.push(() => {
    store.close();
  });
  await store.load({ activeTab: 'units' });
  made.workspace.activateContainer(store);
  made.router.go({ workspaceId: made.shared, courseId, unitId });
  return { ...made, courses, store, courseId, unitId };
}

it('finds the pages of today and the move here by the words a student has for them', async () => {
  const made = await paletteWorld();
  await made.workspace.load(made.shared);
  await openPalette(made);
  const found: Record<string, string | undefined> = {};
  for (const word of ['인강', '학습 일정', 'csat', '플래시카드', 'fsrs', '옵시디언', 'notion']) {
    await typeIn('search-field', `>${word}`);
    found[word] = chosen()?.dataset.command?.slice(3);
  }
  expect(found).toEqual({
    인강: 'learning-today',
    '학습 일정': 'learning-today',
    csat: 'learning-today',
    플래시카드: 'reviews-today',
    fsrs: 'reviews-today',
    옵시디언: 'migrate',
    notion: 'migrate',
  });
});

describe('the tabs of a course', () => {
  it('go from a unit to the schedule in a word, the unit staying open', async () => {
    const made = await onCourse('2026-12-30');
    await openPalette(made);
    await typeIn('search-field', '>');
    expect(tabs()).toEqual(['tab-units', 'tab-schedule']);
    expect(screen.getByTestId('command-views')).toHaveAccessibleName('Views here');
    await typeIn('search-field', '>일정');
    await press(field(), 'Enter');
    await waitFor(() => {
      expect(made.router.route).toMatchObject({ courseTab: 'schedule', unitId: made.unitId });
    });
  });

  it('are those with something in them, and none for the units alone', async () => {
    const made = await onCourse();
    await openPalette(made);
    await typeIn('search-field', '>');
    expect(tabs()).toEqual([]);
    const exam = { title: '6월 모의평가', examDate: '2026-12-30', maxScore: 100 };
    await made.courses.exams.create(made.courseId, exam);
    await made.store.load({ activeTab: 'exams' });
    await waitFor(() => {
      expect(tabs()).toEqual(['tab-units', 'tab-schedule', 'tab-exams']);
    });
  });

  it('are none on the page of another', async () => {
    const made = await onCourse('2026-12-30');
    made.router.go({ workspaceId: made.shared, courseId: '01930000-0000-7000-8000-000000000903' });
    await openPalette(made);
    await typeIn('search-field', '>');
    expect(tabs()).toEqual([]);
  });
});

describe('the panes of a trip', () => {
  async function onTrip() {
    const made = await paletteWorld();
    const { trip } = await placesIn(made, made.shared);
    await made.workspace.load(made.shared);
    const store = new TripStore(made.backend, made.shared, trip.id);
    closing.push(() => {
      store.close();
    });
    await store.load();
    made.workspace.activateContainer(store);
    made.router.go({ workspaceId: made.shared, tripId: trip.id, tripNote: 'n1' });
    return made;
  }

  it('are gone to, the note staying open', async () => {
    const made = await onTrip();
    await openPalette(made);
    await typeIn('search-field', '>');
    expect(tabs()).toEqual(['tab-notes', 'tab-map', 'tab-money']);
    await typeIn('search-field', '>경비');
    await waitFor(() => {
      expect(tabs()[0]).toBe('tab-money');
    });
    await typeIn('search-field', '>View: Map');
    await press(field(), 'Enter');
    await waitFor(() => {
      expect(made.router.route).toMatchObject({ tripTab: 'map', tripNote: 'n1' });
    });
  });
});
