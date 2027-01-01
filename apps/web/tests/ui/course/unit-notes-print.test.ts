/**
 * The reader's notes on a unit, on paper (UnitNotesPanel.svelte): what was written, with its
 * kind and its time, and nothing that is pressed or typed into (`data-print-hide`).
 */
import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/svelte';
import { afterEach, expect, it } from 'vitest';

import UnitNotesPanel from '$lib/features/course/UnitNotesPanel.svelte';
import { CourseStore } from '$lib/state/course.svelte.ts';
import { courseReviews } from '$lib/state/unit-reviews.svelte.ts';

import { setup } from '../../state/support.ts';

afterEach(cleanup);

/** The panel of a unit with `notes`, as one who has just begun a note sees it. */
async function openPanel(notes: readonly string[]) {
  const { backend, workspace, world } = setup();
  await workspace.load();
  const { course: courses } = backend;
  const { id } = await courses.createCourse(world.workspace.id, { title: 'C', visibility: 'open' });
  const unit = await courses.createUnit(id, { kind: 'unit', title: 'Sorting' });
  const course = new CourseStore(workspace, id);
  await course.load();
  for (const content of notes) {
    await courses.reviews.createUnitNote(id, unit.id, { kind: 'question', content });
  }
  render(UnitNotesPanel, { course, unitId: unit.id, startedFor: unit.id });
  const panel = await screen.findByTestId('unit-notes-panel');
  /** The server gives the notes no more, when they are read again. */
  const loseThem = () => {
    courses.reviews.listMyUnitNotes = () => Promise.reject(new Error('offline'));
    return courseReviews(course).loadNotes(unit.id);
  };
  return { panel, loseThem };
}

const isPrinted = (element: Element) => element.closest('[data-print-hide]') === null;
const printed = (panel: Element, what: string) =>
  [...panel.querySelectorAll(what)].filter(isPrinted);

it('prints the notes, and none of the buttons and fields about them', async () => {
  const { panel } = await openPanel(['Why n log n?', 'Is it stable?']);
  const notes = await screen.findAllByTestId('unit-note-content');
  const kinds = screen.getAllByTestId('unit-note-kind-badge');
  expect([...notes, ...kinds].filter(isPrinted)).toHaveLength(4);
  expect(isPrinted(screen.getByRole('heading', { name: 'Personal study notes' }))).toBe(true);
  // Each of them is there to be pressed: the filter, the form, and the two of a note.
  expect(panel.querySelectorAll('button').length).toBeGreaterThan(8);
  expect(printed(panel, 'button, textarea, form')).toEqual([]);
});

it('prints a note being edited as it is written so far, and not the field, which cuts it off', async () => {
  const { panel } = await openPanel(['Why n log n?']);
  await fireEvent.click(await screen.findByTestId('unit-note-edit'));
  const written = Array.from({ length: 9 }, (_, at) => `Line ${at}`).join('\n');
  await fireEvent.input(screen.getByTestId('unit-note-edit-input'), { target: { value: written } });
  await fireEvent.click(screen.getByTestId('unit-note-edit-kind-mistake'));
  expect(printed(panel, 'button, textarea, form')).toEqual([]);
  const paper = screen.getByTestId('unit-note-edit-printed');
  expect(isPrinted(paper)).toBe(true);
  expect(paper.querySelector('p')?.textContent).toBe(written);
  expect(paper).toHaveTextContent(/^Mistake now Line 0/);
});

it.each([
  ['the filter leaves none of them', 'unit-notes-filter-mistake'],
  ['they could not be read again', undefined],
])('prints no heading over nothing when %s', async (_, filter) => {
  const { panel, loseThem } = await openPanel(['Why n log n?']);
  await screen.findByTestId('unit-note-content');
  expect(isPrinted(panel)).toBe(true);
  await (filter ? fireEvent.click(screen.getByTestId(filter)) : loseThem());
  await waitFor(() => {
    expect(screen.queryByTestId('unit-note-content')).toBeNull();
  });
  expect(isPrinted(panel)).toBe(false);
});

it('prints nothing of a unit without notes, where one was only begun', async () => {
  const { panel } = await openPanel([]);
  expect(screen.getByTestId('unit-note-input')).toBeInTheDocument();
  expect(isPrinted(panel)).toBe(false);
});
