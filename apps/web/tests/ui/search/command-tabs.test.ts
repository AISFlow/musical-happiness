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

/** Makes the window as wide as a trip needs for all its panes at once, or narrow again. */
const widen = vi.hoisted(() => {
  const plain = window.matchMedia.bind(window);
  let asked: MediaQueryList | undefined;
  window.matchMedia = (query) => {
    const list = plain(query);
    if (query === '(min-width: 1024px)') asked = list;
    return list;
  };
  return (matches: boolean): void => {
    asked = asked && Object.assign(asked, { matches });
    asked?.dispatchEvent(new Event('change'));
  };
});

beforeAll(() => {
  // jsdom lays nothing out: the chosen row is scrolled to in a browser alone.
  Element.prototype.scrollIntoView = vi.fn();
});

const stores: { close: () => void }[] = [];
afterEach(() => {
  cleanup();
  for (const store of stores.splice(0)) store.close();
  vi.restoreAllMocks();
});

const tabs = (): (string | undefined)[] =>
  Array.from(document.querySelectorAll<HTMLElement>('[data-command^="tab-"]')).map(
    (row) => row.dataset.command,
  );

const waitForTabs = (...there: string[]) =>
  waitFor(() => {
    expect(tabs()).toEqual(there);
  });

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
  stores.push(store);
  await store.load({ activeTab: 'units' });
  made.workspace.activateContainer(store);
  made.router.go({ workspaceId: made.shared, courseId, unitId });
  return { ...made, courses, store, courseId, unitId };
}

it.each([
  ['learning-today', ['인강', '학습 일정', 'csat']],
  ['reviews-today', ['플래시카드', 'fsrs']],
  ['migrate', ['옵시디언', 'notion']],
])('finds %s by the words a student has for it', async (page, words) => {
  const made = await paletteWorld();
  await made.workspace.load(made.shared);
  await openPalette(made);
  for (const word of words) {
    await typeIn('search-field', `>${word}`);
    expect(chosen()?.dataset.command, word).toBe(`go-${page}`);
  }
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
    // Open with nothing in it, as the panel opens the schedule: there is a way back.
    const at = { workspaceId: made.shared, courseId: made.courseId } as const;
    made.router.go({ ...at, courseTab: 'schedule' });
    await waitForTabs('tab-units', 'tab-schedule');
    made.router.go(at);
    const exam = { title: '6월 모의평가', examDate: '2026-12-30', maxScore: 100 };
    await made.courses.exams.create(made.courseId, exam);
    await made.store.load({ activeTab: 'exams' });
    await waitForTabs('tab-units', 'tab-schedule', 'tab-exams');
    // On the page of another there are none of this one's.
    made.router.go({ ...at, courseId: '01930000-0000-7000-8000-000000000903' });
    await waitForTabs();
  });
});

describe('the panes of a trip', () => {
  async function onTrip() {
    const made = await paletteWorld();
    const { trip } = await placesIn(made, made.shared);
    await made.workspace.load(made.shared);
    const store = new TripStore(made.backend, made.shared, trip.id);
    stores.push(store);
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
    // A window that shows them all has none to go to.
    widen(true);
    await waitForTabs();
    widen(false);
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
